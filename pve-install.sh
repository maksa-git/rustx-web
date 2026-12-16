#!/usr/bin/env bash
# ==============================================================================
# rustx-web — Proxmox VE Host TUI LXC Provisioner
# Spins up a Debian LXC (unprivileged by default, nesting=1) with rustx-shell +
# rustx-wm + TurboJPEG browser streaming ready out of the box.
#
# Run on Proxmox VE host as root:
#   bash -c "$(curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/pve-install.sh)"
# ==============================================================================
set -eEuo pipefail

RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
CYAN='\033[0;36m'
BOLD='\033[1m'
DIM='\033[2m'
NC='\033[0m'

REPO="${RUSTX_REPO:-maksa-git/rustx-web}"
BRANCH="${RUSTX_BRANCH:-master}"

# High-contrast Proxmox / Obsidian-Cobalt palette for whiptail (xterm.js + SSH safe)
export NEWT_COLORS='
  root=lightgray,black
  window=lightgray,black
  shadow=black,black
  border=brightblue,black
  title=white,blue
  textbox=white,black
  button=white,blue
  actbutton=black,brightcyan
  compactbutton=lightgray,black
  checkbox=white,black
  actcheckbox=black,brightcyan
  entry=white,blue
  label=brightcyan,black
  listbox=lightgray,black
  actlistbox=black,brightcyan
  actsellistbox=black,brightcyan
  sellistbox=white,blue
  helpline=brightcyan,black
  emptyscale=white,black
  fullscale=white,brightblue
'

CTID=""
CT_CREATED=0
CURRENT_STEP="Initialization"
TEMPLATE_VOL=""
PROVISIONED_IP=""
SVC_STATUS="active"

# Default provisioning parameters
HOSTNAME="rustx-desktop"
ROOTFS_STORAGE=""
TMPL_STORAGE=""
DISK_GB="8"
CORES="2"
RAM_MB="2048"
RESOLUTION="1920x1080"
BRIDGE="vmbr0"
NET_MODE="dhcp"
STATIC_CIDR=""
GATEWAY_IP=""
VLAN_TAG=""
HTTP_PORT="8080"
RUSTX_MODE="setup"
UNPRIVILEGED=1
FPS_TARGET="60"
JPEG_QUALITY="78"
CT_PASSWORD="rustx"
CT_PASSWORD_IS_DEFAULT=1
ENABLE_ZRAM="${ENABLE_ZRAM:-1}"

wt() {
    whiptail --backtitle "rustx-web · Pure-Rust Browser Desktop · Proxmox VE Installer" "$@" 3>&1 1>&2 2>&3 < /dev/tty
}

wt_box() {
    whiptail --backtitle "rustx-web · Pure-Rust Browser Desktop · Proxmox VE Installer" "$@" < /dev/tty > /dev/tty 2>&1
}

print_banner() {
    local host_name
    host_name=$(hostname -s 2>/dev/null || echo "proxmox")
    clear 2>/dev/null || true
    echo -e "${BLUE}┌────────────────────────────────────────────────────────────┐${NC}"
    echo -e "${BLUE}│${NC}  ${BOLD}${CYAN}rustx-web${NC} ${DIM}— Pure-Rust Browser Desktop + rustx-wm${NC}          ${BLUE}│${NC}"
    echo -e "${BLUE}│${NC}  ${DIM}Host:${NC} ${BOLD}${host_name}${NC}  ${DIM}· Unprivileged Debian LXC + nesting=1${NC}     ${BLUE}│${NC}"
    echo -e "${BLUE}└────────────────────────────────────────────────────────────┘${NC}"
    echo ""
}

step_banner() {
    local idx="$1"
    local total="$2"
    local msg="$3"
    echo -e "\n${CYAN}${BOLD}[${idx}/${total}]${NC} ${BOLD}${msg}${NC}"
}

abort_cancel() {
    clear 2>/dev/null || true
    echo -e "${YELLOW}[!] Cancelled by user. Zero changes were made.${NC}"
    exit 0
}

on_error() {
    local rc=$?
    local line=${1:-"?"}
    trap - ERR
    echo -e "\n${RED}[ERROR] Failed during '${CURRENT_STEP}' (exit ${rc} at line ${line}).${NC}" >&2
    if [ "${CT_CREATED:-0}" -eq 1 ] && [ -n "${CTID:-}" ]; then
        if [ -r /dev/tty ] && command -v whiptail >/dev/null 2>&1; then
            if wt_box --title "Provisioning Failed" --yesno \
                "Failed during step: ${CURRENT_STEP}\n(exit code ${rc} at line ${line}).\n\nDestroy partially created container CT ${CTID}?" \
                12 68; then
                echo -e "${YELLOW}[*] Cleaning up CT ${CTID}...${NC}"
                pct stop "$CTID" >/dev/null 2>&1 || true
                pct destroy "$CTID" --purge >/dev/null 2>&1 || true
                echo -e "${GREEN}[✓] CT ${CTID} removed cleanly.${NC}"
            fi
        fi
    fi
    exit "$rc"
}

check_preflight() {
    CURRENT_STEP="Preflight checks"
    if [ "$(id -u)" -ne 0 ]; then
        echo -e "${RED}[ERROR] Please run as root on the Proxmox VE host.${NC}" >&2
        exit 1
    fi
    for cmd in pct pvesm pveam pvesh whiptail; do
        if ! command -v "$cmd" >/dev/null 2>&1; then
            echo -e "${RED}[ERROR] Missing required command '${cmd}'. Run this script directly on a Proxmox VE host.${NC}" >&2
            exit 1
        fi
    done
    if [ ! -r /dev/tty ]; then
        echo -e "${RED}[ERROR] Interactive TTY required for whiptail TUI.${NC}" >&2
        exit 1
    fi
}

# Output lines: "<pool>\t<type> (<free> GB free)"
list_storage_pools() {
    local content="$1"
    pvesm status -content "$content" 2>/dev/null \
        | awk 'NR>1 && $3=="active" {printf "%s\t%s (%.1f GB free)\n", $1, $2, $6/1048576}'
}

list_bridges() {
    local found=""
    found=$(ip -o link show type bridge 2>/dev/null \
        | awk -F': ' '{print $2}' \
        | awk -F'@' '{print $1}' \
        | grep -E '^vmbr[0-9]+$' \
        | sort -V || true)
    if [ -z "$found" ]; then
        echo "vmbr0"
    else
        echo "$found"
    fi
}

is_ctid_valid_and_free() {
    local id="$1"
    [[ "$id" =~ ^[0-9]+$ ]] || return 1
    [ "$id" -ge 100 ] && [ "$id" -le 999999999 ] || return 1
    if pct status "$id" >/dev/null 2>&1; then
        return 1
    fi
    if command -v qm >/dev/null 2>&1; then
        if qm status "$id" >/dev/null 2>&1; then
            return 1
        fi
    fi
    return 0
}

is_valid_hostname() {
    local h="$1"
    [[ "$h" =~ ^[a-zA-Z0-9]([a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(\.[a-zA-Z0-9]([a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)*$ ]]
}

choose_storage_menu() {
    local title="$1"
    local prompt="$2"
    local content="$3"
    local mode="${4:-auto}"
    local lines=()
    while IFS= read -r line; do
        [ -n "$line" ] && lines+=("$line")
    done < <(list_storage_pools "$content")

    if [ "${#lines[@]}" -eq 0 ]; then
        echo -e "${RED}[ERROR] No active Proxmox storage pool supports '${content}'.${NC}" >&2
        exit 1
    fi

    if [ "${#lines[@]}" -eq 1 ] && [ "$mode" = "auto" ]; then
        printf '%s' "${lines[0]%%$'\t'*}"
        return 0
    fi

    local menu_args=()
    for entry in "${lines[@]}"; do
        local name="${entry%%$'\t'*}"
        local desc="${entry#*$'\t'}"
        menu_args+=("$name" "$desc")
    done

    local chosen=""
    if ! chosen=$(wt --title "$title" --menu "$prompt" 16 66 6 "${menu_args[@]}"); then
        abort_cancel
    fi
    printf '%s' "$chosen"
}

choose_resolution_menu() {
    local title="$1"
    local choice=""
    if ! choice=$(wt --title "$title" --menu \
        "Select Xvfb virtual desktop resolution for rustx-shell:" 15 66 5 \
        "1920x1080" "Full HD — Crisp 60 FPS desktop (Recommended)" \
        "1280x720"  "HD      — Lowest CPU & slow Wi-Fi bandwidth" \
        "1366x768"  "Laptop  — Compact 16:9 widescreen" \
        "2560x1440" "QHD     — High-DPI workspace" \
        "custom"    "Custom  — Enter WIDTHxHEIGHT manually"); then
        abort_cancel
    fi

    if [ "$choice" = "custom" ]; then
        while true; do
            local custom_res=""
            if ! custom_res=$(wt --title "${title} · Custom" --inputbox \
                "Enter WIDTHxHEIGHT (3-4 digits each, e.g. 1600x900):" 10 58 "1600x900"); then
                abort_cancel
            fi
            if [[ "$custom_res" =~ ^[0-9]{3,4}x[0-9]{3,4}$ ]]; then
                RESOLUTION="$custom_res"
                break
            fi
            wt_box --title "Invalid Resolution" --msgbox \
                "Expected WIDTHxHEIGHT using 3-4 digit numbers (e.g. 1600x900)." 9 60 || true
        done
    else
        RESOLUTION="$choice"
    fi
}

run_wizard() {
    CURRENT_STEP="Interactive configuration"

    if ! wt_box --title "rustx-web · Proxmox VE Setup" --yesno \
        "Create a Debian LXC for the rustx-web App Portal or Desktop.\n\nThe native browser Control Panel manages GUI apps on dedicated ports and can launch a full RustX desktop. Unprivileged isolation is the default. A privileged hardware option is available for tools such as LACT. Nesting is enabled.\n\nProceed?" 16 74; then
        abort_cancel
    fi

    local setup_mode=""
    if ! setup_mode=$(wt --title "Setup Mode" --menu \
        "Choose installation mode:" 14 70 2 \
        "default" "Quick   — Auto CTID, 2 vCPU, 2048 MB RAM, 8 GB disk, DHCP" \
        "custom"  "Custom  — Configure CTID, Disk, CPU, RAM, Network & Password"); then
        abort_cancel
    fi

    if ! RUSTX_MODE=$(wt --title "Initial Browser Mode" --menu \
        "Choose what opens on the main web port:" 15 72 3 \
        "setup" "First-run setup wizard (default)" \
        "portal" "App Portal with on-demand GUI sessions" \
        "desktop" "Full RustX desktop"); then
        abort_cancel
    fi

    local isolation
    if ! isolation=$(wt --title "Container Isolation" --menu \
        "Choose isolation. Hardware access must be configured separately." 13 76 2 \
        "unprivileged" "Unprivileged (recommended)" \
        "hardware" "Hardware / Privileged — LACT, GPU devices and sysfs"); then
        abort_cancel
    fi
    if [ "$isolation" = "hardware" ]; then
        if ! wt_box --title "Confirm Privileged Container" --defaultno --yesno \
            "A privileged container maps container root to host root and reduces isolation. Select only for a trusted workload that needs hardware access. Continue?" 12 70; then
            abort_cancel
        fi
        UNPRIVILEGED=0
    fi

    CTID=$(pvesh get /cluster/nextid 2>/dev/null | tr -cd '0-9' || true)
    [ -z "$CTID" ] && CTID="100"

    if [ "$setup_mode" = "default" ]; then
        ROOTFS_STORAGE=$(choose_storage_menu "[1/2] Target Disk Pool" \
            "Choose Proxmox storage pool for CT root disk (rootfs):" "rootdir" "auto")
        TMPL_STORAGE=$(choose_storage_menu "Template Storage Pool" \
            "Choose Proxmox storage pool for Debian LXC template:" "vztmpl" "auto")

        local bridges=()
        while IFS= read -r b; do
            [ -n "$b" ] && bridges+=("$b")
        done < <(list_bridges)
        BRIDGE="${bridges[0]}"

        choose_resolution_menu "[2/2] Display Resolution"
    else
        # 1. CT ID
        while true; do
            local input_id=""
            if ! input_id=$(wt --title "[1/10] Container ID" --inputbox \
                "Enter unused Proxmox CT ID (>= 100):" 10 58 "$CTID"); then
                abort_cancel
            fi
            if is_ctid_valid_and_free "$input_id"; then
                CTID="$input_id"
                break
            fi
            wt_box --title "Invalid CT ID" --msgbox \
                "CT ID '${input_id}' is invalid or already used by an existing CT/VM." 9 62 || true
        done

        # 2. Hostname
        while true; do
            local input_host=""
            if ! input_host=$(wt --title "[2/10] Hostname" --inputbox \
                "Enter container hostname:" 10 58 "$HOSTNAME"); then
                abort_cancel
            fi
            if is_valid_hostname "$input_host"; then
                HOSTNAME="$input_host"
                break
            fi
            wt_box --title "Invalid Hostname" --msgbox \
                "Hostname must use letters, digits, hyphens, or dots." 9 60 || true
        done

        # 3. Rootfs Storage + Template Storage
        ROOTFS_STORAGE=$(choose_storage_menu "[3/10] Target Disk Pool" \
            "Choose Proxmox storage pool for container root disk (rootfs):" "rootdir" "menu")
        TMPL_STORAGE=$(choose_storage_menu "Template Cache Pool" \
            "Choose Proxmox storage pool for cached/downloaded Debian template:" "vztmpl" "auto")

        # 4. Disk Size (GB)
        while true; do
            local input_disk=""
            if ! input_disk=$(wt --title "[4/10] Disk Size" --inputbox \
                "Enter root disk size in GB on '${ROOTFS_STORAGE}' (>= 4):" 10 60 "$DISK_GB"); then
                abort_cancel
            fi
            if [[ "$input_disk" =~ ^[0-9]+$ ]] && [ "$input_disk" -ge 4 ] && [ "$input_disk" -le 4096 ]; then
                DISK_GB="$input_disk"
                break
            fi
            wt_box --title "Invalid Disk Size" --msgbox \
                "Please enter an integer between 4 and 4096 GB." 9 56 || true
        done

        # 5. CPU Cores
        local max_cores
        max_cores=$(nproc 2>/dev/null || echo "4")
        while true; do
            local input_cores=""
            if ! input_cores=$(wt --title "[5/10] CPU Cores / Threads" --inputbox \
                "Enter vCPU cores to allocate (1..${max_cores}):" 10 58 "$CORES"); then
                abort_cancel
            fi
            if [[ "$input_cores" =~ ^[0-9]+$ ]] && [ "$input_cores" -ge 1 ] && [ "$input_cores" -le "$max_cores" ]; then
                CORES="$input_cores"
                break
            fi
            wt_box --title "Invalid Core Count" --msgbox \
                "Please enter an integer between 1 and ${max_cores}." 9 56 || true
        done

        # 6. Memory (MB)
        while true; do
            local input_ram=""
            if ! input_ram=$(wt --title "[6/10] Memory (RAM)" --inputbox \
                "Enter container RAM in MB (>= 512):" 10 58 "$RAM_MB"); then
                abort_cancel
            fi
            if [[ "$input_ram" =~ ^[0-9]+$ ]] && [ "$input_ram" -ge 512 ]; then
                RAM_MB="$input_ram"
                break
            fi
            wt_box --title "Invalid RAM" --msgbox \
                "Please enter an integer >= 512 MB." 9 52 || true
        done

        # 6b. Host ZRAM Compression Toggle (default ON)
        if ! ENABLE_ZRAM=$(wt --title "[6/10] Host ZRAM RAM Compression" --menu \
            "Enable compressed ZRAM swap on the Proxmox host (~2.5-3x container capacity, pairs with rustx-cram)?" 12 68 2 \
            "1" "Enabled (Recommended - lz4 on <=2 cores, zstd on 4+)" \
            "0" "Disabled (Standard LXC 512 MB swap)"); then
            abort_cancel
        fi

        # 7. Resolution
        choose_resolution_menu "[7/10] Display Resolution"

        # 8. Network Bridge & IP Mode
        local bridges=()
        while IFS= read -r b; do
            [ -n "$b" ] && bridges+=("$b")
        done < <(list_bridges)
        if [ "${#bridges[@]}" -gt 1 ]; then
            local br_args=()
            for b in "${bridges[@]}"; do
                br_args+=("$b" "Proxmox Linux Bridge")
            done
            if ! BRIDGE=$(wt --title "[8/10] Network Bridge" --menu \
                "Select Proxmox network bridge:" 14 58 6 "${br_args[@]}"); then
                abort_cancel
            fi
        else
            BRIDGE="${bridges[0]}"
        fi

        if ! NET_MODE=$(wt --title "[8/10] IPv4 Configuration" --menu \
            "Choose IPv4 assignment on ${BRIDGE}:" 12 62 2 \
            "dhcp"   "Automatic DHCP lease (Recommended)" \
            "static" "Static IPv4 CIDR + Gateway"); then
            abort_cancel
        fi

        if [ "$NET_MODE" = "static" ]; then
            while true; do
                if ! STATIC_CIDR=$(wt --title "[8/10] Static IPv4" --inputbox \
                    "Enter IPv4 CIDR (e.g. 192.168.1.90/24):" 10 60 ""); then
                    abort_cancel
                fi
                if [[ "$STATIC_CIDR" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}/[0-9]{1,2}$ ]]; then
                    break
                fi
                wt_box --title "Invalid IPv4 CIDR" --msgbox "Expected format like 192.168.1.90/24." 9 56 || true
            done
            while true; do
                if ! GATEWAY_IP=$(wt --title "[8/10] Default Gateway" --inputbox \
                    "Enter IPv4 gateway (e.g. 192.168.1.1):" 10 60 ""); then
                    abort_cancel
                fi
                if [[ "$GATEWAY_IP" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]]; then
                    break
                fi
                wt_box --title "Invalid Gateway" --msgbox "Expected IPv4 address like 192.168.1.1." 9 56 || true
            done
        fi

        if ! VLAN_TAG=$(wt --title "[8/10] VLAN Tag (Optional)" --inputbox \
            "Enter VLAN tag (leave blank for untagged):" 10 58 ""); then
            abort_cancel
        fi
        if [ -n "$VLAN_TAG" ] && ! [[ "$VLAN_TAG" =~ ^[0-9]+$ ]]; then
            VLAN_TAG=""
        fi

        # 9. HTTP Port
        while true; do
            local input_port=""
            if ! input_port=$(wt --title "[9/10] Web Portal Port" --inputbox \
                "Enter HTTP port for rustx-web portal:" 10 58 "$HTTP_PORT"); then
                abort_cancel
            fi
            if [[ "$input_port" =~ ^[0-9]+$ ]] && [ "$input_port" -ge 1 ] && [ "$input_port" -le 65535 ]; then
                HTTP_PORT="$input_port"
                break
            fi
            wt_box --title "Invalid Port" --msgbox "Enter a port number between 1 and 65535." 9 56 || true
        done

        # 10. Password (Proxmox requires >= 5 chars)
        while true; do
            local input_pw=""
            if ! input_pw=$(wt --title "[10/10] Login Password" --passwordbox \
                "Set root & 'desk' password (>= 5 chars).\nLeave blank to use default 'rustx':" 11 64); then
                abort_cancel
            fi
            if [ -z "$input_pw" ]; then
                CT_PASSWORD="rustx"
                CT_PASSWORD_IS_DEFAULT=1
                break
            elif [ "${#input_pw}" -ge 5 ]; then
                CT_PASSWORD="$input_pw"
                CT_PASSWORD_IS_DEFAULT=0
                break
            fi
            wt_box --title "Password Too Short" --msgbox \
                "Proxmox VE requires passwords to be at least 5 characters long.\nLeave blank for default 'rustx', or enter 5+ characters." 10 66 || true
        done
    fi

    local ip_label="DHCP"
    if [ "$NET_MODE" = "static" ]; then
        ip_label="${STATIC_CIDR} via ${GATEWAY_IP}"
    fi
    if [ -n "$VLAN_TAG" ]; then
        ip_label="${ip_label} (VLAN ${VLAN_TAG})"
    fi
    local pw_label="default ('rustx')"
    if [ "$CT_PASSWORD_IS_DEFAULT" -eq 0 ]; then
        pw_label="custom (hidden)"
    fi
    local zram_label="Disabled (512 MB CT swap)"
    if [ "$ENABLE_ZRAM" = "1" ]; then
        zram_label="Enabled (host zram + 1024 MB CT swap)"
    fi

    local isolation_label="Unprivileged"
    [ "$UNPRIVILEGED" -eq 1 ] || isolation_label="Hardware / Privileged"
    if ! wt_box --title "Confirm Container Provisioning" --yesno \
        "Review configuration before creating CT ${CTID}:\n\n┌────────────────────────────────────────────────────────────┐\n│  CT ID / Hostname : ${CTID} / ${HOSTNAME}\n│  Root Disk        : ${ROOTFS_STORAGE} (${DISK_GB} GB)\n│  Template Pool    : ${TMPL_STORAGE} (Debian 13/12)\n│  CPU / Memory     : ${CORES} cores / ${RAM_MB} MB RAM\n│  Host ZRAM / Swap : ${zram_label}\n│  Network          : ${BRIDGE} · ${ip_label}\n│  Resolution       : ${RESOLUTION} @ ${FPS_TARGET} FPS\n│  Web Port / Mode  : ${HTTP_PORT} / ${RUSTX_MODE}\n│  Login (root/desk): ${pw_label}\n│  LXC Isolation    : ${isolation_label} + nesting=1\n└────────────────────────────────────────────────────────────┘\n\nCreate container and install rustx-web now?" 22 70; then
        abort_cancel
    fi
}

find_or_download_debian_template() {
    local tmpl_storage="$1"
    CURRENT_STEP="Resolving Debian LXC template"
    step_banner 1 5 "Checking cached Debian LXC template in '${tmpl_storage}'"

    local cached=""
    cached=$(pveam list "$tmpl_storage" 2>/dev/null \
        | awk 'NR>1 {print $1}' \
        | grep -E '/debian-13-standard_.*amd64\.tar\.(zst|gz|xz)$' \
        | sort -V | tail -n1 || true)
    if [ -z "$cached" ]; then
        cached=$(pveam list "$tmpl_storage" 2>/dev/null \
            | awk 'NR>1 {print $1}' \
            | grep -E '/debian-12-standard_.*amd64\.tar\.(zst|gz|xz)$' \
            | sort -V | tail -n1 || true)
    fi

    if [ -n "$cached" ]; then
        echo -e "  ${GREEN}[✓] Using cached template:${NC} ${cached}"
        TEMPLATE_VOL="$cached"
        return 0
    fi

    echo -e "  ${CYAN}[*] Refreshing Proxmox appliance index...${NC}"
    pveam update

    local avail=""
    avail=$(pveam available --section system 2>/dev/null \
        | awk '{print $2}' \
        | grep -E '^debian-13-standard_.*amd64\.tar\.(zst|gz|xz)$' \
        | sort -V | tail -n1 || true)
    if [ -z "$avail" ]; then
        avail=$(pveam available --section system 2>/dev/null \
            | awk '{print $2}' \
            | grep -E '^debian-12-standard_.*amd64\.tar\.(zst|gz|xz)$' \
            | sort -V | tail -n1 || true)
    fi

    if [ -z "$avail" ]; then
        echo -e "${RED}[ERROR] Could not locate Debian 13 or 12 LXC template via pveam.${NC}" >&2
        return 1
    fi

    echo -e "  ${CYAN}[*] Downloading ${avail} into '${tmpl_storage}'...${NC}"
    pveam download "$tmpl_storage" "$avail"
    TEMPLATE_VOL="${tmpl_storage}:vztmpl/${avail}"
}

build_net0_string() {
    local net="name=eth0,bridge=${BRIDGE}"
    if [ "$NET_MODE" = "static" ]; then
        net="${net},ip=${STATIC_CIDR},gw=${GATEWAY_IP}"
    else
        net="${net},ip=dhcp"
    fi
    if [ -n "$VLAN_TAG" ]; then
        net="${net},tag=${VLAN_TAG}"
    fi
    printf '%s' "$net"
}

setup_host_zram() {
    [ "$ENABLE_ZRAM" = "1" ] || return 0
    if grep -q 'zram' /proc/swaps 2>/dev/null; then
        echo -e "  ${GREEN}[✓] Host ZRAM already active:${NC} $(awk '/zram/{print $1, $3}' /proc/swaps | head -n1)"
        return 0
    fi
    if ! modprobe zram 2>/dev/null; then
        echo -e "  ${YELLOW}[!] zram kernel module unavailable on host; skipping host ZRAM.${NC}"
        return 0
    fi
    cat << 'ZEOF' > /usr/local/sbin/rustx-zram-setup
#!/usr/bin/env bash
set -e
grep -q 'zram' /proc/swaps 2>/dev/null && exit 0
modprobe zram
DEV="/dev/zram0"
if [ ! -b "$DEV" ] && [ -f /sys/class/zram-control/hot_add ]; then
    IDX=$(cat /sys/class/zram-control/hot_add)
    DEV="/dev/zram${IDX}"
fi
ZNAME="${DEV##*/}"
MEM_KB=$(awk '/MemTotal:/{print $2}' /proc/meminfo)
SIZE_MB=$(( MEM_KB / 4096 ))
[ "$SIZE_MB" -lt 512 ] && SIZE_MB=512
[ "$SIZE_MB" -gt 4096 ] && SIZE_MB=4096
ALGO="zstd"
[ "$(nproc 2>/dev/null || echo 4)" -le 2 ] && ALGO="lz4"
if [ -f "/sys/block/${ZNAME}/comp_algorithm" ]; then
    grep -q "$ALGO" "/sys/block/${ZNAME}/comp_algorithm" && echo "$ALGO" > "/sys/block/${ZNAME}/comp_algorithm" || true
fi
echo "$((SIZE_MB * 1024 * 1024))" > "/sys/block/${ZNAME}/disksize"
mkswap "$DEV" >/dev/null
swapon -p 100 "$DEV"
ZEOF
    chmod 755 /usr/local/sbin/rustx-zram-setup
    cat << 'SEOF' > /etc/systemd/system/rustx-zram.service
[Unit]
Description=rustx-web Host ZRAM Compressed Swap
After=local-fs.target

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/usr/local/sbin/rustx-zram-setup

[Install]
WantedBy=multi-user.target
SEOF
    systemctl daemon-reload >/dev/null 2>&1 || true
    systemctl enable --now rustx-zram.service >/dev/null 2>&1 || /usr/local/sbin/rustx-zram-setup || true
    echo -e "  ${GREEN}[✓] Host ZRAM active:${NC} $(awk '/zram/{print $1}' /proc/swaps | head -n1 || echo 'configured')"
}

create_and_provision_ct() {
    local net0_cfg
    net0_cfg=$(build_net0_string)
    local ct_swap="512"
    [ "$ENABLE_ZRAM" = "1" ] && ct_swap="1024"

    setup_host_zram

    CURRENT_STEP="Creating LXC CT ${CTID}"
    step_banner 2 5 "Creating LXC CT ${CTID} (${HOSTNAME}, unprivileged=${UNPRIVILEGED}, nesting=1)"
    pct create "$CTID" "$TEMPLATE_VOL" \
        --hostname "$HOSTNAME" \
        --cores "$CORES" \
        --memory "$RAM_MB" \
        --swap "$ct_swap" \
        --rootfs "${ROOTFS_STORAGE}:${DISK_GB}" \
        --net0 "$net0_cfg" \
        --ostype debian \
        --unprivileged "$UNPRIVILEGED" \
        --features nesting=1 \
        --onboot 1 \
        --start 0 \
        --password "$CT_PASSWORD"
    CT_CREATED=1

    CURRENT_STEP="Starting CT ${CTID}"
    step_banner 3 5 "Starting CT ${CTID} and waiting for IPv4 lease"
    pct start "$CTID"

    local ct_ip=""
    printf "  Waiting for eth0 DHCP/IPv4"
    for _ in $(seq 1 35); do
        ct_ip=$(pct exec "$CTID" -- ip -4 -o addr show scope global 2>/dev/null \
            | awk '{split($4,a,"/"); print a[1]; exit}' || true)
        if [ -n "$ct_ip" ]; then
            break
        fi
        printf "."
        sleep 1
    done
    echo ""
    if [ -z "$ct_ip" ]; then
        ct_ip="<CT_IP>"
        echo -e "  ${YELLOW}[!] No IPv4 lease detected after 35s; continuing setup...${NC}"
    else
        echo -e "  ${GREEN}[✓] CT ${CTID} IPv4:${NC} ${ct_ip}"
    fi

    CURRENT_STEP="Installing rustx-web inside CT ${CTID}"
    step_banner 4 5 "Installing rustx-web inside CT ${CTID} (${RUSTX_MODE} mode)"
    pct exec "$CTID" -- env \
        REPO="$REPO" \
        BRANCH="$BRANCH" \
        RESOLUTION="$RESOLUTION" \
        HTTP_PORT="$HTTP_PORT" \
        RUSTX_MODE="$RUSTX_MODE" \
        FPS_TARGET="$FPS_TARGET" \
        JPEG_QUALITY="$JPEG_QUALITY" \
        bash -euc '
            if ! command -v curl >/dev/null 2>&1; then
                export DEBIAN_FRONTEND=noninteractive
                apt-get update -y
                apt-get install -y --no-install-recommends curl ca-certificates
            fi
            curl -fsSL "https://raw.githubusercontent.com/${REPO}/${BRANCH}/install.sh" \
                | bash -s -- -y --mode "${RUSTX_MODE}" --res "${RESOLUTION}" --port "${HTTP_PORT}" --fps "${FPS_TARGET}" --quality "${JPEG_QUALITY}" --user "desk"
        '

    CURRENT_STEP="Configuring Proxmox CT Notes & verifying service"
    step_banner 5 5 "Syncing user password, CT Notes, and verifying rustx-web.service"
    printf 'desk:%s\n' "$CT_PASSWORD" | pct exec "$CTID" -- chpasswd

    local svc_status="starting"
    if svc_status=$(pct exec "$CTID" -- systemctl is-active rustx-web 2>/dev/null | tr -d '[:space:]'); then
        [ -z "$svc_status" ] && svc_status="active"
    else
        svc_status="starting"
    fi
    SVC_STATUS="$svc_status"

    local notes
    notes=$(cat << EOF
### rustx-web (Pure-Rust Browser Desktop)
- **Control Panel:** http://${ct_ip}:${HTTP_PORT}/control
- **Initial Mode:** ${RUSTX_MODE}
- **Bundle:** 14-binary pure-Rust suite (shell + 11 desktop apps + store + daemon)
- **Features:** Audio Stream, Drag-and-Drop Files, Two-Way Clipboard, Live XRandR Resize
- **Updater:** \`rustx-update\`
- **Resolution:** ${RESOLUTION} @ ${FPS_TARGET} FPS
- **Desktop User:** \`desk\` (passwordless sudo)
EOF
)
    pct set "$CTID" --description "$notes" >/dev/null 2>&1 || true

    PROVISIONED_IP="$ct_ip"
}

main() {
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --zram) ENABLE_ZRAM="1" ;;
            --no-zram) ENABLE_ZRAM="0" ;;
        esac
        shift || true
    done
    print_banner

    check_preflight
    trap 'on_error $LINENO' ERR
    run_wizard

    print_banner
    echo -e "  ${BOLD}Provisioning CT ${CTID} (${HOSTNAME}) — ${RESOLUTION} on ${ROOTFS_STORAGE}:${DISK_GB}G${NC}"

    find_or_download_debian_template "$TMPL_STORAGE"
    create_and_provision_ct
    local ct_ip="${PROVISIONED_IP:-<CT_IP>}"

    trap - ERR

    local cred_msg="desk / rustx (passwordless sudo)"
    if [ "$CT_PASSWORD_IS_DEFAULT" -eq 0 ]; then
        cred_msg="desk / <custom password> (passwordless sudo)"
    fi

    if [ -r /dev/tty ]; then
        wt_box --title "rustx-web CT ${CTID} Ready" --msgbox \
            "CT ${CTID} (${HOSTNAME}) is provisioned and running!\n\n  Portal URL:  http://${ct_ip}:${HTTP_PORT}\n  Service:     rustx-web (${SVC_STATUS})\n  Bundle:      14-binary pure-Rust suite (shell + 11 desktop apps + store + daemon)\n  Resolution:  ${RESOLUTION} @ ${FPS_TARGET} FPS\n  Login:       ${cred_msg}\n\nOpen http://${ct_ip}:${HTTP_PORT} in any web browser." \
            15 68 || true
    fi

    echo ""
    echo -e "${GREEN}┌────────────────────────────────────────────────────────────┐${NC}"
    echo -e "${GREEN}│${NC}  ${BOLD}${GREEN}✓ rustx-web CT ${CTID} (${HOSTNAME}) is ready!${NC}              ${GREEN}│${NC}"
    echo -e "${GREEN}├────────────────────────────────────────────────────────────┤${NC}"
    echo -e "${GREEN}│${NC}  ${BOLD}URL:${NC}         ${CYAN}http://${ct_ip}:${HTTP_PORT}${NC}"
    echo -e "${GREEN}│${NC}  ${BOLD}Panel:${NC}       ${CYAN}http://${ct_ip}:${HTTP_PORT}/control${NC} (${RUSTX_MODE})"
    echo -e "${GREEN}│${NC}  ${BOLD}Service:${NC}     rustx-web.service (${SVC_STATUS})"
    echo -e "${GREEN}│${NC}  ${BOLD}Resolution:${NC}  ${RESOLUTION} @ ${FPS_TARGET} FPS"
    echo -e "${GREEN}│${NC}  ${BOLD}Login:${NC}       ${cred_msg}"
    echo -e "${GREEN}│${NC}  ${BOLD}Enter CT:${NC}    pct enter ${CTID}"
    echo -e "${GREEN}└────────────────────────────────────────────────────────────┘${NC}"
    if [ "$UNPRIVILEGED" -eq 0 ]; then
        echo "GPU passthrough: on the PVE host, select the required /dev/dri node under CT ${CTID} → Resources → Device Passthrough (e.g. /dev/dri/renderD128)."
        echo "For LACT, check the matching card node, container device permissions and driver-specific sysfs access. Restart the CT after changing passthrough."
    fi
    echo ""
}

if [ "${RUSTX_PVE_LIB_ONLY:-0}" -ne 1 ]; then
    main "$@"
fi
