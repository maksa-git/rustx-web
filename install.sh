#!/usr/bin/env bash
# ==============================================================================
# rustx-web — Zero-Passthrough Browser Desktop & Terminal Installer
# Works on: Debian 12/13 • Ubuntu 22.04+ • Arch Linux (Unprivileged LXC Ready)
# Variants: xfce | gnome | kde | term (fullscreen terminal)
# ==============================================================================
set -e

RED='\033[0;31m'
GREEN='\033[0;32m'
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

REPO="${RUSTX_REPO:-maksa-git/headless-gaming-lite}"
BRANCH="${RUSTX_BRANCH:-main}"
GITHUB_TOKEN="${GITHUB_TOKEN:-}"

DESKTOP=""
RESOLUTION=""
HTTP_PORT="${HTTP_PORT:-8080}"
FPS_TARGET="${FPS_TARGET:-60}"
JPEG_QUALITY="${JPEG_QUALITY:-78}"
DESK_USER="${DESK_USER:-desk}"
NON_INTERACTIVE=0

# Parse optional CLI flags
while [ $# -gt 0 ]; do
    case "$1" in
        --de|--desktop) DESKTOP="$2"; shift 2 ;;
        --res|--resolution) RESOLUTION="$2"; shift 2 ;;
        --port) HTTP_PORT="$2"; shift 2 ;;
        --fps) FPS_TARGET="$2"; shift 2 ;;
        --quality) JPEG_QUALITY="$2"; shift 2 ;;
        --user) DESK_USER="$2"; shift 2 ;;
        -y|--yes) NON_INTERACTIVE=1; shift ;;
        xfce|xfce4|gnome|kde|plasma|term|terminal|tty) DESKTOP="$1"; shift ;;
        -h|--help)
            echo "Usage: $0 [--de xfce|gnome|kde|term] [--res WIDTHxHEIGHT] [--port 8080] [--user desk] [-y]"
            exit 0
            ;;
        *) echo -e "${RED}[ERROR] Unknown option: $1${NC}"; exit 1 ;;
    esac
done

# Helper to prompt cleanly even when piped via `curl ... | bash`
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
echo -e "${BOLD}${CYAN}  rustx-web — Browser-Only Linux Desktop & Terminal${NC}"
echo -e "${BLUE}==============================================================${NC}"
echo -e "  ${DIM}Zero GPU passthrough · Unprivileged LXC · Debian / Ubuntu / Arch${NC}"
echo ""

# 1. Choose Variant
if [ -z "$DESKTOP" ]; then
    if [ "$NON_INTERACTIVE" -eq 0 ] && [ -r /dev/tty ]; then
        echo -e "${BOLD}1) Choose environment:${NC}"
        echo -e "   ${GREEN}1)${NC} ${BOLD}XFCE4${NC}      — Classic lightweight desktop (~135 MB RAM) ${DIM}[default]${NC}"
        echo -e "   ${GREEN}2)${NC} ${BOLD}GNOME${NC}      — Minimal GNOME Shell, software GL (~320 MB RAM)"
        echo -e "   ${GREEN}3)${NC} ${BOLD}KDE Plasma${NC} — Minimal Plasma + KWin, no compositing (~580 MB RAM)"
        echo -e "   ${GREEN}4)${NC} ${BOLD}Terminal${NC}   — Pure fullscreen terminal only (~35 MB RAM)"
        echo ""
        prompt_read "Select [1-4] (default 1): " DE_CHOICE
        case "$DE_CHOICE" in
            2|gnome)           DESKTOP="gnome" ;;
            3|kde|plasma)      DESKTOP="kde" ;;
            4|term|terminal|tty) DESKTOP="term" ;;
            *)                 DESKTOP="xfce" ;;
        esac
        echo ""
    else
        DESKTOP="xfce"
    fi
fi

# Normalize variant name
case "$DESKTOP" in
    xfce|xfce4)        DESKTOP="xfce" ;;
    gnome)             DESKTOP="gnome" ;;
    kde|plasma)        DESKTOP="kde" ;;
    term|terminal|tty) DESKTOP="term" ;;
    *)
        echo -e "${RED}[ERROR] Invalid environment '${DESKTOP}'. Choose: xfce, gnome, kde, term${NC}"
        exit 1
        ;;
esac

# 2. Choose Resolution (preset or custom)
if [ -z "$RESOLUTION" ]; then
    if [ "$NON_INTERACTIVE" -eq 0 ] && [ -r /dev/tty ]; then
        echo -e "${BOLD}2) Choose display resolution:${NC}"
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

# Validate WIDTHxHEIGHT format
if ! [[ "$RESOLUTION" =~ ^[0-9]{3,4}x[0-9]{3,4}$ ]]; then
    echo -e "${RED}[ERROR] Invalid resolution '${RESOLUTION}'. Expected WIDTHxHEIGHT (e.g. 1920x1080).${NC}"
    exit 1
fi

# 3. Detect Distro / Package Manager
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
else
    echo -e "${RED}[ERROR] Unsupported distribution (${DISTRO_ID}). Supported: Debian, Ubuntu, Arch Linux.${NC}"
    exit 1
fi

echo -e "${CYAN}[*] Plan:${NC} ${BOLD}${DESKTOP}${NC} @ ${BOLD}${RESOLUTION}${NC} on ${BOLD}${DISTRO_ID}${NC} (${PKG_MGR}), port ${BOLD}${HTTP_PORT}${NC}"

# 4. Stop & disable any previous services/sessions
echo "[*] Step 1/5: Stopping existing sessions..."
for svc in rustx-web headless-lite headless-lite-kde headless-lite-gnome headless-lite-cosmic headless-lite-icewm headless-gaming; do
    systemctl stop "$svc" 2>/dev/null || true
    systemctl disable "$svc" 2>/dev/null || true
done

for proc in rustx-web-daemon headless-gaming-daemon startxfce4 xfwm4 xfce4-session gnome-shell gnome-session startplasma-x11 kwin_x11 plasmashell xterm Xvfb; do
    pkill -9 -x "$proc" 2>/dev/null || true
done

# 5. Install minimal packages for detected distro
echo "[*] Step 2/5: Installing minimal packages (${DESKTOP})..."
if [ "$PKG_MGR" = "apt" ]; then
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -y
    BASE_PKGS=(xvfb dbus-x11 libturbojpeg0 x11-xserver-utils xdotool curl ca-certificates procps sudo fonts-dejavu-core)
    case "$DESKTOP" in
        xfce)
            DE_PKGS=(xfce4 xfce4-terminal)
            ;;
        gnome)
            DE_PKGS=(gnome-shell gnome-session gnome-terminal nautilus gnome-control-center adwaita-icon-theme libgl1-mesa-dri libglx-mesa0 dconf-cli)
            if apt-cache show gnome-session-xsession >/dev/null 2>&1; then
                DE_PKGS+=(gnome-session-xsession)
            fi
            ;;
        kde)
            DE_PKGS=(plasma-desktop kwin-x11 konsole dolphin breeze-icon-theme)
            ;;
        term)
            DE_PKGS=(xterm)
            ;;
    esac
    apt-get install -y --no-install-recommends "${BASE_PKGS[@]}" "${DE_PKGS[@]}"
    apt-get clean 2>/dev/null || true
    rm -rf /var/lib/apt/lists/* 2>/dev/null || true
elif [ "$PKG_MGR" = "pacman" ]; then
    pacman -Sy --noconfirm --needed \
        xorg-server-xvfb dbus libjpeg-turbo xorg-xset xdotool curl ca-certificates procps-ng sudo ttf-dejavu
    case "$DESKTOP" in
        xfce)
            pacman -S --noconfirm --needed xfce4 xfce4-terminal
            ;;
        gnome)
            pacman -S --noconfirm --needed gnome-shell gnome-session gnome-terminal nautilus gnome-control-center adwaita-icon-theme mesa dconf
            ;;
        kde)
            pacman -S --noconfirm --needed plasma-desktop kwin konsole dolphin breeze-icons
            ;;
        term)
            pacman -S --noconfirm --needed xterm
            ;;
    esac
fi

# 6. Configure user & desktop headless tuning
echo "[*] Step 3/5: Configuring user '${DESK_USER}' & headless tuning..."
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
mkdir -p "${USER_HOME}/.config"

case "$DESKTOP" in
    xfce)
        mkdir -p "${USER_HOME}/.config/xfce4/xfconf/xfce-perchannel-xml"
        cat << 'EOF' > "${USER_HOME}/.config/xfce4/xfconf/xfce-perchannel-xml/xfwm4.xml"
<?xml version="1.0" encoding="UTF-8"?>
<channel name="xfwm4" version="1.0">
  <property name="general" type="empty">
    <property name="use_compositing" type="bool" value="false"/>
    <property name="box_move" type="bool" value="false"/>
    <property name="box_resize" type="bool" value="false"/>
  </property>
</channel>
EOF
        for app in xfce4-power-manager.desktop xscreensaver.desktop at-spi-dbus-bus.desktop; do
            [ -f "/etc/xdg/autostart/${app}" ] && mv "/etc/xdg/autostart/${app}" "/etc/xdg/autostart/${app}.disabled" 2>/dev/null || true
        done
        ;;
    gnome)
        mkdir -p /etc/dconf/profile /etc/dconf/db/local.d
        printf "user-db:user\nsystem-db:local\n" > /etc/dconf/profile/user
        cat << 'EOF' > /etc/dconf/db/local.d/00-rustx-web-gnome
[org/gnome/desktop/interface]
enable-animations=false
color-scheme='prefer-dark'

[org/gnome/desktop/screensaver]
lock-enabled=false

[org/gnome/desktop/session]
idle-delay=uint32 0

[org/gnome/settings-daemon/plugins/power]
sleep-inactive-ac-type='nothing'

[org/gnome/mutter]
check-alive-timeout=uint32 0
EOF
        dconf update 2>/dev/null || true
        echo "yes" > "${USER_HOME}/.config/gnome-initial-setup-done"
        for app in gnome-initial-setup-first-login.desktop gnome-welcome-tour.desktop tracker-miner-fs-3.desktop at-spi-dbus-bus.desktop; do
            [ -f "/etc/xdg/autostart/${app}" ] && mv "/etc/xdg/autostart/${app}" "/etc/xdg/autostart/${app}.disabled" 2>/dev/null || true
        done
        ;;
    kde)
        cat << 'EOF' > "${USER_HOME}/.config/kwinrc"
[Compositing]
Enabled=false
GLCore=false

[Windows]
AutoRaise=false
FocusPolicy=ClickToFocus
EOF
        printf "[Basic Settings]\nIndexing-Enabled=false\n" > "${USER_HOME}/.config/baloofilerc"
        printf "[Daemon]\nAutolock=false\nLockOnResume=false\nTimeout=0\n" > "${USER_HOME}/.config/kscreenlockerrc"
        printf "[Wallet]\nEnabled=false\nFirst Use=false\n" > "${USER_HOME}/.config/kwalletrc"
        mkdir -p /etc/xdg
        printf "[Wallet]\nEnabled=false\nFirst Use=false\n" > /etc/xdg/kwalletrc
        ;;
    term)
        cat << 'EOF' > "${USER_HOME}/.Xresources"
XTerm*faceName: DejaVu Sans Mono
XTerm*faceSize: 12
XTerm*background: #0d1117
XTerm*foreground: #e6edf3
XTerm*cursorColor: #58a6ff
XTerm*saveLines: 10000
XTerm*scrollBar: false
XTerm*selectToClipboard: true
XTerm*utf8: 1
EOF
        ;;
esac
chown -R "${DESK_USER}:${DESK_USER}" "${USER_HOME}" 2>/dev/null || true

# 7. Install Rust daemon binary, config, and unified session launcher
echo "[*] Step 4/5: Installing rustx-web daemon & session script..."
if [ -n "$SCRIPT_DIR" ] && [ -f "${SCRIPT_DIR}/bin/rustx-web-daemon" ]; then
    install -m 755 "${SCRIPT_DIR}/bin/rustx-web-daemon" /usr/local/bin/rustx-web-daemon
else
    AUTH_HEADER=()
    [ -n "$GITHUB_TOKEN" ] && AUTH_HEADER=(-H "Authorization: token ${GITHUB_TOKEN}")
    curl -fsSL "${AUTH_HEADER[@]}" \
        "https://raw.githubusercontent.com/${REPO}/${BRANCH}/bin/rustx-web-daemon" \
        -o /usr/local/bin/rustx-web-daemon
    chmod 755 /usr/local/bin/rustx-web-daemon
fi

mkdir -p /etc/rustx-web /etc/headless-gaming
cat << EOF > /etc/rustx-web/config.conf
# rustx-web configuration
DESKTOP="${DESKTOP}"
RESOLUTION="${RESOLUTION}"
DISPLAY_NUM=":0"
HTTP_PORT=${HTTP_PORT}
FPS_TARGET=${FPS_TARGET}
JPEG_QUALITY=${JPEG_QUALITY}
EOF
ln -sf /etc/rustx-web/config.conf /etc/headless-gaming/headless.conf

cat << 'EOF' > /usr/local/bin/rustx-web-session
#!/usr/bin/env bash
set -e

# Load configuration
DESKTOP="xfce"
RESOLUTION="1920x1080"
DISPLAY_NUM=":0"
# shellcheck disable=SC1091
[ -f /etc/rustx-web/config.conf ] && . /etc/rustx-web/config.conf

DISP_ID="${DISPLAY_NUM#:}"
RES_W="${RESOLUTION%x*}"
RES_H="${RESOLUTION#*x}"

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

echo "Starting Xvfb ${DISPLAY_NUM} at ${RESOLUTION}x24 (${DESKTOP})..."
Xvfb "${DISPLAY_NUM}" -screen 0 "${RESOLUTION}x24" -nolisten tcp +extension GLX +extension RANDR +extension RENDER &

for i in $(seq 1 30); do
    [ -e "/tmp/.X11-unix/X${DISP_ID}" ] && break
    sleep 0.1
done

export DISPLAY="${DISPLAY_NUM}"
export XDG_SESSION_TYPE=x11
xset s off -dpms s noblank 2>/dev/null || true

case "$DESKTOP" in
    xfce)
        export XDG_CURRENT_DESKTOP=XFCE
        dbus-launch --exit-with-session startxfce4 &
        sleep 2
        ;;
    gnome)
        export XDG_CURRENT_DESKTOP=GNOME
        export XDG_SESSION_DESKTOP=gnome-xorg
        export LIBGL_ALWAYS_SOFTWARE=1
        export GALLIUM_DRIVER=llvmpipe
        export MESA_GL_VERSION_OVERRIDE=3.3
        export CLUTTER_BACKEND=x11
        export GDK_BACKEND=x11
        eval "$(dbus-launch --sh-syntax)"
        export DBUS_SESSION_BUS_ADDRESS
        gsettings set org.gnome.desktop.interface enable-animations false 2>/dev/null || true
        gsettings set org.gnome.desktop.interface color-scheme 'prefer-dark' 2>/dev/null || true
        gsettings set org.gnome.desktop.screensaver lock-enabled false 2>/dev/null || true
        gsettings set org.gnome.desktop.session idle-delay 0 2>/dev/null || true
        gnome-session --builtin --session=gnome --disable-acceleration-check &
        sleep 4
        if ! pgrep -x gnome-shell >/dev/null 2>&1; then
            gnome-shell --x11 --replace &
            sleep 3
        fi
        ;;
    kde)
        export XDG_CURRENT_DESKTOP=KDE
        export XDG_SESSION_DESKTOP=plasma
        export KDE_FULL_SESSION=true
        export QT_QPA_PLATFORMTHEME=kde
        balooctl6 disable 2>/dev/null || balooctl disable 2>/dev/null || true
        dbus-launch --exit-with-session startplasma-x11 &
        sleep 3
        ;;
    term)
        [ -f "${HOME}/.Xresources" ] && xrdb -merge "${HOME}/.Xresources" 2>/dev/null || true
        xsetroot -solid "#0d1117" 2>/dev/null || true
        (
            while true; do
                xterm -u8 -b 0 -fa "DejaVu Sans Mono" -fs 12 -bg "#0d1117" -fg "#e6edf3" +sb -e /bin/bash -l &
                XTERM_PID=$!
                for i in $(seq 1 30); do
                    WIN_ID=$(xdotool search --onlyvisible --pid "$XTERM_PID" 2>/dev/null | head -n 1 || true)
                    if [ -n "$WIN_ID" ]; then
                        xdotool windowmove "$WIN_ID" 0 0 2>/dev/null || true
                        xdotool windowsize "$WIN_ID" "$RES_W" "$RES_H" 2>/dev/null || true
                        break
                    fi
                    sleep 0.1
                done
                wait "$XTERM_PID" || true
                sleep 0.3
            done
        ) &
        sleep 1
        ;;
esac

exec /usr/local/bin/rustx-web-daemon
EOF
chmod 755 /usr/local/bin/rustx-web-session

# 8. Install & start systemd service
echo "[*] Step 5/5: Registering rustx-web systemd service..."
cat << EOF > /etc/systemd/system/rustx-web.service
[Unit]
Description=rustx-web (Xvfb + ${DESKTOP} + Rust TurboJPEG Browser Stream)
After=network.target

[Service]
Type=simple
User=${DESK_USER}
Group=${DESK_USER}
WorkingDirectory=${USER_HOME}
Environment=HOME=${USER_HOME}
Environment=USER=${DESK_USER}
Environment=LOGNAME=${DESK_USER}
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

mkdir -p /tmp/.X11-unix && chmod 1777 /tmp/.X11-unix
rm -f /tmp/.X0-lock /tmp/.X11-unix/X0 2>/dev/null || true

systemctl daemon-reload
systemctl enable rustx-web
systemctl restart rustx-web

IP=$(hostname -I 2>/dev/null | awk '{print $1}')
[ -z "$IP" ] && IP="<CONTAINER_IP>"

# 9. Final Summary Report
echo ""
echo -e "${GREEN}==============================================================${NC}"
echo -e "${BOLD}${GREEN}  rustx-web is ready!${NC}"
echo -e "${GREEN}==============================================================${NC}"
echo -e "  ${BOLD}URL:${NC}         ${CYAN}http://${IP}:${HTTP_PORT}${NC}"
echo -e "  ${BOLD}Port:${NC}        ${HTTP_PORT}"
echo -e "  ${BOLD}Environment:${NC} ${DESKTOP}"
echo -e "  ${BOLD}Resolution:${NC}  ${RESOLUTION} @ ${FPS_TARGET} FPS (JPEG quality ${JPEG_QUALITY})"
echo -e "  ${BOLD}Login:${NC}       ${DESK_USER} / ${DESK_USER} ${DIM}(passwordless sudo)${NC}"
echo -e "  ${BOLD}Config:${NC}      /etc/rustx-web/config.conf"
echo -e "${GREEN}--------------------------------------------------------------${NC}"
echo -e "  ${BOLD}Manage:${NC}      systemctl status rustx-web"
echo -e "               systemctl restart rustx-web"
echo -e "               journalctl -u rustx-web -f"
echo -e "${GREEN}==============================================================${NC}"
echo ""
