<div align="center">

<img src="docs/logo.svg" width="76" alt="rustx-web logo" />

# rustx-web

**Pure-Rust Linux desktop, X11 `SHAPE` rounded window manager (`rustx-wm`), frosted wallpaper glass shell (`rustx-shell`), bulk 102-app Store (`rustx-store`), lightweight terminal (`rustx-terminal`), and TurboJPEG web portal streamed straight to your browser.**

Zero Openbox · Zero XFCE/GTK Bloat · Zero VNC/Picom · 3.7 ms Wakeup Stream · WebGL1 Deband Filter + Lossless PNG Tiles · 4 Static `musl` Binaries (`13.3 MB` Total, `x86_64` + `aarch64`) · `118 MB` Live LXC RAM

[![CI](https://github.com/maksa-git/rustx-web/actions/workflows/ci.yml/badge.svg)](https://github.com/maksa-git/rustx-web/actions/workflows/ci.yml)
[![Release](https://github.com/maksa-git/rustx-web/actions/workflows/release.yml/badge.svg)](https://github.com/maksa-git/rustx-web/actions/workflows/release.yml)
[![Website](https://img.shields.io/badge/Website-GitHub%20Pages-3B82F6?style=flat-square)](https://maksa-git.github.io/rustx-web/)
[![RustX Store](https://img.shields.io/badge/RustX%20Store-102%20Apps%20%C2%B7%205%20Bundles-10B981?style=flat-square)](#highlights)
[![Arch](https://img.shields.io/badge/Arch-x86__64%20%7C%20aarch64-1F242E?style=flat-square)](#architecture)
[![License: MIT](https://img.shields.io/badge/License-MIT-334155?style=flat-square)](LICENSE)

</div>

---

## Overview

**rustx-web** is a complete Linux desktop environment written from scratch in pure Rust and streamed straight to any web browser. Instead of wrapping heavy toolkits (GTK/Qt) or legacy VNC/compositor stacks, every core component is custom-built for minimal RAM (`118 MB` idle LXC) and low CPU usage — running smoothly even on low-power Celerons:

- **Custom Desktop & WM (`rustx-shell` + `rustx-wm`):** Frosted wallpaper glass UI, X11 `SHAPE` rounded windows, 7-zone drag snapping, dock-anchored app launcher, 4 workspaces, and 4-tab live Settings.
- **Custom Terminal & 102-App Store (`rustx-terminal` + `rustx-store`):** Lightweight `/dev/ptmx` VTE terminal with `4,000`-line LZ4 scrollback + bulk multi-distro App Store with 122 embedded icons and AI Coding Suite.
- **Custom Low-Latency Stream (`rustx-web-daemon`):** Event-driven `poll()` X11 capture, persistent parallel TurboJPEG + lossless PNG tiles, `rustx-cram` LZ4 memory compression, and a single-pass WebGL1 deband/deblock browser portal.
- **Deploy Anywhere:** 4 static `musl` binaries (`13.3 MB` total) with 1-command installers for Proxmox VE (`pve-install.sh`), Arch/CachyOS (`arch-install.sh` + `rustx` CLI), Debian/Ubuntu/Fedora/Alpine (`install.sh`), and Docker.

---

## Highlights

- **Pure Mouse-First Frosted Glass & X11 `SHAPE` UI (`Zero Key Combos`, Zero Touch Mode)** — Built on shared `common/src/theme.rs` tokens with **dual-weight Inter v4.0** (`Regular` + `SemiBold`). Every window manager, shell, terminal, and web-portal control works directly via clicks, edge/corner dragging, and context menus — zero compositor bloat and zero global hotkeys intercepting your browser or remote apps.
- **RustX Store (`rustx-store`, 3.4 MB, 0 MB closed / ~29 MB open RSS)** — Standalone pure-Rust X11 bulk App Store backed by [`catalog.json`](catalog.json) with 122 embedded SVG/PNG app icons rendered via pure-Rust `resvg` + `png`:
  - **102 curated apps across 9 app categories** (including **Codex CLI & Desktop**, **Claude Code CLI & Claude Desktop**, **Antigravity CLI & Desktop**, and **OpenCode 2**) + **Installed** (exact package version & MB footprint), **APT Search**, and **System Updates** (`apt list --upgradable`, **Check Updates**, **Queue All Updates**).
  - **5 one-click starter bundles** (`Daily Essentials`, `Dev Workstation`, `Sysadmin Pack`, `Creative Studio`, `AI Coding Suite`), batched multi-app installs, automatic `--no-sandbox` LXC wrapper patching, live log drawer, **Launch** / **Remove** actions, and desktop toast notifications.
- **Native `rustx-cram` Memory Compression & Host ZRAM (`common/src/cram.rs`, `pve-install.sh`):**
  - Pure-Rust **LZ4** (`lz4_flex`) in-memory compression for older `rustx-terminal` scrollback (`4,000` lines capacity in 32-row compressed chunks) and evicted `rustx-store` decoded icon caches (`28`-icon hot cache).
  - Event-driven `process_madvise(MADV_PAGEOUT / MADV_COLD)` cold-page reclamation in `rustx-wm` when minimizing windows or switching workspaces `1`–`4` (paired with default Host ZRAM `lz4`/`zstd` toggle + `1024 MB` CT swap in `pve-install.sh`).
- **Built-in `rustx-wm`, Frosted Shell, Notifications & Settings (`rustx-shell`, 3.2 MB, ~25 MB RSS)** — Pure-Rust X11 window manager and desktop environment:
  - **True X11 `SHAPE` Rounded Windows** (`WIN_RADIUS = 10` outer frame + curved top titlebar and bottom corner rims with metallic highlights — zero GPU or compositing daemon required).
  - **Precomputed Frosted Wallpaper Glass (`BackdropBlur`)** — 1/4-res 3-pass Gaussian blur of the active wallpaper computed once on wallpaper/resize change for zero per-frame blur cost across the top panel, floating pill dock, hover tooltips, Spotlight launcher (`600x476`), popups, context menus, and notification toasts.
  - **Borderless-at-Rest Top Bar & Floating Pill Dock** (`Activities` switcher, segmented **4-workspace capsule** `1`–`4`, centered Clock Calendar popup, hollow vector icons, dynamic auto-sizing **Floating Pill Dock** with hover tooltips, and right-click context menus).
  - **7-Zone Quarter / Half / Max Drag Snapping** (48 px corner quarter snaps + left/right half + top maximize), hover-revealed titlebar window buttons, right-click actions menu (`Move to Workspace 1–4`, `Maximize`, `Minimize`, `Close`), and 8-edge resize.
  - **Native Toast Daemon** (`org.freedesktop.Notifications` D-Bus + `/tmp/rustx-notify.sock`) with rounded frosted top-right stacked cards.
  - **4-Tab RustX Settings** (`Appearance` with live 5-accent switcher + 6 studio **Silk-Ribbon** presets + custom PNG/JPG wallpapers, `Display` with continuous **Display Scale**, **Resolution** (live XRandR), and live **Quality** sliders, `Keyboard` with 12 clickable `setxkbmap` layouts, `About System` with 1-click `rustx-update`).
- **Custom `rustx-terminal` (1.4 MB, ~22 MB open RSS)** — Pure-Rust `/dev/ptmx` + `vte` X11 terminal enforcing `LANG=C.UTF-8`, TrueColor + 256-color Obsidian palette, procedural Braille/Block/Box Drawing glyphs, DEC `?2026` synchronized frames, SGR mouse tracking, auto drag-copy (`CLIPBOARD` + `PRIMARY`), middle-click paste, and right-click context menu.
- **Hybrid Streaming Engine & Celeron-Safe WebGL1 Filter (`rustx-web-daemon`, 5.3 MB, ~4.6–5.4 MB idle / ~19 MB active RSS)** — Engineered for local-monitor responsiveness:
  - **Low Input Latency (`3.66 ms` wakeup RTT):** Event-driven X11 FD `poll()` with wakeup pipe (eliminating idle sleep polling), `XFixesCursorNotify` event-driven cursors, `TCP_NODELAY`, leading-edge pointer coalescing with cached `ResizeObserver` bounds, and atomic scroll wheel packets.
  - **Parallel Multi-Rect & Hybrid Codecs:** Disjoint dirty-rect clustering (`<= 8` rects packed into atomic `0xFFFE` WebSocket frames), multi-threaded horizontal strip TurboJPEG encoding, **Hybrid Lossless PNG UI tiles** for razor-sharp text & borders, and accurate-DCT `4:4:4` progressive refine (`180 ms` after motion stops).
  - **ACK Pacing, 1:1 HiDPI & WebGL1 Deband/Deblock Shader:** Per-client 5-byte ACK credit flow control (`<= 3` frames in flight), 1:1 `devicePixelRatio` Auto-Fit, and a single-pass WebGL1 GPU fragment shader (Smart filter enabled by default) combining edge-aware 4-tap debanding, `8x8` JPEG seam smoothing, and IGN dithering — automatically falling back to pure 2D Canvas on software-only GPUs.
  - **Audio, Files, Clipboard & TLS:** PulseAudio Stereo IMA-ADPCM `/ws/audio` stream, two-way native X11 `CLIPBOARD`, `/api/files*` drawer with XHR progress bar & drag-drop (up to 512 MB), plus optional `--password` SHA-256 auth and embedded `rustls` HTTPS/WSS (`--tls`).

---

## Quick Start

### Option 1 — Proxmox VE Host *(Fresh Unprivileged LXC via TUI Wizard)*

Run directly in the **Proxmox VE host shell** as `root`:

```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/pve-install.sh)"
```

- Interactive `whiptail` wizard configures storage, disk size, CPU cores, RAM, display resolution, and network (or pick **Quick Default**).
- Enforces **unprivileged LXC + `nesting=1`**, enables **Host ZRAM** (`lz4` on `<=2` cores, `zstd` on `4+` cores, opt-out via `--no-zram`) paired with `rustx-cram`, installs the full 4-binary `rustx-web` suite + `C.UTF-8` locale, and writes the portal URL to Proxmox container **Notes**.

### Option 2 — Arch Linux / CachyOS Desktop (One-Liner + `rustx` CLI)

Run as your normal user on **CachyOS**, **Arch Linux**, **EndeavourOS**, or **Manjaro** (installs without touching your main `:0` display):

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/arch-install.sh | bash
```

Then launch in any terminal to see the exact browser URL and port:

```bash
rustx
```

*(Supports `rustx --open`, `rustx --res 2560x1440 --port 8080`, `rustx --bg`, `rustx status`, `rustx stop`, and `rustx update`.)*

### Option 3 — Inside an Existing Linux Container / VM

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

### Option 4 — Docker / Docker Compose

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
| Open App Launcher | Click **`Apps`** (`3x3` dot icon in top-right bar or bottom dock) |
| Switch Open Windows | Click **`Activities`** (top-left pill) or bottom dock icon |
| Switch Workspaces `1`–`4` | Click workspace pills **`1` `2` `3` `4`** in top-bar segmented capsule |
| Move Window / Stack / Snap | Right-click any window titlebar (`Workspace 1–4`, `Snap Zones`, `Maximize`, `Minimize`, `Close`) |
| Corner / Edge Drag Snap | Drag titlebar into any 48 px screen corner (quarter-screen) or left/right/top edge; double-click titlebar to maximize |
| Change Theme Accent Color | Open **Settings -> Appearance** and click `Cobalt`, `Emerald`, `Indigo`, `Amber`, or `Graphite` |
| Calendar & Power Actions | Click centered **Clock** pill (Calendar) or rightmost **Power** icon (`Settings`, `Store`, `Reload`, `Restart`, `Reboot`) |
| Terminal Copy / Paste / Zoom | Highlight text (auto-copies on release), double-click word, middle-click paste, or right-click menu |
| Browser Audio, Files & Stream | Expand bottom-right web HUD (`Muted/Audio ON`, `Files` / drag-drop onto canvas, `Clipboard`, `Desktop/FPS`, `Fullscreen`, `Lock`); Crisp mode, Smart WebGL1 filter & Auto-Fit are active by default (Scale, Resolution & live Quality sliders in **Settings -> Display**) |

---

## Measured Footprint (Debian 13 LXC, `2560x1440` `@ 125%`)

| Component | Static Binary (`musl`) | Measured RSS | Notes |
|---|---:|---:|---|
| `bin/rustx-shell` *(DE + `rustx-wm`)* | 3.2 MB | ~25 MB | `25,940 KB` RSS · X11 `SHAPE` frames, `BackdropBlur` frosted glass, floating pill dock & tooltips, 5 accents |
| `bin/rustx-store` *(102-App Store)* | 3.4 MB | 0 MB closed (~29 MB open) | `29,280 KB` RSS open · 122 SVG/PNG icons, AI Coding Suite, `Updates` & APT search |
| `bin/rustx-terminal` *(PTY + VTE)* | 1.4 MB | ~22 MB open | `22,192 KB` RSS open · 0 GTK/VTE deps, procedural Braille/Box glyphs |
| `bin/rustx-web-daemon` *(Stream + Portal)* | 5.3 MB | ~4.6 MB idle / ~19 MB stream | `4,568 KB` idle (lazy XShm + `EncoderPool` detach) · X11 `poll()`, strip TurboJPEG, PNG tiles, WebGL1 shader, `rustls` |
| `Xorg dummy` + `pulseaudio` + `systemd` | System | ~90 MB shared/sys | `Xorg` `58,104 KB` (`glx`/`dri` disabled, `MALLOC_ARENA_MAX=2`) · **Total idle container RAM: `118 MB`** (`free -m`) |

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

- `settings.conf` — Persists `WALLPAPER=` (`0`–`5`), `ACCENT=` (`0`–`4`), optional `CUSTOM_WALLPAPER=`, `SCALE=` (`1.00`–`2.00`), and `KEYBOARD_LAYOUT=`.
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
├── Cargo.toml                  # Unified Rust workspace & release LTO profile
├── bin/
│   ├── rustx-shell             # Static x86_64 musl pure-Rust DE + rustx-wm + Settings
│   ├── rustx-store             # Static x86_64 musl bulk 102-app Store & APT Search UI
│   ├── rustx-terminal          # Static x86_64 musl X11/PTY/VTE terminal w/ procedural glyphs
│   └── rustx-web-daemon        # Static musl TurboJPEG + ADPCM audio + Files + TLS + Clipboard
├── catalog.json                # 102-app + 5-bundle curated registry synced by rustx-store
├── common/                     # Shared rustx-common crate
│   └── src/{cram,theme,gfx,icons,notify,xrandr}.rs
├── icons/                      # 122 curated SVG/PNG app & system icons (see icons/ATTRIBUTION.md)
├── icons.tar.gz                # Compressed icon pack deployed to /usr/local/share/rustx-icons/
├── daemon/                     # Axum HTTP/HTTPS+WS portal, XRandR capture, audio, files & clipboard
├── shell/                      # Desktop shell (panel, launcher, popups, wallpaper, toasts, Settings, WM)
│   └── assets/font-{regular,semibold}.ttf   # Official Inter v4.0 Regular + SemiBold TTFs
├── store/                      # Pure-Rust RustX Store, APT Search & Updates UI
├── terminal/                   # Pure-Rust X11 terminal emulator (/dev/ptmx + vte + right-click menu)
├── web-client/                 # Zero-dependency Obsidian Graphite portal (favicon.svg, Audio, Files, Auto-Fit)
├── docs/                       # GitHub Pages site (index.html, og-card.png, logo.svg, favicon.svg, catalog.json, icons/)
├── .github/
│   ├── workflows/{ci,release}.yml   # Automated CI checks + dual x86_64/aarch64 musl releases
│   └── ISSUE_TEMPLATE/         # Bug Report & Store App Request forms + PR template
├── CONTRIBUTING.md / SECURITY.md / CHANGELOG.md
├── Dockerfile / docker-compose.yml
├── rustx                       # Terminal launcher: free display + port, prints browser URL
├── rustx-update                # In-place binary & icon self-updater
├── install.sh / arch-install.sh / pve-install.sh   # Multi-distro, Arch/CachyOS & Proxmox VE installers
└── LICENSE
```

---

## License

MIT
