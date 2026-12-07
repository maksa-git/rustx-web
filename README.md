<div align="center">

# rustx-web

**Pure-Rust Linux desktop, custom X11 window manager (`rustx-wm`), bulk 95-app Store (`rustx-store`), lightweight terminal (`rustx-terminal`), and TurboJPEG web portal streamed straight to your browser.**

Zero Openbox · Zero XFCE/GTK Bloat · Zero VNC/Electron · 4 Static `musl` Binaries (`13.1 MB` Total, `x86_64` + `aarch64`) · Proxmox LXC & Docker

[![Website](https://img.shields.io/badge/Website-GitHub%20Pages-3B82F6?style=flat-square)](https://maksa-git.github.io/rustx-web/)
[![Distros](https://img.shields.io/badge/Debian%20%7C%20Ubuntu%20%7C%20Arch%20%7C%20Fedora%20%7C%20openSUSE%20%7C%20Alpine-Supported-0F172A?style=flat-square)](#quick-start)
[![RustX Store](https://img.shields.io/badge/RustX%20Store-95%20Apps%20%C2%B7%204%20Bundles-10B981?style=flat-square)](#rustx-store)
[![Unprivileged LXC](https://img.shields.io/badge/Proxmox%20LXC-Unprivileged-059669?style=flat-square)](#proxmox-ve-lxc-profile)
[![License: MIT](https://img.shields.io/badge/License-MIT-334155?style=flat-square)](LICENSE)

</div>

---

## Showcase

<div align="center">

![rustx-web desktop with fastfetch and Obsidian Aurora shell](docs/desktop-overview.jpg)

*Pure-Rust `rustx-shell` + `rustx-wm` + `rustx-terminal` running `fastfetch` (`Locale: C.UTF-8`) at `2560x1440` (`125%` scale) inside an unprivileged Debian 13 Proxmox LXC (`~130 MB` container RAM used, zero GTK/XFCE/Openbox packages).*

![RustX Store with 95 curated apps, Updates tab, and 1-click bundles](docs/rustx-store.jpg)

***RustX Store (`rustx-store`)** — 95 curated apps across 9 curated categories + `Installed` (with package version & MB size), `APT Search`, `Updates`, and 4 one-click starter bundles with desktop toast alerts and automatic `--no-sandbox` LXC wrapper patching.*

![rustx-terminal running btop with procedural Braille graphs](docs/terminal-btop.jpg)

***`rustx-terminal` running `btop++`** — Pixel-exact procedural Unicode Braille graphs (`U+2800..U+28FF`), rounded Box Drawing (`╭─╮│╰─╯`), synchronized output (`?2026`), SGR mouse tracking (`?1006`), drag-to-copy, middle-click paste, and right-click context menu.*

![RustX Settings Display and XRandR Live Scaling](docs/settings-display.jpg)

***RustX Settings (`Display`)** — Live `100%`–`200%` HiDPI scaling (`Xft.dpi` + root `RESOURCE_MANAGER` live propagation) and live XRandR virtual resolution switching (`720p` to `4K`) without restarting running apps.*

![RustX Settings Appearance and Custom Wallpapers](docs/settings-appearance.jpg)

***RustX Settings (`Appearance`)** — 6 procedural aurora radial-mesh wallpapers plus custom PNG/JPG wallpaper picker (`~/Pictures` / `~/Downloads`), Keyboard layout switcher (12 X11 keymaps), and About System updater.*

</div>

---

## Highlights

- **Pure Mouse-First Desktop (`Zero Key Combos`, Zero Touch Mode)** — Every window manager, shell, terminal, and web-portal action works directly with mouse clicks, titlebar controls, edge/corner dragging, and context menus — zero global hotkeys intercept your browser or remote apps.
- **RustX Store (`rustx-store`, 3.3 MB, 0 MB idle RAM)** — Standalone pure-Rust X11 bulk App Store backed by [`catalog.json`](catalog.json) with 115 embedded SVG/PNG app icons rendered via pure-Rust `resvg` + `png`:
  - **95 curated apps across 9 app categories** + **Installed** (displaying exact installed version & MB footprint), **APT Search**, and **System Updates** (`apt list --upgradable`, **Check Updates**, **Queue All Updates**).
  - **4 one-click starter bundles** (`Daily Essentials`, `Dev Workstation`, `Sysadmin Pack`, `Creative Studio`), multi-select batched installs, automatic `--no-sandbox` LXC wrapper patching, live log drawer, **Launch** / **Remove** buttons, and native desktop toast notifications on install/upgrade/removal.
- **Built-in `rustx-wm`, Shell, Notifications & Settings (`rustx-shell`, 3.2 MB)** — Pure-Rust X11 window manager and desktop environment:
  - **Top Panel** (`Activities` visual window switcher, **4 virtual workspaces** `1`–`4` with live occupied dots, centered Clock Calendar popup, RAM telemetry badge, quick `>_ Term` / `Apps` buttons, right-side **Power & Session Menu**).
  - **Solid Bottom Taskbar** with dynamic running/pinned grouping, persistent pinning (`~/.config/rustx-shell/pinned.conf`), and dock right-click context menus.
  - **7-Zone Quarter / Half / Max Drag Snapping** (48 px corner quarter snaps + left/right half + top maximize), titlebar right-click actions menu (`Move to Workspace 1–4`, `Maximize`, `Minimize`, `Always on Top`, `Close`), work-area clamping, and 8-edge window resize.
  - **Native Toast Daemon** (`org.freedesktop.Notifications` D-Bus + `/tmp/rustx-notify.sock`) rendering stacked top-right notifications.
  - **4-Tab RustX Settings** (`Appearance` with 6 aurora presets + custom PNG/JPG wallpapers, `Display` with live DPI scale + live XRandR resolution switching, `Keyboard` with 12 clickable `setxkbmap` layouts, `About System` with 1-click `rustx-update`).
- **Custom `rustx-terminal` (1.4 MB)** — Pure-Rust `/dev/ptmx` + `vte` X11 terminal:
  - Enforces `LANG=C.UTF-8`, 24-bit TrueColor + 256-color palette, procedural Braille/Block/Box Drawing glyphs, DEC synchronized output (`?2026`), SGR/X10 mouse reporting (`?1000`/`?1002`/`?1003`/`?1006`), `CSI b` (`REP`), double-click word & drag-release copy to X11 `CLIPBOARD` + `PRIMARY`, middle-click paste, and right-click Obsidian Glass context menu (`Copy`, `Paste`, `Zoom In/Out/Reset`, `Clear Screen`).
- **TurboJPEG + Audio + Files + Auth Web Portal (`rustx-web-daemon`, 5.2 MB)** — MIT-SHM + XDamage dirty-rect capture (`60 FPS` active / `1 FPS` idle), sharp `TJSAMP_444` chroma mode for small UI/text updates + selectable `Balanced` / `Crisp` / `Fast` quality presets, live XRandR browser auto-fit, PulseAudio `module-pipe-sink` Stereo IMA-ADPCM streaming (`/ws/audio`, 0% CPU when idle), two-way native X11 `CLIPBOARD` bridge, sandboxed file manager & browser drag-and-drop (`/api/files*`, up to 512 MB), and optional SHA-256 cookie auth (`--password`) + built-in `rustls` HTTPS/WSS (`--tls`).

---

## Quick Start

### Option 1 — Proxmox VE Host *(Fresh Unprivileged LXC via TUI Wizard)*

Run directly in the **Proxmox VE host shell** as `root`:

```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/pve-install.sh)"
```

- Interactive `whiptail` wizard configures storage, disk size, CPU cores, RAM, display resolution, and network (or pick **Quick Default**).
- Enforces **unprivileged LXC + `nesting=1`**, installs the full 4-binary `rustx-web` suite + `C.UTF-8` locale, and writes the portal URL to Proxmox container **Notes**.

### Option 2 — Inside an Existing Linux Container / VM

Run inside any **Debian**, **Ubuntu**, **Arch**, **Fedora**, **openSUSE**, or **Alpine** `x86_64` or `aarch64` container as `root`:

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/install.sh | bash
```

*(On minimal Alpine containers without `curl`/`bash`, run `apk add curl bash` first.)*

Unattended install with custom resolution, port, password auth, and self-signed HTTPS (`--tls`):

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/install.sh \
  | bash -s -- -y --res 1920x1080 --port 8080 --fps 60 --quality 78 --password changeme --tls
```

### Option 3 — Docker / Docker Compose

```bash
docker compose up -d --build
```

Update all binaries & icons in place inside any deployed container via `rustx-update` (or **Settings -> About System -> Check Updates**).

### Connect

Open any browser and navigate to:

```text
http://<CONTAINER_IP>:8080
```

- **Default login:** `desk` / `rustx` for **Proxmox Host TUI installs** *(customizable in the wizard)*, or `desk` / `desk` for standalone `install.sh` installs *(both configured with passwordless `sudo`)*.

---

## Mouse-First Controls *(Zero Key Combos)*

| Action | Mouse / UI Control |
|---|---|
| Open App Launcher | Click **`Apps`** (top-right bar or bottom dock) |
| Switch Open Windows | Click **`Activities`** (top-left pill) or bottom taskbar icon |
| Switch Workspaces `1`–`4` | Click workspace pills **`1` `2` `3` `4`** in top bar |
| Move Window to Workspace / Toggle Stack | Right-click any window titlebar (`Workspace 1–4`, `Maximize`, `Minimize`, `Always on Top`, `Close`) |
| Quarter / Half / Maximize Snap | Drag titlebar into any 48 px screen corner (quarter-screen) or left/right/top edge; double-click titlebar to maximize |
| Calendar & Power Actions | Click centered **Clock** pill (Calendar) or rightmost **Power** icon (`Settings`, `Store`, `Reload`, `Restart`, `Reboot`) |
| Terminal Copy / Paste / Zoom | Highlight text (auto-copies on release), double-click word, middle-click paste, or right-click for the **Obsidian Glass Menu** |
| Browser Audio, Files, Clipboard, Resize & Quality | Use the auto-hiding bottom-right web control pill (`Sound`, `Files` / drag-drop onto canvas, `Clipboard`, `Auto-Fit`, `Quality`, `Pointer Lock`, `Lock`) |

---

## Measured Footprint (Debian 13 LXC)

| Component | Binary Size | Idle / Live RSS | Notes |
|---|---:|---:|---|
| `bin/rustx-shell` *(DE + `rustx-wm`)* | 3.2 MB | ~25 MB | Static `musl` PIE binary (`resvg` icons, D-Bus toasts, XRandR Settings) |
| `bin/rustx-store` *(95-App Store)* | 3.3 MB | 0 MB closed | Event-driven X11 + self-pipe worker + 115 icons + `Updates` tab |
| `bin/rustx-terminal` *(PTY + VTE)* | 1.4 MB | ~22 MB | Static `musl` PIE binary, 0 GTK/VTE deps, right-click menu |
| `bin/rustx-web-daemon` *(Stream + Portal)* | 5.2 MB | ~19 MB | Static `musl` PIE + `libturbojpeg`, `rustls` TLS, ADPCM audio, `/api/files*`, X11 clipboard |
| `Xorg dummy` + `pulseaudio` + `systemd` | System | ~60 MB | Total booted idle container RAM **~130 MB** at `2560x1440` (`free -m`) |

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
AUTH_PASSWORD=""
TLS_CERT=""
TLS_KEY=""
AUDIO_FIFO="/tmp/rustx-audio.fifo"
```

### User Shell Files (`~/.config/rustx-shell/`)

- `settings.conf` — Persists `WALLPAPER=` preset (`0`–`5`), optional `CUSTOM_WALLPAPER=`, `SCALE=` (`1.00`–`2.00`), and `KEYBOARD_LAYOUT=`.
- `pinned.conf` — Tab-separated dock pins (managed via **App Launcher Pin**, dock **Right-Click Context Menu**, or manual edits).

### Service Management

```bash
systemctl status rustx-web
systemctl restart rustx-web
journalctl -u rustx-web -f
```

*(Alpine OpenRC uses `rc-service rustx-web status|restart` and `/var/log/rustx-web.log`.)*

### Proxmox VE LXC Profile

Works cleanly on a factory-default unprivileged container with zero GPU/input passthrough:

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
├── Cargo.toml               # Unified Rust workspace & release LTO profile
├── bin/
│   ├── rustx-shell          # Static x86_64 musl pure-Rust DE + rustx-wm + Settings
│   ├── rustx-store          # Static x86_64 musl bulk 95-app Store & APT Search UI
│   ├── rustx-terminal       # Static x86_64 musl X11/PTY/VTE terminal w/ procedural glyphs
│   └── rustx-web-daemon     # Static musl TurboJPEG + ADPCM audio + Files + TLS + Clipboard server
├── catalog.json             # 95-app + 4-bundle curated registry synced by rustx-store
├── common/                  # Shared rustx-common crate (BGRA Canvas, icons, XRandR, notify socket)
├── icons/                   # 115 curated SVG/PNG app & system icons (see icons/ATTRIBUTION.md)
├── icons.tar.gz             # Compressed icon pack deployed to /usr/local/share/rustx-icons/
├── daemon/                  # Axum HTTP/HTTPS+WS portal, XRandR capture, audio, files & X11 clipboard
├── shell/                   # Desktop shell (panel, launcher, popups, wallpaper, toasts, Settings, WM)
├── store/                   # Pure-Rust RustX Store, APT Search & Updates UI
├── terminal/                # Pure-Rust X11 terminal emulator (/dev/ptmx + vte + right-click menu)
├── web-client/              # Zero-dependency HTML/CSS/JS portal (Audio, Files, Clipboard, Auto-Fit)
├── docs/                    # GitHub Pages site (index.html, catalog.json, icons/) & screenshots
├── .github/workflows/       # Dual x86_64 + aarch64 static musl release builder
├── Dockerfile               # Ready-to-run Debian Trixie container image
├── docker-compose.yml       # Single-command Docker Compose deployment
├── rustx-update             # In-place binary & icon self-updater
├── install.sh               # Multi-arch container installer (apt, pacman, dnf, zypper, apk)
├── pve-install.sh           # Proxmox VE host TUI LXC provisioner
└── LICENSE
```

---

## License

MIT
