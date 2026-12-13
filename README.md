<div align="center">

<img src="docs/logo.svg" width="76" alt="rustx-web logo" />

# rustx-web

**Pure-Rust Linux desktop environment with a Material 3 Expressive dynamic wallpaper UI (`rustx-shell` + `rustx-wm`), 12 built-in pure-Rust apps, 103-app Store, and a low-latency TurboJPEG web portal.**

Zero Openbox · Zero XFCE/GTK Bloat · Zero VNC/Picom · 3.7 ms Wakeup Stream · WebGL1 Deband Filter · 14 Static `musl` Binaries (`46.04 MB` Total) · `118 MB` Live LXC RAM

[![CI](https://github.com/maksa-git/rustx-web/actions/workflows/ci.yml/badge.svg)](https://github.com/maksa-git/rustx-web/actions/workflows/ci.yml)
[![Release](https://github.com/maksa-git/rustx-web/actions/workflows/release.yml/badge.svg)](https://github.com/maksa-git/rustx-web/actions/workflows/release.yml)
[![Website](https://img.shields.io/badge/Website-GitHub%20Pages-3B82F6?style=flat-square)](https://maksa-git.github.io/rustx-web/)
[![Desktop Suite](https://img.shields.io/badge/Pure--Rust%20Apps-12%20Built--In-6366F1?style=flat-square)](#built-in-pure-rust-desktop-suite)
[![RustX Store](https://img.shields.io/badge/RustX%20Store-103%20Apps%20%C2%B7%205%20Bundles-10B981?style=flat-square)](#highlights)
[![License: MIT](https://img.shields.io/badge/License-MIT-334155?style=flat-square)](LICENSE)

</div>

---

## Highlights

- **Material 3 Expressive Dynamic UI (`Google Sans Flex`):** Extracts the dominant hue from your active or custom wallpaper (`Auto` mode + 5 presets), generates contrast-calibrated pastel accents (`on_primary` / `on_tertiary`) and tonal dark surfaces, and syncs live across `rustx-wm`, `rustx-shell`, all 12 apps, `rustx-terminal`, and the browser portal (`RustX.seed` + WebSocket `type: "theme"`).
- **Zero-Compositor Glass & Mouse-First Controls:** `20 px` X11 `SHAPE` rounded windows, precomputed 1/4-res `BackdropBlur` glass, `66 px` floating pill dock with XDG Trash, 4 workspaces, 7-zone drag snapping, GNOME-style top-bar `[US ▾]` language switcher, and continuous Display Scale (`100%–200%`) with automatic browser Auto-Fit.
- **Low-Latency Hybrid Stream (`3.7 ms` wakeup RTT):** Event-driven `poll()` X11 capture, parallel strip TurboJPEG + lossless PNG UI tiles, `4:4:4` idle refine, `rustx-cram` LZ4 memory compression, PulseAudio ADPCM audio, drag-drop `/api/files*`, and WebGL1 deband/deblock filter.
- **103-App Store (`rustx-store`):** 5 one-click bundles (incl. `AI Coding Suite`: Codex, Claude, Antigravity, OpenCode 2), `135` icons, APT Search, and System Updates.

---

## Quick Start

### Proxmox VE Host *(Fresh Unprivileged LXC via TUI Wizard)*

```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/pve-install.sh)"
```

### Arch Linux / CachyOS Desktop *(Leaves `:0` untouched)*

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/arch-install.sh | bash
rustx
```

### Existing Linux Container / VM *(Debian, Ubuntu, Arch, Fedora, openSUSE, Alpine)*

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/install.sh | bash
```

Unattended install with custom options:

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/install.sh \
  | bash -s -- -y --res 1920x1080 --port 8080 --fps 60 --quality 78 --password changeme --tls
```

### Docker & Updates

```bash
docker compose up -d --build
```

- **Connect:** Open `http://<CONTAINER_IP>:8080` (`desk` / `rustx` on PVE wizard installs, `desk` / `desk` on standalone installs).
- **Update Existing Installs:** Click **Settings → About System → Check Updates** or run `rustx-update` in terminal.

---

## Examples

```bash
# Launch on-demand session on a free display & port (Arch/CachyOS)
rustx --open --res 2560x1440

# Evaluate expressions from CLI with RustX Calc
rustx-calc --eval "sin(30) + sqrt(144)"

# Capture a region (4x Pixel Loupe) or fullscreen screenshot from CLI
rustx-shot --region --save ~/Pictures/region.png
rustx-shot --full --cursor --save ~/Pictures/desktop.png

# Open Trash or a specific folder in RustX Files
rustx-files --trash
```

---

## Built-In Pure-Rust Desktop Suite (`46.04 MB` Total)

| App / Binary | `musl` Size | Key Features |
|---|---:|---|
| **`rustx-shell`** *(DE + WM + Settings)* | `3.99 MB` | Dynamic wallpaper M3 palette (`RustX.seed`), `20 px` `SHAPE` frames, `BackdropBlur`, Catmull-Rom + thresholded sharpen wallpaper filter, pill dock + Trash, `[US ▾]` language switcher, custom wallpaper picker, Display Scale slider |
| **`rustx-web-daemon`** *(Stream + Portal)* | `5.32 MB` | X11 `poll()`, `inotify` `JPEG_QUALITY` & `THEME_SEED` live sync, strip TurboJPEG + PNG tiles, WebGL1 shader, ADPCM audio, `/api/files*`, `rustls` |
| **`rustx-documents`** *(Document Suite)* | `11.11 MB` | `hayro` PDF (search/copy/unlock/Night Invert), `DOCX`/`ODT`/`PPTX`/`ODP`/`RTF`, `calamine` spreadsheets + CSV export, `EPUB`/`FB2`/`CBZ`/`XPS`/Markdown |
| **`rustx-shot`** *(Screenshot + Studio)* | `3.94 MB` | Fullscreen, Region (**4× Loupe**) & Window capture + non-destructive Studio (Arrows, Steps `#1..#N`, Highlight, Pixelate, Redact, Beautify, PNG clipboard) |
| **`rustx-photo`** *(Image Viewer)* | `3.59 MB` | Async `image`/`resvg`/`ffmpeg` decode, gallery nav, wheel zoom, rotate/flip, live `Set as Wallpaper` (updates M3 theme), Move to Trash, slideshow |
| **`rustx-store`** *(103-App Store)* | `3.26 MB` | 103 curated apps (incl. Helium, Brave, Chrome, Firefox ESR), 5 bundles, `135` icons, `--no-sandbox` LXC patching, Installed versions, APT Search & System Updates |
| **`rustx-audio`** *(Audio Player)* | `2.99 MB` | `symphonia`/`ffmpeg` + PulseAudio, 24-band Goertzel spectrum, animated **wavy M3 scrubber**, morphing Play squircle, thick volume slider, queue |
| **`rustx-notepad`** *(Text & Code Editor)* | `2.13 MB` | Multi-tab pill editor, syntax highlighting, line numbers, undo/redo, Find & Replace, X11 clipboard, unsaved guard |
| **`rustx-archive`** *(Archive Manager)* | `2.03 MB` | Pure-Rust `zip`/`tar`/`flate2` + `7z`/`unrar`/`bsdtar`, zip-slip guard, `--extract-*`/`--compress` CLI hooks for Files |
| **`rustx-files`** *(File Manager + Trash)* | `1.63 MB` | Navigation drawer pills, mounts & Trash (`--trash`), breadcrumbs, sort/filter, `Move to Trash`/`Restore`, Terminal Here, archive actions |
| **`rustx-video`** *(Video Player)* | `1.63 MB` | `ffprobe` + dual-pipe `ffmpeg` theater viewport, animated **wavy M3 scrubber**, speed cycle, loop, Info overlay, 1-click FFmpeg installer |
| **`rustx-calc`** *(Desktop Calculator)* | `1.53 MB` | Classic **Basic** (`340×480`) & **Scientific** (`580×480`) with segmented switcher, morphing keys, `DEG`/`RAD`, `2nd`, memory, History & `--eval` |
| **`rustx-monitor`** *(System Monitor)* | `1.45 MB` | Connected segmented tabs, CPU/RAM/Net/Disk cards, 60 s sparklines, per-core bars, searchable process signals & storage mounts |
| **`rustx-terminal`** *(PTY + VTE)* | `1.45 MB` | `/dev/ptmx` + VTE, live `RustX.seed` tonal palette, `4,000`-line LZ4 `rustx-cram` scrollback, procedural glyphs, drag-copy & close guard |

---

<details>
<summary><strong>Configuration, Mouse-First Controls &amp; Architecture</strong></summary>

### Configuration (`/etc/rustx-web/config.conf` & `~/.config/rustx-shell/settings.conf`)
- `config.conf`: `DESKTOP`, `RESOLUTION`, `DISPLAY_NUM`, `HTTP_PORT`, `FPS_TARGET`, `JPEG_QUALITY`, `AUTH_PASSWORD`, `TLS_CERT`, `TLS_KEY`, `AUDIO_FIFO`
- `settings.conf`: `WALLPAPER` (`0–5`), `ACCENT` (`0–5`, `0 = Auto`), `THEME_SEED`, `CUSTOM_WALLPAPER`, `SCALE` (`1.00–2.00`), `KEYBOARD_LAYOUT`, `KEYBOARD_LAYOUTS`

### Mouse-First Controls *(Zero Key Combos)*
- **Apps / Windows / Workspaces:** `Apps` (`3×3` icon), `Activities` pill, `1–4` workspace capsule, right-click titlebar (`Move to Workspace`, `Maximize`, `Minimize`, `Close`), 48 px edge/corner drag snap.
- **Trash / Theme / Layouts:** Dock **Trash** icon, **Settings → Appearance** (`Auto` wallpaper seed + 5 presets + **Choose Image...**), top-right **`[US ▾]`** layout switcher.

### Workspace Layout
- `common/` (`rustx-common`: M3 theme, `Google Sans Flex` + `Inter` fallback, `AppWindow` widgets, `rustx-cram`, XDG Trash, XRandR)
- `media/` (`rustx-media`: file routing, `PcmSink`, image/audio/video decoders)
- `daemon/`, `shell/`, `web-client/`, `bin/` (14 stripped static `musl` PIE binaries, `46.04 MB` total), `docs/` (GitHub Pages)

</details>

---

## License

MIT
