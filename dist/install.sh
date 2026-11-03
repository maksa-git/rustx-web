#!/usr/bin/env bash
# ==============================================================================
# headless-gaming Automated Installer (Gamescope Root Display + Sunshine)
# Target: Debian 12 / 13 (LXC container or bare-metal)
# Optimized for AMD & Intel GPUs (Hardware Vulkan + VA-API)
# ==============================================================================
set -euo pipefail

RED='\033[0;31m'
GREEN='\033[0;32m'
BLUE='\033[0;34m'
YELLOW='\033[1;33m'
NC='\033[0m'

echo -e "${BLUE}======================================================${NC}"
echo -e "${BLUE}  🚀 Installing Gamescope Root Display + Sunshine     ${NC}"
echo -e "${BLUE}======================================================${NC}"

# 1. Root Check
if [ "$EUID" -ne 0 ]; then
    echo -e "${RED}[ERROR] This script must be run as root.${NC}"
    exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
export DEBIAN_FRONTEND=noninteractive

# 2. Add 32-bit Architecture for Steam & Wine/Proton
echo -e "${GREEN}[1/7] Enabling i386 multiarch architecture...${NC}"
dpkg --add-architecture i386 || true
apt-get update -y

# 3. Install GPU drivers, Vulkan, and VA-API (AMD & Intel)
echo -e "${GREEN}[2/7] Installing AMD & Intel Mesa, Vulkan & VA-API drivers...${NC}"
apt-get install -y --no-install-recommends \
    mesa-vulkan-drivers \
    mesa-vulkan-drivers:i386 \
    mesa-va-drivers \
    libgl1-mesa-dri \
    libgl1-mesa-dri:i386 \
    libvulkan1 \
    libvulkan1:i386 \
    vulkan-tools \
    libva2 \
    libva-drm2 \
    vainfo \
    libturbojpeg0 \
    pciutils \
    udev \
    curl \
    wget \
    sudo

# 4. Install Minimal XFCE4 Desktop
echo -e "${GREEN}[3/7] Installing minimal XFCE4 desktop...${NC}"
apt-get install -y --no-install-recommends \
    x11-xserver-utils \
    x11-utils \
    xdotool \
    dbus-x11 \
    xfce4-session \
    xfwm4 \
    xfce4-panel \
    xfce4-terminal \
    xfconf \
    xfdesktop4

# 5. Install Modern Audio Pipeline (PipeWire + ALSA emulation)
echo -e "${GREEN}[4/7] Installing PipeWire audio subsystem...${NC}"
apt-get install -y --no-install-recommends \
    pipewire \
    wireplumber \
    pipewire-audio-client-libraries \
    pipewire-pulse \
    pipewire-alsa

# Configure ALSA to output directly through PipeWire (eliminates ALSA card 0 errors)
cat << 'EOF' > /etc/asound.conf
pcm.!default {
    type pipewire
}
ctl.!default {
    type pipewire
}
EOF

# 6. Install Gamescope Root Micro-Compositor
echo -e "${GREEN}[5/7] Installing Gamescope (Root Virtual Display)...${NC}"
if ! command -v gamescope &>/dev/null; then
    echo "deb http://deb.debian.org/debian sid main contrib non-free non-free-firmware" > /etc/apt/sources.list.d/sid.list
    cat << 'EOF' > /etc/apt/preferences.d/sid
Package: *
Pin: release a=unstable
Pin-Priority: 100
EOF
    apt-get update -y
    DEBIAN_FRONTEND=noninteractive apt-get install -y -t sid gamescope
fi
ln -sf /usr/games/gamescope /usr/local/bin/gamescope 2>/dev/null || true
setcap 'cap_sys_nice=eip' /usr/games/gamescope 2>/dev/null || true

# 7. Install Sunshine Moonlight Streaming Server
echo -e "${GREEN}[6/7] Installing Sunshine Moonlight Streaming Server...${NC}"
if ! command -v sunshine &>/dev/null; then
    SUNSHINE_DEB="/tmp/sunshine.deb"
    echo "Downloading latest Sunshine package for Debian..."
    curl -fSL -o "$SUNSHINE_DEB" "https://github.com/LizardByte/Sunshine/releases/download/v2026.914.233613/sunshine_2026.914.233613-1%2Bdebiantrixie_amd64.deb" || \
    curl -fSL -o "$SUNSHINE_DEB" "https://github.com/LizardByte/Sunshine/releases/download/v2026.914.233613/sunshine_2026.914.233613-1%2Bubuntu24.04_amd64.deb"
    apt-get install -y --no-install-recommends "$SUNSHINE_DEB" || apt-get install -y -f
    rm -f "$SUNSHINE_DEB"
fi
setcap cap_sys_admin+p /usr/bin/sunshine 2>/dev/null || true

# 8. Configure Gamer User, Permissions & systemd services
echo -e "${GREEN}[7/7] Configuring 'gamer' user, Sunshine config & systemd services...${NC}"
GAMER_USER="gamer"
if ! id "$GAMER_USER" &>/dev/null; then
    echo "Creating user $GAMER_USER..."
    useradd -m -s /bin/bash "$GAMER_USER"
    echo "$GAMER_USER:gamer" | chpasswd
fi

usermod -aG video,render,audio,input,sudo "$GAMER_USER" 2>/dev/null || true
loginctl enable-linger "$GAMER_USER" 2>/dev/null || true

# Setup uinput permissions for virtual gamepads and mice
mkdir -p /etc/udev/rules.d
cat << 'EOF' > /etc/udev/rules.d/99-uinput.rules
KERNEL=="uinput", MODE="0660", GROUP="input", OPTIONS+="static_node=uinput"
EOF
udevadm control --reload-rules 2>/dev/null || true
udevadm trigger 2>/dev/null || true
chmod 666 /dev/uinput 2>/dev/null || true
chmod 666 /dev/dri/* 2>/dev/null || true

# Pre-configure Sunshine for user gamer
mkdir -p "/home/$GAMER_USER/.config/sunshine"
cp "$SCRIPT_DIR/config/sunshine.conf" "/home/$GAMER_USER/.config/sunshine/sunshine.conf"

# Detect active render node
RENDER_NODE=$(ls -1 /dev/dri/renderD* 2>/dev/null | head -n 1 || echo "/dev/dri/renderD128")
if [ -n "$RENDER_NODE" ]; then
    sed -i "s|adapter_name = .*|adapter_name = $RENDER_NODE|" "/home/$GAMER_USER/.config/sunshine/sunshine.conf"
fi
chown -R "$GAMER_USER:$GAMER_USER" "/home/$GAMER_USER/.config"

# Stop any previous service variations
systemctl stop headless-gaming.service headless-xfce.service headless-xorg.service headless-x11.service headless-desktop.service sunshine.service 2>/dev/null || true

# Remove obsolete legacy units
rm -f /etc/systemd/system/headless-x11.service /etc/systemd/system/headless-xorg.service /etc/systemd/system/headless-xfce.service

# Install scripts and binaries
mkdir -p /etc/headless-gaming
cp "$SCRIPT_DIR/config/headless.conf" /etc/headless-gaming/headless.conf
install -m 755 "$SCRIPT_DIR/scripts/headless-session" /usr/local/bin/headless-session

if [ -f "$SCRIPT_DIR/bin/headless-gaming-daemon" ]; then
    install -m 755 "$SCRIPT_DIR/bin/headless-gaming-daemon" /usr/local/bin/headless-gaming-daemon
elif [ -f "$SCRIPT_DIR/daemon/target/release/headless-gaming-daemon" ]; then
    install -m 755 "$SCRIPT_DIR/daemon/target/release/headless-gaming-daemon" /usr/local/bin/headless-gaming-daemon
fi

# Install systemd services
cp "$SCRIPT_DIR/systemd/headless-desktop.service" /etc/systemd/system/headless-desktop.service
cp "$SCRIPT_DIR/systemd/headless-gaming.service" /etc/systemd/system/headless-gaming.service
cp "$SCRIPT_DIR/systemd/sunshine.service" /etc/systemd/system/sunshine.service

systemctl daemon-reload
systemctl enable --now headless-desktop.service
systemctl enable --now headless-gaming.service
systemctl enable --now sunshine.service

IP_ADDR=$(hostname -I | awk '{print $1}')
echo -e "\n${GREEN}======================================================${NC}"
echo -e "${GREEN}  🎉 Gamescope Root Display + Sunshine Ready!         ${NC}"
echo -e "${GREEN}======================================================${NC}"
echo -e "1. Lightweight Web Desktop (Setup / 2FA / Steam):"
echo -e "   ${YELLOW}http://${IP_ADDR}:8080${NC}\n"
echo -e "2. Sunshine Moonlight Pairing Web UI:"
echo -e "   ${YELLOW}https://${IP_ADDR}:47990${NC}\n"
