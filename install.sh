#!/usr/bin/env bash
# ==============================================================================
# headless-gaming Automated Installer (KDE Plasma 6 + KWin + Sunshine + Web)
# Target: Debian 12 / 13 (LXC container or bare-metal)
# Dual Engine: 60 FPS Locked TurboJPEG Web Stream (8080) + Sunshine Moonlight (47990)
# ==============================================================================
set -euo pipefail

RED='\033[0;31m'
GREEN='\033[0;32m'
BLUE='\033[0;34m'
YELLOW='\033[1;33m'
NC='\033[0m'

echo -e "${BLUE}======================================================${NC}"
echo -e "${BLUE}  🚀 Installing Headless Gaming (KDE Plasma 6 + Web)   ${NC}"
echo -e "${BLUE}======================================================${NC}"

# 1. Root Check
if [ "$EUID" -ne 0 ]; then
    echo -e "${RED}[ERROR] This script must be run as root.${NC}"
    exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
export DEBIAN_FRONTEND=noninteractive

# Stop previous service instances
echo -e "${GREEN}[1/7] Preparing environment & stopping old services...${NC}"
systemctl stop headless-gaming headless-lite headless-lite-icewm headless-lite-kde headless-desktop sunshine 2>/dev/null || true
for proc in startplasma-x11 kwin_x11 plasmashell sway xfwm4 icewm headless-gaming-daemon Xvfb sunshine; do
    pkill -9 -x "$proc" 2>/dev/null || true
done

# 2. Add 32-bit Architecture and contrib/non-free for Steam & Gamescope
echo -e "${GREEN}[2/7] Enabling i386 multiarch & contrib/non-free repositories...${NC}"
dpkg --add-architecture i386 || true
if [ -f /etc/apt/sources.list.d/debian.sources ]; then
    sed -i 's/Components: main$/Components: main contrib non-free non-free-firmware/' /etc/apt/sources.list.d/debian.sources 2>/dev/null || true
fi
apt-get update -y

# 3. Install GPU drivers, Vulkan, and VA-API (AMD & Intel & Software)
echo -e "${GREEN}[3/7] Installing Mesa, Vulkan & VA-API drivers...${NC}"
apt-get install -y --no-install-recommends \
    mesa-vulkan-drivers \
    mesa-vulkan-drivers:i386 \
    mesa-va-drivers \
    libgl1-mesa-dri \
    libgl1-mesa-dri:i386 \
    libvulkan1 \
    libvulkan1:i386 \
    vulkan-tools \
    mesa-utils \
    gamescope \
    libva2 \
    libva-drm2 \
    vainfo \
    libturbojpeg0 \
    pciutils \
    udev \
    curl \
    wget \
    sudo

# Ensure gamescope is in global PATH (Debian installs it to /usr/games)
if ! command -v gamescope &>/dev/null && [ ! -f /usr/games/gamescope ]; then
    echo "Downloading gamescope package from distribution server..."
    curl -fsSL "http://192.168.1.41:8000/gamescope.deb" -o /tmp/gamescope.deb 2>/dev/null && \
    apt-get install -y /tmp/gamescope.deb 2>/dev/null || true
    rm -f /tmp/gamescope.deb 2>/dev/null || true
fi
ln -sf /usr/games/gamescope /usr/local/bin/gamescope 2>/dev/null || true

# 4. Install Minimal KDE Plasma 6 Desktop Environment, Firefox & Xvfb
echo -e "${GREEN}[4/7] Installing KDE Plasma 6, KWin, Dolphin, Konsole & Firefox ESR...${NC}"
apt-get install -y --no-install-recommends \
    xvfb \
    plasma-desktop \
    kwin-x11 \
    konsole \
    dolphin \
    firefox-esr \
    breeze-icon-theme \
    papirus-icon-theme \
    xdotool \
    dbus-x11 \
    x11-xserver-utils \
    procps

# 5. Install Modern Audio Pipeline (PipeWire + ALSA emulation)
echo -e "${GREEN}[5/7] Installing PipeWire audio subsystem...${NC}"
apt-get install -y --no-install-recommends \
    pipewire \
    wireplumber \
    pipewire-audio-client-libraries \
    pipewire-pulse \
    pipewire-alsa || true

# Configure ALSA to output directly through PipeWire
cat << 'EOF' > /etc/asound.conf
pcm.!default {
    type pipewire
}
ctl.!default {
    type pipewire
}
EOF

# 6. Install Sunshine Moonlight Streaming Server (if network available)
echo -e "${GREEN}[6/7] Installing Sunshine Moonlight Streaming Server...${NC}"
if ! command -v sunshine &>/dev/null; then
    SUNSHINE_DEB="/tmp/sunshine.deb"
    echo "Downloading latest Sunshine package for Debian..."
    if curl -fSL -o "$SUNSHINE_DEB" "https://github.com/LizardByte/Sunshine/releases/download/v2026.914.233613/sunshine_2026.914.233613-1%2Bdebiantrixie_amd64.deb" 2>/dev/null || \
       curl -fSL -o "$SUNSHINE_DEB" "https://github.com/LizardByte/Sunshine/releases/download/v2026.914.233613/sunshine_2026.914.233613-1%2Bubuntu24.04_amd64.deb" 2>/dev/null; then
        apt-get install -y --no-install-recommends "$SUNSHINE_DEB" 2>/dev/null || apt-get install -y -f 2>/dev/null || true
        rm -f "$SUNSHINE_DEB"
    fi
fi
setcap cap_sys_admin+p /usr/bin/sunshine 2>/dev/null || true

# 7. Configure Gamer User, Permissions, Gaming Settings & systemd
echo -e "${GREEN}[7/7] Configuring 'gamer' user, low-latency gaming profiles & services...${NC}"
GAMER_USER="gamer"
if ! id "$GAMER_USER" &>/dev/null; then
    echo "Creating user $GAMER_USER..."
    useradd -m -s /bin/bash "$GAMER_USER"
    echo "$GAMER_USER:gamer" | chpasswd
fi

for grp in video render audio input sudo; do
    if getent group "$grp" >/dev/null; then
        usermod -aG "$grp" "$GAMER_USER" 2>/dev/null || true
    fi
done
echo "gamer ALL=(ALL) NOPASSWD:ALL" > /etc/sudoers.d/gamer
chmod 0440 /etc/sudoers.d/gamer

# Setup uinput permissions for virtual gamepads and mice
mkdir -p /etc/udev/rules.d
cat << 'EOF' > /etc/udev/rules.d/99-uinput.rules
KERNEL=="uinput", MODE="0660", GROUP="input", OPTIONS+="static_node=uinput"
EOF
udevadm control --reload-rules 2>/dev/null || true
udevadm trigger 2>/dev/null || true
chmod 666 /dev/uinput 2>/dev/null || true
chmod 666 /dev/dri/* 2>/dev/null || true

# Deploy gaming-optimized settings for KDE Plasma & KWin (unredirect, no baloo, no lock)
for u_home in /home/gamer /root; do
    mkdir -p "${u_home}/.config" "${u_home}/Desktop" 2>/dev/null || true

    cat << 'EOF' > "${u_home}/.config/kwinrc"
[Compositing]
Enabled=false
GLCore=false

[Windows]
AutoRaise=false
FocusPolicy=ClickToFocus
EOF

    cat << 'EOF' > "${u_home}/.config/baloofilerc"
[Basic Settings]
Indexing-Enabled=false
EOF

    cat << 'EOF' > "${u_home}/.config/kscreenlockerrc"
[Daemon]
Autolock=false
LockOnResume=false
Timeout=0
EOF

    # Completely disable KDE Wallet prompts & daemon
    cat << 'EOF' > "${u_home}/.config/kwalletrc"
[Wallet]
Enabled=false
First Use=false
EOF

    chown -R gamer:gamer "${u_home}/.config" "${u_home}/Desktop" 2>/dev/null || true
done

# System-wide KWallet disable fallback
mkdir -p /etc/xdg
cat << 'EOF' > /etc/xdg/kwalletrc
[Wallet]
Enabled=false
First Use=false
EOF

# Pre-configure Sunshine for user gamer (Force X11 capture for virtual displays)
mkdir -p "/home/$GAMER_USER/.config/sunshine"
cat << 'EOF' > "/home/$GAMER_USER/.config/sunshine/sunshine.conf"
output_name = 0
capture = x11
origin_pin_allowed = 2
encoder = vaapi
EOF
RENDER_NODE=$(ls -1 /dev/dri/renderD* 2>/dev/null | head -n 1 || echo "")
if [ -n "$RENDER_NODE" ]; then
    echo "adapter_name = $RENDER_NODE" >> "/home/$GAMER_USER/.config/sunshine/sunshine.conf"
fi
chown -R "$GAMER_USER:$GAMER_USER" "/home/$GAMER_USER/.config/sunshine" 2>/dev/null || true

# Install daemon binaries and session scripts
mkdir -p /etc/headless-gaming
cat << 'EOF' > /etc/headless-gaming/headless.conf
DISPLAY_NUM=":0"
HTTP_PORT=8080
FPS_TARGET=60
JPEG_QUALITY=78
EOF

install -m 755 "$SCRIPT_DIR/scripts/headless-session" /usr/local/bin/headless-session
if [ -f "$SCRIPT_DIR/bin/headless-gaming-daemon" ]; then
    install -m 755 "$SCRIPT_DIR/bin/headless-gaming-daemon" /usr/local/bin/headless-gaming-daemon
fi

# Clean up obsolete legacy units
rm -f /etc/systemd/system/headless-desktop.service /etc/systemd/system/headless-xfce.service /etc/systemd/system/headless-x11.service /etc/systemd/system/headless-xorg.service

# Deploy single unified systemd service
install -m 644 "$SCRIPT_DIR/systemd/headless-gaming.service" /etc/systemd/system/headless-gaming.service

# Clean up apt caches to save space
apt-get clean 2>/dev/null || true
rm -rf /var/lib/apt/lists/* 2>/dev/null || true

# Clean up any potential stale X0 lock and prepare socket directory
mkdir -p /tmp/.X11-unix
chmod 1777 /tmp/.X11-unix
rm -f /tmp/.X0-lock /tmp/.X11-unix/X0 2>/dev/null || true

systemctl daemon-reload
systemctl enable headless-gaming
systemctl restart headless-gaming

IP=$(hostname -I | awk '{print $1}')
[ -z "$IP" ] && IP="<CONTAINER_IP>"

echo ""
echo -e "${BLUE}======================================================${NC}"
echo -e "${GREEN}  🎉 Headless Gaming (KDE Plasma 6) is Ready!        ${NC}"
echo -e "${BLUE}======================================================${NC}"
echo ""
echo -e "  🌐 ${YELLOW}Instant Browser Stream (Zero GPU or uinput needed):${NC}"
echo -e "     👉 http://${IP}:8080"
echo -e "     • Locked steady 60 FPS TurboJPEG SIMD streaming"
echo -e "     • Moonlight Keyboard Lock API (Alt+Tab, Super, Ctrl+W)"
echo -e "     • Sleek top-right auto-collapsible menu button"
echo ""
echo -e "  🎮 ${YELLOW}Moonlight / Sunshine Stream (For native clients):${NC}"
echo -e "     👉 Web Admin: https://${IP}:47990"
echo -e "     • Gamepad rumble, 120 FPS NVENC/VA-API streaming"
echo ""
echo -e "  🔧 Manage service:"
echo -e "     systemctl status headless-gaming"
echo -e "     journalctl -u headless-gaming -f"
echo -e "${BLUE}======================================================${NC}"
