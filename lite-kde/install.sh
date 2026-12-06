#!/usr/bin/env bash
set -e

# ==============================================================================
# headless-gaming-lite-kde: Minimal KDE Plasma Headless Desktop Installer
# Zero GPU Passthrough • Zero /dev/uinput • 100% Container Friendly (LXC/Docker)
# Optimized for Headless: Compositing disabled for CPU efficiency, Baloo disabled
# ==============================================================================

if [ "$(id -u)" -ne 0 ]; then
    echo "[-] Error: This installation script must be run as root."
    exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

echo "======================================================"
echo "  🚀 Installing Headless Gaming Lite (Minimal KDE)    "
echo "  (Xvfb + Plasma 6 + KWin + Dolphin + TurboJPEG 60)   "
echo "======================================================"

# 0. Stop & disable conflicting services and sessions
echo "[*] Step 1/5: Preparing environment..."
for svc in headless-lite headless-lite-kde headless-lite-gnome headless-gaming; do
    systemctl stop "$svc" 2>/dev/null || true
    systemctl disable "$svc" 2>/dev/null || true
done

# Exact process kill (avoids self-matching)
for proc in startplasma-x11 kwin_x11 plasmashell gnome-shell gnome-session startxfce4 xfwm4 xfce4-session headless-gaming-daemon Xvfb; do
    pkill -9 -x "$proc" 2>/dev/null || true
done

# 1. Update and install packages
echo "[*] Step 2/5: Installing base packages, Minimal KDE Plasma & KWin..."
export DEBIAN_FRONTEND=noninteractive
apt-get update -y
apt-get install -y --no-install-recommends \
    xvfb \
    plasma-desktop \
    kwin-x11 \
    konsole \
    dolphin \
    firefox-esr \
    breeze-icon-theme \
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

# 3. Pre-configure low-CPU Headless settings (disable baloo indexing, screen lock & compositing)
echo "[*] Step 4/5: Pre-configuring performance settings..."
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

# 4. Install streaming daemon and session binaries
install -m 755 "${SCRIPT_DIR}/bin/headless-gaming-daemon" /usr/local/bin/headless-gaming-daemon
install -m 755 "${SCRIPT_DIR}/scripts/headless-lite-kde-session" /usr/local/bin/headless-lite-kde-session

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
install -m 644 "${SCRIPT_DIR}/systemd/headless-lite-kde.service" /etc/systemd/system/headless-lite-kde.service

# Clean apt caches to save space
apt-get clean 2>/dev/null || true
rm -rf /var/lib/apt/lists/* 2>/dev/null || true

# Prepare X11 socket
mkdir -p /tmp/.X11-unix
chmod 1777 /tmp/.X11-unix
rm -f /tmp/.X0-lock /tmp/.X11-unix/X0 2>/dev/null || true

systemctl daemon-reload
systemctl enable headless-lite-kde
systemctl restart headless-lite-kde

IP=$(hostname -I | awk '{print $1}')
[ -z "$IP" ] && IP="<CONTAINER_IP>"

echo ""
echo "======================================================"
echo "  🎉 Headless Gaming Lite (Minimal KDE) is Ready!     "
echo "======================================================"
echo ""
echo "  🌐 Access your high-speed desktop in your browser:"
echo "     👉 http://${IP}:8080"
echo ""
echo "  ✨ Key Highlights:"
echo "     • Minimal KDE Plasma 6 + KWin (No bloat, no akonadi)"
echo "     • Dolphin file manager & Konsole terminal emulator"
echo "     • Zero GPU or /dev/uinput passthroughs required!"
echo "     • Software-optimized: Baloo indexing & compositing disabled"
echo "     • Locked 60 FPS TurboJPEG ultra-low-latency streaming"
echo "     • Moonlight Keyboard Lock API & auto-collapsible top bar"
echo ""
echo "  🔧 Manage service:"
echo "     systemctl status headless-lite-kde"
echo "     journalctl -u headless-lite-kde -f"
echo "======================================================"
