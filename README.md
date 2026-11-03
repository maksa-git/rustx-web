# ⚡ headless-gaming

A lightweight, zero-bloat, scriptable headless gaming environment designed specifically for **Proxmox VE LXC containers** and **AMD / Intel GPUs**.

Combines a **featherweight, zero-GPU web viewer** for management and 2FA with a **pre-configured, persistent Sunshine Moonlight server** for ultra-low latency, full-GPU gaming.

---

## 🌟 Key Features

* **Dual-Tier Stream Architecture**:
  * **Web Desktop (`:8080`)**: Zero GPU overhead, pure CPU fast integer SIMD streaming. Perfect for first-time Steam setup, 2FA logins, game installs, and desktop management.
  * **Sunshine Moonlight (`:47990`)**: Fully hardware-accelerated (VA-API / VCE) low-latency stream with gamepad rumble, HDR, and 60–120+ FPS.
* **Rock-Solid Mouse Capture (XFCE4 over X11)**: Solves Sway/Wayland pointer drift and camera spinning bugs for all Proton, Wine, and native titles.
* **Persistent Services**: Supervised independently by systemd (`headless-xorg`, `headless-xfce`, `headless-gaming`, `sunshine`).
* **Hardware Virtual Gamepad**: Emulates a Microsoft Xbox 360 controller via Linux `/dev/uinput`, recognized natively by Steam and all games.
* **PipeWire Audio Subsystem**: High-fidelity, low-latency audio capture with modern virtual audio sinks.
* **1-Click Scriptable Install**: Minimal Debian base with under 1 MB package bundle.

---

## 🚀 Quick Start (Inside Fresh Container)

```bash
git clone https://github.com/your-username/headless-gaming.git /opt/headless-gaming
cd /opt/headless-gaming
sudo ./install.sh
```

Or deploy from local network:
```bash
curl -fsSL http://<HOST_IP>:8000/setup.sh | bash
```

---

## 🖥️ Proxmox Host Configuration (LXC Passthrough)

Add the following to `/etc/pve/lxc/<CONTAINER_ID>.conf` on your Proxmox host:

```conf
# Allow GPU & uinput devices
lxc.cgroup2.devices.allow: c 226:* rwm
lxc.cgroup2.devices.allow: c 10:223 rwm

# Bind-mount device nodes
lxc.mount.entry: /dev/dri dev/dri none bind,optional,create=dir
lxc.mount.entry: /dev/uinput dev/uinput none bind,optional,create=file
```

Ensure permissions on the host:
```bash
chmod 666 /dev/uinput
chmod 666 /dev/dri/*
```

---

## 🎮 Ports & Endpoints

| Port | Service | Purpose |
| :--- | :--- | :--- |
| **`8080`** | Web Desktop | Browser-based desktop for Steam login, 2FA, settings |
| **`47990`** | Sunshine Web UI | Pairing Moonlight clients, encoder settings |
| **`47984-48010`** | Sunshine Streaming | Moonlight video, audio, and gamepad traffic |

---

## ⚙️ Service Control

All components run as systemd services under user `gamer`:

```bash
# Check statuses
systemctl status headless-xorg headless-xfce headless-gaming sunshine

# Restart session
systemctl restart headless-xorg headless-xfce sunshine
```

---

## 📂 Project Architecture

```
headless-gaming/
├── install.sh                  # One-click Debian LXC installer
├── pve-lxc-config.example      # Snippet for Proxmox host /etc/pve/lxc/<id>.conf
├── config/
│   ├── headless.conf           # Resolution, Refresh rate, User, Port
│   ├── xorg.conf               # Headless GPU-accelerated X11 dummy setup
│   └── sunshine.conf           # Pre-configured Sunshine VA-API settings
├── systemd/
│   ├── headless-xorg.service   # Xorg dummy display server
│   ├── headless-xfce.service   # Minimal XFCE4 desktop session
│   ├── headless-gaming.service # Web desktop streaming daemon
│   └── sunshine.service        # Persistent Sunshine Moonlight host
├── daemon/                     # Rust web streaming daemon (<2MB binary)
│   ├── Cargo.toml
│   └── src/
│       ├── main.rs             # Axum HTTP & WebSocket orchestrator
│       ├── capture.rs          # X11 framebuffer grabber
│       ├── turbo.rs            # SIMD Fast-DCT TurboJPEG compressor
│       └── input.rs            # /dev/uinput virtual Xbox 360 controller
└── web-client/                 # Zero-slop minimal HTML5 player
    ├── index.html
    ├── style.css
    └── player.js
```
