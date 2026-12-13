<div align="center">

<img src="docs/logo.svg" width="80" alt="rustx-web" />

# rustx-web

**A fast, pure-Rust Linux desktop built for containers and VMs — streamed to any browser.**

[![CI](https://github.com/maksa-git/rustx-web/actions/workflows/ci.yml/badge.svg)](https://github.com/maksa-git/rustx-web/actions/workflows/ci.yml)
[![Website](https://img.shields.io/badge/Website-GitHub%20Pages-3B82F6?style=flat-square)](https://maksa-git.github.io/rustx-web/)
[![Binaries](https://img.shields.io/badge/14%20Static%20Binaries-46.05%20MB-6366F1?style=flat-square)](#whats-included)
[![License: MIT](https://img.shields.io/badge/License-MIT-334155?style=flat-square)](LICENSE)

<br />

<img src="docs/screenshots/desktop.png" alt="rustx-web desktop with dynamic wallpaper Material 3 palette, RustX Monitor and RustX Calc" width="100%" />

</div>

## Why rustx-web?

- **Tiny footprint:** 14 static `musl` binaries (`46.05 MB` total) and `~118 MB` idle LXC RAM — no GTK, XFCE, Openbox, or VNC bloat.
- **Dynamic Material 3 UI:** Extracts colors from your preset or custom wallpaper (`Auto` + 5 themes) and syncs them live across windows, apps, terminal, and web portal.
- **Crisp, low-latency stream:** Event-driven X11 capture, parallel TurboJPEG + lossless PNG UI tiles, PulseAudio sound, drag-and-drop file transfer, and browser Auto-Fit.
- **12 built-in apps + 103-app Store:** Files with Trash, Documents, Screenshot Studio, Calculator, Notepad, Archive Manager, System Monitor, Photo, Audio, Video, Terminal, and App Store.

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/store.png" alt="RustX Store on Nebula Violet theme" /><br />
      <sub><strong>103-App Store</strong> · 1-click bundles, Helium, browsers &amp; AI tools</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/apps.png" alt="RustX Files and RustX Notepad on Emerald Aurora theme" /><br />
      <sub><strong>Built-In Apps</strong> · Files + XDG Trash &amp; syntax-highlighted Notepad</sub>
    </td>
  </tr>
</table>

## Quick Start

**Proxmox VE Host** *(creates an unprivileged LXC container)*
```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/pve-install.sh)"
```

**Existing Linux Container or VM** *(Debian, Ubuntu, Arch, Fedora, openSUSE, Alpine)*
```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/install.sh | bash
```

**Arch Linux / CachyOS Desktop** *(runs on demand, leaves your main session untouched)*
```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/arch-install.sh | bash
rustx
```

Open `http://<CONTAINER_IP>:8080` in your browser (`desk` / `rustx` on Proxmox wizard installs, `desk` / `desk` on standalone installs).  
To update anytime, open **Settings → About System → Check Updates** or run `rustx-update`.

<details>
<summary>Docker, unattended install flags &amp; CLI examples</summary>

```bash
# Docker
docker compose up -d --build

# Unattended install with custom resolution, port & password
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/install.sh \
  | bash -s -- -y --res 1920x1080 --port 8080 --fps 60 --quality 78 --password changeme --tls

# Handy CLI shortcuts
rustx --open --res 2560x1440                      # Launch Arch on-demand session
rustx-shot --region --save ~/Pictures/shot.png    # Region screenshot (4x pixel loupe)
rustx-calc --eval "sin(30) + sqrt(144)"           # Evaluate math from terminal
rustx-files --trash                               # Open Trash in RustX Files
```

</details>

## What's Included

| Binary | Size | Role |
|---|---:|---|
| **`rustx-shell`** | `3.99 MB` | Window manager, top bar, dock, launcher, Trash & 4-tab Settings |
| **`rustx-web-daemon`** | `5.33 MB` | X11 capture stream, TurboJPEG/PNG tiles, WebGL1 filter, audio & file portal |
| **`rustx-store`** | `3.27 MB` | 103 curated apps (Helium, Brave, Chrome, AI tools), 5 bundles & APT Search |
| **`rustx-documents`** | `11.11 MB` | PDF (search/unlock), DOCX/ODT/PPTX, Excel/ODS spreadsheets, EPUB/CBZ/Markdown |
| **`rustx-shot`** | `3.94 MB` | Fullscreen, Window & Region (4× Loupe) capture + annotation Studio |
| **`rustx-photo`** | `3.59 MB` | Fast image viewer, gallery navigation, Set as Wallpaper & slideshow |
| **`rustx-audio`** | `2.99 MB` | Audio player with spectrum visualizer & wavy scrubber |
| **`rustx-notepad`** | `2.12 MB` | Multi-tab text & code editor with syntax highlighting & Find/Replace |
| **`rustx-archive`** | `2.03 MB` | Archive browser & extractor (`zip`, `tar.gz`, `7z`, `rar`) |
| **`rustx-files`** | `1.63 MB` | File manager with XDG Trash, breadcrumbs, disk usage & archive hooks |
| **`rustx-video`** | `1.63 MB` | Video player (`ffmpeg`/`ffprobe`) with speed controls & wavy scrubber |
| **`rustx-calc`** | `1.53 MB` | Classic Basic & expandable Scientific calculator with history |
| **`rustx-monitor`** | `1.45 MB` | Live CPU, RAM, network, disk sparklines & process manager |
| **`rustx-terminal`** | `1.45 MB` | Pure-Rust PTY terminal synced to active wallpaper theme |

<details>
<summary>Configuration &amp; workspace layout (`46.05 MB` total across 14 static binaries)</summary>

- `/etc/rustx-web/config.conf`: `DESKTOP`, `RESOLUTION`, `DISPLAY_NUM`, `HTTP_PORT`, `FPS_TARGET`, `JPEG_QUALITY`, `AUTH_PASSWORD`, `TLS_CERT`, `TLS_KEY`, `AUDIO_FIFO`
- `~/.config/rustx-shell/settings.conf`: `WALLPAPER` (`0–5`), `ACCENT` (`0–5`, `0 = Auto`), `THEME_SEED`, `CUSTOM_WALLPAPER`, `SCALE` (`1.00–2.00`), `KEYBOARD_LAYOUT`, `KEYBOARD_LAYOUTS`
- Workspace crates: `common/`, `media/`, `daemon/`, `shell/`, `store/`, `terminal/`, `notepad/`, `files/`, `archive/`, `monitor/`, `photo/`, `audio/`, `video/`, `documents/`, `shot/`, `calc/`

</details>

## License

MIT
