#!/usr/bin/env bash
set -e

# ==============================================================================
# headless-gaming-lite-gnome: Minimal GNOME 48 Headless Desktop Installer
# Zero GPU Passthrough • Zero /dev/uinput • 100% Container Friendly (LXC/Docker)
# Software OpenGL (llvmpipe) + Animations Disabled for Headless CPU Efficiency
# ==============================================================================

if [ "$(id -u)" -ne 0 ]; then
    echo "[-] Error: This installation script must be run as root."
    exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

echo "======================================================"
echo "  🚀 Installing Headless Gaming Lite (Minimal GNOME)  "
echo "  (Xvfb + GNOME 48 + llvmpipe + TurboJPEG 60 FPS)     "
echo "======================================================"

# 0. Stop & disable conflicting services and sessions
echo "[*] Step 1/5: Preparing environment..."
for svc in headless-lite headless-lite-kde headless-lite-gnome headless-gaming; do
    systemctl stop "$svc" 2>/dev/null || true
    systemctl disable "$svc" 2>/dev/null || true
done

for proc in gnome-shell gnome-session startplasma-x11 kwin_x11 plasmashell startxfce4 xfwm4 xfce4-session headless-gaming-daemon Xvfb; do
    pkill -9 -x "$proc" 2>/dev/null || true
done

# 1. Update and install packages
echo "[*] Step 2/5: Installing base packages, Minimal GNOME Shell & Mesa llvmpipe..."
export DEBIAN_FRONTEND=noninteractive
apt-get update -y
apt-get install -y --no-install-recommends \
    xvfb \
    gnome-shell \
    gnome-session \
    gnome-session-xsession \
    gnome-terminal \
    nautilus \
    gnome-control-center \
    adwaita-icon-theme \
    fonts-dejavu-core \
    firefox-esr \
    libgl1-mesa-dri \
    libglx-mesa0 \
    mesa-utils \
    dconf-cli \
    xdotool \
    dbus-x11 \
    libturbojpeg0 \
    x11-xserver-utils \
    curl \
    procps \
    sudo

# 2. Configure dedicated 'gamer' user
echo "[*] Step 3/5: Configuring 'gamer' user..."
if ! id -u gamer &>/dev/null; then
    useradd -m -s /bin/bash gamer
    echo "gamer:gamer" | chpasswd
fi

for grp in sudo video audio render input; do
    if getent group "$grp" >/dev/null; then
        usermod -aG "$grp" gamer 2>/dev/null || true
    fi
done

echo "gamer ALL=(ALL) NOPASSWD:ALL" > /etc/sudoers.d/gamer
chmod 0440 /etc/sudoers.d/gamer

# 3. Pre-configure low-CPU Headless GNOME defaults via dconf
echo "[*] Step 4/5: Pre-configuring headless GNOME performance settings..."
mkdir -p /etc/dconf/profile /etc/dconf/db/local.d
cat << 'EOF' > /etc/dconf/profile/user
user-db:user
system-db:local
EOF

cat << 'EOF' > /etc/dconf/db/local.d/00-headless-gnome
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

# Disable GNOME initial setup & welcome tour
for autostart_app in gnome-initial-setup-first-login.desktop gnome-welcome-tour.desktop tracker-miner-fs-3.desktop at-spi-dbus-bus.desktop; do
    if [ -f "/etc/xdg/autostart/${autostart_app}" ]; then
        mv "/etc/xdg/autostart/${autostart_app}" "/etc/xdg/autostart/${autostart_app}.disabled" 2>/dev/null || true
    fi
done
mkdir -p /home/gamer/.config
echo "yes" > /home/gamer/.config/gnome-initial-setup-done
chown -R gamer:gamer /home/gamer/.config

# 4. Install streaming daemon and session binaries
install -m 755 "${SCRIPT_DIR}/bin/headless-gaming-daemon" /usr/local/bin/headless-gaming-daemon
install -m 755 "${SCRIPT_DIR}/scripts/headless-lite-gnome-session" /usr/local/bin/headless-lite-gnome-session

mkdir -p /etc/headless-gaming
cat << 'EOF' > /etc/headless-gaming/headless.conf
# Headless Gaming Lite Configuration
DISPLAY_NUM=":0"
HTTP_PORT=8080
FPS_TARGET=60
JPEG_QUALITY=78
EOF

# 5. Register and start systemd service
echo "[*] Step 5/5: Registering systemd service..."
install -m 644 "${SCRIPT_DIR}/systemd/headless-lite-gnome.service" /etc/systemd/system/headless-lite-gnome.service

# Clean apt caches to save space
apt-get clean 2>/dev/null || true
rm -rf /var/lib/apt/lists/* 2>/dev/null || true

# Prepare X11 socket
mkdir -p /tmp/.X11-unix
chmod 1777 /tmp/.X11-unix
rm -f /tmp/.X0-lock /tmp/.X11-unix/X0 2>/dev/null || true

systemctl daemon-reload
systemctl enable headless-lite-gnome
systemctl restart headless-lite-gnome

IP=$(hostname -I | awk '{print $1}')
[ -z "$IP" ] && IP="<CONTAINER_IP>"

echo ""
echo "======================================================"
echo "  🎉 Headless Gaming Lite (Minimal GNOME) is Ready!   "
echo "======================================================"
echo ""
echo "  🌐 Access your high-speed desktop in your browser:"
echo "     👉 http://${IP}:8080"
echo ""
echo "  ✨ Key Highlights:"
echo "     • Minimal GNOME 48 Shell + Nautilus + GNOME Terminal"
echo "     • Zero GPU or /dev/uinput passthroughs required!"
echo "     • Software OpenGL (llvmpipe) with animations disabled"
echo "     • Locked 60 FPS TurboJPEG ultra-low-latency streaming"
echo ""
echo "  🔧 Manage service:"
echo "     systemctl status headless-lite-gnome"
echo "     journalctl -u headless-lite-gnome -f"
echo "======================================================"
