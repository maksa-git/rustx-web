#!/usr/bin/env bash
# ==============================================================================
# rustx-web — Proxmox VE Host TUI LXC Provisioner
# Spins up a hardened unprivileged Debian LXC (nesting=1) with rustx-shell +
# rustx-wm + TurboJPEG browser streaming ready out of the box.
#
# Run on Proxmox VE host as root:
#   bash -c "$(curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/pve-install.sh)"
# ==============================================================================
set -euo pipefail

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

# Obsidian-Cobalt palette for whiptail (compatible with Proxmox xterm.js & SSH)
export NEWT_COLORS='
  root=,black
  window=white,black
  border=blue,black
  shadow=,black
  title=brightblue,black
  textbox=white,black
  button=black,blue
  actbutton=white,brightblue
  compactbutton=white,black
  checkbox=white,black
  actcheckbox=brightblue,black
  entry=white,blue
  label=brightcyan,black
  listbox=white,black
  actlistbox=white,blue
  actsellistbox=white,brightblue
  sellistbox=white,blue
  emptyscale=,black
  fullscale=,blue
'

CTID=""
CT_CREATED=0
CURRENT_STEP="Initialization"
TEMPLATE_VOL=""
PROVISIONED_IP=""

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
FPS_TARGET="60"
JPEG_QUALITY="78"
CT_PASSWORD="desk"

wt() {
    whiptail --backtitle "rustx-web · Proxmox VE LXC Installer" "$@" 3>&1 1>&2 2>&3 < /dev/tty
}

wt_box() {
    whiptail --backtitle "rustx-web · Proxmox VE LXC Installer" "$@" < /dev/tty > /dev/tty 2>&1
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
                echo -e "${GREEN}[*] CT ${CTID} removed.${NC}"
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
    ! pct status "$id" >/dev/null 2>&1 || return 1
    if command -v qm >/dev/null 2>&1; then
        ! qm status "$id" >/dev/null 2>&1 || return 1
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
    local lines=()
    while IFS= read -r line; do
        [ -n "$line" ] && lines+=("$line")
    done < <(list_storage_pools "$content")

    if [ "${#lines[@]}" -eq 0 ]; then
        echo -e "${RED}[ERROR] No active Proxmox storage pool supports '${content}'.${NC}" >&2
        exit 1
    fi

    if [ "${#lines[@]}" -eq 1 ] && [ "${4:-auto}" = "auto" ]; then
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
    if ! chosen=$(wt --title "$title" --menu "$prompt" 16 64 6 "${menu_args[@]}"); then
        abort_cancel
    fi
    printf '%s' "$chosen"
}

choose_resolution_menu() {
    local choice=""
    if ! choice=$(wt --title "Display Resolution" --menu \
        "Select Xvfb virtual desktop resolution for rustx-shell:" 15 62 5 \
        "1920x1080" "Full HD (Default — crisp 60 FPS desktop)" \
        "1280x720"  "HD (Lowest CPU & Wi-Fi bandwidth)" \
        "1366x768"  "Compact Laptop" \
        "2560x1440" "QHD High-DPI" \
        "custom"    "Enter custom WIDTHxHEIGHT"); then
        abort_cancel
    fi

    if [ "$choice" = "custom" ]; then
        while true; do
            local custom_res=""
            if ! custom_res=$(wt --title "Custom Resolution" --inputbox \
                "Enter WIDTHxHEIGHT (e.g. 1600x900):" 10 54 "1600x900"); then
                abort_cancel
            fi
            if [[ "$custom_res" =~ ^[0-9]{3,4}x[0-9]{3,4}$ ]]; then
                RESOLUTION="$custom_res"
                break
            fi
            wt_box --title "Invalid Input" --msgbox \
                "Expected WIDTHxHEIGHT using 3-4 digit numbers (e.g. 1600x900)." 9 58 || true
        done
    else
        RESOLUTION="$choice"
    fi
}

run_wizard() {
    CURRENT_STEP="Interactive configuration"

    if ! wt_box --title "rustx-web · Proxmox VE Installer" --yesno \
        "This wizard creates a new unprivileged Debian LXC container and installs the pure-Rust desktop bundle:\n\n  • rustx-shell + rustx-wm (Pure Rust X11 DE & WM)\n  • rustx-web-daemon (MIT-SHM + XDamage TurboJPEG portal)\n\nRequired LXC settings are enforced automatically:\n  • Unprivileged Container: Yes\n  • Features: nesting=1\n\nNo host config files or existing containers are modified.\n\nProceed with installation?" 18 68; then
        abort_cancel
    fi

    local setup_mode=""
    if ! setup_mode=$(wt --title "Setup Mode" --menu \
        "Choose provisioning mode:" 13 66 2 \
        "default" "Default — 2 vCPU, 2048 MB RAM, 8 GB disk, DHCP (Fast)" \
        "custom"  "Custom  — Customize CT ID, CPU, RAM, Disk, Network & Password"); then
        abort_cancel
    fi

    CTID=$(pvesh get /cluster/nextid 2>/dev/null | tr -d '[:space:]' || echo "100")

    if [ "$setup_mode" = "default" ]; then
        ROOTFS_STORAGE=$(choose_storage_menu "Target Disk Storage" \
            "Choose Proxmox storage pool for container root disk (rootfs):" "rootdir" "auto")
        TMPL_STORAGE=$(choose_storage_menu "Template Cache Storage" \
            "Choose Proxmox storage pool for Debian LXC template:" "vztmpl" "auto")

        local bridges=()
        while IFS= read -r b; do
            [ -n "$b" ] && bridges+=("$b")
        done < <(list_bridges)
        BRIDGE="${bridges[0]}"

        choose_resolution_menu
    else
        # 1. CT ID
        while true; do
            local input_id=""
            if ! input_id=$(wt --title "Container ID" --inputbox \
                "Enter unused Proxmox CT ID (>= 100):" 10 56 "$CTID"); then
                abort_cancel
            fi
            if is_ctid_valid_and_free "$input_id"; then
                CTID="$input_id"
                break
            fi
            wt_box --title "Invalid CT ID" --msgbox \
                "CT ID '${input_id}' is invalid or already used by an existing CT/VM." 9 60 || true
        done

        # 2. Hostname
        while true; do
            local input_host=""
            if ! input_host=$(wt --title "Hostname" --inputbox \
                "Enter container hostname:" 10 56 "$HOSTNAME"); then
                abort_cancel
            fi
            if is_valid_hostname "$input_host"; then
                HOSTNAME="$input_host"
                break
            fi
            wt_box --title "Invalid Hostname" --msgbox \
                "Hostname must use letters, digits, hyphens, or dots." 9 58 || true
        done

        # 3. Rootfs Storage + Template Storage
        ROOTFS_STORAGE=$(choose_storage_menu "Target Disk Storage" \
            "Choose Proxmox storage pool for container root disk (rootfs):" "rootdir" "menu")
        TMPL_STORAGE=$(choose_storage_menu "Template Cache Storage" \
            "Choose Proxmox storage pool for cached/downloaded Debian template:" "vztmpl" "auto")

        # 4. Disk Size (GB)
        while true; do
            local input_disk=""
            if ! input_disk=$(wt --title "Disk Size (GB)" --inputbox \
                "Enter root disk size in GB (>= 4):" 10 56 "$DISK_GB"); then
                abort_cancel
            fi
            if [[ "$input_disk" =~ ^[0-9]+$ ]] && [ "$input_disk" -ge 4 ] && [ "$input_disk" -le 4096 ]; then
                DISK_GB="$input_disk"
                break
            fi
            wt_box --title "Invalid Disk Size" --msgbox \
                "Please enter an integer between 4 and 4096 GB." 9 54 || true
        done

        # 5. CPU Cores
        local max_cores
        max_cores=$(nproc 2>/dev/null || echo "4")
        while true; do
            local input_cores=""
            if ! input_cores=$(wt --title "CPU Cores / Threads" --inputbox \
                "Enter vCPU cores (1..${max_cores}):" 10 56 "$CORES"); then
                abort_cancel
            fi
            if [[ "$input_cores" =~ ^[0-9]+$ ]] && [ "$input_cores" -ge 1 ] && [ "$input_cores" -le "$max_cores" ]; then
                CORES="$input_cores"
                break
            fi
            wt_box --title "Invalid Core Count" --msgbox \
                "Please enter an integer between 1 and ${max_cores}." 9 54 || true
        done

        # 6. Memory (MB)
        while true; do
            local input_ram=""
            if ! input_ram=$(wt --title "Memory (RAM)" --inputbox \
                "Enter container RAM in MB (>= 512):" 10 56 "$RAM_MB"); then
                abort_cancel
            fi
            if [[ "$input_ram" =~ ^[0-9]+$ ]] && [ "$input_ram" -ge 512 ]; then
                RAM_MB="$input_ram"
                break
            fi
            wt_box --title "Invalid RAM" --msgbox \
                "Please enter an integer >= 512 MB." 9 50 || true
        done

        # 7. Resolution
        choose_resolution_menu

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
            if ! BRIDGE=$(wt --title "Network Bridge" --menu \
                "Select Proxmox network bridge:" 14 54 6 "${br_args[@]}"); then
                abort_cancel
            fi
        else
            BRIDGE="${bridges[0]}"
        fi

        if ! NET_MODE=$(wt --title "Network Configuration" --menu \
            "Choose IPv4 assignment on ${BRIDGE}:" 12 58 2 \
            "dhcp"   "Automatic DHCP (Recommended)" \
            "static" "Static IPv4 CIDR + Gateway"); then
            abort_cancel
        fi

        if [ "$NET_MODE" = "static" ]; then
            while true; do
                if ! STATIC_CIDR=$(wt --title "Static IPv4" --inputbox \
                    "Enter IPv4 CIDR (e.g. 192.168.1.90/24):" 10 58 ""); then
                    abort_cancel
                fi
                if [[ "$STATIC_CIDR" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}/[0-9]{1,2}$ ]]; then
                    break
                fi
                wt_box --title "Invalid IPv4 CIDR" --msgbox "Expected format like 192.168.1.90/24." 9 54 || true
            done
            while true; do
                if ! GATEWAY_IP=$(wt --title "Default Gateway" --inputbox \
                    "Enter IPv4 gateway (e.g. 192.168.1.1):" 10 58 ""); then
                    abort_cancel
                fi
                if [[ "$GATEWAY_IP" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]]; then
                    break
                fi
                wt_box --title "Invalid Gateway" --msgbox "Expected IPv4 address like 192.168.1.1." 9 54 || true
            done
        fi

        if ! VLAN_TAG=$(wt --title "VLAN Tag (Optional)" --inputbox \
            "Enter VLAN tag (leave blank for untagged):" 10 56 ""); then
            abort_cancel
        fi
        if [ -n "$VLAN_TAG" ] && ! [[ "$VLAN_TAG" =~ ^[0-9]+$ ]]; then
            VLAN_TAG=""
        fi

        # 9. HTTP Port
        while true; do
            local input_port=""
            if ! input_port=$(wt --title "Web Portal Port" --inputbox \
                "Enter HTTP port for rustx-web portal:" 10 56 "$HTTP_PORT"); then
                abort_cancel
            fi
            if [[ "$input_port" =~ ^[0-9]+$ ]] && [ "$input_port" -ge 1 ] && [ "$input_port" -le 65535 ]; then
                HTTP_PORT="$input_port"
                break
            fi
            wt_box --title "Invalid Port" --msgbox "Enter a port number between 1 and 65535." 9 54 || true
        done

        # 10. Password
        local input_pw=""
        if ! input_pw=$(wt --title "Container Password" --passwordbox \
            "Set root & 'desk' login password (leave blank for 'desk'):" 10 62); then
            abort_cancel
        fi
        if [ -n "$input_pw" ]; then
            CT_PASSWORD="$input_pw"
        fi
    fi

    local ip_label="DHCP"
    if [ "$NET_MODE" = "static" ]; then
        ip_label="${STATIC_CIDR} (gw ${GATEWAY_IP})"
    fi

    if ! wt_box --title "Confirm Container Creation" --yesno \
        "Ready to create and provision CT ${CTID}:\n\n  Hostname:    ${HOSTNAME}\n  Root Disk:   ${ROOTFS_STORAGE} (${DISK_GB} GB)\n  Templates:   ${TMPL_STORAGE}\n  CPU / RAM:   ${CORES} cores / ${RAM_MB} MB RAM\n  Network:     ${BRIDGE} — ${ip_label}\n  Resolution:  ${RESOLUTION} @ ${FPS_TARGET} FPS\n  Portal Port: ${HTTP_PORT}\n  Security:    Unprivileged + nesting=1 (enforced)\n\nCreate container now?" 19 66; then
        abort_cancel
    fi
}

find_or_download_debian_template() {
    local tmpl_storage="$1"
    CURRENT_STEP="Resolving Debian LXC template"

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
        echo -e "${GREEN}[✓] Using cached template:${NC} ${cached}"
        TEMPLATE_VOL="$cached"
        return 0
    fi

    echo -e "${CYAN}[*] Updating Proxmox template index...${NC}"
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

    echo -e "${CYAN}[*] Downloading ${avail} into ${tmpl_storage}...${NC}"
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

create_and_provision_ct() {
    local net0_cfg
    net0_cfg=$(build_net0_string)

    CURRENT_STEP="Creating LXC CT ${CTID}"
    echo -e "${CYAN}[*] Creating unprivileged LXC CT ${CTID} (${HOSTNAME}) with nesting=1...${NC}"
    pct create "$CTID" "$TEMPLATE_VOL" \
        --hostname "$HOSTNAME" \
        --cores "$CORES" \
        --memory "$RAM_MB" \
        --swap 512 \
        --rootfs "${ROOTFS_STORAGE}:${DISK_GB}" \
        --net0 "$net0_cfg" \
        --ostype debian \
        --unprivileged 1 \
        --features nesting=1 \
        --onboot 1 \
        --start 0 \
        --password "$CT_PASSWORD"
    CT_CREATED=1

    CURRENT_STEP="Starting CT ${CTID}"
    echo -e "${CYAN}[*] Starting CT ${CTID}...${NC}"
    pct start "$CTID"

    CURRENT_STEP="Waiting for container network & IPv4"
    echo -e "${CYAN}[*] Waiting for CT ${CTID} IPv4 lease...${NC}"
    local ct_ip=""
    for _ in $(seq 1 35); do
        ct_ip=$(pct exec "$CTID" -- ip -4 -o addr show scope global 2>/dev/null \
            | awk '{split($4,a,"/"); print a[1]; exit}' || true)
        if [ -n "$ct_ip" ]; then
            break
        fi
        sleep 1
    done
    [ -z "$ct_ip" ] && ct_ip="<CT_IP>"

    CURRENT_STEP="Installing rustx-web inside CT ${CTID}"
    echo -e "${CYAN}[*] Installing rustx-shell + rustx-wm + rustx-web-daemon inside CT ${CTID}...${NC}"
    pct exec "$CTID" -- env \
        REPO="$REPO" \
        BRANCH="$BRANCH" \
        RESOLUTION="$RESOLUTION" \
        HTTP_PORT="$HTTP_PORT" \
        FPS_TARGET="$FPS_TARGET" \
        JPEG_QUALITY="$JPEG_QUALITY" \
        bash -euc '
            if ! command -v curl >/dev/null 2>&1; then
                export DEBIAN_FRONTEND=noninteractive
                apt-get update -y
                apt-get install -y --no-install-recommends curl ca-certificates
            fi
            curl -fsSL "https://raw.githubusercontent.com/${REPO}/${BRANCH}/install.sh" \
                | bash -s -- -y --res "${RESOLUTION}" --port "${HTTP_PORT}" --fps "${FPS_TARGET}" --quality "${JPEG_QUALITY}" --user "desk"
        '

    if [ "$CT_PASSWORD" != "desk" ]; then
        printf 'desk:%s\n' "$CT_PASSWORD" | pct exec "$CTID" -- chpasswd
    fi

    CURRENT_STEP="Updating Proxmox CT Notes"
    local notes
    notes=$(cat << EOF
### rustx-web (Pure-Rust Browser Desktop)
- **Web Portal:** http://${ct_ip}:${HTTP_PORT}
- **Bundle:** rustx-shell + rustx-wm + rustx-web-daemon
- **Resolution:** ${RESOLUTION} @ ${FPS_TARGET} FPS
- **Desktop User:** \`desk\` (passwordless sudo)
EOF
)
    pct set "$CTID" --description "$notes" >/dev/null 2>&1 || true

    PROVISIONED_IP="$ct_ip"
}

main() {
    clear 2>/dev/null || true
    echo -e "${BLUE}==============================================================${NC}"
    echo -e "${BOLD}${CYAN}  rustx-web — Proxmox VE LXC Provisioner${NC}"
    echo -e "${BLUE}==============================================================${NC}"

    check_preflight
    trap 'on_error $LINENO' ERR
    run_wizard

    clear 2>/dev/null || true
    echo -e "${BLUE}==============================================================${NC}"
    echo -e "${BOLD}${CYAN}  Provisioning CT ${CTID} (${HOSTNAME})${NC}"
    echo -e "${BLUE}==============================================================${NC}"

    find_or_download_debian_template "$TMPL_STORAGE"
    create_and_provision_ct
    local ct_ip="${PROVISIONED_IP:-<CT_IP>}"

    trap - ERR

    if [ -r /dev/tty ]; then
        wt_box --title "rustx-web Ready" --msgbox \
            "CT ${CTID} (${HOSTNAME}) is up and running!\n\n  Portal URL: http://${ct_ip}:${HTTP_PORT}\n  Bundle:     rustx-shell + rustx-wm\n  Resolution: ${RESOLUTION} @ ${FPS_TARGET} FPS\n  User:       desk (passwordless sudo)\n\nOpen http://${ct_ip}:${HTTP_PORT} in any browser." \
            14 64 || true
    fi

    echo ""
    echo -e "${GREEN}==============================================================${NC}"
    echo -e "${BOLD}${GREEN}  rustx-web CT ${CTID} is ready!${NC}"
    echo -e "${GREEN}==============================================================${NC}"
    echo -e "  ${BOLD}CT ID:${NC}       ${CTID} (${HOSTNAME}, unprivileged + nesting=1)"
    echo -e "  ${BOLD}URL:${NC}         ${CYAN}http://${ct_ip}:${HTTP_PORT}${NC}"
    echo -e "  ${BOLD}Resolution:${NC}  ${RESOLUTION} @ ${FPS_TARGET} FPS"
    echo -e "  ${BOLD}User:${NC}        desk ${DIM}(passwordless sudo)${NC}"
    echo -e "  ${BOLD}Shell:${NC}       pct enter ${CTID}"
    echo -e "${GREEN}==============================================================${NC}"
    echo ""
}

if [[ "${BASH_SOURCE[0]}" == "${0}" ]] && [ "${RUSTX_PVE_LIB_ONLY:-0}" -ne 1 ]; then
    main "$@"
fi
