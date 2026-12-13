#!/usr/bin/env bash
# ==============================================================================
# rustx-web — Arch Linux & CachyOS One-Liner Installer (Desktop / On-Demand)
# Installs static musl binaries + `rustx` CLI launcher without touching :0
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

if ! command -v pacman >/dev/null 2>&1; then
    echo -e "${RED}[ERROR] pacman not found. Use install.sh for Debian/Ubuntu/Fedora/Alpine.${NC}" >&2
    exit 1
fi

REPO="${RUSTX_REPO:-maksa-git/rustx-web}"
BRANCH="${RUSTX_BRANCH:-master}"
GITHUB_TOKEN="${GITHUB_TOKEN:-}"
AUTO_START=0

while [ $# -gt 0 ]; do
    case "$1" in
        --start) AUTO_START=1; shift ;;
        -h|--help)
            echo "Usage: $0 [--start]"
            echo "  --start   Launch 'rustx' immediately after installation"
            exit 0
            ;;
        *) echo -e "${RED}[ERROR] Unknown option: $1${NC}" >&2; exit 1 ;;
    esac
done

SCRIPT_DIR=""
if [ -n "${BASH_SOURCE[0]:-}" ] && [ -f "${BASH_SOURCE[0]}" ]; then
    SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
fi

SUDO=""
if [ "$(id -u)" -ne 0 ]; then
    if ! command -v sudo >/dev/null 2>&1; then
        echo -e "${RED}[ERROR] Please run as root or install sudo.${NC}" >&2
        exit 1
    fi
    SUDO="sudo"
fi

echo ""
echo -e "${BLUE}==============================================================${NC}"
echo -e "${BOLD}${CYAN}  rustx-web — Arch Linux & CachyOS Installer${NC}"
echo -e "${BLUE}==============================================================${NC}"
echo ""

echo "[*] Step 1/3: Installing minimal X11 & utility packages via pacman..."
PKGS=(
    xorg-server xf86-video-dummy xorg-server-xvfb dbus
    xorg-xrandr xorg-xset xorg-setxkbmap xdotool
    curl ca-certificates openssl procps-ng ttf-dejavu
)
# CachyOS / modern Arch uses pipewire-pulse which conflicts with pulseaudio
if ! pacman -Qi pipewire-pulse >/dev/null 2>&1 && ! pacman -Qi pulseaudio >/dev/null 2>&1; then
    PKGS+=(pulseaudio)
fi
$SUDO pacman -Sy --noconfirm --needed "${PKGS[@]}"
$SUDO pacman -Sy --noconfirm --needed 7zip unrar ffmpeg >/dev/null 2>&1 \
    || $SUDO pacman -Sy --noconfirm --needed p7zip unrar ffmpeg >/dev/null 2>&1 \
    || true

echo "[*] Step 2/3: Installing rustx-web static binaries, icons & 'rustx' CLI..."
TMP_DIR="$(mktemp -d /tmp/rustx-arch.XXXXXX)"
trap 'rm -rf "$TMP_DIR"' EXIT

AUTH_HEADER=()
[ -n "$GITHUB_TOKEN" ] && AUTH_HEADER=(-H "Authorization: token ${GITHUB_TOKEN}")

ALL_BINS=(
    rustx-web-daemon rustx-shell rustx-terminal rustx-store
    rustx-notepad rustx-files rustx-archive rustx-monitor
    rustx-video rustx-photo rustx-audio
    rustx-documents rustx-shot rustx-calc
)
ARCH="$(uname -m)"
if [ -n "$SCRIPT_DIR" ] && [ -f "${SCRIPT_DIR}/bin/rustx-web-daemon" ] && [ "$ARCH" = "x86_64" ]; then
    for b in "${ALL_BINS[@]}"; do
        [ -f "${SCRIPT_DIR}/bin/${b}" ] && $SUDO install -m 755 "${SCRIPT_DIR}/bin/${b}" "/usr/local/bin/${b}"
    done
elif [ "$ARCH" = "x86_64" ]; then
    for b in "${ALL_BINS[@]}"; do
        curl -fsSL "${AUTH_HEADER[@]}" \
            "https://raw.githubusercontent.com/${REPO}/${BRANCH}/bin/${b}" \
            -o "${TMP_DIR}/${b}"
        $SUDO install -m 755 "${TMP_DIR}/${b}" "/usr/local/bin/${b}"
    done
elif [ "$ARCH" = "aarch64" ]; then
    curl -fsSL "${AUTH_HEADER[@]}" \
        "https://github.com/${REPO}/releases/latest/download/rustx-web-linux-aarch64-musl.tar.gz" \
        | tar -xz -C "${TMP_DIR}"
    for b in "${ALL_BINS[@]}"; do
        [ -f "${TMP_DIR}/${b}" ] && $SUDO install -m 755 "${TMP_DIR}/${b}" "/usr/local/bin/${b}"
    done
else
    echo -e "${RED}[ERROR] Unsupported CPU architecture '${ARCH}'. Supported: x86_64, aarch64.${NC}" >&2
    exit 1
fi

for tool in rustx rustx-update; do
    if [ -n "$SCRIPT_DIR" ] && [ -f "${SCRIPT_DIR}/${tool}" ]; then
        $SUDO install -m 755 "${SCRIPT_DIR}/${tool}" "/usr/local/bin/${tool}"
    else
        curl -fsSL "${AUTH_HEADER[@]}" \
            "https://raw.githubusercontent.com/${REPO}/${BRANCH}/${tool}" \
            -o "${TMP_DIR}/${tool}"
        $SUDO install -m 755 "${TMP_DIR}/${tool}" "/usr/local/bin/${tool}"
    fi
done

$SUDO mkdir -p /usr/local/share/rustx-icons
if [ -n "$SCRIPT_DIR" ] && [ -f "${SCRIPT_DIR}/icons.tar.gz" ]; then
    $SUDO tar -xzf "${SCRIPT_DIR}/icons.tar.gz" -C /usr/local/share/rustx-icons
else
    curl -fsSL "${AUTH_HEADER[@]}" \
        "https://raw.githubusercontent.com/${REPO}/${BRANCH}/icons.tar.gz" \
        -o "${TMP_DIR}/icons.tar.gz"
    $SUDO tar -xzf "${TMP_DIR}/icons.tar.gz" -C /usr/local/share/rustx-icons
fi

echo "[*] Step 3/3: Writing Xorg dummy config & desktop entries..."
$SUDO mkdir -p /etc/X11 /etc/rustx-web /usr/share/applications
$SUDO tee /etc/X11/Xwrapper.config >/dev/null << 'EOF'
allowed_users=anybody
needs_root_rights=no
EOF

$SUDO tee /etc/X11/xorg-rustx-dummy.conf >/dev/null << 'EOF'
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

$SUDO tee /usr/share/applications/rustx-terminal.desktop >/dev/null << 'EOF'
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

$SUDO tee /usr/share/applications/rustx-store.desktop >/dev/null << 'EOF'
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

$SUDO tee /usr/share/applications/rustx-notepad.desktop >/dev/null << 'EOF'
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

$SUDO tee /usr/share/applications/rustx-files.desktop >/dev/null << 'EOF'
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

$SUDO tee /usr/share/applications/rustx-archive.desktop >/dev/null << 'EOF'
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

$SUDO tee /usr/share/applications/rustx-monitor.desktop >/dev/null << 'EOF'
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

$SUDO tee /usr/share/applications/rustx-video.desktop >/dev/null << 'EOF'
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

$SUDO tee /usr/share/applications/rustx-photo.desktop >/dev/null << 'EOF'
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

$SUDO tee /usr/share/applications/rustx-audio.desktop >/dev/null << 'EOF'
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

$SUDO tee /usr/share/applications/rustx-documents.desktop >/dev/null << 'EOF'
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

$SUDO tee /usr/share/applications/rustx-shot.desktop >/dev/null << 'EOF'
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

$SUDO tee /usr/share/applications/rustx-calc.desktop >/dev/null << 'EOF'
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

REMOTE_SHA="$(curl -fsSL --max-time 6 "https://api.github.com/repos/${REPO}/commits/${BRANCH}" 2>/dev/null \
    | sed -n 's/^[[:space:]]*"sha":[[:space:]]*"\([0-9a-f]\{7,40\}\)".*/\1/p' | head -n1 || true)"
[ -n "$REMOTE_SHA" ] && echo "${REMOTE_SHA:0:12}" | $SUDO tee /etc/rustx-web/version >/dev/null

echo ""
echo -e "${GREEN}==============================================================${NC}"
echo -e "${BOLD}${GREEN}  rustx-web installed on Arch / CachyOS!${NC}"
echo -e "${GREEN}==============================================================${NC}"
echo -e "  ${BOLD}Launch:${NC}      ${CYAN}rustx${NC}  ${DIM}(starts in terminal & prints browser URL)${NC}"
echo -e "  ${BOLD}Auto-open:${NC}   ${CYAN}rustx --open${NC}"
echo -e "  ${BOLD}Custom:${NC}      ${CYAN}rustx --res 2560x1440 --port 8080${NC}"
echo -e "  ${BOLD}Background:${NC}  ${CYAN}rustx --bg${NC}   ${DIM}(stop with: rustx stop)${NC}"
echo -e "  ${BOLD}Update:${NC}      ${CYAN}rustx update${NC}"
echo -e "${GREEN}==============================================================${NC}"
echo ""

if [ "$AUTO_START" -eq 1 ]; then
    exec /usr/local/bin/rustx
fi
