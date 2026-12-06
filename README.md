<div align="center">

# rustx-web

**Zero-passthrough X11 desktop & terminal streamed straight to your browser in Rust.**

No GPU passthrough · No `/dev/uinput` · No client app · Single curl installer

[![Distros](https://img.shields.io/badge/Debian%20%7C%20Ubuntu%20%7C%20Arch-Supported-222222?style=flat-square)](#quick-start)
[![Rust](https://img.shields.io/badge/Engine-Rust%20XShm%20%2B%20TurboJPEG-DE5833?style=flat-square)](#architecture)
[![Unprivileged LXC](https://img.shields.io/badge/Proxmox%20LXC-Unprivileged-1f6feb?style=flat-square)](#)
[![License: MIT](https://img.shields.io/badge/License-MIT-444444?style=flat-square)](LICENSE)

</div>

---

## Quick Start

Run inside any **Debian**, **Ubuntu**, or **Arch Linux** container as `root`:

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/headless-gaming-lite/main/install.sh | bash
```

The installer interactively asks you to pick:
1. **Environment** — `XFCE4`, `GNOME`, `KDE Plasma`, or `Terminal`
2. **Resolution** — preset (`1920x1080`, `1280x720`, `1366x768`, `2560x1440`) or any custom `WIDTHxHEIGHT`

Or pass flags directly for unattended installs:

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/headless-gaming-lite/main/install.sh \
  | bash -s -- --de xfce --res 1920x1080 --port 8080
```

> **Private repo?** Export `GITHUB_TOKEN="<token>"` and add `-H "Authorization: token $GITHUB_TOKEN"` to `curl`.

---

## Environments

| Variant | Flag | Idle RAM | CPU | Description |
|---|---|---:|---|---|
| **Terminal** | `term` | ~35 MB | Minimal | Fullscreen dark terminal only, auto-respawns on exit |
| **XFCE4** *(default)* | `xfce` | ~135 MB | Low | Classic desktop with compositing disabled |
| **GNOME** | `gnome` | ~320 MB | Medium | Minimal GNOME Shell on `llvmpipe`, dark theme, animations off |
| **KDE Plasma** | `kde` | ~580 MB | Low–Medium | Minimal Plasma + KWin, compositing & Baloo disabled |

---

## Connect

Open any browser and go to the URL printed at the end of installation:

```text
http://<CONTAINER_IP>:8080
```

- **Default login:** `desk` / `desk` *(passwordless `sudo`)*
- **Controls:** `F11` fullscreen, top-right collapsible bar for clipboard & pointer lock

---

<details>
<summary><strong>Configuration, Service &amp; Proxmox LXC</strong></summary>

### Configuration (`/etc/rustx-web/config.conf`)

Change resolution, port, desktop, FPS, or quality anytime, then restart:

```ini
DESKTOP="xfce"
RESOLUTION="1920x1080"
DISPLAY_NUM=":0"
HTTP_PORT=8080
FPS_TARGET=60
JPEG_QUALITY=78
```

### Systemd Service

```bash
systemctl status rustx-web
systemctl restart rustx-web
journalctl -u rustx-web -f
```

### Proxmox VE LXC Profile

Works on a factory-default unprivileged container—no device passthrough or cgroup edits required:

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
rustx-web/
├── bin/
│   └── rustx-web-daemon   # Precompiled Rust XShm + SIMD TurboJPEG server
├── daemon/                # Rust server source (Axum + WebSockets + XTest)
├── web-client/            # Zero-dependency HTML/JS browser client
├── install.sh             # Unified Debian / Ubuntu / Arch interactive installer
└── LICENSE
```

---

## License

MIT
