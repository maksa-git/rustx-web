#!/usr/bin/env bash
# ==============================================================================
# headless-gaming Automated Installer
# Target: Debian 12 / 13 (LXC container or bare-metal)
# Optimized for AMD & Intel GPUs (Mesa / VA-API / Vulkan)
# ==============================================================================
set -euo pipefail

RED='\033[0;31m'
GREEN='\033[0;32m'
BLUE='\033[0;34m'
YELLOW='\033[1;33m'
NC='\033[0m'

echo -e "${BLUE}======================================================${NC}"
echo -e "${BLUE}        🚀 Installing headless-gaming Stack           ${NC}"
echo -e "${BLUE}======================================================${NC}"

# 1. Root Check
if [ "$EUID" -ne 0 ]; then
    echo -e "${RED}[ERROR] This script must be run as root.${NC}"
    exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
export DEBIAN_FRONTEND=noninteractive

# 2. Add 32-bit Architecture for Steam & Wine/Proton compatibility
echo -e "${GREEN}[1/6] Enabling i386 multiarch architecture...${NC}"
dpkg --add-architecture i386 || true
apt-get update -y

# 3. Install GPU drivers, Vulkan, and VA-API (AMD & Intel)
echo -e "${GREEN}[2/6] Installing AMD & Intel Mesa, Vulkan & VA-API drivers...${NC}"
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
    udev \
    curl \
    wget \
    sudo

# 4. Install Minimal XFCE4 Desktop & Xorg Dummy Display Server
echo -e "${GREEN}[3/6] Installing minimal XFCE4 & Xorg dummy display server...${NC}"
apt-get install -y --no-install-recommends \
    xserver-xorg-core \
    xserver-xorg-video-dummy \
    x11-xserver-utils \
    x11-utils \
    xdotool \
    dbus-x11 \
    xfce4-session \
    xfwm4 \
    xfce4-panel \
    xfce4-terminal \
    xfconf

# 5. Install Modern Audio Pipeline (PipeWire)
echo -e "${GREEN}[4/6] Installing PipeWire audio subsystem...${NC}"
apt-get install -y --no-install-recommends \
    pipewire \
    wireplumber \
    pipewire-audio-client-libraries \
    pipewire-pulse

# 6. Configure Gamer User & Permissions
echo -e "${GREEN}[5/6] Configuring 'gamer' user and group permissions...${NC}"
GAMER_USER="gamer"
if ! id "$GAMER_USER" &>/dev/null; then
    echo "Creating user $GAMER_USER..."
    useradd -m -s /bin/bash "$GAMER_USER"
    echo "$GAMER_USER:gamer" | chpasswd
fi

usermod -aG video,render,audio,input,sudo "$GAMER_USER" 2>/dev/null || true

# Setup uinput permissions for virtual gamepads
mkdir -p /etc/udev/rules.d
cat << 'EOF' > /etc/udev/rules.d/99-uinput.rules
KERNEL=="uinput", MODE="0660", GROUP="input", OPTIONS+="static_node=uinput"
EOF
udevadm control --reload-rules 2>/dev/null || true
udevadm trigger 2>/dev/null || true
chmod 666 /dev/uinput 2>/dev/null || true

# 7. Install Configuration Files and Binaries
echo -e "${GREEN}[6/6] Installing headless-gaming configurations & binaries...${NC}"
systemctl stop headless-gaming.service headless-xfce.service headless-xorg.service 2>/dev/null || true

mkdir -p /etc/headless-gaming

cp "$SCRIPT_DIR/config/headless.conf" /etc/headless-gaming/headless.conf
cp "$SCRIPT_DIR/config/xorg.conf" /etc/headless-gaming/xorg.conf
install -m 755 "$SCRIPT_DIR/scripts/headless-init-display" /usr/local/bin/headless-init-display

# Install daemon binary
if [ -f "$SCRIPT_DIR/bin/headless-gaming-daemon" ]; then
    install -m 755 "$SCRIPT_DIR/bin/headless-gaming-daemon" /usr/local/bin/headless-gaming-daemon
elif [ -f "$SCRIPT_DIR/daemon/target/release/headless-gaming-daemon" ]; then
    install -m 755 "$SCRIPT_DIR/daemon/target/release/headless-gaming-daemon" /usr/local/bin/headless-gaming-daemon
fi

# 8. Install and Start Systemd Services
rm -f /etc/systemd/system/headless-x11.service
cp "$SCRIPT_DIR/systemd/headless-xorg.service" /etc/systemd/system/headless-xorg.service
cp "$SCRIPT_DIR/systemd/headless-xfce.service" /etc/systemd/system/headless-xfce.service
cp "$SCRIPT_DIR/systemd/headless-gaming.service" /etc/systemd/system/headless-gaming.service

systemctl daemon-reload
systemctl enable --now headless-xorg.service
systemctl enable --now headless-xfce.service
systemctl enable --now headless-gaming.service

IP_ADDR=$(hostname -I | awk '{print $1}')
echo -e "\n${GREEN}======================================================${NC}"
echo -e "${GREEN}    🎉 headless-gaming successfully installed!        ${NC}"
echo -e "${GREEN}======================================================${NC}"
echo -e "Open your browser at:"
echo -e "  ${YELLOW}http://${IP_ADDR}:8080${NC}\n"
