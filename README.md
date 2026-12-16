# <img src="docs/logo.svg" width="32" align="absmiddle" alt="" /> rustx-web

A lightweight, pure-Rust Linux desktop and app portal for headless servers, containers, and VMs.

`rustx-web` runs native X11 processes (`rustx-shell` and 12 built-in apps) on a virtual display (`Xorg` dummy driver or `Xvfb`) without GTK, Qt, XFCE, Openbox, or VNC. `rustx-web-daemon` captures the display, encodes dirty regions with TurboJPEG and lossless PNG tiles, streams PulseAudio output, and forwards keyboard, mouse, clipboard, and file transfers to the browser client.

![rustx-web desktop](docs/screenshots/desktop.png)

## Overview

- **Browser-streamed X11 desktop:** Event-driven display capture, automatic viewport fitting, WebGL1 post-processing, PulseAudio sound, and drag-and-drop file transfer.
- **App Portal Mode:** Pin GUI apps to their own ports, open them fullscreen on demand, and launch a full Desktop Session from the native browser Control Panel.
- **Material 3 theming:** Extracts a dynamic color palette from the active preset or custom wallpaper (`Auto` or manual accent presets) and syncs it across the shell, native apps, terminal, and web portal.
- **Self-contained native suite:** Compiled as static `musl` binaries covering window management, desktop shell, terminal, file manager (with XDG Trash), app store, document viewer, screenshot studio, media players, editor, system monitor, archive manager, and calculator.

## Installation

### Proxmox VE (LXC Container)

Run on the Proxmox host to create an LXC container. **Unprivileged** is the default; choose **Hardware / Privileged** for trusted tools such as LACT that need GPU device passthrough or sysfs access.

```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/pve-install.sh)"
```

### Existing Linux Container or VM

Supports Debian, Ubuntu, Arch, Fedora, openSUSE, and Alpine:

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/install.sh | bash
```

Unattended install with custom options:

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/install.sh \
  | bash -s -- -y --res 1920x1080 --port 8080 --fps 60 --quality 78 --password changeme --tls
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

- Fresh installs open a native Setup Wizard at `http://<HOST_IP>:8080` to choose App Portal or Desktop Mode, set an optional browser password, and pin apps. To skip the wizard, pass `--mode portal` or `--mode desktop` to `install.sh`.
- Visit `/control` to manage apps or switch modes. In Desktop Mode, the main URL opens the full desktop.
- Update an existing installation via **Settings → About System → Check Updates** or by running `rustx-update`.

## Components

| Binary | Crate | Role |
| --- | --- | --- |
| `rustx-shell` | [`shell/`](shell/) | Window manager, top bar, dock, app launcher, notifications, and Settings |
| `rustx-web-daemon` | [`daemon/`](daemon/) | X11 capture stream, TurboJPEG/PNG tile encoder, audio stream, and web portal |
| `rustx-store` | [`store/`](store/) | App catalog ([`catalog.json`](catalog.json)), software bundles, and package manager integration |
| `rustx-terminal` | [`terminal/`](terminal/) | Pure-Rust PTY terminal synced to the active wallpaper palette |
| `rustx-files` | [`files/`](files/) | File manager with XDG Trash, breadcrumbs, disk usage, and archive actions |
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
```

## Configuration

- **Daemon & display (`/etc/rustx-web/config.conf`, or `RUSTX_CONFIG`):** `MODE` (`setup`, `portal`, or `desktop`), `HTTP_PORT`, `RESOLUTION`, `FPS_TARGET`, `JPEG_QUALITY`, `AUTH_PASSWORD`, `TLS_CERT`, `TLS_KEY`. Set `PORTAL_HOSTS` for additional passwordless hostnames.
- **App Portal (`~/.config/rustx-web/portal.json`, or `RUSTX_PORTAL_CONFIG`):** Pinned apps, dedicated ports, startup policy, and the secondary desktop session.
- **Desktop & appearance (`~/.config/rustx-shell/settings.conf`):** `WALLPAPER`, `ACCENT`, `THEME_SEED`, `CUSTOM_WALLPAPER`, `SCALE`, `KEYBOARD_LAYOUT`, `KEYBOARD_LAYOUTS`

## Building from Source

Requires a Rust toolchain and standard X11/build dependencies:

```bash
cargo build --release
```

For architecture notes, release history, and contribution guidelines, see [ARCHITECTURE.md](ARCHITECTURE.md), [CHANGELOG.md](CHANGELOG.md), and [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)
