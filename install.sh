#!/usr/bin/env bash
# ==============================================================================
# rustx-web — Pure-Rust Browser Desktop (rustx-shell + rustx-wm) Installer
# Works on: Debian • Ubuntu • Arch • Fedora • openSUSE • Alpine (x86_64 LXC)
# ==============================================================================
set -e

RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
CYAN='\033[0;36m'
BOLD='\033[1m'
DIM='\033[2m'
NC='\033[0m'

if [ "$(id -u)" -ne 0 ]; then
    echo -e "${RED}[ERROR] Please run as root (or with sudo).${NC}"
    exit 1
fi

SCRIPT_DIR=""
if [ -n "${BASH_SOURCE[0]:-}" ] && [ -f "${BASH_SOURCE[0]}" ]; then
    SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
fi

REPO="${RUSTX_REPO:-maksa-git/rustx-web}"
BRANCH="${RUSTX_BRANCH:-master}"
GITHUB_TOKEN="${GITHUB_TOKEN:-}"

DESKTOP="rustx-shell"
RESOLUTION=""
HTTP_PORT="${HTTP_PORT:-8080}"
FPS_TARGET="${FPS_TARGET:-60}"
JPEG_QUALITY="${JPEG_QUALITY:-78}"
DESK_USER="${DESK_USER:-desk}"
NON_INTERACTIVE=0

# Parse optional CLI flags
while [ $# -gt 0 ]; do
    case "$1" in
        --res|--resolution) RESOLUTION="$2"; shift 2 ;;
        --port) HTTP_PORT="$2"; shift 2 ;;
        --fps) FPS_TARGET="$2"; shift 2 ;;
        --quality) JPEG_QUALITY="$2"; shift 2 ;;
        --user) DESK_USER="$2"; shift 2 ;;
        -y|--yes) NON_INTERACTIVE=1; shift ;;
        -h|--help)
            echo "Usage: $0 [--res WIDTHxHEIGHT] [--port 8080] [--fps 60] [--quality 78] [--user desk] [-y]"
            exit 0
            ;;
        *) echo -e "${RED}[ERROR] Unknown option: $1${NC}"; exit 1 ;;
    esac
done

prompt_read() {
    local prompt_text="$1"
    local var_name="$2"
    if [ -r /dev/tty ]; then
        read -r -p "$prompt_text" "$var_name" < /dev/tty
    else
        read -r -p "$prompt_text" "$var_name" || true
    fi
}

echo ""
echo -e "${BLUE}==============================================================${NC}"
echo -e "${BOLD}${CYAN}  rustx-web — Pure-Rust Browser Desktop (rustx-shell + rustx-wm)${NC}"
echo -e "${BLUE}==============================================================${NC}"
echo -e "  ${DIM}Debian · Ubuntu · Arch · Fedora · openSUSE · Alpine${NC}"
echo ""

# 1. Choose Resolution (preset or custom)
if [ -z "$RESOLUTION" ]; then
    if [ "$NON_INTERACTIVE" -eq 0 ] && [ -r /dev/tty ]; then
        echo -e "${BOLD}Choose display resolution:${NC}"
        echo -e "   ${GREEN}1)${NC} 1920x1080 ${DIM}(Full HD — default)${NC}"
        echo -e "   ${GREEN}2)${NC} 1280x720  ${DIM}(HD — lowest CPU & bandwidth)${NC}"
        echo -e "   ${GREEN}3)${NC} 1366x768  ${DIM}(Laptop)${NC}"
        echo -e "   ${GREEN}4)${NC} 2560x1440 ${DIM}(QHD)${NC}"
        echo -e "   ${GREEN}5)${NC} Custom    ${DIM}(type WIDTHxHEIGHT, e.g. 1600x900)${NC}"
        echo ""
        prompt_read "Select [1-5] or type WIDTHxHEIGHT (default 1): " RES_CHOICE
        case "$RES_CHOICE" in
            ""|1) RESOLUTION="1920x1080" ;;
            2)    RESOLUTION="1280x720" ;;
            3)    RESOLUTION="1366x768" ;;
            4)    RESOLUTION="2560x1440" ;;
            5|custom)
                prompt_read "Enter custom resolution (e.g. 1600x900): " RESOLUTION
                ;;
            *)    RESOLUTION="$RES_CHOICE" ;;
        esac
        echo ""
    else
        RESOLUTION="1920x1080"
    fi
fi

if ! [[ "$RESOLUTION" =~ ^[0-9]{3,4}x[0-9]{3,4}$ ]]; then
    echo -e "${RED}[ERROR] Invalid resolution '${RESOLUTION}'. Expected WIDTHxHEIGHT (e.g. 1920x1080).${NC}"
    exit 1
fi

# 2. Detect Distro, Package Manager & Init System
DISTRO_ID="unknown"
if [ -f /etc/os-release ]; then
    # shellcheck disable=SC1091
    . /etc/os-release
    DISTRO_ID="${ID:-unknown}"
fi

PKG_MGR=""
if command -v apt-get >/dev/null 2>&1; then
    PKG_MGR="apt"
elif command -v pacman >/dev/null 2>&1; then
    PKG_MGR="pacman"
elif command -v dnf >/dev/null 2>&1; then
    PKG_MGR="dnf"
elif command -v zypper >/dev/null 2>&1; then
    PKG_MGR="zypper"
elif command -v apk >/dev/null 2>&1; then
    PKG_MGR="apk"
else
    echo -e "${RED}[ERROR] Unsupported distribution (${DISTRO_ID}). Supported: Debian, Ubuntu, Arch, Fedora, openSUSE, Alpine.${NC}"
    exit 1
fi

INIT_SYS="none"
if [ -d /run/systemd/system ] && command -v systemctl >/dev/null 2>&1; then
    INIT_SYS="systemd"
elif command -v rc-service >/dev/null 2>&1; then
    INIT_SYS="openrc"
fi

echo -e "${CYAN}[*] Plan:${NC} ${BOLD}rustx-shell + rustx-wm${NC} @ ${BOLD}${RESOLUTION}${NC} on ${BOLD}${DISTRO_ID}${NC} (${PKG_MGR} / ${INIT_SYS}), port ${BOLD}${HTTP_PORT}${NC}"

# 3. Stop any previous rustx-web session
echo "[*] Step 1/5: Stopping existing session..."
if [ "$INIT_SYS" = "systemd" ]; then
    systemctl stop rustx-web 2>/dev/null || true
elif [ "$INIT_SYS" = "openrc" ]; then
    rc-service rustx-web stop 2>/dev/null || true
fi

for proc in rustx-web-daemon rustx-shell rustx-terminal rustx-store Xvfb; do
    pkill -9 -x "$proc" 2>/dev/null || true
done

# 4. Install minimal packages for detected distro
echo "[*] Step 2/5: Installing minimal packages (rustx-shell bundle)..."
case "$PKG_MGR" in
    apt)
        export DEBIAN_FRONTEND=noninteractive
        apt-get update -y
        apt-get install -y --no-install-recommends \
            xvfb dbus-x11 x11-xserver-utils xdotool curl ca-certificates procps sudo fonts-dejavu-core
        apt-get clean 2>/dev/null || true
        rm -rf /var/lib/apt/lists/* 2>/dev/null || true
        ;;

    pacman)
        pacman -Sy --noconfirm --needed \
            xorg-server-xvfb dbus xorg-xset xdotool curl ca-certificates procps-ng sudo ttf-dejavu
        ;;

    dnf)
        dnf install -y --setopt=install_weak_deps=False \
            xorg-x11-server-Xvfb dbus-x11 xset xdotool curl ca-certificates procps-ng sudo dejavu-sans-mono-fonts dejavu-sans-fonts
        dnf clean all 2>/dev/null || true
        ;;

    zypper)
        zypper --non-interactive refresh
        zypper --non-interactive install --no-recommends \
            xorg-x11-server-extra dbus-1-x11 xset xdotool curl ca-certificates procps sudo dejavu-fonts
        zypper clean --all 2>/dev/null || true
        ;;

    apk)
        if [ -f /etc/apk/repositories ]; then
            sed -i 's|^#\(.*community\)|\1|' /etc/apk/repositories 2>/dev/null || true
        fi
        apk update
        apk add --no-cache \
            bash shadow sudo curl ca-certificates procps xvfb dbus dbus-x11 xset xdotool font-dejavu
        ;;
esac

# 5. Configure user & shell directory
echo "[*] Step 3/5: Configuring user '${DESK_USER}'..."
if ! id -u "${DESK_USER}" &>/dev/null; then
    useradd -m -s /bin/bash "${DESK_USER}"
    echo "${DESK_USER}:${DESK_USER}" | chpasswd
fi

for grp in sudo wheel video audio render input; do
    if getent group "$grp" >/dev/null; then
        usermod -aG "$grp" "${DESK_USER}" 2>/dev/null || true
    fi
done

mkdir -p /etc/sudoers.d
echo "${DESK_USER} ALL=(ALL) NOPASSWD:ALL" > "/etc/sudoers.d/${DESK_USER}"
chmod 0440 "/etc/sudoers.d/${DESK_USER}"

USER_HOME="$(getent passwd "${DESK_USER}" | cut -d: -f6)"
mkdir -p "${USER_HOME}/.config/rustx-shell"
chown -R "${DESK_USER}:${DESK_USER}" "${USER_HOME}" 2>/dev/null || true

# 6. Install Rust binaries, config, and session launcher
echo "[*] Step 4/5: Installing rustx-web binaries & session script..."
AUTH_HEADER=()
[ -n "$GITHUB_TOKEN" ] && AUTH_HEADER=(-H "Authorization: token ${GITHUB_TOKEN}")

if [ -n "$SCRIPT_DIR" ] && [ -f "${SCRIPT_DIR}/bin/rustx-web-daemon" ]; then
    install -m 755 "${SCRIPT_DIR}/bin/rustx-web-daemon" /usr/local/bin/rustx-web-daemon
else
    curl -fsSL "${AUTH_HEADER[@]}" \
        "https://raw.githubusercontent.com/${REPO}/${BRANCH}/bin/rustx-web-daemon" \
        -o /usr/local/bin/rustx-web-daemon
    chmod 755 /usr/local/bin/rustx-web-daemon
fi

if [ -n "$SCRIPT_DIR" ] && [ -f "${SCRIPT_DIR}/bin/rustx-shell" ]; then
    install -m 755 "${SCRIPT_DIR}/bin/rustx-shell" /usr/local/bin/rustx-shell
else
    curl -fsSL "${AUTH_HEADER[@]}" \
        "https://raw.githubusercontent.com/${REPO}/${BRANCH}/bin/rustx-shell" \
        -o /usr/local/bin/rustx-shell
    chmod 755 /usr/local/bin/rustx-shell
fi

if [ -n "$SCRIPT_DIR" ] && [ -f "${SCRIPT_DIR}/bin/rustx-terminal" ]; then
    install -m 755 "${SCRIPT_DIR}/bin/rustx-terminal" /usr/local/bin/rustx-terminal
else
    curl -fsSL "${AUTH_HEADER[@]}" \
        "https://raw.githubusercontent.com/${REPO}/${BRANCH}/bin/rustx-terminal" \
        -o /usr/local/bin/rustx-terminal
    chmod 755 /usr/local/bin/rustx-terminal
fi

if [ -n "$SCRIPT_DIR" ] && [ -f "${SCRIPT_DIR}/bin/rustx-store" ]; then
    install -m 755 "${SCRIPT_DIR}/bin/rustx-store" /usr/local/bin/rustx-store
else
    curl -fsSL "${AUTH_HEADER[@]}" \
        "https://raw.githubusercontent.com/${REPO}/${BRANCH}/bin/rustx-store" \
        -o /usr/local/bin/rustx-store
    chmod 755 /usr/local/bin/rustx-store
fi

mkdir -p /usr/local/share/rustx-icons
if [ -n "$SCRIPT_DIR" ] && [ -f "${SCRIPT_DIR}/icons.tar.gz" ]; then
    tar -xzf "${SCRIPT_DIR}/icons.tar.gz" -C /usr/local/share/rustx-icons
else
    curl -fsSL "${AUTH_HEADER[@]}" \
        "https://raw.githubusercontent.com/${REPO}/${BRANCH}/icons.tar.gz" \
        | tar -xz -C /usr/local/share/rustx-icons
fi

mkdir -p /usr/share/applications
cat << 'EOF' > /usr/share/applications/rustx-terminal.desktop
[Desktop Entry]
Type=Application
Name=RustX Terminal
Comment=Pure-Rust lightweight X11 terminal
Exec=/usr/local/bin/rustx-terminal
Icon=__rustx_terminal__
Terminal=false
Categories=System;TerminalEmulator;
EOF

cat << 'EOF' > /usr/share/applications/rustx-store.desktop
[Desktop Entry]
Type=Application
Name=RustX Store
Comment=Curated bulk App Store (95 apps & 1-click bundles)
Exec=/usr/local/bin/rustx-store
Icon=__rustx_store__
Terminal=false
StartupWMClass=rustx-store
Categories=System;PackageManager;
EOF

mkdir -p /etc/rustx-web
cat << EOF > /etc/rustx-web/config.conf
# rustx-web configuration
DESKTOP="${DESKTOP}"
RESOLUTION="${RESOLUTION}"
DISPLAY_NUM=":0"
HTTP_PORT=${HTTP_PORT}
FPS_TARGET=${FPS_TARGET}
JPEG_QUALITY=${JPEG_QUALITY}
EOF

cat << 'EOF' > /usr/local/bin/rustx-web-session
#!/usr/bin/env bash
set -e

RESOLUTION="1920x1080"
DISPLAY_NUM=":0"
# shellcheck disable=SC1091
[ -f /etc/rustx-web/config.conf ] && . /etc/rustx-web/config.conf

DISP_ID="${DISPLAY_NUM#:}"

rm -f "/tmp/.X${DISP_ID}-lock" "/tmp/.X11-unix/X${DISP_ID}" 2>/dev/null || true
mkdir -p /tmp/.X11-unix 2>/dev/null || true
chmod 1777 /tmp/.X11-unix 2>/dev/null || true

if [ -z "${XDG_RUNTIME_DIR:-}" ]; then
    export XDG_RUNTIME_DIR="/tmp/runtime-${USER:-desk}"
    mkdir -p "$XDG_RUNTIME_DIR"
    chmod 0700 "$XDG_RUNTIME_DIR"
fi

export NO_AT_SPI=1
export NO_AT_BRIDGE=1
if [ -z "${LANG:-}" ] || [ "${LANG}" = "C" ] || [ "${LANG}" = "POSIX" ]; then
    export LANG="C.UTF-8"
fi
if [ -n "${LC_ALL:-}" ] && { [ "${LC_ALL}" = "C" ] || [ "${LC_ALL}" = "POSIX" ]; }; then
    unset LC_ALL
fi
export LC_CTYPE="${LANG}"

echo "Starting Xvfb ${DISPLAY_NUM} at ${RESOLUTION}x24 (rustx-shell + rustx-wm)..."
Xvfb "${DISPLAY_NUM}" -screen 0 "${RESOLUTION}x24" -nolisten tcp +extension GLX +extension RANDR +extension RENDER &

for i in $(seq 1 30); do
    [ -e "/tmp/.X11-unix/X${DISP_ID}" ] && break
    sleep 0.1
done

export DISPLAY="${DISPLAY_NUM}"
export XDG_SESSION_TYPE=x11
export XDG_CURRENT_DESKTOP=rustx-shell
xset s off -dpms s noblank 2>/dev/null || true

eval "$(dbus-launch --sh-syntax)"
export DBUS_SESSION_BUS_ADDRESS
/usr/local/bin/rustx-shell &
sleep 0.5

exec /usr/local/bin/rustx-web-daemon
EOF
chmod 755 /usr/local/bin/rustx-web-session

# 7. Install & start service (systemd or OpenRC)
echo "[*] Step 5/5: Registering rustx-web service (${INIT_SYS})..."
mkdir -p /tmp/.X11-unix && chmod 1777 /tmp/.X11-unix
rm -f /tmp/.X0-lock /tmp/.X11-unix/X0 2>/dev/null || true

if [ "$INIT_SYS" = "systemd" ]; then
    cat << EOF > /etc/systemd/system/rustx-web.service
[Unit]
Description=rustx-web (Xvfb + rustx-shell + rustx-wm + Rust TurboJPEG Stream)
After=network.target

[Service]
Type=simple
User=${DESK_USER}
Group=${DESK_USER}
WorkingDirectory=${USER_HOME}
Environment=HOME=${USER_HOME}
Environment=USER=${DESK_USER}
Environment=LOGNAME=${DESK_USER}
Environment=LANG=C.UTF-8
Nice=-5
ExecStartPre=+/bin/sh -c 'mkdir -p /tmp/.X11-unix && chmod 1777 /tmp/.X11-unix && rm -f /tmp/.X0-lock /tmp/.X11-unix/X0'
ExecStart=/usr/local/bin/rustx-web-session
Restart=always
RestartSec=2
StandardOutput=journal
StandardError=journal

[Install]
WantedBy=multi-user.target
EOF
    systemctl daemon-reload
    systemctl enable rustx-web
    systemctl restart rustx-web
    MANAGE_STATUS="systemctl status rustx-web"
    MANAGE_RESTART="systemctl restart rustx-web"
    MANAGE_LOGS="journalctl -u rustx-web -f"
elif [ "$INIT_SYS" = "openrc" ]; then
    cat << EOF > /etc/init.d/rustx-web
#!/sbin/openrc-run

name="rustx-web"
description="rustx-web (Xvfb + rustx-shell + rustx-wm + Rust TurboJPEG Stream)"
command="/usr/local/bin/rustx-web-session"
command_user="${DESK_USER}:${DESK_USER}"
command_background=true
pidfile="/run/rustx-web.pid"
output_log="/var/log/rustx-web.log"
error_log="/var/log/rustx-web.log"
export HOME="${USER_HOME}"
export USER="${DESK_USER}"
export LOGNAME="${DESK_USER}"
export LANG="C.UTF-8"

depend() {
    need net
}

start_pre() {
    mkdir -p /tmp/.X11-unix
    chmod 1777 /tmp/.X11-unix
    rm -f /tmp/.X0-lock /tmp/.X11-unix/X0
    touch /var/log/rustx-web.log
    chown "${DESK_USER}:${DESK_USER}" /var/log/rustx-web.log
}
EOF
    chmod 755 /etc/init.d/rustx-web
    rc-update add rustx-web default 2>/dev/null || true
    rc-service rustx-web restart
    MANAGE_STATUS="rc-service rustx-web status"
    MANAGE_RESTART="rc-service rustx-web restart"
    MANAGE_LOGS="tail -f /var/log/rustx-web.log"
else
    su - "${DESK_USER}" -c "nohup /usr/local/bin/rustx-web-session >/var/log/rustx-web.log 2>&1 &"
    MANAGE_STATUS="pgrep -af rustx-web"
    MANAGE_RESTART="pkill -f rustx-web && su - ${DESK_USER} -c 'nohup /usr/local/bin/rustx-web-session >/var/log/rustx-web.log 2>&1 &'"
    MANAGE_LOGS="tail -f /var/log/rustx-web.log"
fi

IP=$(ip -4 -o addr show scope global 2>/dev/null | awk '{split($4,a,"/"); print a[1]; exit}')
[ -z "$IP" ] && IP=$(hostname -I 2>/dev/null | awk '{print $1}')
[ -z "$IP" ] && IP="<CONTAINER_IP>"

# 8. Final Summary Report
echo ""
echo -e "${GREEN}==============================================================${NC}"
echo -e "${BOLD}${GREEN}  rustx-web is ready!${NC}"
echo -e "${GREEN}==============================================================${NC}"
echo -e "  ${BOLD}URL:${NC}         ${CYAN}http://${IP}:${HTTP_PORT}${NC}"
echo -e "  ${BOLD}Port:${NC}        ${HTTP_PORT}"
echo -e "  ${BOLD}Bundle:${NC}      rustx-shell + rustx-wm + rustx-terminal + rustx-store + rustx-web-daemon"
echo -e "  ${BOLD}Resolution:${NC}  ${RESOLUTION} @ ${FPS_TARGET} FPS (JPEG quality ${JPEG_QUALITY})"
echo -e "  ${BOLD}Login:${NC}       ${DESK_USER} / ${DESK_USER} ${DIM}(passwordless sudo)${NC}"
echo -e "  ${BOLD}Config:${NC}      /etc/rustx-web/config.conf"
echo -e "${GREEN}--------------------------------------------------------------${NC}"
echo -e "  ${BOLD}Manage:${NC}      ${MANAGE_STATUS}"
echo -e "               ${MANAGE_RESTART}"
echo -e "               ${MANAGE_LOGS}"
echo -e "${GREEN}==============================================================${NC}"
echo ""
