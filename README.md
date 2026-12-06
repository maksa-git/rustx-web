<div align="center">

# Headless Gaming Lite

**Minimal, browser-only Linux desktop for unprivileged Debian LXC containers.**

No GPU passthrough · No `/dev/uinput` · No client app required

[![Debian 12/13](https://img.shields.io/badge/Debian-12%20%2F%2013-A81D33?style=flat-square)](https://www.debian.org/)
[![Unprivileged LXC](https://img.shields.io/badge/Proxmox%20LXC-Unprivileged-222222?style=flat-square)](https://www.proxmox.com/)
[![Stream](https://img.shields.io/badge/Stream-60%20FPS%20TurboJPEG-1f6feb?style=flat-square)](#)
[![License: MIT](https://img.shields.io/badge/License-MIT-444444?style=flat-square)](LICENSE)

</div>

---

## Editions

Choose one of three pre-tuned desktop editions. All run on `Xvfb` + a Rust `XShm`/TurboJPEG streaming daemon and open directly in any browser at `http://<CONTAINER_IP>:8080`.

| Edition | Flag | RAM *(idle)* | CPU | Highlights |
|---|---|---:|---|---|
| **XFCE4** *(default)* | `xfce` | ~135 MB | Low | Classic desktop, compositing disabled, lowest footprint |
| **GNOME 48** | `gnome` | ~320 MB | Medium | Minimal GNOME Shell on `llvmpipe`, dark mode, animations off |
| **KDE Plasma 6** | `kde` | ~580 MB | Low–Medium | Minimal Plasma 6 + KWin, compositing & Baloo disabled |

---

## Quick Start

Run inside a fresh, unprivileged Debian 12 or 13 container as `root`:

### From GitHub

```bash
# Public repo (or export GITHUB_TOKEN="..." if private)
curl -fsSL https://raw.githubusercontent.com/maksa-git/headless-gaming-lite/main/quick-install.sh \
  | bash -s -- xfce
```

Replace `xfce` with `gnome` or `kde`.

### From Clone

```bash
git clone git@github.com:maksa-git/headless-gaming-lite.git
cd headless-gaming-lite
./install.sh [xfce|gnome|kde]
```

### From Local LAN Server

```bash
curl -fsSL http://192.168.1.41:8000/setup.sh | bash -s -- [xfce|gnome|kde]
```

---

## Connect

Open your browser and go to:

```text
http://<CONTAINER_IP>:8080
```

- **Login:** `gamer` / `gamer` *(passwordless `sudo` enabled)*
- **Display:** `:0` (`1920x1080` @ 60 FPS)
- **Controls:** `F11` for fullscreen, top-right collapsible bar for clipboard & pointer lock

---

<details>
<summary><strong>Configuration, Services &amp; Proxmox LXC</strong></summary>

### Stream Config (`/etc/headless-gaming/headless.conf`)

```ini
DISPLAY_NUM=":0"
HTTP_PORT=8080
FPS_TARGET=60
JPEG_QUALITY=78
```

### Systemd Services

| Edition | Service Name |
|---|---|
| XFCE4 | `headless-lite` |
| GNOME 48 | `headless-lite-gnome` |
| KDE Plasma 6 | `headless-lite-kde` |

```bash
systemctl status headless-lite
journalctl -u headless-lite -f
systemctl restart headless-lite
```

### Proxmox VE LXC Profile

Works on a factory-default unprivileged Debian LXC template—no device passthroughs or cgroup edits needed:

```ini
arch: amd64
cores: 4
features: nesting=1
memory: 2048
ostype: debian
unprivileged: 1
```

</details>

---

## Architecture

```text
headless-gaming-lite/
├── daemon/       # Rust XShm + TurboJPEG streaming server
├── web-client/   # Zero-dependency HTML/JS browser client
├── lite-xfce/    # XFCE4 edition installer & session
├── lite-gnome/   # GNOME 48 edition installer & session
├── lite-kde/     # KDE Plasma 6 edition installer & session
├── serve/        # Pre-packaged LAN bootstrap bundles
├── install.sh    # Interactive / CLI multi-edition installer
└── quick-install.sh
```

---

## License

MIT
