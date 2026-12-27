# <img src="docs/logo.svg" width="32" align="absmiddle" alt="" /> rustx-web

A lightweight, pure-Rust Linux desktop and browser app portal for headless servers, containers, and VMs.

`rustx-web` runs native X11 sessions (`rustx-shell` and 12 built-in apps, or single-app kiosk windows) on a virtual display (`Xorg` dummy driver or `Xvfb`) without GTK, Qt, XFCE, Openbox, or VNC. `rustx-web-daemon` serves a native browser Control Panel and streams X11 sessions via TurboJPEG/PNG tiles, PulseAudio, clipboard sync, and file transfer.

![rustx-web desktop](docs/screenshots/desktop.png)

## Overview

- **App Portal & Control Panel:** Native HTML/CSS/JS Control Panel on `:8080` (no X11 stream required for the panel itself) with a first-run Setup Wizard, built-in App Store, self-updater, and per-app fullscreen ports (`:8081`, `:8082`, …) with on-demand startup, idle teardown, and automatic reopen if an app is closed.
- **Browser-streamed X11 desktop:** Event-driven `DAMAGE` capture, automatic viewport fitting via XRandR, WebGL1 post-processing, PulseAudio output, two-way clipboard, and drag-and-drop file transfer.
- **GNOME / Libadwaita theming:** Extracts a dynamic accent color from the active preset or custom wallpaper (`Auto` or GNOME 47+ accent presets) and syncs Light/Dark/System theme and reduced-motion preferences across the shell, native apps, terminal, and browser UI.
- **Self-contained static suite:** 14 stripped static `musl` binaries covering the daemon, window manager/shell (including `--kiosk` mode), app store, terminal, file manager (with XDG Trash), editor, document viewer, screenshot studio, media players, system monitor, archive manager, and calculator.

## Installation

Use a dedicated container or VM. **Anyone who can reach a passwordless session can run commands as the desktop user.** The Linux service and CLI listen on all IPv4 interfaces. Restrict access to the main and app ports before starting, including during setup. See [Security and upgrades](SECURITY.md) if you installed an older version.

One-liners download and run directly without cloning the repo (you can also download and inspect each script first or clone the repository).

### Proxmox VE (LXC Container)

Run on the Proxmox host to create a Debian LXC container. **Unprivileged** is the default; choose **Hardware / Privileged** only for trusted tools such as LACT that require GPU device passthrough or sysfs write access.

```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/pve-install.sh)"
```

The wizard asks for a browser password (4+ characters). Use `pct enter <CTID>` on the host for administration. The guest downloads the installer from GitHub (`RUSTX_REPO` and `RUSTX_BRANCH` select the source). Host ZRAM is opt-in and persists after deleting the guest.

### Existing Linux Container or VM

The installer uses apt, pacman, dnf, zypper or apk. Install Bash and curl first. On Alpine enable the community repository; on Arch start from an up-to-date system. GitHub hosts prebuilt x86_64 binaries; on aarch64 the installer needs a tagged ARM64 release with `SHA256SUMS` or a [local build](#building-from-source).

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/install.sh | sudo bash -s -- --tls
```

Omit `sudo` if you are already running as `root`. For unattended installs, provision a private password file first. The installer strips trailing newlines. `--tls` creates a self-signed certificate; verify it before entering credentials.

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/install.sh \
  | sudo bash -s -- -y --mode portal --res 1920x1080 --port 8080 \
  --fps 60 --quality 78 --password-file /root/rustx-password --tls
```

New service accounts have locked Linux passwords. By default, the installer adds only scoped passwordless sudo rules: `/usr/local/bin/rustx-store --privileged` for validated Store package operations, `/usr/local/bin/rustx-update --apply` for browser updates, and `systemctl reboot`/`reboot` for the desktop power menu. Administrators can still run `sudo rustx-update` from the host. On a dedicated trusted guest only, `--allow-sudo` grants the entire desktop unrestricted passwordless sudo and requires a browser password. Reinstalling without the flag preserves existing sudo rules.

### Arch Linux / CachyOS (On-Demand)

Installs the `rustx` CLI launcher without modifying your primary desktop session:

```bash
curl -fsSL https://raw.githubusercontent.com/maksa-git/rustx-web/master/arch-install.sh | bash
rustx --tls --password-file "$HOME/.config/rustx-password"
```

Create the private password file before launching. Run the launcher as your regular user. `rustx --bg`, `rustx status` and `rustx stop` manage a single user session. The CLI starts a desktop directly; `/control` belongs to the system service.

### Docker

Docker Compose v2 and BuildKit compile a checkout for the target CPU. The initial build needs a Rust toolchain download, network access and enough memory for release linking.

```bash
git clone https://github.com/maksa-git/rustx-web.git
cd rustx-web
docker compose up -d --build
```

Open [http://127.0.0.1:8080](http://127.0.0.1:8080). Compose publishes the panel and secondary desktop (`8089`) on loopback. Add a matching mapping such as `127.0.0.1:8081:8081` for each pinned app. Configure network protection before exposing any port remotely.

`MODE`, `RESOLUTION`, `HTTP_PORT`, `FPS_TARGET`, `JPEG_QUALITY` and the optional browser password apply once per configuration volume. Prefer `AUTH_PASSWORD_FILE` pointing to a secret readable by `desk`; `AUTH_PASSWORD` is visible in container metadata. Match the published port to `HTTP_PORT`. Subsequent starts use the saved settings.

Rebuild with `docker compose up -d --build` to update. Named volumes persist `/var/lib/rustx-web` and `/home/desk`, including the login settings, pinned apps and user files. `docker compose down -v` deletes both. Back up older containers **before** recreating them; their writable layers do not migrate into new volumes. Install additional system packages in your image.

### Access & Updates

- Fresh service installs open a Setup Wizard at `https://<HOST_IP>:8080` with `--tls`, or `http://<HOST_IP>:8080` otherwise. Pass `--mode portal` or `--mode desktop` to skip the wizard. Use `/control` to manage pinned apps and switch modes.
- `rustx-update --check` returns 0 for the same version, 10 for a different revision and other nonzero codes on error. `rustx-update --apply` (or **Apply** in Control Panel) replaces the installed bundle and restarts a registered service. Apply runs through `sudo rustx-update --apply` from the host or the scoped browser helper. Save your work first. Relaunch on-demand sessions manually.
- x86_64 updates use the checked-in binaries at a single GitHub commit (`master` by default). ARM64 updates use the latest checksummed release. Local installs report `local`, so the next check reports a different revision. Rebuild and reinstall local source changes to keep them; applying a remote update replaces them.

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

Shared libraries live in [`common/`](common/) (`rustx-common`: X11 windowing, software canvas, Libadwaita theme, spring motion engine, shared UI widgets) and [`media/`](media/) (`rustx-media`: file classification, decoding, and PCM output).

## CLI Examples

```bash
rustx --open --res 2560x1440                    # Launch an on-demand session (Arch/CachyOS)
rustx-shot --region --save ~/Pictures/shot.png  # Capture a screen region
rustx-calc --eval "sin(30) + sqrt(144)"         # Evaluate an expression from the terminal
rustx-files --trash                             # Open Trash in RustX Files
rustx-update --check                            # Check for updates from the terminal
```

## Configuration

- **Daemon & display (`/etc/rustx-web/config.conf`, or `RUSTX_CONFIG`):** `MODE` (`setup`, `portal`, or `desktop`), `HTTP_PORT`, `RESOLUTION` (up to `3840x2160`), `FPS_TARGET` (15–120), `JPEG_QUALITY` (40–95), `AUTH_PASSWORD`, `TLS_CERT`, `TLS_KEY`, `FILES_ROOT`, `PORTAL_CONFIG`, and `PORTAL_HOSTS` (extra allowed hostnames when running without a password). The installer links this file to `/var/lib/rustx-web/config.conf` so the service can save settings atomically. Preserve the link and mode `0600`.
- **App Portal (`~/.config/rustx-web/portal.json`, or `RUSTX_PORTAL_CONFIG`):** Pinned apps, dedicated ports, on-demand/always-on policy, idle timeouts, auto-reopen behavior, and the secondary desktop session.
- **Desktop & appearance (`~/.config/rustx-shell/settings.conf`):** `WALLPAPER`, `ACCENT`, `THEME_SEED`, `CUSTOM_WALLPAPER`, `SCALE`, `KEYBOARD_LAYOUT`, `KEYBOARD_LAYOUTS`.

`rustx-web-daemon --portal` requires a readable configuration file. A file without `MODE` still selects desktop mode. Requests from browsers must use the same origin, including the scheme and port, for HTTP and WebSockets. See [Security Policy](SECURITY.md) for login limits, password formats and session expiry.

## Building from Source

Use a current stable Rust toolchain, a C compiler and `libturbojpeg0-dev` (Debian/Ubuntu). To install the actual checkout, explicitly point the installer at your trusted build directory:

```bash
cargo build --locked --workspace --bins --release
sudo RUSTX_BIN_DIR="$PWD/target/release" bash install.sh --tls
```

For static binaries on either supported CPU, `docker build --target bundle --output type=local,dest=dist .` exports the same suite used by the image. Set `RUSTX_BIN_DIR="$PWD/dist"` when installing it. A native glibc build needs its runtime libraries on the destination system.

See [ARCHITECTURE.md](ARCHITECTURE.md), [CHANGELOG.md](CHANGELOG.md), [CONTRIBUTING.md](CONTRIBUTING.md), and [SECURITY.md](SECURITY.md) for architecture notes, release history, contribution checks, and security details.

## License

[MIT](LICENSE)
