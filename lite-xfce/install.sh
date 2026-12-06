#!/usr/bin/env bash
set -e

# ==============================================================================
# headless-gaming-lite-xfce: Lightweight Headless XFCE4 Desktop Installer
# Zero GPU Passthrough • Zero /dev/uinput • 100% Unprivileged Container Friendly
# Pure Browser Access via TurboJPEG SIMD 60 FPS Stream (Port 8080)
# ==============================================================================

if [ "$(id -u)" -ne 0 ]; then
    echo "[-] Error: This installation script must be run as root."
    exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

echo "======================================================"
echo "  🚀 Installing Headless Gaming Lite (XFCE4 Edition)  "
echo "  (Xvfb + XFCE4 + TurboJPEG Browser Streaming)        "
echo "  Zero GPU Passthrough • 100% Container Friendly      "
echo "======================================================"

# 0. Stop & disable conflicting services and sessions
echo "[*] Step 1/5: Preparing environment & stopping existing sessions..."
for svc in headless-lite headless-lite-kde headless-lite-gnome headless-gaming; do
    systemctl stop "$svc" 2>/dev/null || true
    systemctl disable "$svc" 2>/dev/null || true
done

for proc in startxfce4 xfwm4 xfce4-session gnome-shell gnome-session startplasma-x11 kwin_x11 plasmashell headless-gaming-daemon Xvfb; do
    pkill -9 -x "$proc" 2>/dev/null || true
done

# 1. Update and install packages
echo "[*] Step 2/5: Installing base dependencies & XFCE4 desktop..."
export DEBIAN_FRONTEND=noninteractive
apt-get update -y
apt-get install -y --no-install-recommends \
    xvfb \
    xfce4 \
    xfce4-terminal \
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

# Add gamer to standard groups
for grp in sudo video audio render input; do
    if getent group "$grp" >/dev/null; then
        usermod -aG "$grp" gamer 2>/dev/null || true
    fi
done

# Enable passwordless sudo for gamer
echo "gamer ALL=(ALL) NOPASSWD:ALL" > /etc/sudoers.d/gamer
chmod 0440 /etc/sudoers.d/gamer

# Pre-configure XFCE window manager (disable compositor, force opaque window moving)
for u_home in /home/gamer /root; do
    mkdir -p "${u_home}/.config/xfce4/xfconf/xfce-perchannel-xml" 2>/dev/null || true
    cat << 'EOF' > "${u_home}/.config/xfce4/xfconf/xfce-perchannel-xml/xfwm4.xml"
<?xml version="1.0" encoding="UTF-8"?>
<channel name="xfwm4" version="1.0">
  <property name="general" type="empty">
    <property name="use_compositing" type="bool" value="false"/>
    <property name="box_move" type="bool" value="false"/>
    <property name="box_resize" type="bool" value="false"/>
  </property>
</channel>
EOF
    chown -R gamer:gamer "${u_home}/.config" 2>/dev/null || true
done

# Strip unneeded bloated background autostarts (saves ~80MB RAM in low-spec containers)
echo "NO_AT_SPI=1" >> /etc/environment
echo "NO_AT_BRIDGE=1" >> /etc/environment
for autostart_app in xfce4-power-manager.desktop xscreensaver.desktop at-spi-dbus-bus.desktop; do
    if [ -f "/etc/xdg/autostart/${autostart_app}" ]; then
        mv "/etc/xdg/autostart/${autostart_app}" "/etc/xdg/autostart/${autostart_app}.disabled" 2>/dev/null || true
    fi
done

# 3. Install daemon binaries and session scripts
echo "[*] Step 4/5: Installing headless streaming binaries..."
install -m 755 "${SCRIPT_DIR}/bin/headless-gaming-daemon" /usr/local/bin/headless-gaming-daemon
install -m 755 "${SCRIPT_DIR}/scripts/headless-lite-session" /usr/local/bin/headless-lite-session

mkdir -p /etc/headless-gaming
cat << 'EOF' > /etc/headless-gaming/headless.conf
# Headless Gaming Lite Configuration
DISPLAY_NUM=":0"
HTTP_PORT=8080
FPS_TARGET=60
JPEG_QUALITY=75
EOF

# 4. Install and enable systemd service
echo "[*] Step 5/5: Registering systemd service..."
install -m 644 "${SCRIPT_DIR}/systemd/headless-lite.service" /etc/systemd/system/headless-lite.service

# Clean up apt caches to save container disk space
apt-get clean 2>/dev/null || true
rm -rf /var/lib/apt/lists/* 2>/dev/null || true

# Clean up any potential stale X0 lock and prepare X11 socket directory
mkdir -p /tmp/.X11-unix
chmod 1777 /tmp/.X11-unix
rm -f /tmp/.X0-lock /tmp/.X11-unix/X0 2>/dev/null || true

systemctl daemon-reload
systemctl enable headless-lite
systemctl restart headless-lite

# 5. Done! Display connection instructions
IP=$(hostname -I 2>/dev/null | awk '{print $1}')
[ -z "$IP" ] && IP="<CONTAINER_IP>"

echo ""
echo "======================================================"
echo "  🎉 Headless Gaming Lite (XFCE4) is Ready!           "
echo "======================================================"
echo ""
echo "  🌐 Access your high-speed desktop in your browser:"
echo "     👉 http://${IP}:8080"
echo ""
echo "  ✨ Key Features:"
echo "     • Zero GPU or /dev/uinput passthroughs required!"
echo "     • Works in standard unprivileged LXC containers"
echo "     • Instant mouse clicks & smooth scrolling"
echo "     • Direct text pasting (Clipboard button in top bar)"
echo "     • 60 FPS TurboJPEG ultra-low-latency streaming"
echo "     • Full XFCE4 desktop with terminal & apps"
echo ""
echo "  🔧 Manage service:"
echo "     systemctl status headless-lite"
echo "     journalctl -u headless-lite -f"
echo "======================================================"
