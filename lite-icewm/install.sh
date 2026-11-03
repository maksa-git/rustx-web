#!/usr/bin/env bash
set -e

# ==============================================================================
# headless-gaming-lite-icewm: Modernized IceWM Headless Desktop Installer
# Ultra-Low Overhead (~35MB RAM) • Modern Nordic Dark Theme • Rofi Spotlight
# Zero GPU Passthrough • Zero /dev/uinput • 100% Container Friendly (LXC/Docker)
# ==============================================================================

if [ "$(id -u)" -ne 0 ]; then
    echo "[-] Error: This installation script must be run as root."
    exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

echo "======================================================"
echo "  🚀 Installing Headless Gaming Lite (Modern IceWM)   "
echo "  (~35MB RAM • Nordic Dark • Rofi • TurboJPEG 60 FPS) "
echo "======================================================"

# 0. Stop conflicting services and sessions
echo "[*] Step 1/5: Preparing environment..."
systemctl stop headless-lite 2>/dev/null || true
systemctl stop headless-lite-icewm 2>/dev/null || true

# Kill exact process names only (avoid self-match)
for proc in icewm icewmbg icewm-session startxfce4 xfwm4 xfce4-session lxqt-session headless-gaming-daemon Xvfb; do
    pkill -9 -x "$proc" 2>/dev/null || true
done

# 1. Update and install packages
echo "[*] Step 2/5: Installing base packages, IceWM, Rofi & fonts..."
export DEBIAN_FRONTEND=noninteractive
apt-get update -y
apt-get install -y --no-install-recommends \
    xvfb \
    icewm \
    icewm-common \
    pcmanfm \
    lxterminal \
    rofi \
    papirus-icon-theme \
    fonts-inter \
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

# 3. Deploy Modern Nordic-Dark Theme & Configurations
echo "[*] Step 4/5: Deploying Nordic-Dark theme and modern configurations..."

# System-wide theme installation
mkdir -p /usr/share/icewm/themes/Nordic-Dark
cp -r "${SCRIPT_DIR}/themes/Nordic-Dark/"* /usr/share/icewm/themes/Nordic-Dark/

for u_home in /home/gamer /root; do
    mkdir -p "${u_home}/.icewm/themes/Nordic-Dark" "${u_home}/.config/rofi" "${u_home}/Desktop" 2>/dev/null || true

    # Copy user configs
    cp "${SCRIPT_DIR}/config/preferences" "${u_home}/.icewm/preferences"
    cp "${SCRIPT_DIR}/config/toolbar" "${u_home}/.icewm/toolbar"
    cp "${SCRIPT_DIR}/config/menu" "${u_home}/.icewm/menu"
    cp "${SCRIPT_DIR}/config/keys" "${u_home}/.icewm/keys"
    cp "${SCRIPT_DIR}/config/theme" "${u_home}/.icewm/theme"
    cp -r "${SCRIPT_DIR}/themes/Nordic-Dark/"* "${u_home}/.icewm/themes/Nordic-Dark/"
    cp "${SCRIPT_DIR}/rofi/config.rasi" "${u_home}/.config/rofi/config.rasi"

    # Preconfigure pcmanfm desktop background
    mkdir -p "${u_home}/.config/pcmanfm/default"
    cat << 'EOF' > "${u_home}/.config/pcmanfm/default/pcmanfm.conf"
[ui]
always_show_tabs=0
max_thumbnail_file_size=2048

[volume]
mount_on_startup=1
mount_removable=1
autorun=1
EOF

    cat << 'EOF' > "${u_home}/.config/pcmanfm/default/desktop-items-0.conf"
[*]
wallpaper_mode=stretch
wallpaper=
desktop_bg=#1a1b26
desktop_fg=#c0caf5
desktop_shadow=#16161e
desktop_font=Inter 10
show_wm_menu=0
sort_by=2
sort_type=0
show_documents=0
show_trash=1
show_mounts=0
EOF

    chown -R gamer:gamer "${u_home}/.icewm" "${u_home}/.config" "${u_home}/Desktop" 2>/dev/null || true
done

# 4. Install streaming daemon and session binaries
install -m 755 "${SCRIPT_DIR}/bin/headless-gaming-daemon" /usr/local/bin/headless-gaming-daemon
install -m 755 "${SCRIPT_DIR}/scripts/headless-lite-icewm-session" /usr/local/bin/headless-lite-icewm-session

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
install -m 644 "${SCRIPT_DIR}/systemd/headless-lite-icewm.service" /etc/systemd/system/headless-lite-icewm.service

# Clean apt caches to save space
apt-get clean 2>/dev/null || true
rm -rf /var/lib/apt/lists/* 2>/dev/null || true

# Prepare X11 socket
mkdir -p /tmp/.X11-unix
chmod 1777 /tmp/.X11-unix
rm -f /tmp/.X0-lock /tmp/.X11-unix/X0 2>/dev/null || true

systemctl daemon-reload
systemctl enable headless-lite-icewm
systemctl restart headless-lite-icewm

IP=$(hostname -I | awk '{print $1}')
[ -z "$IP" ] && IP="<CONTAINER_IP>"

echo ""
echo "======================================================"
echo "  🎉 Headless Gaming Lite (Modern IceWM) is Ready!    "
echo "======================================================"
echo ""
echo "  🌐 Access your high-speed desktop in your browser:"
echo "     👉 http://${IP}:8080"
echo ""
echo "  ✨ Key Highlights:"
echo "     • Extreme Low Footprint: Runs in only ~35MB RAM!"
echo "     • Nordic-Dark Modern Flat Theme with smooth titlebars"
echo "     • Rofi Spotlight Search: Press Super or click Search"
echo "     • QuickLaunch Dock: Terminal, Files, Search on taskbar"
echo "     • Locked 60 FPS TurboJPEG ultra-low-latency streaming"
echo "     • Moonlight Keyboard Lock API & auto-collapsible top bar"
echo ""
echo "  🔧 Manage service:"
echo "     systemctl status headless-lite-icewm"
echo "     journalctl -u headless-lite-icewm -f"
echo "======================================================"
