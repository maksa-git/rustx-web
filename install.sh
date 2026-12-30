#!/usr/bin/env bash
# ==============================================================================
# rustx-web — Browser Desktop & App Portal Installer
# Works on: Debian • Ubuntu • Arch • Fedora • openSUSE • Alpine (x86_64/arm64)
# ==============================================================================
set -euo pipefail
export -n AUTH_PASSWORD GITHUB_TOKEN

RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
CYAN='\033[0;36m'
BOLD='\033[1m'
DIM='\033[2m'
NC='\033[0m'

SCRIPT_DIR=""
if [ -n "${BASH_SOURCE[0]:-}" ] && [ -f "${BASH_SOURCE[0]}" ]; then
    SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
fi

REPO="${RUSTX_REPO:-maksa-git/rustx-web}"
BRANCH="${RUSTX_BRANCH:-main}"
GITHUB_TOKEN="${GITHUB_TOKEN:-}"

config_value() {
    if [ -f /etc/rustx-web/config.conf ]; then
        # Match the daemon's whitespace and last-assignment rules. Never source
        # a file writable by the desktop account in a privileged shell.
        local raw
        raw="$(sed -n "s/^[[:space:]]*$1[[:space:]]*=[[:space:]]*//p" /etc/rustx-web/config.conf |
            tail -n 1 | sed 's/[[:space:]]*$//')"
        if [[ "$raw" == \"*\" && ${#raw} -ge 2 ]]; then
            raw="${raw:1:${#raw}-2}"
            raw="${raw//\\\"/\"}"
            raw="${raw//\\\\/\\}"
        fi
        printf '%s' "$raw"
    fi
}

DESKTOP="rustx-shell"
RESOLUTION="${RESOLUTION:-}"
DESK_USER="${DESK_USER:-}"
AUTH_PASSWORD="${AUTH_PASSWORD:-}"
MODE=""
ENABLE_TLS=0
NON_INTERACTIVE=0
CLI_ONLY=0
NO_START=0
ALLOW_SUDO=0

die() { echo "Error: $*" >&2; exit 1; }

while [ $# -gt 0 ]; do
    case "$1" in
        --res|--resolution|--mode|--port|--fps|--quality|--user|--password|--password-file)
            [[ -n "${2:-}" && "$2" != --* ]] || die "$1 requires a value" ;;
    esac
    case "$1" in
        --res|--resolution) RESOLUTION="$2"; shift 2 ;;
        --mode) MODE="$2"; shift 2 ;;
        --port) HTTP_PORT="$2"; shift 2 ;;
        --fps) FPS_TARGET="$2"; shift 2 ;;
        --quality) JPEG_QUALITY="$2"; shift 2 ;;
        --user) DESK_USER="$2"; shift 2 ;;
        --password) AUTH_PASSWORD="$2"; shift 2 ;;
        --password-file)
            if [[ "$2" == /dev/stdin || "$2" == - ]]; then
                AUTH_PASSWORD="$(cat)"
            else
                AUTH_PASSWORD="$(cat -- "$2")"
            fi
            [[ -n "$AUTH_PASSWORD" ]] || die "Empty password file"
            shift 2 ;;
        --allow-sudo) ALLOW_SUDO=1; shift ;;
        --cli-only) CLI_ONLY=1; shift ;;
        --no-start) NO_START=1; shift ;;
        --tls) ENABLE_TLS=1; shift ;;
        -y|--yes) NON_INTERACTIVE=1; shift ;;
        -h|--help)
            echo "Usage: $0 [--mode setup|portal|desktop] [--res WIDTHxHEIGHT] [--port 8080] [--fps 60] [--quality 78] [--user desk] [--password-file PATH | --password PASS] [--tls] [-y]"
            echo "  --allow-sudo  Grant the desktop unrestricted passwordless root access (trusted guests only)"
            echo "  --no-start    Provision files without service registration or startup"
            echo "  --cli-only    Install the on-demand launcher and apps without a service account"
            exit 0
            ;;
        *) echo -e "${RED}[ERROR] Unknown option: $1${NC}"; exit 1 ;;
    esac
done

(( EUID == 0 )) || die "Run as root (or with sudo)"
ARCH="$(uname -m)"
[[ "$ARCH" == x86_64 || "$ARCH" == aarch64 ]] || die "Unsupported architecture: $ARCH"
if (( CLI_ONLY )); then
    NON_INTERACTIVE=1
elif [[ -L /etc/rustx-web/config.conf && ! -f /etc/rustx-web/config.conf ]]; then
    die "Broken configuration link; restore /var/lib/rustx-web/config.conf before reinstalling"
elif [[ -f /etc/rustx-web/config.conf ]]; then
    RESOLUTION="${RESOLUTION:-$(config_value RESOLUTION)}"
    HTTP_PORT="${HTTP_PORT:-$(config_value HTTP_PORT)}"
    FPS_TARGET="${FPS_TARGET:-$(config_value FPS_TARGET)}"
    JPEG_QUALITY="${JPEG_QUALITY:-$(config_value JPEG_QUALITY)}"
    if [[ -f /etc/rustx-web/service-user ]]; then
        previous_user="$(cat /etc/rustx-web/service-user)"
        [[ -z "$DESK_USER" || "$DESK_USER" == "$previous_user" ]] ||
            die "Service account change requires a manual data migration from $previous_user"
        DESK_USER="$previous_user"
    elif [[ -z "$DESK_USER" && -f /etc/systemd/system/rustx-web.service ]]; then
        # Older installs recorded the custom account only in the unit.
        DESK_USER="$(sed -n 's/^User=//p' /etc/systemd/system/rustx-web.service | tail -n 1)"
    fi
fi
HTTP_PORT="${HTTP_PORT:-8080}"
FPS_TARGET="${FPS_TARGET:-60}"
JPEG_QUALITY="${JPEG_QUALITY:-78}"
if [[ -z "$DESK_USER" ]] && (( ! CLI_ONLY )) && [[ ! -f /etc/rustx-web/config.conf ]] && id -u desk &>/dev/null; then
    die "Account desk already exists; choose a dedicated account explicitly with --user"
fi
DESK_USER="${DESK_USER:-desk}"
[[ "$DESK_USER" =~ ^[a-z_][a-z0-9_-]{0,30}$ && "$DESK_USER" != root ]] || die "Invalid desktop user"
if (( ! CLI_ONLY )) && id -u "$DESK_USER" &>/dev/null; then
    (( $(id -u "$DESK_USER") >= 1000 )) || die "Refusing to use a system account"
    [[ -f /etc/rustx-web/config.conf || "$ALLOW_SUDO" == 0 ]] || die "Refusing to grant sudo to an existing account on a fresh install"
fi
[[ "$HTTP_PORT" =~ ^[1-9][0-9]{0,4}$ ]] && (( HTTP_PORT <= 65535 )) || die "Port must be 1–65535"
if (( HTTP_PORT < 1024 )); then
    read -r first_port < /proc/sys/net/ipv4/ip_unprivileged_port_start || first_port=1024
    (( HTTP_PORT >= first_port )) || die "The desktop account cannot bind a privileged port"
fi
[[ "$FPS_TARGET" =~ ^[1-9][0-9]{1,2}$ ]] && (( FPS_TARGET >= 15 && FPS_TARGET <= 120 )) || die "FPS must be 15–120"
[[ "$JPEG_QUALITY" =~ ^[1-9][0-9]$ ]] && (( JPEG_QUALITY >= 40 && JPEG_QUALITY <= 95 )) || die "Quality must be 40–95"
if ! ( : < /dev/tty ) 2>/dev/null; then NON_INTERACTIVE=1; fi

prompt_read() {
    read -r -p "$1" "$2" < /dev/tty
}

if (( ! CLI_ONLY )) && [ -f /etc/rustx-web/config.conf ]; then
    [ -n "$MODE" ] || MODE="$(config_value MODE)"
    MODE="${MODE:-desktop}"
    [ -n "$AUTH_PASSWORD" ] || AUTH_PASSWORD="$(config_value AUTH_PASSWORD)"
    EXISTING_TLS_CERT="$(config_value TLS_CERT)"
    EXISTING_TLS_KEY="$(config_value TLS_KEY)"
    PORTAL_HOSTS="$(config_value PORTAL_HOSTS)"
    PORTAL_CONFIG="$(config_value PORTAL_CONFIG)"
    FILES_ROOT="$(config_value FILES_ROOT)"
elif [ -z "$MODE" ] && [ "$NON_INTERACTIVE" -eq 0 ] && [ -r /dev/tty ]; then
    prompt_read "Initial mode [setup/portal/desktop] (default setup): " MODE
fi
MODE="${MODE:-setup}"
if (( ALLOW_SUDO )) && [[ -z "$AUTH_PASSWORD" ]]; then
    die "--allow-sudo requires a browser password"
fi
case "$MODE" in
    setup|portal|desktop) ;;
    *) echo "Invalid mode '$MODE'; choose setup, portal, or desktop." >&2; exit 1 ;;
esac

echo ""
echo -e "${BLUE}==============================================================${NC}"
echo -e "${BOLD}${CYAN}  rustx-web — Browser Desktop & App Portal${NC}"
echo -e "${BLUE}==============================================================${NC}"
echo -e "  ${DIM}Debian · Ubuntu · Arch · Fedora · openSUSE · Alpine${NC}"
echo ""

RESOLUTION="${RESOLUTION:-1920x1080}"

if ! [[ "$RESOLUTION" =~ ^[1-9][0-9]{2,3}x[1-9][0-9]{2,3}$ ]] ||
    (( ${RESOLUTION%x*} > 3840 || ${RESOLUTION#*x} > 2160 )); then
    echo -e "${RED}[ERROR] Invalid resolution '${RESOLUTION}'. Expected WIDTHxHEIGHT (e.g. 1920x1080).${NC}"
    exit 1
fi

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
    echo -e "${RED}[ERROR] Unsupported distribution (${DISTRO_ID}).${NC}"
    exit 1
fi

INIT_SYS="none"
if [ -d /run/systemd/system ] && command -v systemctl >/dev/null 2>&1; then
    INIT_SYS="systemd"
elif command -v rc-service >/dev/null 2>&1; then
    INIT_SYS="openrc"
fi

echo -e "${CYAN}[*] Plan:${NC} ${BOLD}${MODE}${NC} @ ${BOLD}${RESOLUTION}${NC} on ${BOLD}${DISTRO_ID}/${ARCH}${NC} (${PKG_MGR} / ${INIT_SYS}), port ${BOLD}${HTTP_PORT}${NC}"

# Install minimal runtime packages (Xorg dummy + Xvfb fallback + PulseAudio + X11 utils)
echo "[*] Installing display, audio & utility packages..."
case "$PKG_MGR" in
    apt)
        export DEBIAN_FRONTEND=noninteractive
        apt-get update -y
        apt-get install -y --no-install-recommends \
            xserver-xorg-core xserver-xorg-video-dummy xvfb pulseaudio \
            dbus-x11 x11-xserver-utils x11-xkb-utils xdotool curl ca-certificates openssl procps sudo fonts-dejavu-core \
            ffmpeg pulseaudio-utils util-linux jq
        apt-get install -y --no-install-recommends 7zip unrar-free \
            || apt-get install -y --no-install-recommends p7zip-full \
            || echo "Optional archive tools unavailable" >&2
        ;;
    pacman)
        PACMAN_PKGS=(
            xorg-server xf86-video-dummy xorg-server-xvfb dbus
            xorg-xrandr xorg-xset xorg-setxkbmap xdotool curl ca-certificates openssl procps-ng sudo ttf-dejavu jq ffmpeg libpulse
        )
        if ! pacman -Qi pipewire-pulse >/dev/null 2>&1 && ! pacman -Qi pulseaudio >/dev/null 2>&1; then
            PACMAN_PKGS+=(pulseaudio)
        fi
        pacman -S --noconfirm --needed "${PACMAN_PKGS[@]}"
        pacman -S --noconfirm --needed 7zip unrar || echo "Optional archive tools unavailable" >&2
        ;;
    dnf)
        dnf install -y --setopt=install_weak_deps=False \
            xorg-x11-server-Xorg xorg-x11-drv-dummy xorg-x11-server-Xvfb pulseaudio \
            dbus-x11 xrandr xset setxkbmap xdotool curl ca-certificates openssl procps-ng sudo dejavu-sans-mono-fonts dejavu-sans-fonts jq ffmpeg-free pulseaudio-utils util-linux tar gzip
        dnf install -y --setopt=install_weak_deps=False p7zip p7zip-plugins || echo "Optional archive tools unavailable" >&2
        ;;
    zypper)
        zypper --non-interactive refresh
        zypper --non-interactive install --no-recommends \
            xorg-x11-server xf86-video-dummy xorg-x11-server-extra pulseaudio \
            dbus-1-x11 xrandr xset setxkbmap xdotool curl ca-certificates openssl procps sudo dejavu-fonts jq util-linux pulseaudio-utils
        zypper --non-interactive install --no-recommends ffmpeg || echo "FFmpeg unavailable; video playback disabled" >&2
        zypper --non-interactive install --no-recommends 7zip || echo "Optional archive tools unavailable" >&2
        ;;
    apk)
        apk add --no-cache \
            bash shadow sudo curl ca-certificates openssl procps-ng xorg-server xf86-video-dummy \
            xvfb pulseaudio xrandr xset setxkbmap dbus dbus-x11 xdotool font-dejavu \
            coreutils tar jq flock ffmpeg pulseaudio-utils
        apk add --no-cache 7zip || echo "Optional archive tools unavailable" >&2
        ;;
esac

echo "[*] Staging and validating the rustx-web bundle..."
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
if [[ -n "$SCRIPT_DIR" && ( -f "$SCRIPT_DIR/rustx-update" || -f "$SCRIPT_DIR/Cargo.toml" ) ]]; then
    [[ -f "$SCRIPT_DIR/SHA256SUMS" ]] || die "Missing checkout SHA256SUMS"
    GITHUB_TOKEN="$GITHUB_TOKEN" bash "$SCRIPT_DIR/rustx-update" --install "$SCRIPT_DIR"
else
    # A piped installer has no sibling scripts. Pin the helper and its payload
    # to one commit even when the branch moves during a download.
    download() {
        local args=(-q -fsSL --proto '=https' --max-time 60)
        if [[ -n "$GITHUB_TOKEN" ]]; then
            curl "${args[@]}" -H @- "$@" <<< "Authorization: Bearer $GITHUB_TOKEN"
        else
            curl "${args[@]}" "$@"
        fi
    }
    sha="$(download -H 'Accept: application/vnd.github.sha' "https://api.github.com/repos/$REPO/commits/$BRANCH")"
    [[ "$sha" =~ ^[0-9a-f]{40}$ ]] || die "Cannot resolve $REPO:$BRANCH"
    download "https://raw.githubusercontent.com/$REPO/$sha/rustx-update" -o "$WORK/rustx-update"
    GITHUB_TOKEN="$GITHUB_TOKEN" RUSTX_BRANCH="$sha" bash "$WORK/rustx-update" --install
fi
unset GITHUB_TOKEN
mkdir -p /etc/X11 /etc/rustx-web

cat << 'EOF' > /etc/X11/xorg-rustx-dummy.conf
Section "Module"
    Disable "dri"
    Disable "dri2"
EndSection

Section "ServerFlags"
    Option "AutoAddDevices" "false"
    Option "AutoEnableDevices" "false"
    Option "DontZap" "true"
    Option "BlankTime" "0"
    Option "StandbyTime" "0"
    Option "SuspendTime" "0"
    Option "OffTime" "0"
EndSection

Section "Device"
    Identifier "DummyVideo"
    Driver "dummy"
    VideoRam 40960
EndSection

Section "Monitor"
    Identifier "DummyMonitor"
    HorizSync 28.0-200.0
    VertRefresh 24.0-120.0
    Option "ReducedBlanking" "true"
    Modeline "3840x2160" 262.75 3840 3888 3920 4000 2160 2163 2168 2191 +hsync -vsync
    Modeline "2560x1440" 241.50 2560 2608 2640 2720 1440 1443 1448 1481 +hsync -vsync
    Modeline "1920x1080" 148.50 1920 1968 2000 2080 1080 1083 1088 1111 +hsync -vsync
    Modeline "1600x900" 101.00 1600 1648 1680 1760 900 903 908 926 +hsync -vsync
    Modeline "1366x768" 72.00 1366 1414 1446 1526 768 771 776 790 +hsync -vsync
    Modeline "1280x720" 64.00 1280 1328 1360 1440 720 723 728 741 +hsync -vsync
EndSection

Section "Screen"
    Identifier "DummyScreen"
    Device "DummyVideo"
    Monitor "DummyMonitor"
    DefaultDepth 24
    SubSection "Display"
        Depth 24
        Virtual 3840 2160
        Modes "3840x2160" "2560x1440" "1920x1080" "1600x900" "1366x768" "1280x720"
    EndSubSection
EndSection

Section "ServerLayout"
    Identifier "DummyLayout"
    Screen 0 "DummyScreen"
EndSection
EOF

if (( CLI_ONLY )); then
    echo "Installed rustx-web. Run rustx as your regular desktop user."
    exit 0
fi

if ! id -u "$DESK_USER" &>/dev/null; then
    # useradd creates a locked password by default.
    useradd -m -U -s /bin/bash "$DESK_USER"
fi
DESK_GROUP="$(id -gn "$DESK_USER")"
USER_HOME="$(getent passwd "$DESK_USER" | cut -d: -f6)"
[[ "$USER_HOME" =~ ^/[a-zA-Z0-9_./-]+$ && "$DESK_GROUP" =~ ^[a-zA-Z0-9_-]+$ ]] || die "Unsupported home or group"
printf '%s\n' "$DESK_USER" > /etc/rustx-web/service-user
sudo -u "$DESK_USER" -- mkdir -p "$USER_HOME/.config/rustx-shell" "$USER_HOME/Downloads" "$USER_HOME/Pictures"
if (( ALLOW_SUDO )); then
    echo "WARNING: every browser session will have root access." >&2
    printf '%s ALL=(ALL) NOPASSWD:ALL\n' "$DESK_USER" > "$WORK/sudoers"
    visudo -cf "$WORK/sudoers"
    install -D -m 0440 "$WORK/sudoers" /etc/sudoers.d/rustx-web
elif [[ -e /etc/sudoers.d/rustx-web || -e "/etc/sudoers.d/$DESK_USER" ]]; then
    echo -e "${YELLOW}Existing sudo rules preserved. Review sudo -l -U $DESK_USER and lock legacy login passwords.${NC}" >&2
else
    {
        printf '# Narrow helpers for browser Store operations and rustx-update --apply.\n'
        printf '%s ALL=(root) NOPASSWD: /usr/local/bin/rustx-store --privileged\n' "$DESK_USER"
        printf '%s ALL=(root) NOPASSWD: /usr/local/bin/rustx-update --apply\n' "$DESK_USER"
        printf '%s ALL=(root) NOPASSWD: /usr/bin/systemctl reboot, /sbin/reboot, /usr/sbin/reboot\n' "$DESK_USER"
    } > "$WORK/sudoers"
    visudo -cf "$WORK/sudoers"
    install -D -m 0440 "$WORK/sudoers" /etc/sudoers.d/rustx-web
fi

TLS_CERT="${EXISTING_TLS_CERT:-}"
TLS_KEY="${EXISTING_TLS_KEY:-}"
if [ "$ENABLE_TLS" -eq 1 ]; then
    if [ ! -f /etc/rustx-web/tls.crt ] || [ ! -f /etc/rustx-web/tls.key ]; then
        openssl req -x509 -newkey rsa:2048 -nodes -days 3650 \
            -subj "/CN=rustx-web" \
            -keyout "$WORK/tls.key" -out "$WORK/tls.crt" >/dev/null 2>&1
        install -m 0600 "$WORK/tls.key" /etc/rustx-web/tls.key
        install -m 0644 "$WORK/tls.crt" /etc/rustx-web/tls.crt
    fi
    TLS_CERT="/etc/rustx-web/tls.crt"
    TLS_KEY="/etc/rustx-web/tls.key"
fi
if [[ -n "$TLS_KEY" || -n "$TLS_CERT" ]]; then
    if [[ "$TLS_KEY" == /etc/rustx-web/tls.key ]]; then
        chmod 0600 "$TLS_KEY"
        chown "$DESK_USER:$DESK_GROUP" "$TLS_KEY"
    fi
    sudo -u "$DESK_USER" -- test -r "$TLS_KEY" && sudo -u "$DESK_USER" -- test -r "$TLS_CERT" ||
        die "Both TLS_KEY and TLS_CERT must be readable by $DESK_USER"
fi

# The service can atomically update this file without writing to /etc.
install -d -m 0700 -o "$DESK_USER" -g "$DESK_GROUP" /var/lib/rustx-web
CONFIG_TEMP="$(mktemp /var/lib/rustx-web-config.XXXXXX)"
trap 'rm -rf "$WORK"; rm -f "$CONFIG_TEMP"' EXIT
escape_config_value() {
    local name="$1" value="$2"
    if [[ "$value" == *$'\n'* || "$value" == *$'\r'* ]]; then
        die "Config value for $name must not contain newlines"
    fi
    value="${value//\\/\\\\}"
    value="${value//\"/\\\"}"
    printf '%s' "$value"
}

if [ -n "$AUTH_PASSWORD" ] && ! [[ "$AUTH_PASSWORD" =~ ^sha256:[[:xdigit:]]{64}$ || "$AUTH_PASSWORD" =~ ^pbkdf2-sha256:[0-9]+:[[:xdigit:]]{32}:[[:xdigit:]]{64}$ ]]; then
    PASSWORD_HASH="$(printf '%s' "$AUTH_PASSWORD" | /usr/local/bin/rustx-web-daemon --hash-password)"
    [[ "$PASSWORD_HASH" =~ ^pbkdf2-sha256:[0-9]+:[[:xdigit:]]{32}:[[:xdigit:]]{64}$ ]] || die "Failed to hash browser password"
    AUTH_PASSWORD="$PASSWORD_HASH"
fi

# Validate and escape config strings in the main shell so die() aborts cleanly.
CFG_MODE="$MODE"
CFG_DESKTOP="$DESKTOP"
CFG_RESOLUTION="$RESOLUTION"
CFG_AUTH_PASSWORD="$AUTH_PASSWORD"
CFG_TLS_CERT="$TLS_CERT"
CFG_TLS_KEY="$TLS_KEY"
CFG_FILES_ROOT="${FILES_ROOT:-}"
CFG_PORTAL_CONFIG="${PORTAL_CONFIG:-}"
CFG_PORTAL_HOSTS="${PORTAL_HOSTS:-}"
for _cfg_pair in \
    "MODE:CFG_MODE" "DESKTOP:CFG_DESKTOP" "RESOLUTION:CFG_RESOLUTION" \
    "AUTH_PASSWORD:CFG_AUTH_PASSWORD" "TLS_CERT:CFG_TLS_CERT" "TLS_KEY:CFG_TLS_KEY" \
    "FILES_ROOT:CFG_FILES_ROOT" "PORTAL_CONFIG:CFG_PORTAL_CONFIG" "PORTAL_HOSTS:CFG_PORTAL_HOSTS"; do
    _cfg_name="${_cfg_pair%%:*}"
    _cfg_var="${_cfg_pair#*:}"
    if [[ "${!_cfg_var}" == *$'\n'* || "${!_cfg_var}" == *$'\r'* ]]; then
        die "Config value for ${_cfg_name} must not contain newlines"
    fi
    _cfg_esc="$(escape_config_value "$_cfg_name" "${!_cfg_var}")"
    printf -v "$_cfg_var" '%s' "$_cfg_esc"
done

cat << EOF > "$CONFIG_TEMP"
# rustx-web configuration
MODE="${CFG_MODE}"
DESKTOP="${CFG_DESKTOP}"
RESOLUTION="${CFG_RESOLUTION}"
DISPLAY_NUM=":0"
HTTP_PORT=${HTTP_PORT}
FPS_TARGET=${FPS_TARGET}
JPEG_QUALITY=${JPEG_QUALITY}
AUTH_PASSWORD="${CFG_AUTH_PASSWORD}"
TLS_CERT="${CFG_TLS_CERT}"
TLS_KEY="${CFG_TLS_KEY}"
FILES_ROOT="${CFG_FILES_ROOT}"
PORTAL_CONFIG="${CFG_PORTAL_CONFIG}"
# Additional allowed hostnames for passwordless access (comma-separated).
PORTAL_HOSTS="${CFG_PORTAL_HOSTS}"
EOF
chown "${DESK_USER}:${DESK_GROUP}" "$CONFIG_TEMP"
mv -fT "$CONFIG_TEMP" /var/lib/rustx-web/config.conf
ln -sfn /var/lib/rustx-web/config.conf /etc/rustx-web/config.conf

cat << 'EOF' > /usr/local/bin/rustx-web-session
#!/usr/bin/env bash
set -e

if [ -z "${XDG_RUNTIME_DIR:-}" ]; then
    export XDG_RUNTIME_DIR="/var/lib/rustx-web/runtime"
    mkdir -p "$XDG_RUNTIME_DIR"
    chmod 0700 "$XDG_RUNTIME_DIR"
fi

export NO_AT_SPI=1
export NO_AT_BRIDGE=1
export MALLOC_ARENA_MAX=2
if [ -z "${LANG:-}" ] || [ "${LANG}" = "C" ] || [ "${LANG}" = "POSIX" ]; then
    export LANG="C.UTF-8"
fi
if [ -n "${LC_ALL:-}" ] && { [ "${LC_ALL}" = "C" ] || [ "${LC_ALL}" = "POSIX" ]; }; then
    unset LC_ALL
fi
export LC_CTYPE="${LANG}"
export RUSTX_CONFIG="${RUSTX_CONFIG:-/var/lib/rustx-web/config.conf}"

# The supervisor reads MODE (absent means desktop). Only streamed sessions
# start a display server, desktop shell/kiosk, D-Bus and audio.
exec /usr/local/bin/rustx-web-daemon --portal
EOF
chmod 755 /usr/local/bin/rustx-web-session

# Install & start service
if (( NO_START )); then
    echo "Provisioned rustx-web without starting a service."
    exit 0
fi
echo "[*] Registering rustx-web service (${INIT_SYS})..."

if [ "$INIT_SYS" = "systemd" ]; then
    cat << EOF > /etc/systemd/system/rustx-web.service
[Unit]
Description=rustx-web Control Panel and GUI sessions
After=network.target

[Service]
Type=simple
User=${DESK_USER}
Group=${DESK_GROUP}
RuntimeDirectory=rustx-web
RuntimeDirectoryMode=0700
Environment=XDG_RUNTIME_DIR=/run/rustx-web
PrivateTmp=yes
WorkingDirectory=${USER_HOME}
Environment=HOME=${USER_HOME}
Environment=USER=${DESK_USER}
Environment=LOGNAME=${DESK_USER}
Environment=LANG=C.UTF-8
Environment=RUSTX_CONFIG=/var/lib/rustx-web/config.conf
Nice=-5
ExecStartPre=!/usr/bin/install -d -m 1777 /tmp/.X11-unix
ExecStart=/usr/local/bin/rustx-web-session
KillMode=mixed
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
description="rustx-web Control Panel and GUI sessions"
command="/usr/local/bin/rustx-web-session"
command_user="${DESK_USER}:${DESK_GROUP}"
command_background=true
pidfile="/run/rustx-web.pid"
output_log="/var/log/rustx-web.log"
error_log="/var/log/rustx-web.log"
export HOME="${USER_HOME}"
export USER="${DESK_USER}"
export LOGNAME="${DESK_USER}"
export LANG="C.UTF-8"
export RUSTX_CONFIG="/var/lib/rustx-web/config.conf"

depend() {
    need net
}

start_pre() {
    test ! -L /tmp/.X11-unix || return 1
    install -d -m 1777 /tmp/.X11-unix
    touch /var/log/rustx-web.log
    chown "${DESK_USER}:${DESK_GROUP}" /var/log/rustx-web.log
}
EOF
    chmod 755 /etc/init.d/rustx-web
    rc-update add rustx-web default
    rc-service rustx-web restart
    MANAGE_STATUS="rc-service rustx-web status"
    MANAGE_RESTART="rc-service rustx-web restart"
    MANAGE_LOGS="tail -f /var/log/rustx-web.log"
else
    [[ ! -L /tmp/.X11-unix ]] || die "Unsafe X11 socket directory"
    install -d -m 1777 /tmp/.X11-unix
    touch /var/log/rustx-web.log
    chown "${DESK_USER}:${DESK_GROUP}" /var/log/rustx-web.log
    su - "${DESK_USER}" -c "nohup /usr/local/bin/rustx-web-session >/var/log/rustx-web.log 2>&1 &"
    MANAGE_STATUS="pgrep -af rustx-web"
    MANAGE_RESTART="Stop the supervisor with SIGTERM, then run /usr/local/bin/rustx-web-session as ${DESK_USER}"
    MANAGE_LOGS="tail -f /var/log/rustx-web.log"
fi

IP=$(ip -4 -o addr show scope global 2>/dev/null | awk 'NR==1 {split($4,a,"/"); print a[1]}' || true)
[ -z "$IP" ] && IP=$(hostname -I 2>/dev/null | awk '{print $1}' || true)
[ -z "$IP" ] && IP="<CONTAINER_IP>"
PROTO="http"
[ -n "$TLS_CERT" ] && [ -n "$TLS_KEY" ] && PROTO="https"
if ! curl -q --noproxy '*' -kfsS --retry 6 --retry-delay 1 --retry-connrefused \
    --max-time 5 -o /dev/null "$PROTO://127.0.0.1:$HTTP_PORT/control"; then
    die "Control Panel did not respond. Check: $MANAGE_LOGS"
fi

echo ""
echo -e "${GREEN}==============================================================${NC}"
echo -e "${BOLD}${GREEN}  rustx-web is ready!${NC}"
echo -e "${GREEN}==============================================================${NC}"
echo -e "  ${BOLD}URL:${NC}         ${CYAN}${PROTO}://${IP}:${HTTP_PORT}${NC}"
echo -e "  ${BOLD}Panel:${NC}       ${CYAN}${PROTO}://${IP}:${HTTP_PORT}/control${NC} (${MODE})"
echo -e "  ${BOLD}Bundle:${NC}      14 binaries (daemon, shell, and 12 built-in apps)"
echo -e "  ${BOLD}Display:${NC}     ${RESOLUTION} @ ${FPS_TARGET} FPS (live XRandR + PulseAudio stream)"
echo -e "  ${BOLD}Service user:${NC} ${DESK_USER}"
if [[ -z "$AUTH_PASSWORD" ]]; then
    echo -e "${YELLOW}  No browser password set. Restrict network access before connecting.${NC}"
fi
echo -e "  ${BOLD}Updater:${NC}     rustx-update --check | sudo rustx-update --apply"
echo -e "  ${BOLD}Config:${NC}      /etc/rustx-web/config.conf"
echo -e "${GREEN}--------------------------------------------------------------${NC}"
echo -e "  ${BOLD}Manage:${NC}      ${MANAGE_STATUS}"
echo -e "               ${MANAGE_RESTART}"
echo -e "               ${MANAGE_LOGS}"
echo -e "${GREEN}==============================================================${NC}"
echo ""
