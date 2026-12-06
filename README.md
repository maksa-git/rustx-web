<div align="center">

# rustx-web

**Pure-Rust Linux desktop, custom X11 window manager (`rustx-wm`), and zero-passthrough TurboJPEG portal streamed straight to your browser.**

Zero Openbox · Zero XFCE/GTK Bloat · Zero Electron · No GPU passthrough · Proxmox VE Host & Container Installers

[![Distros](https://img.shields.io/badge/Debian%20%7C%20Ubuntu%20%7C%20Arch%20%7C%20Fedora%20%7C%20openSUSE%20%7C%20Alpine-Supported-0F172A?style=flat-square)](#quick-start)
[![Rust](https://img.shields.io/badge/Stack-Pure%20Rust%20(shell%20%2B%20wm%20%2B%20terminal%20%2B%20daemon)-3B82F6?style=flat-square)](#architecture)
[![Unprivileged LXC](https://img.shields.io/badge/Proxmox%20LXC-Unprivileged-10B981?style=flat-square)](#proxmox-ve-lxc-profile)
[![License: MIT](https://img.shields.io/badge/License-MIT-334155?style=flat-square)](LICENSE)

</div>

---

## Showcase

<div align="center">

![rustx-web desktop with rustx-terminal and RustX Settings About](docs/desktop-overview.jpg)

*100% pure-Rust `rustx-shell` + `rustx-wm` + `rustx-terminal` session inside a Debian 13 unprivileged LXC container at `2560x1440` (`~121 MiB` total container RAM used, zero GTK/XFCE/Openbox packages).*

![RustX Settings Appearance with 6 procedural aurora wallpapers](docs/settings-appearance.jpg)

*Built-in **RustX Settings** app, procedural Aurora Cobalt backdrop, frosted wallpaper-blended dock, and rounded titlebar controls — all rendered without an external X11 compositor.*

</div>

---

## Highlights

- **Built-in `rustx-wm` (Pure-Rust X11 WM)** — Replaces Openbox (~27 MB of packages eliminated) directly inside `rustx-shell`: centered spawns, per-app remembered resized dimensions, live edge-snap previews, 8-edge resize with synced cursors, active/inactive gradient titlebars, CSD `_NET_WM_MOVERESIZE` & `WM_CHANGE_STATE` (Firefox, Chrome, VS Code, GTK3/4), and EWMH/ICCCM compliance.
- **Custom `rustx-terminal` (Pure-Rust X11 Terminal)** — Replaces `xfce4-terminal` (eliminating 66 GTK3/VTE/XFCE/Wayland dependencies and ~96 MB of disk bloat): direct `/dev/ptmx` PTY, full VT100/xterm-256color/TrueColor `vte` state machine, embedded DejaVu Sans Mono Regular/Bold fonts, dirty-row incremental X11 rendering, X11 clipboard (`Ctrl+Shift+C/V`), 2000-line scrollback, and font zoom (`Ctrl+=`/`-`/`0`).
- **Obsidian Aurora Glass Desktop (`rustx-shell`)** — Floating top bar with RAM pill & minimized restore chip, wallpaper-blended frosted dock, `mtime`-cached launcher search, built-in **RustX Settings** (6 procedural radial-mesh wallpapers + live container specs), and event-driven POSIX `poll()` (`< 1%` idle CPU, lazy overlay buffers).
- **2-Gear TurboJPEG Browser Stream (`rustx-web-daemon`)** — MIT-SHM + XDamage dirty-rect capture, pinned 60 FPS active / 1 FPS idle heartbeat, zero-client CPU sleep, adaptive Wi-Fi JPEG quality scaling on congested links, compact 3–5 byte binary WebSocket input, and live XFixes browser cursor sync.
- **Frosted Glass Web Portal (`web-client`)** — Zero external JS dependencies; auto-hiding top-right control bar with monochrome icons, clipboard paste modal, FPS pointer-lock mode, and fullscreen keyboard capture.

---

## Quick Start

### Option 1 — Proxmox VE Host *(Fresh LXC via TUI Wizard)*

Run directly in the **Proxmox VE host shell** as `root`:

```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/pve-install.sh)"
```

- Interactive `whiptail` TUI asks for target storage disk, disk size, CPU cores, RAM, display resolution, and network (or pick **Default** for one-click smart values).
- Automatically enforces **unprivileged LXC + `nesting=1`**, uses a cached Debian 13/12 template (or downloads one via `pveam`), installs `rustx-web`, and writes the portal URL right into the container's Proxmox **Notes**.

### Option 2 — Inside an Existing Linux Container / VM

Run inside any **Debian**, **Ubuntu**, **Arch**, **Fedora**, **openSUSE**, or **Alpine** `x86_64` container as `root`:

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/install.sh | bash
```

*(On minimal Alpine containers without `curl`/`bash`, run `apk add curl bash` first.)*

Unattended install with custom resolution, port, FPS, and JPEG quality:

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/install.sh \
  | bash -s -- -y --res 1920x1080 --port 8080 --fps 60 --quality 78
```

### Connect

Open any browser and navigate to:

```text
http://<CONTAINER_IP>:8080
```

- **Default login:** `desk` / `rustx` for **Proxmox Host TUI installs** *(Proxmox requires >= 5-char passwords; customizable in the TUI)*, or `desk` / `desk` for standalone `install.sh` installs *(both with passwordless `sudo`)*.

---

## Shortcuts & Window Controls

| Action | Shortcut |
|---|---|
| Toggle App Launcher | `Super` (tap) or `Alt + Space` |
| Snap Window Left / Right | `Super + Left` / `Super + Right` *(or drag to screen edge)* |
| Maximize / Unmaximize | `Super + Up` / `Super + Down` *(or double-click titlebar)* |
| Move / Resize Any Window | `Alt + Left-Click Drag` / `Alt + Right-Click Drag` |
| Cycle Windows | `Alt + Tab` |
| Close Active Window | `Alt + F4` |
| Open Terminal | `Ctrl + Alt + T` |
| Terminal Copy / Paste / Zoom | `Ctrl+Shift+C` / `Ctrl+Shift+V` / `Ctrl + =/-/0` |
| Toggle Pointer Lock (FPS Mode) | `Ctrl + Alt + M` *(or browser top-right pill)* |

---

## Footprint (`2560x1440` on Debian 13 LXC)

| Component | Binary Size | Live RSS | Notes |
|---|---:|---:|---|
| `bin/rustx-shell` *(DE + `rustx-wm`)* | ~1.9 MB | ~23–25 MB | Static `musl` PIE binary, 0 external WM packages |
| `bin/rustx-terminal` *(PTY + VTE)* | ~1.4 MB | ~22 MB | Static `musl` PIE binary, 0 GTK/VTE dependencies |
| `bin/rustx-web-daemon` *(Stream + Input)* | ~2.8 MB | ~17 MB | Static `musl` PIE + static `libturbojpeg` |
| `Xvfb :0` + `dbus-daemon` | System | ~56 MB | Software X11 framebuffer (`-screen 0 2560x1440x24`) |

---

## Configuration & Management

<details>
<summary><strong>Configuration, Service Commands &amp; Proxmox LXC Profile</strong></summary>

### Configuration (`/etc/rustx-web/config.conf`)

```ini
DESKTOP="rustx-shell"
RESOLUTION="1920x1080"
DISPLAY_NUM=":0"
HTTP_PORT=8080
FPS_TARGET=60
JPEG_QUALITY=78
```

### Service Management

```bash
systemctl status rustx-web
systemctl restart rustx-web
journalctl -u rustx-web -f
```

*(Alpine OpenRC uses `rc-service rustx-web status|restart` and `/var/log/rustx-web.log`.)*

### Proxmox VE LXC Profile

Works on a factory-default unprivileged container with zero GPU/input device passthrough:

```ini
arch: amd64
cores: 2
features: nesting=1
memory: 1024
ostype: debian
unprivileged: 1
```

</details>

---

## Architecture

```text
rustx-web/
├── bin/
│   ├── rustx-shell          # Static x86_64 musl pure-Rust DE + rustx-wm + Settings
│   ├── rustx-terminal       # Static x86_64 musl pure-Rust X11/PTY/VTE terminal
│   └── rustx-web-daemon     # Static x86_64 musl XShm + XDamage + SIMD TurboJPEG server
├── daemon/                  # Axum WebSocket server, XDamage capture & binary XTest input
├── shell/                   # Desktop shell, canvas renderer, settings app & rustx-wm
├── terminal/                # Pure-Rust X11 terminal emulator (/dev/ptmx + vte + fontdue)
├── web-client/              # Zero-dependency HTML/CSS/JS browser portal
├── docs/                    # Showcase screenshots
├── install.sh               # Existing container installer (apt, pacman, dnf, zypper, apk)
├── pve-install.sh           # Proxmox VE host TUI LXC provisioner
└── LICENSE
```

---

## License

MIT
