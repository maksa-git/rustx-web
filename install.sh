#!/usr/bin/env bash
# ==============================================================================
# rustx-web — Zero-Passthrough Browser Desktop & Terminal Installer
# Works on: Debian • Ubuntu • Arch • Fedora • openSUSE • Alpine (x86_64 LXC)
# Variants: rustx-shell (default) | xfce | gnome | kde | term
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
BRANCH="${RUSTX_BRANCH:-rustx-shell}"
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
        rustx-shell|shell|gnome|xfce|xfce4|kde|plasma|term|terminal|tty) DESKTOP="$1"; shift ;;
        -h|--help)
            echo "Usage: $0 [--de rustx-shell|xfce|gnome|kde|term] [--res WIDTHxHEIGHT] [--port 8080] [--user desk] [-y]"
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
echo -e "${BOLD}${CYAN}  rustx-web — Browser-Only Linux Desktop & rustx-shell${NC}"
echo -e "${BLUE}==============================================================${NC}"
echo -e "  ${DIM}Debian · Ubuntu · Arch · Fedora · openSUSE · Alpine${NC}"
echo ""

# 1. Choose Variant
if [ -z "$DESKTOP" ]; then
    if [ "$NON_INTERACTIVE" -eq 0 ] && [ -r /dev/tty ]; then
        echo -e "${BOLD}1) Choose environment:${NC}"
        echo -e "   ${GREEN}1)${NC} ${BOLD}rustx-shell${NC} — GNOME-style Rust shell + Openbox (~55 MB RAM, all distros) ${DIM}[default]${NC}"
        echo -e "   ${GREEN}2)${NC} ${BOLD}XFCE4${NC}       — Classic lightweight desktop (~135 MB RAM)"
        echo -e "   ${GREEN}3)${NC} ${BOLD}GNOME${NC}       — Native GNOME ≤ 48 (Debian 13 / Ubuntu 24.04)"
        echo -e "   ${GREEN}4)${NC} ${BOLD}KDE Plasma${NC}  — Minimal Plasma + KWin, no compositing (~580 MB RAM)"
        echo -e "   ${GREEN}5)${NC} ${BOLD}Terminal${NC}    — Pure fullscreen terminal only (~40 MB RAM)"
        echo ""
        prompt_read "Select [1-5] (default 1): " DE_CHOICE
        case "$DE_CHOICE" in
            2|xfce|xfce4)        DESKTOP="xfce" ;;
            3|gnome)             DESKTOP="gnome" ;;
            4|kde|plasma)        DESKTOP="kde" ;;
            5|term|terminal|tty) DESKTOP="term" ;;
            *)                   DESKTOP="rustx-shell" ;;
        esac
        echo ""
    else
        DESKTOP="rustx-shell"
    fi
fi

# Normalize variant name
case "$DESKTOP" in
    rustx-shell|shell) DESKTOP="rustx-shell" ;;
    gnome)             DESKTOP="gnome" ;;
    xfce|xfce4)        DESKTOP="xfce" ;;
    kde|plasma)        DESKTOP="kde" ;;
    term|terminal|tty) DESKTOP="term" ;;
    *)
        echo -e "${RED}[ERROR] Invalid environment '${DESKTOP}'. Choose: rustx-shell, xfce, gnome, kde, term${NC}"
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

if ! [[ "$RESOLUTION" =~ ^[0-9]{3,4}x[0-9]{3,4}$ ]]; then
    echo -e "${RED}[ERROR] Invalid resolution '${RESOLUTION}'. Expected WIDTHxHEIGHT (e.g. 1920x1080).${NC}"
    exit 1
fi

# 3. Detect Distro, Package Manager & Init System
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

echo -e "${CYAN}[*] Plan:${NC} ${BOLD}${DESKTOP}${NC} @ ${BOLD}${RESOLUTION}${NC} on ${BOLD}${DISTRO_ID}${NC} (${PKG_MGR} / ${INIT_SYS}), port ${BOLD}${HTTP_PORT}${NC}"

# 4. Stop any previous rustx-web session
echo "[*] Step 1/5: Stopping existing session..."
if [ "$INIT_SYS" = "systemd" ]; then
    systemctl stop rustx-web 2>/dev/null || true
elif [ "$INIT_SYS" = "openrc" ]; then
    rc-service rustx-web stop 2>/dev/null || true
fi

for proc in rustx-web-daemon rustx-shell openbox startxfce4 xfwm4 xfce4-session gnome-shell gnome-session startplasma-x11 kwin_x11 plasmashell xterm Xvfb; do
    pkill -9 -x "$proc" 2>/dev/null || true
done

# 5. Install minimal packages for detected distro
echo "[*] Step 2/5: Installing minimal packages (${DESKTOP})..."
case "$PKG_MGR" in
    apt)
        export DEBIAN_FRONTEND=noninteractive
        apt-get update -y
        BASE_PKGS=(xvfb dbus-x11 x11-xserver-utils xdotool curl ca-certificates procps sudo fonts-dejavu-core)
        case "$DESKTOP" in
            rustx-shell) DE_PKGS=(openbox xfce4-terminal) ;;
            xfce)        DE_PKGS=(xfce4 xfce4-terminal) ;;
            gnome)
                DE_PKGS=(gnome-shell gnome-session gnome-terminal nautilus gnome-control-center adwaita-icon-theme libgl1-mesa-dri libglx-mesa0 dconf-cli)
                apt-cache show gnome-session-xsession >/dev/null 2>&1 && DE_PKGS+=(gnome-session-xsession)
                ;;
            kde)         DE_PKGS=(plasma-desktop kwin-x11 konsole dolphin breeze-icon-theme) ;;
            term)        DE_PKGS=(xterm) ;;
        esac
        apt-get install -y --no-install-recommends "${BASE_PKGS[@]}" "${DE_PKGS[@]}"
        apt-get clean 2>/dev/null || true
        rm -rf /var/lib/apt/lists/* 2>/dev/null || true
        ;;

    pacman)
        pacman -Sy --noconfirm --needed \
            xorg-server-xvfb dbus xorg-xset xdotool curl ca-certificates procps-ng sudo ttf-dejavu
        case "$DESKTOP" in
            rustx-shell) pacman -S --noconfirm --needed openbox xfce4-terminal ;;
            xfce)        pacman -S --noconfirm --needed xfce4 xfce4-terminal ;;
            gnome)       pacman -S --noconfirm --needed gnome-shell gnome-session gnome-terminal nautilus gnome-control-center adwaita-icon-theme mesa dconf ;;
            kde)         pacman -S --noconfirm --needed plasma-desktop kwin konsole dolphin breeze-icons ;;
            term)        pacman -S --noconfirm --needed xterm ;;
        esac
        ;;

    dnf)
        BASE_PKGS=(xorg-x11-server-Xvfb dbus-x11 xset xdotool curl ca-certificates procps-ng sudo dejavu-sans-mono-fonts dejavu-sans-fonts)
        case "$DESKTOP" in
            rustx-shell) DE_PKGS=(openbox xfce4-terminal) ;;
            xfce)        DE_PKGS=(xfce4-session xfwm4 xfce4-panel xfdesktop thunar xfce4-terminal xfce4-settings) ;;
            gnome)       DE_PKGS=(gnome-shell gnome-session gnome-terminal nautilus gnome-control-center adwaita-icon-theme mesa-dri-drivers dconf) ;;
            kde)
                KWIN_PKG="kwin"
                dnf list --available kwin-x11 >/dev/null 2>&1 && KWIN_PKG="kwin-x11"
                DE_PKGS=(plasma-desktop "$KWIN_PKG" konsole dolphin breeze-icon-theme)
                ;;
            term)        DE_PKGS=(xterm) ;;
        esac
        dnf install -y --setopt=install_weak_deps=False "${BASE_PKGS[@]}" "${DE_PKGS[@]}"
        dnf clean all 2>/dev/null || true
        ;;

    zypper)
        zypper --non-interactive refresh
        BASE_PKGS=(xorg-x11-server-extra dbus-1-x11 xset xdotool curl ca-certificates procps sudo dejavu-fonts)
        case "$DESKTOP" in
            rustx-shell) DE_PKGS=(openbox xfce4-terminal) ;;
            xfce)        DE_PKGS=(xfce4-session xfwm4 xfce4-panel xfdesktop thunar xfce4-terminal xfce4-settings) ;;
            gnome)       DE_PKGS=(gnome-shell gnome-session gnome-terminal nautilus gnome-control-center adwaita-icon-theme Mesa-dri dconf) ;;
            kde)
                if zypper search -x plasma6-desktop >/dev/null 2>&1; then
                    DE_PKGS=(plasma6-desktop kwin6 konsole dolphin breeze6-icons)
                else
                    DE_PKGS=(plasma5-desktop kwin5 konsole dolphin breeze5-icons)
                fi
                ;;
            term)        DE_PKGS=(xterm) ;;
        esac
        zypper --non-interactive install --no-recommends "${BASE_PKGS[@]}" "${DE_PKGS[@]}"
        zypper clean --all 2>/dev/null || true
        ;;

    apk)
        if [ -f /etc/apk/repositories ]; then
            sed -i 's|^#\(.*community\)|\1|' /etc/apk/repositories 2>/dev/null || true
        fi
        apk update
        BASE_PKGS=(bash shadow sudo curl ca-certificates procps xvfb dbus dbus-x11 xset xdotool font-dejavu)
        case "$DESKTOP" in
            rustx-shell) DE_PKGS=(openbox xfce4-terminal) ;;
            xfce)        DE_PKGS=(xfce4 xfce4-terminal) ;;
            gnome)       DE_PKGS=(gnome-shell gnome-session gnome-terminal nautilus gnome-control-center adwaita-icon-theme mesa-dri-gallium dconf) ;;
            kde)         DE_PKGS=(plasma-desktop kwin konsole dolphin breeze-icons) ;;
            term)        DE_PKGS=(xterm) ;;
        esac
        apk add --no-cache "${BASE_PKGS[@]}" "${DE_PKGS[@]}"
        ;;
esac

# Warn if GNOME 49+ (Wayland-only) is installed on a rolling distro
if [ "$DESKTOP" = "gnome" ] && command -v gnome-shell >/dev/null 2>&1; then
    GS_VER=$(gnome-shell --version 2>/dev/null | awk '{print $3}' | cut -d. -f1 || echo "0")
    if [ "${GS_VER:-0}" -ge 49 ] 2>/dev/null; then
        echo -e "${YELLOW}[!] Note: GNOME ${GS_VER} removed X11 support upstream. Use --de rustx-shell, --de xfce, --de kde, or --de term on ${DISTRO_ID}.${NC}"
    fi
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
    rustx-shell)
        # Install flat GNOME Adwaita Dark Openbox theme
        mkdir -p /usr/share/themes/RustX-Adwaita/openbox-3
        cat << 'EOF' > /usr/share/themes/RustX-Adwaita/openbox-3/themerc
border.width: 2
border.color: #383838
padding.width: 8
padding.height: 6
window.handle.width: 4
window.active.handle.bg: flat solid
window.active.handle.bg.color: #242424
window.inactive.handle.bg: flat solid
window.inactive.handle.bg.color: #1c1c1c
window.active.grip.bg: flat solid
window.active.grip.bg.color: #3584e4
window.inactive.grip.bg: flat solid
window.inactive.grip.bg.color: #2c2c2c
window.client.padding.width: 0
window.client.padding.height: 0

window.active.title.bg: flat solid
window.active.title.bg.color: #242424
window.active.label.bg: parentrelative
window.active.label.text.color: #ffffff
window.active.button.unpressed.bg: parentrelative
window.active.button.unpressed.image.color: #d0d0d0
window.active.button.hover.bg: flat solid
window.active.button.hover.bg.color: #3584e4
window.active.button.hover.image.color: #ffffff
window.active.button.pressed.bg: flat solid
window.active.button.pressed.bg.color: #1c71d8
window.active.button.pressed.image.color: #ffffff

window.inactive.title.bg: flat solid
window.inactive.title.bg.color: #1c1c1c
window.inactive.label.bg: parentrelative
window.inactive.label.text.color: #8c8c8c
window.inactive.button.unpressed.bg: parentrelative
window.inactive.button.unpressed.image.color: #6e6e6e
window.inactive.button.hover.bg: flat solid
window.inactive.button.hover.bg.color: #303030
window.inactive.button.hover.image.color: #ffffff

menu.border.width: 1
menu.border.color: #383838
menu.items.bg: flat solid
menu.items.bg.color: #242424
menu.items.text.color: #ffffff
menu.items.active.bg: flat solid
menu.items.active.bg.color: #3584e4
menu.items.active.text.color: #ffffff
menu.title.bg: flat solid
menu.title.bg.color: #181818
menu.title.text.color: #a8a8a8
EOF

        # Configure Openbox with RustX-Adwaita theme & Super/Alt+Space Activities shortcut
        mkdir -p "${USER_HOME}/.config/openbox"
        cat << 'EOF' > "${USER_HOME}/.config/openbox/rc.xml"
<?xml version="1.0" encoding="UTF-8"?>
<openbox_config xmlns="http://openbox.org/3.4/rc">
  <resistance><strength>10</strength><screen_edge_strength>20</screen_edge_strength></resistance>
  <focus><focusNew>yes</focusNew><followMouse>no</followMouse></focus>
  <placement><policy>Smart</policy><center>yes</center></placement>
  <theme>
    <name>RustX-Adwaita</name>
    <titleLayout>LIMC</titleLayout>
    <keepBorder>yes</keepBorder>
    <animateIconify>no</animateIconify>
    <font place="ActiveWindow"><name>DejaVu Sans</name><size>10</size><weight>Bold</weight></font>
    <font place="InactiveWindow"><name>DejaVu Sans</name><size>10</size><weight>Normal</weight></font>
  </theme>
  <desktops><number>2</number><firstdesk>1</firstdesk></desktops>
  <keyboard>
    <keybind key="Super_L"><action name="Execute"><command>pkill -USR1 rustx-shell</command></action></keybind>
    <keybind key="A-space"><action name="Execute"><command>pkill -USR1 rustx-shell</command></action></keybind>
    <keybind key="A-F4"><action name="Close"/></keybind>
    <keybind key="A-Tab"><action name="NextWindow"/></keybind>
    <keybind key="C-A-t"><action name="Execute"><command>xfce4-terminal</command></action></keybind>
    <keybind key="W-Up"><action name="ToggleMaximize"/></keybind>
    <keybind key="W-Left">
      <action name="UnmaximizeFull"/>
      <action name="MoveResizeTo"><x>0</x><y>0</y><width>50%</width><height>100%</height></action>
    </keybind>
    <keybind key="W-Right">
      <action name="UnmaximizeFull"/>
      <action name="MoveResizeTo"><x>-0</x><y>0</y><width>50%</width><height>100%</height></action>
    </keybind>
  </keyboard>
  <mouse>
    <context name="Frame">
      <mousebind button="A-Left" action="Drag"><action name="Move"/></mousebind>
      <mousebind button="A-Right" action="Drag"><action name="Resize"/></mousebind>
    </context>
    <context name="Titlebar">
      <mousebind button="Left" action="Drag"><action name="Move"/></mousebind>
      <mousebind button="Left" action="DoubleClick"><action name="ToggleMaximize"/></mousebind>
    </context>
    <context name="Top"><mousebind button="Left" action="Drag"><action name="Resize"><edge>top</edge></action></mousebind></context>
    <context name="Bottom"><mousebind button="Left" action="Drag"><action name="Resize"><edge>bottom</edge></action></mousebind></context>
    <context name="Left"><mousebind button="Left" action="Drag"><action name="Resize"><edge>left</edge></action></mousebind></context>
    <context name="Right"><mousebind button="Left" action="Drag"><action name="Resize"><edge>right</edge></action></mousebind></context>
    <context name="TLCorner"><mousebind button="Left" action="Drag"><action name="Resize"><edge>topleft</edge></action></mousebind></context>
    <context name="TRCorner"><mousebind button="Left" action="Drag"><action name="Resize"><edge>topright</edge></action></mousebind></context>
    <context name="BLCorner"><mousebind button="Left" action="Drag"><action name="Resize"><edge>bottomleft</edge></action></mousebind></context>
    <context name="BRCorner"><mousebind button="Left" action="Drag"><action name="Resize"><edge>bottomright</edge></action></mousebind></context>
    <context name="Close"><mousebind button="Left" action="Click"><action name="Close"/></mousebind></context>
    <context name="Maximize"><mousebind button="Left" action="Click"><action name="ToggleMaximize"/></mousebind></context>
    <context name="Iconify"><mousebind button="Left" action="Click"><action name="Iconify"/></mousebind></context>
    <context name="Client">
      <mousebind button="Left" action="Press"><action name="Focus"/><action name="Raise"/></mousebind>
    </context>
  </mouse>
</openbox_config>
EOF
        ;;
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

# 7. Install Rust binaries, config, and unified session launcher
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

if [ "$DESKTOP" = "rustx-shell" ]; then
    if [ -n "$SCRIPT_DIR" ] && [ -f "${SCRIPT_DIR}/bin/rustx-shell" ]; then
        install -m 755 "${SCRIPT_DIR}/bin/rustx-shell" /usr/local/bin/rustx-shell
    else
        curl -fsSL "${AUTH_HEADER[@]}" \
            "https://raw.githubusercontent.com/${REPO}/${BRANCH}/bin/rustx-shell" \
            -o /usr/local/bin/rustx-shell
        chmod 755 /usr/local/bin/rustx-shell
    fi
fi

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

DESKTOP="rustx-shell"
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
    rustx-shell)
        export XDG_CURRENT_DESKTOP=rustx-shell
        eval "$(dbus-launch --sh-syntax)"
        export DBUS_SESSION_BUS_ADDRESS
        openbox &
        sleep 0.5
        /usr/local/bin/rustx-shell &
        sleep 0.5
        ;;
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

# 8. Install & start service (systemd or OpenRC)
echo "[*] Step 5/5: Registering rustx-web service (${INIT_SYS})..."
mkdir -p /tmp/.X11-unix && chmod 1777 /tmp/.X11-unix
rm -f /tmp/.X0-lock /tmp/.X11-unix/X0 2>/dev/null || true

if [ "$INIT_SYS" = "systemd" ]; then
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
description="rustx-web (Xvfb + ${DESKTOP} + Rust TurboJPEG Browser Stream)"
command="/usr/local/bin/rustx-web-session"
command_user="${DESK_USER}:${DESK_USER}"
command_background=true
pidfile="/run/rustx-web.pid"
output_log="/var/log/rustx-web.log"
error_log="/var/log/rustx-web.log"
export HOME="${USER_HOME}"
export USER="${DESK_USER}"
export LOGNAME="${DESK_USER}"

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
echo -e "  ${BOLD}Manage:${NC}      ${MANAGE_STATUS}"
echo -e "               ${MANAGE_RESTART}"
echo -e "               ${MANAGE_LOGS}"
echo -e "${GREEN}==============================================================${NC}"
echo ""
