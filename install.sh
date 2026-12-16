#!/usr/bin/env bash
# ==============================================================================
# rustx-web — Browser Desktop & App Portal Installer
# Works on: Debian • Ubuntu • Arch • Fedora • openSUSE • Alpine (x86_64/arm64)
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

config_value() {
    if [ -f /etc/rustx-web/config.conf ]; then
        sed -n "s/^$1=//p" /etc/rustx-web/config.conf | tail -n 1 | sed 's/^"//; s/"$//'
    fi
}

DESKTOP="rustx-shell"
RESOLUTION="$(config_value RESOLUTION)"
HTTP_PORT="${HTTP_PORT:-$(config_value HTTP_PORT)}"
HTTP_PORT="${HTTP_PORT:-8080}"
FPS_TARGET="${FPS_TARGET:-$(config_value FPS_TARGET)}"
FPS_TARGET="${FPS_TARGET:-60}"
JPEG_QUALITY="${JPEG_QUALITY:-$(config_value JPEG_QUALITY)}"
JPEG_QUALITY="${JPEG_QUALITY:-78}"
DESK_USER="${DESK_USER:-desk}"
AUTH_PASSWORD="${AUTH_PASSWORD:-}"
MODE=""
ENABLE_TLS=0
NON_INTERACTIVE=0

while [ $# -gt 0 ]; do
    case "$1" in
        --res|--resolution) RESOLUTION="$2"; shift 2 ;;
        --mode)
            if [ "$#" -lt 2 ]; then echo "--mode requires setup, portal, or desktop" >&2; exit 1; fi
            MODE="$2"; shift 2 ;;
        --port) HTTP_PORT="$2"; shift 2 ;;
        --fps) FPS_TARGET="$2"; shift 2 ;;
        --quality) JPEG_QUALITY="$2"; shift 2 ;;
        --user) DESK_USER="$2"; shift 2 ;;
        --password) AUTH_PASSWORD="$2"; shift 2 ;;
        --tls) ENABLE_TLS=1; shift ;;
        -y|--yes) NON_INTERACTIVE=1; shift ;;
        -h|--help)
            echo "Usage: $0 [--mode setup|portal|desktop] [--res WIDTHxHEIGHT] [--port 8080] [--fps 60] [--quality 78] [--user desk] [--password PASS] [--tls] [-y]"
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

if [ -f /etc/rustx-web/config.conf ]; then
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

ARCH="$(uname -m)"
echo -e "${CYAN}[*] Plan:${NC} ${BOLD}${MODE}${NC} @ ${BOLD}${RESOLUTION}${NC} on ${BOLD}${DISTRO_ID}/${ARCH}${NC} (${PKG_MGR} / ${INIT_SYS}), port ${BOLD}${HTTP_PORT}${NC}"

# Stop previous session
echo "[*] Step 1/5: Stopping existing session..."
if [ "$INIT_SYS" = "systemd" ]; then
    systemctl stop rustx-web 2>/dev/null || true
elif [ "$INIT_SYS" = "openrc" ]; then
    rc-service rustx-web stop 2>/dev/null || true
fi

# Install minimal runtime packages (Xorg dummy + Xvfb fallback + PulseAudio + X11 utils)
echo "[*] Step 2/5: Installing minimal display, audio & utility packages..."
case "$PKG_MGR" in
    apt)
        export DEBIAN_FRONTEND=noninteractive
        apt-get update -y
        apt-get install -y --no-install-recommends \
            xserver-xorg-core xserver-xorg-video-dummy xvfb pulseaudio \
            dbus-x11 x11-xserver-utils x11-xkb-utils xdotool curl ca-certificates openssl procps sudo fonts-dejavu-core
        apt-get install -y --no-install-recommends 7zip unrar-free ffmpeg pulseaudio-utils 2>/dev/null \
            || apt-get install -y --no-install-recommends p7zip-full ffmpeg pulseaudio-utils 2>/dev/null \
            || true
        apt-get clean 2>/dev/null || true
        rm -rf /var/lib/apt/lists/* 2>/dev/null || true
        ;;
    pacman)
        PACMAN_PKGS=(
            xorg-server xf86-video-dummy xorg-server-xvfb dbus
            xorg-xrandr xorg-xset xorg-setxkbmap xdotool curl ca-certificates openssl procps-ng sudo ttf-dejavu
        )
        if ! pacman -Qi pipewire-pulse >/dev/null 2>&1 && ! pacman -Qi pulseaudio >/dev/null 2>&1; then
            PACMAN_PKGS+=(pulseaudio)
        fi
        pacman -Sy --noconfirm --needed "${PACMAN_PKGS[@]}"
        pacman -Sy --noconfirm --needed 7zip unrar ffmpeg >/dev/null 2>&1 \
            || pacman -Sy --noconfirm --needed p7zip unrar ffmpeg >/dev/null 2>&1 \
            || true
        ;;
    dnf)
        dnf install -y --setopt=install_weak_deps=False \
            xorg-x11-server-Xorg xorg-x11-drv-dummy xorg-x11-server-Xvfb pulseaudio \
            dbus-x11 xrandr xset setxkbmap xdotool curl ca-certificates openssl procps-ng sudo dejavu-sans-mono-fonts dejavu-sans-fonts
        dnf install -y --setopt=install_weak_deps=False p7zip p7zip-plugins unrar ffmpeg-free pulseaudio-utils >/dev/null 2>&1 || true
        dnf clean all 2>/dev/null || true
        ;;
    zypper)
        zypper --non-interactive refresh
        zypper --non-interactive install --no-recommends \
            xorg-x11-server xf86-video-dummy xorg-x11-server-extra pulseaudio \
            dbus-1-x11 xrandr xset setxkbmap xdotool curl ca-certificates openssl procps sudo dejavu-fonts
        zypper --non-interactive install --no-recommends 7zip unrar ffmpeg pulseaudio-utils >/dev/null 2>&1 || true
        zypper clean --all 2>/dev/null || true
        ;;
    apk)
        if [ -f /etc/apk/repositories ]; then
            sed -i 's|^#\(.*community\)|\1|' /etc/apk/repositories 2>/dev/null || true
        fi
        apk update
        apk add --no-cache \
            bash shadow sudo curl ca-certificates openssl procps xorg-server xf86-video-dummy \
            xvfb pulseaudio xrandr xset setxkbmap dbus dbus-x11 xdotool font-dejavu
        apk add --no-cache 7zip unrar ffmpeg pulseaudio-utils >/dev/null 2>&1 \
            || apk add --no-cache p7zip ffmpeg >/dev/null 2>&1 \
            || true
        ;;
esac

# Configure user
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
mkdir -p "${USER_HOME}/.config/rustx-shell" "${USER_HOME}/Downloads" "${USER_HOME}/Pictures"
chown -R "${DESK_USER}:${DESK_USER}" "${USER_HOME}" 2>/dev/null || true

# Install Rust binaries, Xorg dummy config, PulseAudio pipe config, icons & updater
echo "[*] Step 4/5: Installing rustx-web binaries, icons & configs..."
AUTH_HEADER=()
[ -n "$GITHUB_TOKEN" ] && AUTH_HEADER=(-H "Authorization: token ${GITHUB_TOKEN}")

ALL_BINS=(
    rustx-web-daemon rustx-shell rustx-terminal rustx-store
    rustx-notepad rustx-files rustx-archive rustx-monitor
    rustx-video rustx-photo rustx-audio
    rustx-documents rustx-shot rustx-calc
)
if [ -n "$SCRIPT_DIR" ] && [ -f "${SCRIPT_DIR}/bin/rustx-web-daemon" ] && [ "$ARCH" = "x86_64" ]; then
    for b in "${ALL_BINS[@]}"; do
        [ -f "${SCRIPT_DIR}/bin/${b}" ] && install -m 755 "${SCRIPT_DIR}/bin/${b}" "/usr/local/bin/${b}"
    done
elif [ "$ARCH" = "x86_64" ]; then
    for b in "${ALL_BINS[@]}"; do
        curl -fsSL "${AUTH_HEADER[@]}" \
            "https://raw.githubusercontent.com/${REPO}/${BRANCH}/bin/${b}" \
            -o "/usr/local/bin/${b}"
        chmod 755 "/usr/local/bin/${b}"
    done
elif [ "$ARCH" = "aarch64" ]; then
    curl -fsSL "${AUTH_HEADER[@]}" \
        "https://github.com/${REPO}/releases/latest/download/rustx-web-linux-aarch64-musl.tar.gz" \
        | tar -xz -C /usr/local/bin
    for b in "${ALL_BINS[@]}"; do
        [ -f "/usr/local/bin/${b}" ] && chmod 755 "/usr/local/bin/${b}"
    done
else
    echo -e "${RED}[ERROR] Unsupported CPU architecture '${ARCH}'. Supported: x86_64, aarch64.${NC}"
    exit 1
fi

for tool in rustx rustx-update; do
    if [ -n "$SCRIPT_DIR" ] && [ -f "${SCRIPT_DIR}/${tool}" ]; then
        install -m 755 "${SCRIPT_DIR}/${tool}" "/usr/local/bin/${tool}"
    else
        curl -fsSL "${AUTH_HEADER[@]}" \
            "https://raw.githubusercontent.com/${REPO}/${BRANCH}/${tool}" \
            -o "/usr/local/bin/${tool}"
        chmod 755 "/usr/local/bin/${tool}"
    fi
done

mkdir -p /usr/local/share/rustx-icons
if [ -n "$SCRIPT_DIR" ] && [ -f "${SCRIPT_DIR}/icons.tar.gz" ]; then
    tar -xzf "${SCRIPT_DIR}/icons.tar.gz" -C /usr/local/share/rustx-icons
else
    curl -fsSL "${AUTH_HEADER[@]}" \
        "https://raw.githubusercontent.com/${REPO}/${BRANCH}/icons.tar.gz" \
        | tar -xz -C /usr/local/share/rustx-icons
fi

write_desktop_entry() {
    local id="$1" name="$2" comment="$3" exec_cmd="$4" icon="$5" categories="$6" mime="${7:-}"
    {
        printf '[Desktop Entry]\nType=Application\nName=%s\nComment=%s\nExec=%s\nIcon=%s\nTerminal=false\nStartupWMClass=%s\n' \
            "$name" "$comment" "$exec_cmd" "$icon" "$id"
        [ -n "$mime" ] && printf 'MimeType=%s\n' "$mime"
        printf 'Categories=%s\n' "$categories"
    } > "/usr/share/applications/${id}.desktop"
}

mkdir -p /usr/share/applications
write_desktop_entry rustx-terminal  "RustX Terminal"  "Lightweight X11 PTY terminal"                                    "/usr/local/bin/rustx-terminal"     __rustx_terminal__  "System;TerminalEmulator;"
write_desktop_entry rustx-store     "RustX Store"     "Curated app catalog, bundles, package search & updates"          "/usr/local/bin/rustx-store"        __rustx_store__     "System;PackageManager;"
write_desktop_entry rustx-notepad   "RustX Notepad"   "Multi-tab text & code editor with syntax highlighting"           "/usr/local/bin/rustx-notepad %F"   __rustx_notepad__   "Utility;TextEditor;"       "text/plain;text/markdown;"
write_desktop_entry rustx-files     "RustX Files"     "File manager with XDG Trash & integrated archive actions"        "/usr/local/bin/rustx-files %F"     __rustx_files__     "System;FileManager;"       "inode/directory;"
write_desktop_entry rustx-archive   "RustX Archive"   "Archive manager for ZIP, TAR, GZ, 7Z & RAR"                      "/usr/local/bin/rustx-archive %F"   __rustx_archive__   "Utility;Archiving;"        "application/zip;application/x-tar;application/gzip;application/x-7z-compressed;application/x-rar;"
write_desktop_entry rustx-monitor   "RustX Monitor"   "Live system telemetry, process & storage monitor"                "/usr/local/bin/rustx-monitor"      __rustx_monitor__   "System;Monitor;"
write_desktop_entry rustx-video     "RustX Video"     "Video player powered by FFmpeg"                                  "/usr/local/bin/rustx-video %F"     __rustx_video__     "AudioVideo;Video;Player;"  "video/mp4;video/x-matroska;video/webm;video/quicktime;"
write_desktop_entry rustx-photo     "RustX Photo"     "Fast image viewer with zoom, pan, rotate & slideshow"            "/usr/local/bin/rustx-photo %F"     __rustx_photo__     "Graphics;Viewer;"          "image/png;image/jpeg;image/webp;image/gif;image/svg+xml;"
write_desktop_entry rustx-audio     "RustX Audio"     "Audio player with 24-band spectrum & playlist queue"             "/usr/local/bin/rustx-audio %F"     __rustx_audio__     "AudioVideo;Audio;Player;"  "audio/mpeg;audio/flac;audio/ogg;audio/wav;audio/aac;"
write_desktop_entry rustx-documents "RustX Documents" "PDF, Office, spreadsheet, slides & e-book reader"                "/usr/local/bin/rustx-documents %F" __rustx_documents__ "Office;Viewer;"            "application/pdf;application/vnd.openxmlformats-officedocument.wordprocessingml.document;application/vnd.oasis.opendocument.text;application/vnd.openxmlformats-officedocument.spreadsheetml.sheet;application/vnd.openxmlformats-officedocument.presentationml.presentation;application/epub+zip;application/x-cbz;text/markdown;"
write_desktop_entry rustx-shot      "RustX Shot"      "Screenshot capture & non-destructive annotation studio"          "/usr/local/bin/rustx-shot"         __rustx_shot__      "Graphics;Utility;"
write_desktop_entry rustx-calc      "RustX Calc"      "Basic & scientific desktop calculator with history"              "/usr/local/bin/rustx-calc"         __rustx_calc__      "Utility;Calculator;"

mkdir -p /etc/X11 /etc/rustx-web
REMOTE_SHA="$(curl -fsSL --max-time 6 "${AUTH_HEADER[@]}" "https://api.github.com/repos/${REPO}/commits/${BRANCH}" 2>/dev/null \
    | sed -n 's/^[[:space:]]*"sha":[[:space:]]*"\([0-9a-f]\{7,40\}\)".*/\1/p' | head -n1 || true)"
[ -n "$REMOTE_SHA" ] && printf '%s\n' "${REMOTE_SHA:0:12}" > /etc/rustx-web/version

cat << 'EOF' > /etc/X11/Xwrapper.config
allowed_users=anybody
needs_root_rights=no
EOF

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

cat << 'EOF' > /etc/rustx-web/pulse.pa
load-module module-pipe-sink sink_name=rustx_sink file=/tmp/rustx-audio.fifo rate=48000 channels=2 format=s16le use_system_clock_for_timing=yes
load-module module-native-protocol-unix auth-anonymous=1
load-module module-always-sink
set-default-sink rustx_sink
EOF

TLS_CERT="${EXISTING_TLS_CERT:-}"
TLS_KEY="${EXISTING_TLS_KEY:-}"
if [ "$ENABLE_TLS" -eq 1 ]; then
    if [ ! -f /etc/rustx-web/tls.crt ] || [ ! -f /etc/rustx-web/tls.key ]; then
        openssl req -x509 -newkey rsa:2048 -nodes -days 3650 \
            -subj "/CN=rustx-web" \
            -keyout /etc/rustx-web/tls.key \
            -out /etc/rustx-web/tls.crt >/dev/null 2>&1
        chown "${DESK_USER}:${DESK_USER}" /etc/rustx-web/tls.key /etc/rustx-web/tls.crt 2>/dev/null || true
        chmod 600 /etc/rustx-web/tls.key 2>/dev/null || true
    fi
    TLS_CERT="/etc/rustx-web/tls.crt"
    TLS_KEY="/etc/rustx-web/tls.key"
fi

# The service can atomically update this file without writing to /etc.
install -d -m 0700 -o "$DESK_USER" -g "$DESK_USER" /var/lib/rustx-web
CONFIG_TEMP="$(mktemp /var/lib/rustx-web-config.XXXXXX)"
if [ -n "$AUTH_PASSWORD" ] && ! [[ "$AUTH_PASSWORD" =~ ^sha256:[[:xdigit:]]{64}$ ]]; then
    PASSWORD_HASH="$(printf '%s' "$AUTH_PASSWORD" | sha256sum)"
    AUTH_PASSWORD="sha256:${PASSWORD_HASH%% *}"
fi
cat << EOF > "$CONFIG_TEMP"
# rustx-web configuration
MODE="${MODE}"
DESKTOP="${DESKTOP}"
RESOLUTION="${RESOLUTION}"
DISPLAY_NUM=":0"
HTTP_PORT=${HTTP_PORT}
FPS_TARGET=${FPS_TARGET}
JPEG_QUALITY=${JPEG_QUALITY}
AUTH_PASSWORD="${AUTH_PASSWORD}"
TLS_CERT="${TLS_CERT}"
TLS_KEY="${TLS_KEY}"
AUDIO_FIFO="/tmp/rustx-audio.fifo"
FILES_ROOT="${FILES_ROOT:-}"
PORTAL_CONFIG="${PORTAL_CONFIG:-}"
# Additional allowed hostnames for passwordless access (comma-separated).
PORTAL_HOSTS="${PORTAL_HOSTS:-}"
EOF
chown "${DESK_USER}:${DESK_USER}" "$CONFIG_TEMP"
mv -fT "$CONFIG_TEMP" /var/lib/rustx-web/config.conf
ln -sfn /var/lib/rustx-web/config.conf /etc/rustx-web/config.conf

cat << 'EOF' > /usr/local/bin/rustx-web-session
#!/usr/bin/env bash
set -e

if [ -z "${XDG_RUNTIME_DIR:-}" ]; then
    export XDG_RUNTIME_DIR="/tmp/runtime-${USER:-desk}"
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

# The supervisor reads MODE (absent means desktop). Only streamed sessions
# start a display server, desktop shell/kiosk, D-Bus and audio.
exec /usr/local/bin/rustx-web-daemon --portal
EOF
chmod 755 /usr/local/bin/rustx-web-session

# Install & start service
echo "[*] Step 5/5: Registering rustx-web service (${INIT_SYS})..."
mkdir -p /tmp/.X11-unix && chmod 1777 /tmp/.X11-unix

if [ "$INIT_SYS" = "systemd" ]; then
    mkdir -p /etc/systemd/journald.conf.d
    cat << 'JEOF' > /etc/systemd/journald.conf.d/99-rustx-lowmem.conf
[Journal]
RuntimeMaxUse=4M
SystemMaxUse=8M
JEOF
    systemctl restart systemd-journald 2>/dev/null || true
    systemctl disable --now postfix 2>/dev/null || true
    cat << EOF > /etc/systemd/system/rustx-web.service
[Unit]
Description=rustx-web Control Panel and GUI sessions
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
ExecStartPre=+/bin/sh -c 'mkdir -p /tmp/.X11-unix && chmod 1777 /tmp/.X11-unix'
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
    touch /var/log/rustx-web.log
    chown "${DESK_USER}:${DESK_USER}" /var/log/rustx-web.log
    su - "${DESK_USER}" -c "nohup /usr/local/bin/rustx-web-session >/var/log/rustx-web.log 2>&1 &"
    MANAGE_STATUS="pgrep -af rustx-web"
    MANAGE_RESTART="Stop the supervisor with SIGTERM, then run /usr/local/bin/rustx-web-session as ${DESK_USER}"
    MANAGE_LOGS="tail -f /var/log/rustx-web.log"
fi

IP=$(ip -4 -o addr show scope global 2>/dev/null | awk '{split($4,a,"/"); print a[1]; exit}')
[ -z "$IP" ] && IP=$(hostname -I 2>/dev/null | awk '{print $1}')
[ -z "$IP" ] && IP="<CONTAINER_IP>"
PROTO="http"
[ -n "$TLS_CERT" ] && [ -n "$TLS_KEY" ] && PROTO="https"

echo ""
echo -e "${GREEN}==============================================================${NC}"
echo -e "${BOLD}${GREEN}  rustx-web is ready!${NC}"
echo -e "${GREEN}==============================================================${NC}"
echo -e "  ${BOLD}URL:${NC}         ${CYAN}${PROTO}://${IP}:${HTTP_PORT}${NC}"
echo -e "  ${BOLD}Panel:${NC}       ${CYAN}${PROTO}://${IP}:${HTTP_PORT}/control${NC} (${MODE})"
echo -e "  ${BOLD}Bundle:${NC}      14 static binaries (daemon, shell, and 12 built-in apps)"
echo -e "  ${BOLD}Display:${NC}     ${RESOLUTION} @ ${FPS_TARGET} FPS (live XRandR + PulseAudio stream)"
echo -e "  ${BOLD}Login:${NC}       ${DESK_USER} / ${DESK_USER} ${DIM}(passwordless sudo)${NC}"
echo -e "  ${BOLD}Updater:${NC}     rustx-update"
echo -e "  ${BOLD}Config:${NC}      /etc/rustx-web/config.conf"
echo -e "${GREEN}--------------------------------------------------------------${NC}"
echo -e "  ${BOLD}Manage:${NC}      ${MANAGE_STATUS}"
echo -e "               ${MANAGE_RESTART}"
echo -e "               ${MANAGE_LOGS}"
echo -e "${GREEN}==============================================================${NC}"
echo ""
