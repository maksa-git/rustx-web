<div align="center">

<img src="docs/logo.svg" width="76" alt="rustx-web logo" />

# rustx-web

**Pure-Rust Linux desktop environment, X11 `SHAPE` rounded window manager (`rustx-wm`), frosted wallpaper glass shell (`rustx-shell`), 10 built-in core desktop apps (`Files`, `Documents`, `Shot`, `Calc`, `Notepad`, `Archive`, `Monitor`, `Photo`, `Audio`, `Video`), 102-app Store (`rustx-store`), lightweight terminal (`rustx-terminal`), and TurboJPEG web portal streamed straight to your browser.**

Zero Openbox · Zero XFCE/GTK Bloat · Zero VNC/Picom · 3.7 ms Wakeup Stream · WebGL1 Deband Filter + Lossless PNG Tiles · 14 Static `musl` Binaries (`47.84 MB` Total Suite, `x86_64` + `aarch64`) · `118 MB` Live LXC RAM

[![CI](https://github.com/maksa-git/rustx-web/actions/workflows/ci.yml/badge.svg)](https://github.com/maksa-git/rustx-web/actions/workflows/ci.yml)
[![Release](https://github.com/maksa-git/rustx-web/actions/workflows/release.yml/badge.svg)](https://github.com/maksa-git/rustx-web/actions/workflows/release.yml)
[![Website](https://img.shields.io/badge/Website-GitHub%20Pages-3B82F6?style=flat-square)](https://maksa-git.github.io/rustx-web/)
[![Desktop Suite](https://img.shields.io/badge/Pure--Rust%20Apps-12%20Built--In-6366F1?style=flat-square)](#built-in-pure-rust-desktop-suite)
[![RustX Store](https://img.shields.io/badge/RustX%20Store-102%20Apps%20%C2%B7%205%20Bundles-10B981?style=flat-square)](#highlights)
[![Arch](https://img.shields.io/badge/Arch-x86__64%20%7C%20aarch64-1F242E?style=flat-square)](#architecture)
[![License: MIT](https://img.shields.io/badge/License-MIT-334155?style=flat-square)](LICENSE)

</div>

---

## Overview

**rustx-web** is a complete Linux desktop environment written from scratch in pure Rust and streamed straight to any web browser. Instead of wrapping heavy toolkits (GTK/Qt) or legacy VNC/compositor stacks, every component is custom-built for minimal idle RAM (`118 MB` LXC) and low CPU usage — running smoothly even on low-power Celerons:

- **Custom Desktop & WM (`rustx-shell` + `rustx-wm`):** Frosted wallpaper glass UI, X11 `SHAPE` rounded windows, 7-zone drag snapping, dock Trash & app launcher, 4 workspaces, GNOME-style top-bar language switcher, custom image wallpaper picker, and live **Display Scale** slider (with automatic browser Auto-Fit resolution).
- **Full 12-App Built-In Desktop Suite:** Ships ready to use out of the box with **`rustx-files`**, **`rustx-documents`**, **`rustx-shot`**, **`rustx-calc`**, **`rustx-notepad`**, **`rustx-archive`**, **`rustx-monitor`**, **`rustx-photo`**, **`rustx-audio`**, **`rustx-video`**, **`rustx-terminal`**, and **`rustx-store`** (`102` curated apps + AI Coding Suite, `134` embedded icons) backed by proven libraries/tools (`hayro`, `calamine`, `quick-xml`, `pulldown-cmark`, `zip`, `tar`, `flate2`, `image`, `resvg`, `symphonia`, `7z`/`unrar`/`ffmpeg`).
- **Custom Low-Latency Stream (`rustx-web-daemon`):** Event-driven `poll()` X11 capture, persistent parallel TurboJPEG + lossless PNG tiles, `rustx-cram` LZ4 memory compression, and a single-pass WebGL1 deband/deblock browser portal with Auto-Fit and Crisp mode active immediately on connect.
- **Deploy Anywhere:** 14 static `musl` binaries (`47.84 MB` total suite on disk, `0 MB` RAM for closed apps) with 1-command installers for Proxmox VE (`pve-install.sh`), Arch/CachyOS (`arch-install.sh` + `rustx` CLI), Debian/Ubuntu/Fedora/Alpine (`install.sh`), and Docker.

---

## Built-In Pure-Rust Desktop Suite

Every desktop app shares the lightweight X11 widget toolkit in [`common/src/app.rs`](common/src/app.rs) (Obsidian Glass styling, HiDPI scaling, native `CLIPBOARD`/`PRIMARY` X11 selection, context menus, sliders, and file dialogs) and media/archive plumbing in [`media/`](media/):

| App | Binary (`musl`) | Backend / Libraries | Key Features |
|---|---:|---|---|
| **RustX Files** | `1.76 MB` | Pure-Rust FS + XDG Trash + `rustx-archive` | Places, mounts & Trash sidebar, disk free bar, breadcrumbs, filter/sort, multi-select, double-click app routing, Terminal Here, `Move to Trash` & `Restore`, image `Set as Wallpaper`, `Open in Documents`, plus `Extract Here` / `Compress to Archive...` |
| **RustX Documents** | `11.25 MB` | `hayro` + `calamine` + `quick-xml` + `pulldown-cmark` | Universal reader for PDF (password/search/text-copy/Night Invert), DOCX, ODT, RTF, XLSX/XLSM/XLSB/XLS/ODS/CSV/TSV (sheet tabs + cell inspector + CSV export), PPTX/ODP slides + notes, EPUB, FB2, CBZ/CBT/CBR comics, XPS, Markdown & HTML |
| **RustX Shot** | `4.08 MB` | X11 `GetImage` + `XFixes` + RGBA studio | Freeze-frame Fullscreen, Region (8 resize handles + **4× Pixel Loupe** & `#RRGGBB`), Window picker, delay/cursor capture, plus non-destructive studio (Arrows, Shapes, Highlight, Text, Step `#1..#N`, Pixelate, Redact, Crop, Beautify frames, `image/png` clipboard & PNG/JPEG/WEBP export) |
| **RustX Calc** | `1.85 MB` | Pure-Rust AST, bitwise, units & `chrono` solvers | 6 modes: Scientific (`DEG`/`RAD`/`GRAD`, Gamma, combinatorics, fractions, history tape), Programmer (interactive **64-bit clickable toggle grid**, HEX/DEC/OCT/BIN/ASCII/IPv4/IEEE-754), 4-curve Graphing (trace, roots & Simpson integral), Converter (`14` categories/`122` units), Finance & Date, and Quadratic/Cubic/Matrix/Statistics solvers |
| **RustX Notepad** | `2.26 MB` | Pure-Rust [`notepad/src/buffer.rs`](notepad/src/buffer.rs) | Multi-tab text & code editor with syntax highlighting, gutter line numbers, undo/redo, Find & Replace, X11 clipboard copy/paste, native file picker, and unsaved-tab close modal |
| **RustX Archive** | `2.10 MB` | `zip`, `tar`, `flate2` + `7z`/`unrar`/`bsdtar` | Inspect, create, test, and safely extract (`zip-slip` hardened) ZIP, TAR, TAR.GZ, GZ, 7Z, RAR, XZ & ISO archives; encrypted entry badges, double-click preview, CLI flags for `rustx-files`, and 1-click tool installer |
| **RustX Monitor** | `1.58 MB` | Pure-Rust `/proc` & `/sys` reader | Overview cards for CPU, RAM, Network & Disk I/O with 60 s sparklines and per-core utilization bars, searchable/sortable Processes (`SIGTERM`/`SIGKILL` + details), Storage mounts, and System info |
| **RustX Photo** | `3.72 MB` | `image`, `resvg` + `ffmpeg` fallback | Async image loader for PNG/JPEG/WEBP/GIF/BMP/SVG/HEIC, sibling gallery navigation, checkerboard transparency, cursor-centered wheel zoom, drag pan, rotate L/R, flip H/V, Save Copy, live Set as Wallpaper, Move to Trash, and slideshow |
| **RustX Audio** | `3.13 MB` | `symphonia` + `ffmpeg` fallback + `PulseAudio` | Plays MP3, FLAC, OGG/Vorbis, WAV, AAC/M4A & Opus via `PcmSink` (`pacat`/`paplay`/`aplay`/fallback) with a real-time 24-band Goertzel spectrum visualizer, transport/seek/volume sliders, shuffle/repeat, and searchable playlist queue |
| **RustX Video** | `1.76 MB` | `ffprobe` + dual-pipe `ffmpeg` + `PulseAudio` | Hardware-friendly theater viewport with transport (`-10s`/`Play`/`Step`/`+10s`/`Stop`), timeline scrubber, volume, playback speed cycle, loop, Info overlay, and 1-click FFmpeg install prompt if missing |
| **RustX Terminal** | `1.43 MB` | `/dev/ptmx` + `vte` + LZ4 scrollback | Fast X11 PTY emulator with TrueColor Obsidian palette, procedural Braille/Box glyphs, `4,000`-line `rustx-cram` scrollback, auto drag-copy, middle-click paste & job close confirmation |
| **RustX Store** | `3.45 MB` | `resvg` + `catalog.json` (`134` icons) | Zero-daemon 102-app Store with 5 starter bundles, AI Coding Suite (`Codex`, `Claude`, `Antigravity`, `OpenCode 2`), `--no-sandbox` LXC wrapping, Installed versions/sizes, APT Search & Updates |

---

## Highlights

- **Pure Mouse-First Frosted Glass & X11 `SHAPE` UI (`Zero Key Combos`, Zero Touch Mode)** — Built on shared [`common/src/theme.rs`](common/src/theme.rs) & [`common/src/app.rs`](common/src/app.rs) tokens with **dual-weight Inter v4.0** (`Regular` + `SemiBold`) and JetBrains Mono for code/monitor views. Every window manager, shell, app, terminal, and web-portal control works directly via clicks, edge/corner dragging, and context menus — zero compositor bloat and zero global hotkeys intercepting your browser or remote apps.
- **RustX Store (`rustx-store`, `3.45 MB`, `0 MB` closed / ~29 MB open RSS)** — Standalone pure-Rust X11 bulk App Store backed by [`catalog.json`](catalog.json) with `134` embedded SVG/PNG icons rendered via pure-Rust `resvg` + `png`:
  - **102 curated apps across 9 app categories** (including **Codex CLI & Desktop**, **Claude Code CLI & Claude Desktop**, **Antigravity CLI & Desktop**, and **OpenCode 2**) + **Installed** (exact package version & MB footprint), **APT Search**, and **System Updates** (`apt list --upgradable`, **Check Updates**, **Queue All Updates**).
  - **5 one-click starter bundles** (`Daily Essentials`, `Dev Workstation`, `Sysadmin Pack`, `Creative Studio`, `AI Coding Suite`), batched multi-app installs, automatic `--no-sandbox` LXC wrapper patching, live log drawer, **Launch** / **Remove** actions, and desktop toast notifications.
- **Native `rustx-cram` Memory Compression & Host ZRAM (`common/src/cram.rs`, `pve-install.sh`):**
  - Pure-Rust **LZ4** (`lz4_flex`) in-memory compression for older `rustx-terminal` scrollback (`4,000` lines capacity in 32-row compressed chunks) and evicted `rustx-store` decoded icon caches (`28`-icon hot cache).
  - Event-driven `process_madvise(MADV_PAGEOUT / MADV_COLD)` cold-page reclamation in `rustx-wm` when minimizing windows or switching workspaces `1`–`4` (paired with default Host ZRAM `lz4`/`zstd` toggle + `1024 MB` CT swap in `pve-install.sh`).
- **Built-in `rustx-wm`, Frosted Shell, Trash, Notifications & Settings (`rustx-shell`, `4.18 MB`, ~25 MB RSS)** — Pure-Rust X11 window manager and desktop environment:
  - **True X11 `SHAPE` Rounded Windows** (`WIN_RADIUS = 10` outer frame + curved top titlebar and bottom corner rims with metallic highlights — zero GPU or compositing daemon required).
  - **Precomputed Frosted Wallpaper Glass (`BackdropBlur`)** — 1/4-res 3-pass Gaussian blur of the active wallpaper computed once on wallpaper/resize change for zero per-frame blur cost across the top panel, floating pill dock, hover tooltips, Spotlight launcher (`600x476`), popups, context menus, and notification toasts.
  - **Borderless-at-Rest Top Bar & Floating Pill Dock** (`Activities` switcher, segmented **4-workspace capsule** `1`–`4`, centered Clock Calendar popup, GNOME-style **`[US ▾]`** top-bar keyboard layout switcher, hollow vector icons, dynamic **Floating Pill Dock** pinning Terminal, Store, Files & Notepad plus empty/full XDG **Trash Can** next to Applications).
  - **7-Zone Quarter / Half / Max Drag Snapping** (48 px corner quarter snaps + left/right half + top maximize), hover-revealed titlebar window buttons, right-click actions menu (`Move to Workspace 1–4`, `Maximize`, `Minimize`, `Close`), and 8-edge resize.
  - **4-Tab RustX Settings** (`Appearance` with live 5-accent switcher, 6 **Silk-Ribbon** presets, **Choose Image...** picker for `PNG`/`JPEG`/`WEBP`/`BMP`/`GIF` wallpapers with live `SIGUSR2` reload & removable saved chips; `Display` with continuous **Display Scale** `100%–200%` slider and read-only **Auto-Fit Active** viewport status; `Keyboard & Languages` with **+ Add Language**, **Primary** management & removal; `About System` with 1-click `rustx-update`).
- **Hybrid Streaming Engine & Celeron-Safe WebGL1 Filter (`rustx-web-daemon`, `5.29 MB`, ~4.6–5.4 MB idle / ~19 MB active RSS):**
  - **Zero-Friction Stream Defaults:** Auto-Fit (`devicePixelRatio`-exact XRandR resize), Crisp mode (`set_quality: crisp` respecting your `JPEG_QUALITY` slider), and the Smart WebGL1 deband/deblock/IGN-dither fragment shader activate automatically on connect, keeping the bottom-right HUD compact (`Muted/Audio ON`, `Files`, `Clipboard`, `Desktop/FPS`, `Fullscreen`, `Lock`).
  - **Low Input Latency (`3.66 ms` wakeup RTT):** Event-driven X11 FD `poll()` with wakeup pipe, `XFixesCursorNotify` event-driven cursors, `TCP_NODELAY`, leading-edge pointer coalescing, atomic scroll wheel packets, multi-threaded horizontal strip TurboJPEG + Hybrid Lossless PNG UI tiles, accurate-DCT `4:4:4` progressive refine (`180 ms` after motion stops), and ACK flow control (`<= 3` frames in flight).
  - **Audio, Files, Clipboard & TLS:** PulseAudio Stereo IMA-ADPCM `/ws/audio` stream, two-way native X11 `CLIPBOARD`, `/api/files*` drawer with XHR progress bar & drag-drop (up to 512 MB), plus optional `--password` SHA-256 auth and embedded `rustls` HTTPS/WSS (`--tls`).

---

## Quick Start

### Option 1 — Proxmox VE Host *(Fresh Unprivileged LXC via TUI Wizard)*

Run directly in the **Proxmox VE host shell** as `root`:

```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/pve-install.sh)"
```

- Interactive `whiptail` wizard configures storage, disk size, CPU cores, RAM, display resolution, and network (or pick **Quick Default**).
- Enforces **unprivileged LXC + `nesting=1`**, enables **Host ZRAM** (`lz4` on `<=2` cores, `zstd` on `4+` cores, opt-out via `--no-zram`) paired with `rustx-cram`, installs all **14 static `rustx-web` binaries** (`47.84 MB`) + `134` icons + `C.UTF-8` locale, and writes the portal URL to Proxmox container **Notes**.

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

Update all 14 binaries, `.desktop` launchers & icons in place inside any deployed container via `rustx-update` (or **Settings -> About System -> Check Updates**).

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
| Trash & Safe Delete | Click **Trash** in the dock or Files sidebar (`Open Trash`, `Restore`, `Empty Trash`); `Move to Trash` from Files or Photo |
| Switch Input Language | Click top-right **`[US ▾]`** layout indicator (`Primary` & active layouts) or configure in **Settings -> Keyboard** |
| Change Theme / Scale | Open **Settings -> Appearance** (5 accents, presets, **Choose Image...** wallpaper) or **Settings -> Display** (**Display Scale** slider) |
| Calendar & Power Actions | Click centered **Clock** pill (Calendar) or rightmost **Power** icon (`Settings`, `Store`, `Reload`, `Restart`, `Reboot`) |
| Terminal Copy / Paste / Zoom | Highlight text (auto-copies on release), double-click word, middle-click paste, or right-click menu |
| Browser Audio, Files & Stream | Expand bottom-right web HUD (`Muted/Audio ON`, `Files` / drag-drop onto canvas, `Clipboard`, `Desktop/FPS`, `Fullscreen`, `Lock`); Auto-Fit, Crisp mode & Smart WebGL1 filter activate automatically on connect |

---

## Measured Footprint (`x86_64` Static `musl`, `2560x1440`)

| Component | Static Binary (`musl`) | Memory Footprint | Notes |
|---|---:|---:|---|
| `bin/rustx-shell` *(DE + `rustx-wm`)* | `4.18 MB` | ~25 MB | `4,387,688 B` · X11 `SHAPE` frames, `BackdropBlur` glass, Trash dock, top-bar language menu, custom wallpaper picker, Display Scale slider |
| `bin/rustx-web-daemon` *(Stream + Portal)* | `5.29 MB` | ~4.6 MB idle / ~19 MB stream | `5,548,672 B` · X11 `poll()`, live `JPEG_QUALITY` `inotify` reload, strip TurboJPEG, PNG tiles, WebGL1 shader, `rustls` |
| `bin/rustx-terminal` *(PTY + VTE)* | `1.43 MB` | ~22 MB open | `1,495,728 B` · 0 GTK/VTE deps, `4,000`-line LZ4 `rustx-cram` scrollback, procedural Braille/Box glyphs |
| `bin/rustx-store` *(102-App Store)* | `3.45 MB` | 0 MB closed / ~29 MB open | `3,613,512 B` · 134 SVG/PNG icons, AI Coding Suite (`OpenCode 2` + more), `Updates` & APT search |
| `bin/rustx-files` *(File Manager + Trash)* | `1.76 MB` | 0 MB closed (on-demand) | `1,848,120 B` · Places/mounts/Trash sidebar (`--trash`), app routing, Wallpaper, `Open in Documents` & `rustx-archive` actions |
| `bin/rustx-documents` *(Document Suite)* | `11.25 MB` | 0 MB closed (on-demand) | `11,793,672 B` · `hayro` PDF + text search/copy, `DOCX`/`ODT`/`PPTX`/`ODP`/`RTF`, `calamine` spreadsheets, `EPUB`/`FB2`/`CBZ`/MD/HTML |
| `bin/rustx-shot` *(Screenshot + Studio)* | `4.08 MB` | 0 MB closed (on-demand) | `4,272,952 B` · Full/Region (**4× Loupe**)/Window capture, Arrows/Steps/Highlight/Pixelate/Redact/Beautify & `image/png` clipboard |
| `bin/rustx-calc` *(6-Mode Calculator)* | `1.85 MB` | 0 MB closed (on-demand) | `1,938,200 B` · Scientific, Programmer (64-bit grid), 4-curve Graphing, `122`-unit Converter, Finance/Date & Equations/Matrix/Stats |
| `bin/rustx-notepad` *(Text & Code Editor)* | `2.26 MB` | 0 MB closed (on-demand) | `2,372,272 B` · Multi-tab buffer, syntax highlight, line numbers, undo/redo, Find & Replace |
| `bin/rustx-archive` *(Archive Manager)* | `2.10 MB` | 0 MB closed (on-demand) | `2,204,520 B` · `zip`/`tar`/`flate2` + `7z`/`unrar`/`bsdtar`, zip-slip guard & `--extract-*`/`--compress` CLI |
| `bin/rustx-monitor` *(System Monitor)* | `1.58 MB` | 0 MB closed (on-demand) | `1,659,568 B` · 60 s sparklines, per-core bars, searchable process signals & storage view |
| `bin/rustx-photo` *(Image Viewer)* | `3.72 MB` | 0 MB closed (on-demand) | `3,900,280 B` · Async `image`/`resvg`/`ffmpeg` decode, zoom/pan, live wallpaper, Move to Trash & slideshow |
| `bin/rustx-audio` *(Audio Player)* | `3.13 MB` | 0 MB closed (on-demand) | `3,278,440 B` · `symphonia`/`ffmpeg` + PulseAudio `PcmSink`, 24-band spectrum & playlist queue |
| `bin/rustx-video` *(Video Player)* | `1.76 MB` | 0 MB closed (on-demand) | `1,848,104 B` · `ffprobe` + dual-pipe `ffmpeg` theater viewport, scrubber, speed, loop & FFmpeg prompt |
| **Total 14 Static `musl` Binaries** | **`47.84 MB`** | **118 MB booted LXC RAM** | `50,161,728 B` total on disk · Idle LXC (`shell` + `daemon` + `Xorg` `58.1 MB` + `pulseaudio` + `systemd`) = `118 MB` (`free -m`) |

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

- `settings.conf` — Persists `WALLPAPER=` (`0`–`5`), `ACCENT=` (`0`–`4`), optional `CUSTOM_WALLPAPER=` + saved `CUSTOM_WALLPAPERS=`, `SCALE=` (`1.00`–`2.00`), `KEYBOARD_LAYOUT=`, and ordered `KEYBOARD_LAYOUTS=` (primary first).
- `pinned.conf` — Tab-separated dock pins (defaults to Terminal, Store, Files, Notepad, detected browser & Settings; customizable via **App Launcher Pin**, dock **Right-Click Context Menu**, or manual edits).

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
├── Cargo.toml                  # Unified 16-crate Rust workspace & release LTO profile
├── bin/                        # 14 stripped static x86_64 musl PIE binaries (47.84 MB total)
│   ├── rustx-shell             # Static musl pure-Rust DE + rustx-wm + Settings (4.18 MB)
│   ├── rustx-store             # Static musl bulk 102-app Store & APT Search UI (3.45 MB)
│   ├── rustx-terminal          # Static musl X11/PTY/VTE terminal w/ procedural glyphs (1.43 MB)
│   ├── rustx-web-daemon        # Static musl TurboJPEG + ADPCM audio + Files + TLS (5.29 MB)
│   ├── rustx-files             # Static musl File Manager w/ Trash & archive actions (1.76 MB)
│   ├── rustx-documents         # Static musl Universal PDF/Office/Sheet/E-Book Reader (11.25 MB)
│   ├── rustx-shot              # Static musl Screenshot Capture & Annotation Studio (4.08 MB)
│   ├── rustx-calc              # Static musl 6-Mode Scientific/Prog/Graph Calculator (1.85 MB)
│   ├── rustx-notepad           # Static musl Multi-tab Text & Code Editor (2.26 MB)
│   ├── rustx-archive           # Static musl Archive Manager + CLI backend (2.10 MB)
│   ├── rustx-monitor           # Static musl System Telemetry & Process Monitor (1.58 MB)
│   ├── rustx-photo             # Static musl Image Viewer & Slideshow (3.72 MB)
│   ├── rustx-audio             # Static musl Audio Player & 24-band Spectrum (3.13 MB)
│   └── rustx-video             # Static musl Video Player via FFmpeg/PulseAudio (1.76 MB)
├── catalog.json                # 102-app + 5-bundle curated registry synced by rustx-store
├── common/                     # Shared rustx-common crate (UI toolkit, GFX, Cram, Theme, Trash, Notify)
│   └── src/{app,cram,gfx,icons,notify,theme,trash,xrandr}.rs
├── media/                      # Shared rustx-media crate (classify, pcm_out, image/audio/video decoders)
├── daemon/                     # Axum HTTP/HTTPS+WS portal, XRandR capture, inotify quality, audio, files & clipboard
├── shell/                      # Desktop shell (panel, top-bar kbd, launcher, popups, wallpaper, Trash dock, Settings, WM)
│   └── assets/font-{regular,semibold}.ttf   # Official Inter v4.0 Regular + SemiBold TTFs
├── store/                      # Pure-Rust RustX Store, APT Search & Updates UI
├── terminal/                   # Pure-Rust X11 terminal emulator (/dev/ptmx + vte + mono fonts)
├── notepad/                    # Pure-Rust multi-tab text & code editor
├── files/                      # Pure-Rust file manager with XDG Trash & rustx-archive actions
├── archive/                    # Pure-Rust archive manager (zip/tar/flate2 + 7z/unrar)
├── monitor/                    # Pure-Rust /proc & /sys telemetry & process monitor
├── documents/                  # Pure-Rust PDF/Office/Spreadsheet/Slides/E-Book/Comic/MD reader
├── shot/                       # Pure-Rust X11 capture overlays (4x Loupe) & Annotation Studio
├── calc/                       # Pure-Rust 6-mode Scientific/Programmer/Graph/Unit/Solver calc
├── photo/                      # Pure-Rust async image viewer
├── audio/                      # Pure-Rust Symphonia + FFmpeg music player
├── video/                      # Pure-Rust FFmpeg + PulseAudio video player
├── icons/                      # 134 curated SVG/PNG app & system icons (see icons/ATTRIBUTION.md)
├── icons.tar.gz                # Compressed icon pack deployed to /usr/local/share/rustx-icons/
├── web-client/                 # Zero-dependency Obsidian Graphite portal (Auto-Fit, Crisp, WebGL1, Audio, Files)
├── docs/                       # GitHub Pages site (index.html, og-card.png, logo.svg, favicon.svg, catalog.json, icons/)
├── .github/
│   ├── workflows/{ci,release}.yml   # Automated CI checks + dual x86_64/aarch64 11-binary musl releases
│   └── ISSUE_TEMPLATE/         # Bug Report & Store App Request forms + PR template
├── CONTRIBUTING.md / SECURITY.md / CHANGELOG.md / ROADMAP.md
├── Dockerfile / docker-compose.yml
├── rustx                       # Terminal launcher: free display + port, prints browser URL
├── rustx-update                # In-place 11-binary, desktop-entry & icon self-updater
├── install.sh / arch-install.sh / pve-install.sh   # Multi-distro, Arch/CachyOS & Proxmox VE installers
└── LICENSE
```

---

## License

MIT
