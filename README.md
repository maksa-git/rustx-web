# <img src="docs/logo.svg" width="32" align="absmiddle" alt="" /> rustx-web

A lightweight, pure-Rust Linux desktop and browser app portal for headless servers, containers, and VMs.

`rustx-web` runs native X11 sessions (`rustx-shell` and 12 built-in apps, or single-app kiosk windows) on a virtual display (`Xorg` dummy driver or `Xvfb`) without GTK, Qt, XFCE, Openbox, or VNC. `rustx-web-daemon` serves a native browser Control Panel and streams X11 sessions via TurboJPEG/PNG tiles, PulseAudio, clipboard sync, and file transfer.

![rustx-web desktop](docs/screenshots/desktop.png)

## Overview

- **App Portal & Control Panel:** Native HTML/CSS/JS Control Panel on `:8080` (no X11 stream required for the panel itself) with a first-run Setup Wizard, built-in App Store, self-updater, and per-app fullscreen ports (`:8081`, `:8082`, …) with on-demand startup, idle teardown, and automatic reopen if an app is closed.
- **Browser-streamed X11 desktop:** Event-driven `DAMAGE` capture, automatic viewport fitting via XRandR, WebGL1 post-processing, PulseAudio output, two-way clipboard, and drag-and-drop file transfer.
- **Material 3 theming:** Extracts a dynamic color palette from the active preset or custom wallpaper (`Auto` or manual presets) and syncs it across the shell, native apps, terminal, and browser UI.
- **Self-contained static suite:** 14 stripped static `musl` binaries covering the daemon, window manager/shell (including `--kiosk` mode), app store, terminal, file manager (with XDG Trash), editor, document viewer, screenshot studio, media players, system monitor, archive manager, and calculator.

## Installation

### Proxmox VE (LXC Container)

Run on the Proxmox host to create a Debian LXC container. **Unprivileged** is the default; choose **Hardware / Privileged** only for trusted tools such as LACT that require GPU device passthrough or sysfs write access.

```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/pve-install.sh)"
```

### Existing Linux Container or VM

Supports Debian, Ubuntu, Arch, Fedora, openSUSE, and Alpine (`x86_64` and `aarch64`):

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/install.sh | bash
```

Unattended install with custom options:

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/install.sh \
  | bash -s -- -y --mode setup --res 1920x1080 --port 8080 --fps 60 --quality 78 --password changeme --tls
```

### Arch Linux / CachyOS (On-Demand)

Installs the `rustx` CLI launcher without modifying your primary desktop session:

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/arch-install.sh | bash
rustx
```

### Docker

```bash
docker compose up -d --build
```

### Access & Updates

- Fresh installs open a native Setup Wizard at `http://<HOST_IP>:8080` to choose **App Portal Mode** or **Desktop Mode**, set an optional browser password, and pin apps. Pass `--mode portal` or `--mode desktop` to `install.sh` to skip the wizard.
- Open `/control` anytime to manage pinned apps, install packages from the browser App Store, check/apply updates, or switch between App Portal and Desktop modes.
- You can also update from **Settings → About System → Check Updates** inside the desktop or by running `rustx-update`.

## Components

| Binary | Crate | Role |
| --- | --- | --- |
| `rustx-web-daemon` | [`daemon/`](daemon/) | Native browser Control Panel, app supervisor, X11 capture stream, TurboJPEG/PNG tiles, audio, and file portal |
| `rustx-shell` | [`shell/`](shell/) | Window manager, top bar, dock, launcher, notifications, Settings, and `--kiosk` single-app WM mode |
| `rustx-store` | [`store/`](store/) | Curated app catalog ([`catalog.json`](catalog.json)), starter bundles, package search, and headless CLI backend for the browser Store |
| `rustx-terminal` | [`terminal/`](terminal/) | PTY terminal synced to the active wallpaper palette |
| `rustx-files` | [`files/`](files/) | File manager with XDG Trash, breadcrumbs, thumbnails, disk usage, and archive actions |
| `rustx-notepad` | [`notepad/`](notepad/) | Multi-tab text and code editor with syntax highlighting and Find/Replace |
| `rustx-documents` | [`documents/`](documents/) | Reader for PDF, DOCX/ODT/PPTX, XLSX/ODS/CSV, EPUB/CBZ, and Markdown |
| `rustx-shot` | [`shot/`](shot/) | Fullscreen, window, and region screenshot capture with annotation studio |
| `rustx-photo` | [`photo/`](photo/) | Image viewer with gallery navigation, slideshow, and wallpaper setter |
| `rustx-audio` | [`audio/`](audio/) | Audio player with spectrum visualizer and playlist queue |
| `rustx-video` | [`video/`](video/) | Video player (`ffmpeg`/`ffprobe`) with speed controls and seek bar |
| `rustx-archive` | [`archive/`](archive/) | Archive browser and extractor (`zip`, `tar`, `tar.gz`, `7z`, `rar`) |
| `rustx-monitor` | [`monitor/`](monitor/) | System monitor with per-CPU history, memory/network/disk graphs, and process manager |
| `rustx-calc` | [`calc/`](calc/) | Basic and scientific calculator with history and `--eval` CLI mode |

Shared libraries live in [`common/`](common/) (`rustx-common`: X11 windowing, software canvas, Material 3 theme, shared UI widgets) and [`media/`](media/) (`rustx-media`: file classification, decoding, and PCM output).

## CLI Examples

```bash
rustx --open --res 2560x1440                    # Launch an on-demand session (Arch/CachyOS)
rustx-shot --region --save ~/Pictures/shot.png  # Capture a screen region
rustx-calc --eval "sin(30) + sqrt(144)"         # Evaluate an expression from the terminal
rustx-files --trash                             # Open Trash in RustX Files
rustx-update --check                            # Check for updates from the terminal
```

## Configuration

- **Daemon & display (`/etc/rustx-web/config.conf`, or `RUSTX_CONFIG`):** `MODE` (`setup`, `portal`, or `desktop`), `HTTP_PORT`, `RESOLUTION`, `FPS_TARGET`, `JPEG_QUALITY`, `AUTH_PASSWORD`, `TLS_CERT`, `TLS_KEY`, `FILES_ROOT`, `PORTAL_CONFIG`, and `PORTAL_HOSTS` (extra allowed hostnames when running without a password).
- **App Portal (`~/.config/rustx-web/portal.json`, or `RUSTX_PORTAL_CONFIG`):** Pinned apps, dedicated ports, on-demand/always-on policy, idle timeouts, auto-reopen behavior, and the secondary desktop session.
- **Desktop & appearance (`~/.config/rustx-shell/settings.conf`):** `WALLPAPER`, `ACCENT`, `THEME_SEED`, `CUSTOM_WALLPAPER`, `SCALE`, `KEYBOARD_LAYOUT`, `KEYBOARD_LAYOUTS`.

## Building from Source

Requires a Rust toolchain and `libturbojpeg0-dev` (on Debian/Ubuntu):

```bash
cargo build --release
```

See [ARCHITECTURE.md](ARCHITECTURE.md), [CHANGELOG.md](CHANGELOG.md), [CONTRIBUTING.md](CONTRIBUTING.md), and [SECURITY.md](SECURITY.md) for architecture notes, release history, contribution checks, and security details.

## License

[MIT](LICENSE)
