#!/usr/bin/env bash
# ==============================================================================
# rustx-web — Pure-Rust Browser Desktop (rustx-shell + rustx-wm) Installer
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

DESKTOP="rustx-shell"
RESOLUTION=""
HTTP_PORT="${HTTP_PORT:-8080}"
FPS_TARGET="${FPS_TARGET:-60}"
JPEG_QUALITY="${JPEG_QUALITY:-78}"
DESK_USER="${DESK_USER:-desk}"
AUTH_PASSWORD="${AUTH_PASSWORD:-}"
ENABLE_TLS=0
NON_INTERACTIVE=0

while [ $# -gt 0 ]; do
    case "$1" in
        --res|--resolution) RESOLUTION="$2"; shift 2 ;;
        --port) HTTP_PORT="$2"; shift 2 ;;
        --fps) FPS_TARGET="$2"; shift 2 ;;
        --quality) JPEG_QUALITY="$2"; shift 2 ;;
        --user) DESK_USER="$2"; shift 2 ;;
        --password) AUTH_PASSWORD="$2"; shift 2 ;;
        --tls) ENABLE_TLS=1; shift ;;
        -y|--yes) NON_INTERACTIVE=1; shift ;;
        -h|--help)
            echo "Usage: $0 [--res WIDTHxHEIGHT] [--port 8080] [--fps 60] [--quality 78] [--user desk] [--password PASS] [--tls] [-y]"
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
echo -e "${CYAN}[*] Plan:${NC} ${BOLD}rustx-shell + rustx-wm${NC} @ ${BOLD}${RESOLUTION}${NC} on ${BOLD}${DISTRO_ID}/${ARCH}${NC} (${PKG_MGR} / ${INIT_SYS}), port ${BOLD}${HTTP_PORT}${NC}"

# Stop previous session
echo "[*] Step 1/5: Stopping existing session..."
if [ "$INIT_SYS" = "systemd" ]; then
    systemctl stop rustx-web 2>/dev/null || true
elif [ "$INIT_SYS" = "openrc" ]; then
    rc-service rustx-web stop 2>/dev/null || true
fi

for proc in rustx-web-daemon rustx-shell rustx-terminal rustx-store rustx-notepad rustx-files rustx-archive rustx-monitor rustx-video rustx-photo rustx-audio rustx-documents rustx-shot rustx-calc Xorg Xvfb pulseaudio; do
    pkill -9 -x "$proc" 2>/dev/null || true
done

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

mkdir -p /usr/share/applications
cat << 'EOF' > /usr/share/applications/rustx-terminal.desktop
[Desktop Entry]
Type=Application
Name=RustX Terminal
Comment=Pure-Rust lightweight X11 terminal
Exec=/usr/local/bin/rustx-terminal
Icon=__rustx_terminal__
Terminal=false
StartupWMClass=rustx-terminal
Categories=System;TerminalEmulator;
EOF

cat << 'EOF' > /usr/share/applications/rustx-store.desktop
[Desktop Entry]
Type=Application
Name=RustX Store
Comment=Curated bulk App Store (102 apps, 1-click bundles & updates)
Exec=/usr/local/bin/rustx-store
Icon=__rustx_store__
Terminal=false
StartupWMClass=rustx-store
Categories=System;PackageManager;
EOF

cat << 'EOF' > /usr/share/applications/rustx-notepad.desktop
[Desktop Entry]
Type=Application
Name=RustX Notepad
Comment=Lightweight multi-tab text & code editor
Exec=/usr/local/bin/rustx-notepad %F
Icon=__rustx_notepad__
Terminal=false
StartupWMClass=rustx-notepad
MimeType=text/plain;text/markdown;
Categories=Utility;TextEditor;
EOF

cat << 'EOF' > /usr/share/applications/rustx-files.desktop
[Desktop Entry]
Type=Application
Name=RustX Files
Comment=Pure-Rust file manager with integrated archive actions
Exec=/usr/local/bin/rustx-files %F
Icon=__rustx_files__
Terminal=false
StartupWMClass=rustx-files
MimeType=inode/directory;
Categories=System;FileManager;
EOF

cat << 'EOF' > /usr/share/applications/rustx-archive.desktop
[Desktop Entry]
Type=Application
Name=RustX Archive
Comment=Archive manager for ZIP, TAR, GZ, 7Z & RAR
Exec=/usr/local/bin/rustx-archive %F
Icon=__rustx_archive__
Terminal=false
StartupWMClass=rustx-archive
MimeType=application/zip;application/x-tar;application/gzip;application/x-7z-compressed;application/x-rar;
Categories=Utility;Archiving;
EOF

cat << 'EOF' > /usr/share/applications/rustx-monitor.desktop
[Desktop Entry]
Type=Application
Name=RustX Monitor
Comment=Live system telemetry, process & storage monitor
Exec=/usr/local/bin/rustx-monitor
Icon=__rustx_monitor__
Terminal=false
StartupWMClass=rustx-monitor
Categories=System;Monitor;
EOF

cat << 'EOF' > /usr/share/applications/rustx-video.desktop
[Desktop Entry]
Type=Application
Name=RustX Video
Comment=Hardware-friendly video player powered by FFmpeg
Exec=/usr/local/bin/rustx-video %F
Icon=__rustx_video__
Terminal=false
StartupWMClass=rustx-video
MimeType=video/mp4;video/x-matroska;video/webm;video/quicktime;
Categories=AudioVideo;Video;Player;
EOF

cat << 'EOF' > /usr/share/applications/rustx-photo.desktop
[Desktop Entry]
Type=Application
Name=RustX Photo
Comment=Fast image viewer with zoom, pan, rotate & slideshow
Exec=/usr/local/bin/rustx-photo %F
Icon=__rustx_photo__
Terminal=false
StartupWMClass=rustx-photo
MimeType=image/png;image/jpeg;image/webp;image/gif;image/svg+xml;
Categories=Graphics;Viewer;
EOF

cat << 'EOF' > /usr/share/applications/rustx-audio.desktop
[Desktop Entry]
Type=Application
Name=RustX Audio
Comment=Audio player with 24-band spectrum & playlist queue
Exec=/usr/local/bin/rustx-audio %F
Icon=__rustx_audio__
Terminal=false
StartupWMClass=rustx-audio
MimeType=audio/mpeg;audio/flac;audio/ogg;audio/wav;audio/aac;
Categories=AudioVideo;Audio;Player;
EOF

cat << 'EOF' > /usr/share/applications/rustx-documents.desktop
[Desktop Entry]
Type=Application
Name=RustX Documents
Comment=Universal PDF, Office, Spreadsheet, Slides & E-Book reader
Exec=/usr/local/bin/rustx-documents %F
Icon=__rustx_documents__
Terminal=false
StartupWMClass=rustx-documents
MimeType=application/pdf;application/vnd.openxmlformats-officedocument.wordprocessingml.document;application/vnd.oasis.opendocument.text;application/vnd.openxmlformats-officedocument.spreadsheetml.sheet;application/vnd.openxmlformats-officedocument.presentationml.presentation;application/epub+zip;application/x-cbz;text/markdown;
Categories=Office;Viewer;
EOF

cat << 'EOF' > /usr/share/applications/rustx-shot.desktop
[Desktop Entry]
Type=Application
Name=RustX Shot
Comment=Screenshot capture & non-destructive annotation studio
Exec=/usr/local/bin/rustx-shot
Icon=__rustx_shot__
Terminal=false
StartupWMClass=rustx-shot
Categories=Graphics;Utility;
EOF

cat << 'EOF' > /usr/share/applications/rustx-calc.desktop
[Desktop Entry]
Type=Application
Name=RustX Calc
Comment=6-mode Scientific, Programmer, Graphing & Unit calculator
Exec=/usr/local/bin/rustx-calc
Icon=__rustx_calc__
Terminal=false
StartupWMClass=rustx-calc
Categories=Utility;Calculator;
EOF

mkdir -p /etc/X11 /etc/rustx-web

cat << 'EOF' > /etc/X11/Xwrapper.config
allowed_users=anybody
needs_root_rights=no
EOF

cat << 'EOF' > /etc/X11/xorg-rustx-dummy.conf
Section "Module"
    Disable "glx"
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

TLS_CERT=""
TLS_KEY=""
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

cat << EOF > /etc/rustx-web/config.conf
# rustx-web configuration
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
EOF

cat << 'EOF' > /usr/local/bin/rustx-web-session
#!/usr/bin/env bash
set -e

RESOLUTION="1920x1080"
DISPLAY_NUM=":0"
AUDIO_FIFO="/tmp/rustx-audio.fifo"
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
export MALLOC_ARENA_MAX=2
if [ -z "${LANG:-}" ] || [ "${LANG}" = "C" ] || [ "${LANG}" = "POSIX" ]; then
    export LANG="C.UTF-8"
fi
if [ -n "${LC_ALL:-}" ] && { [ "${LC_ALL}" = "C" ] || [ "${LC_ALL}" = "POSIX" ]; }; then
    unset LC_ALL
fi
export LC_CTYPE="${LANG}"

# Prepare PulseAudio pipe-sink for browser audio capture
if command -v pulseaudio >/dev/null 2>&1 && [ -f /etc/rustx-web/pulse.pa ]; then
    rm -f "${AUDIO_FIFO}" 2>/dev/null || true
    mkfifo -m 0666 "${AUDIO_FIFO}" 2>/dev/null || true
    pulseaudio --kill 2>/dev/null || true
    pulseaudio --daemonize=no --exit-idle-time=-1 -n --file=/etc/rustx-web/pulse.pa >/tmp/rustx-pulse.log 2>&1 &
    export PULSE_SINK="rustx_sink"
fi

X_STARTED=0
if command -v Xorg >/dev/null 2>&1 && [ -f /etc/X11/xorg-rustx-dummy.conf ]; then
    echo "Starting Xorg dummy ${DISPLAY_NUM} at ${RESOLUTION} (XRandR live resize enabled)..."
    Xorg "${DISPLAY_NUM}" -config /etc/X11/xorg-rustx-dummy.conf -nolisten tcp -noreset -logfile /tmp/rustx-xorg.log >/tmp/rustx-xorg.out 2>&1 &
    X_PID=$!
    for _ in $(seq 1 30); do
        if [ -e "/tmp/.X11-unix/X${DISP_ID}" ]; then
            X_STARTED=1
            break
        fi
        kill -0 "$X_PID" 2>/dev/null || break
        sleep 0.1
    done
    if [ "$X_STARTED" -eq 0 ]; then
        kill "$X_PID" 2>/dev/null || true
        rm -f "/tmp/.X${DISP_ID}-lock" "/tmp/.X11-unix/X${DISP_ID}" 2>/dev/null || true
        echo "Xorg dummy unavailable, falling back to Xvfb..."
    fi
fi

if [ "$X_STARTED" -eq 0 ]; then
    echo "Starting Xvfb ${DISPLAY_NUM} at ${RESOLUTION}x24 (rustx-shell + rustx-wm)..."
    Xvfb "${DISPLAY_NUM}" -screen 0 "${RESOLUTION}x24" -nolisten tcp +extension GLX +extension RANDR +extension RENDER &
    for _ in $(seq 1 30); do
        [ -e "/tmp/.X11-unix/X${DISP_ID}" ] && break
        sleep 0.1
    done
fi

export DISPLAY="${DISPLAY_NUM}"
export XDG_SESSION_TYPE=x11
export XDG_CURRENT_DESKTOP=rustx-shell

if [ "$X_STARTED" -eq 1 ] && command -v xrandr >/dev/null 2>&1; then
    OUT_NAME=$(xrandr -q 2>/dev/null | awk '/ connected/{print $1; exit}')
    [ -z "$OUT_NAME" ] && OUT_NAME="default"
    if ! xrandr --output "$OUT_NAME" --mode "${RESOLUTION}" 2>/dev/null; then
        W="${RESOLUTION%x*}"
        H="${RESOLUTION#*x}"
        MNAME="rustx_${W}x${H}"
        HT=$((W + 160))
        VT=$((H + (H * 32 + 500) / 1000))
        [ "$VT" -lt $((H + 18)) ] && VT=$((H + 18))
        HZ=60
        PCLK_X100=$((HT * VT * HZ / 10000))
        if [ "$PCLK_X100" -gt 29000 ]; then
            HZ=30
            PCLK_X100=$((HT * VT * HZ / 10000))
        fi
        PCLK=$(awk "BEGIN{printf \"%.2f\", ${PCLK_X100}/100}")
        xrandr --newmode "$MNAME" "$PCLK" "$W" "$((W + 48))" "$((W + 80))" "$HT" "$H" "$((H + 3))" "$((H + 9))" "$VT" +hsync -vsync 2>/dev/null || true
        xrandr --addmode "$OUT_NAME" "$MNAME" 2>/dev/null || true
        xrandr --output "$OUT_NAME" --mode "$MNAME" 2>/dev/null || true
    fi
fi

xset s off -dpms s noblank 2>/dev/null || true

eval "$(dbus-launch --sh-syntax)"
export DBUS_SESSION_BUS_ADDRESS
/usr/local/bin/rustx-shell &
sleep 0.5

exec /usr/local/bin/rustx-web-daemon
EOF
chmod 755 /usr/local/bin/rustx-web-session

# Install & start service
echo "[*] Step 5/5: Registering rustx-web service (${INIT_SYS})..."
mkdir -p /tmp/.X11-unix && chmod 1777 /tmp/.X11-unix
rm -f /tmp/.X0-lock /tmp/.X11-unix/X0 2>/dev/null || true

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
Description=rustx-web (Xorg/Xvfb + PulseAudio + rustx-shell + TurboJPEG Stream)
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
description="rustx-web (Xorg/Xvfb + PulseAudio + rustx-shell + TurboJPEG Stream)"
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
PROTO="http"
[ "$ENABLE_TLS" -eq 1 ] && PROTO="https"

echo ""
echo -e "${GREEN}==============================================================${NC}"
echo -e "${BOLD}${GREEN}  rustx-web is ready!${NC}"
echo -e "${GREEN}==============================================================${NC}"
echo -e "  ${BOLD}URL:${NC}         ${CYAN}${PROTO}://${IP}:${HTTP_PORT}${NC}"
echo -e "  ${BOLD}Bundle:${NC}      11-binary pure-Rust desktop suite (shell + terminal + store + 7 core apps + web-daemon)"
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
