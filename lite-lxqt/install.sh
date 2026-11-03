#!/usr/bin/env bash
set -e

# ==============================================================================
# headless-gaming-lite: One-Script Lightweight Headless Desktop Installer
# Zero GPU Passthrough • Zero /dev/uinput • 100% Container Friendly (LXC/Docker)
# Desktop Environment: LXQt + Openbox + Papirus Icons (~130MB RAM, zero bloat)
# ==============================================================================

if [ "$(id -u)" -ne 0 ]; then
    echo "[-] Error: This installation script must be run as root."
    exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

echo "======================================================"
echo "  🚀 Installing Headless Gaming Lite                  "
echo "  (Xvfb + LXQt + Openbox + Papirus + TurboJPEG)       "
echo "======================================================"

# 0. Stop running service and clean legacy XFCE if present
echo "[*] Step 1/5: Preparing environment and purging legacy desktop packages..."
systemctl stop headless-lite 2>/dev/null || true
for proc in startxfce4 xfwm4 xfce4-session headless-gaming-daemon Xvfb; do
    pkill -9 -x "$proc" 2>/dev/null || true
done

# If XFCE is installed, purge it to reclaim disk space and fully migrate to LXQt
if dpkg -l | grep -qE 'xfce4|xfwm4'; then
    echo "[*] Removing legacy XFCE4 packages to reclaim disk space..."
    export DEBIAN_FRONTEND=noninteractive
    apt-get purge -y xfce4 xfce4-* xfwm4 xfdesktop4 xfconf 2>/dev/null || true
    apt-get autoremove -y --purge 2>/dev/null || true
    rm -rf /etc/xdg/xfce4 /home/gamer/.config/xfce4 /root/.config/xfce4 2>/dev/null || true
fi

# 1. Update and install packages (including Papirus and Breeze icons)
echo "[*] Step 2/5: Installing base dependencies, LXQt & icon packs..."
export DEBIAN_FRONTEND=noninteractive
apt-get update -y
apt-get install -y --no-install-recommends \
    xvfb \
    lxqt-core \
    lxqt-theme-debian \
    papirus-icon-theme \
    breeze-icon-theme \
    openbox \
    obconf-qt \
    qterminal \
    pcmanfm-qt \
    xdotool \
    dbus-x11 \
    libturbojpeg0 \
    x11-xserver-utils \
    curl \
    procps \
    sudo \
    desktop-file-utils

# 2. Configure dedicated 'gamer' user
echo "[*] Step 3/5: Configuring 'gamer' user & LXQt desktop icons..."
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

# Pre-configure LXQt, PCManFM-Qt, and Openbox settings with Papirus icons
for u_home in /home/gamer /root; do
    mkdir -p "${u_home}/.config/lxqt" "${u_home}/.config/pcmanfm-qt/lxqt" "${u_home}/.config/openbox" "${u_home}/Desktop" 2>/dev/null || true

    cat << 'EOF' > "${u_home}/.config/lxqt/session.conf"
[General]
window_manager=openbox
leave_confirmation=false

[Environment]
GTK_CSD=0
GTK_OVERLAY_SCROLLING=0
EOF

    cat << 'EOF' > "${u_home}/.config/lxqt/lxqt.conf"
[General]
icon_theme=Papirus
theme=debian

[Qt]
style=Fusion
EOF

    cat << 'EOF' > "${u_home}/.config/pcmanfm-qt/lxqt/settings.conf"
[System]
IconThemeName=Papirus
FallbackIconThemeName=breeze

[Desktop]
WallpaperMode=stretch
BgColor=#1e222a
ShowHidden=false
EOF

    chown -R gamer:gamer "${u_home}/.config" "${u_home}/Desktop" 2>/dev/null || true
done

# Disable heavy background services (xscreensaver, powermanagement, at-spi) to save RAM
echo "NO_AT_SPI=1" >> /etc/environment
echo "NO_AT_BRIDGE=1" >> /etc/environment
for autostart_app in lxqt-xscreensaver-autostart.desktop xscreensaver.desktop at-spi-dbus-bus.desktop lxqt-powermanagement.desktop; do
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
JPEG_QUALITY=78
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
IP=$(hostname -I | awk '{print $1}')
[ -z "$IP" ] && IP="<CONTAINER_IP>"

echo ""
echo "======================================================"
echo "  🎉 Headless Gaming Lite (LXQt) is Ready!            "
echo "======================================================"
echo ""
echo "  🌐 Access your high-speed desktop in your browser:"
echo "     👉 http://${IP}:8080"
echo ""
echo "  ✨ Key Features:"
echo "     • 100% LXQt + Openbox + Full Papirus Icon Theme"
echo "     • Zero GPU or /dev/uinput passthroughs required!"
echo "     • Locked 60 FPS TurboJPEG ultra-low-latency streaming"
echo "     • Moonlight-grade keyboard lock & hotkey capture"
echo "     • Auto-collapsible top-right menu button"
echo ""
echo "  🔧 Manage service:"
echo "     systemctl status headless-lite"
echo "     journalctl -u headless-lite -f"
echo "======================================================"
