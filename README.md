# ⚡ headless-gaming

A lightweight, zero-bloat, scriptable headless gaming environment designed specifically for **Proxmox VE LXC containers** and **AMD / Intel GPUs**.

No NVIDIA driver-version hell, no broken Sway mouse confinement bugs, and no multi-GB bloated images. Just pure Mesa, standard X11/XFCE4, and a high-performance **Rust streaming daemon** running directly in your web browser.

---

## 🌟 Key Features

* **Browser-Native Low Latency**: Access your gaming session instantly by navigating to `http://<container-ip>:8080`. No client installation required!
* **Fixed Mouse Capture (XFCE4 + X11)**: Solves the infamous Sway/Wayland cursor drift and camera spin bugs. 25 years of proven X11 mouse grabbing compatibility for all Proton, Wine, and native titles.
* **Native Virtual Gamepad (/dev/uinput)**: Plug any controller into your client device (phone, laptop, Steam Deck); the browser streams it to a virtual hardware-level **Microsoft Xbox 360 controller**, auto-recognized by Steam and all games.
* **Zero-Bloat Minimal Stack**: Uses minimal core XFCE4, taking only ~150MB of RAM at idle.
* **Hardware Video Acceleration**: Native AMD VCN and Intel QuickSync / VA-API acceleration via upstream Linux Mesa drivers.
* **PipeWire Audio Subsystem**: High-fidelity, low-latency audio capture with modern virtual audio sinks.
* **One-Click Scriptable Install**: A single idempotent bash script turns a blank Debian container into a ready-to-play cloud rig.

---

## 🚀 Quick Start (Inside Container)

On a fresh Debian 12 / 13 container:

```bash
git clone https://github.com/your-username/headless-gaming.git /opt/headless-gaming
cd /opt/headless-gaming
sudo ./install.sh
```

Then open your browser at:
```
http://<CONTAINER_IP>:8080
```

---

## 🖥️ Proxmox Host Configuration (LXC Passthrough)

To pass your AMD or Intel GPU and `/dev/uinput` from your Proxmox host into the LXC container, add the following lines to `/etc/pve/lxc/<CONTAINER_ID>.conf`:

```conf
# Allow GPU & uinput devices
lxc.cgroup2.devices.allow: c 226:* rwm
lxc.cgroup2.devices.allow: c 10:223 rwm

# Bind-mount device nodes
lxc.mount.entry: /dev/dri dev/dri none bind,optional,create=dir
lxc.mount.entry: /dev/uinput dev/uinput none bind,optional,create=file
```

Make sure the host has permissions:
```bash
chmod 666 /dev/uinput
chmod 666 /dev/dri/*
```

---

## ⚙️ Configuration

Settings can be customized in `/etc/headless-gaming/headless.conf`:

```ini
# Display Settings
DISPLAY_NUM=":0"
SCREEN_WIDTH=1920
SCREEN_HEIGHT=1080
REFRESH_RATE=60

# Web Streamer Settings
HTTP_PORT=8080
FPS_TARGET=60
JPEG_QUALITY=80

# User session
GAMING_USER="gamer"
```

---

## 🎮 Services Management

Control the stack via systemd:

```bash
# Check status
systemctl status headless-x11
systemctl status headless-gaming

# Restart session
systemctl restart headless-x11
systemctl restart headless-gaming
```

---

## 📂 Project Architecture

```
headless-gaming/
├── install.sh                  # One-click Debian LXC setup script
├── pve-lxc-config.example      # Snippet for Proxmox host /etc/pve/lxc/<id>.conf
├── config/
│   ├── headless.conf           # Resolution, Refresh rate, User, Port
│   └── xorg.conf               # Headless GPU-accelerated X11 layout
├── systemd/
│   ├── headless-gaming.service # Master streaming daemon service
│   └── headless-x11.service    # Virtual Xorg + XFCE4 session service
├── daemon/                     # Rust streaming daemon
│   ├── src/
│   │   ├── main.rs             # Daemon orchestrator, Axum server & WS
│   │   ├── capture.rs          # Fast X11 framebuffer capture
│   │   └── input.rs            # /dev/uinput Xbox 360 pad + XTest mouse/keys
├── web-client/                 # Vanilla HTML5 + Canvas Web player
│   ├── index.html
│   ├── style.css
│   └── player.js
└── scripts/
    └── headless-init-display   # Display initialization helper
```
