# 🚀 Headless Gaming Lite

> **Ultra-Low Latency, Browser-Only Headless Linux Desktop for Unprivileged LXC & Containers**  
> *Zero GPU Passthrough • Zero `/dev/uinput` • Zero Sunshine/Moonlight • 100% Unprivileged Container Friendly*

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Stream: 60 FPS TurboJPEG](https://img.shields.io/badge/Stream-60%20FPS%20TurboJPEG-success.svg)](#)
[![No Passthrough](https://img.shields.io/badge/Passthrough-None%20Required-brightgreen.svg)](#)

---

## 🌟 Overview

**Headless Gaming Lite** gives you a responsive, full-featured Linux desktop accessible directly in any web browser without needing Moonlight, Sunshine, or GPU passthrough.

It runs in standard, unprivileged Debian 12 / 13 containers (LXC, Docker, Proxmox VE) with **factory-default container profiles**—no custom kernel modules, no `/dev/dri` passthrough, and no `/dev/uinput` permissions required.

---

## ✨ Key Capabilities

* 🌐 **100% In-Browser Access**: Open `http://<CONTAINER_IP>:8080` in Chrome, Safari, Firefox, Edge, iPad, or Android. No client apps, plugins, or Moonlight pairing needed.
* ⚡ **High-Speed Rust Streaming Daemon**:
  * Direct X11 Shared Memory (`XShm`) screen grabbing.
  * SIMD-accelerated **TurboJPEG** compression for locked 60 FPS streaming with minimal CPU overhead.
  * Direct `XTest` input injection with zero input lag and automatic modifier key unsticking.
* 🛡️ **True Unprivileged Container Support**:
  * Runs in standard Proxmox unprivileged LXC (`unprivileged: 1`).
  * Requires zero hardware passthroughs and zero cgroup device whitelists.
* 📋 **Modern Web Client**:
  * Full keyboard and mouse capture with Pointer Lock API.
  * Dedicated top-right collapsible toolbar.
  * Clipboard modal for bidirectional text copy/pasting.
  * F11 fullscreen toggle.

---

## 🎨 Choose Your Desktop Flavor

| Flavor | Directory | Base Memory | Description |
|---|---|---|---|
| **XFCE4** *(Default)* | `lite-xfce/` | ~120 MB | Full classic desktop with panel, file manager, terminal, and low-RAM tuning. |
| **IceWM** | `lite-icewm/` | ~35 MB | Featherweight Nordic-Dark theme, Inter typography, and Rofi spotlight launcher (`Super+Space`). |
| **LXQt** | `lite-lxqt/` | ~85 MB | Modern Qt desktop paired with Openbox window manager and Papirus icons. |
| **KDE Plasma** | `lite-kde/` | ~250 MB | Minimal KDE Plasma 6 + KWin with compositing disabled for pure CPU rendering. |

---

## 🚀 1-Minute Quick Start

### Option A: Clone & Run Master Installer

```bash
git clone https://github.com/maksa-git/headless-gaming-lite.git /opt/headless-gaming-lite
cd /opt/headless-gaming-lite
sudo ./install.sh
```

You can also pass your preferred flavor directly:
```bash
sudo ./install.sh xfce       # XFCE4 Edition
sudo ./install.sh icewm      # Ultra-light IceWM Edition
sudo ./install.sh lxqt       # LXQt + Openbox Edition
sudo ./install.sh kde        # Minimal KDE Plasma 6 Edition
```

### Option B: Standalone Edition Install

Each edition can be installed directly from its respective directory:
```bash
cd lite-xfce && sudo ./install.sh
# OR
cd lite-icewm && sudo ./install.sh
```

---

## 🌐 Connecting to Your Desktop

Once installed, navigate in any browser to:
```
http://<CONTAINER_IP>:8080
```

* **Default User**: `gamer` (password: `gamer`, passwordless `sudo` enabled)
* **Default Display**: `:0` (1920x1080 @ 60 Hz)
* **Fullscreen**: Press `F11` or click the Fullscreen icon in the top toolbar.
* **Clipboard**: Click the Clipboard icon in the top toolbar to paste text into your headless session.

---

## ⚙️ Service Management

The stream runs under systemd as `headless-lite`:

```bash
# Check status
systemctl status headless-lite

# View live streaming logs
journalctl -u headless-lite -f

# Restart session
systemctl restart headless-lite
```

Configuration file: `/etc/headless-gaming/headless.conf`
```conf
DISPLAY_NUM=":0"
HTTP_PORT=8080
FPS_TARGET=60
JPEG_QUALITY=75
```

---

## 📦 Proxmox VE LXC Notes

No special configurations needed! A completely standard unprivileged container template works out-of-the-box:

```conf
# /etc/pve/lxc/<ID>.conf
arch: amd64
cores: 4
features: nesting=1
memory: 2048
ostype: debian
unprivileged: 1
```

---

## 📄 License

MIT License. Designed and maintained for lightweight headless cloud and homelab workstations.
