<div align="center">

# rustx-web

**Pure-Rust Linux desktop, custom X11 window manager (`rustx-wm`), bulk 95-app Store (`rustx-store`), lightweight terminal (`rustx-terminal`), and TurboJPEG web portal streamed straight to your browser.**

Zero Openbox · Zero XFCE/GTK Bloat · Zero VNC/Electron · 4 Static `musl` Binaries (`10.2 MB` Total) · Proxmox VE Host & Container Installers

[![Website](https://img.shields.io/badge/Website-GitHub%20Pages-3B82F6?style=flat-square)](https://maksa-git.github.io/rustx-web/)
[![Distros](https://img.shields.io/badge/Debian%20%7C%20Ubuntu%20%7C%20Arch%20%7C%20Fedora%20%7C%20openSUSE%20%7C%20Alpine-Supported-0F172A?style=flat-square)](#quick-start)
[![RustX Store](https://img.shields.io/badge/RustX%20Store-95%20Apps%20%C2%B7%204%20Bundles-10B981?style=flat-square)](#rustx-store)
[![Unprivileged LXC](https://img.shields.io/badge/Proxmox%20LXC-Unprivileged-059669?style=flat-square)](#proxmox-ve-lxc-profile)
[![License: MIT](https://img.shields.io/badge/License-MIT-334155?style=flat-square)](LICENSE)

</div>

---

## Showcase

<div align="center">

![rustx-web desktop with fastfetch and solid KDE-style bottom bar](docs/desktop-overview.jpg)

*Pure-Rust `rustx-shell` + `rustx-wm` + `rustx-terminal` running `fastfetch` (`Locale: C.UTF-8`) at `2560x1440` (`125%` scale) inside an unprivileged Debian 13 Proxmox LXC (`~100–130 MB` container RAM used, zero GTK/XFCE/Openbox packages).*

![RustX Store with 95 curated apps and 1-click bundles](docs/rustx-store.jpg)

***RustX Store (`rustx-store`)** — 95 curated apps across 9 categories, 4 one-click starter bundles, multi-select batch `apt` + official `.deb`/tarball installer, live APT search, and automatic `--no-sandbox` LXC wrapper patching.*

![rustx-terminal running btop with procedural Braille graphs](docs/terminal-btop.jpg)

***`rustx-terminal` running `btop++`** — Pixel-exact procedural Unicode Braille graphs (`U+2800..U+28FF`), rounded Box Drawing (`╭─╮│╰─╯`), synchronized output (`?2026`), and SGR mouse tracking (`?1006`).*

![RustX Settings Display and Scaling](docs/settings-display.jpg)

***RustX Settings (`Display`)** — Live `100%`–`200%` HiDPI scaling (`Xft.dpi` + root `RESOURCE_MANAGER` live propagation) and one-click virtual display resolution switching (`720p` to `4K`).*

![RustX Settings Appearance](docs/settings-appearance.jpg)

***RustX Settings (`Appearance`)** — 6 procedural aurora radial-mesh wallpapers and zero-compositor Obsidian Glass desktop styling.*

</div>

---

## Highlights

- **RustX Store (`rustx-store`, 3.2 MB, 0 MB idle RAM)** — Standalone pure-Rust X11 bulk App Store backed by a GitHub-syncable [`catalog.json`](catalog.json) with embedded SVG/PNG app icons rendered cleanly via pure-Rust `resvg` + `png`:
  - **95 curated apps across 9 categories** (`Browsers`, `Dev & IDEs`, `Files & Utils`, `System & TUI`, `Media`, `Graphics & 3D`, `Office & Docs`, `Comms & Net`, `Security & VPN`) — zero bloat, zero Snap wrappers.
  - **4 one-click starter bundles** (`Daily Essentials`, `Dev Workstation`, `Sysadmin Pack`, `Creative Studio`) plus **Queue All Shown** and multi-select batch execution.
  - Combines native repo installs (`apt`, `pacman`, `dnf`, `apk`) in a single batched transaction with official upstream `.deb`/tarball/repo recipes (`Chrome`, `Brave`, `Vivaldi`, `LibreWolf`, `Zen Browser`, `VS Code`, `VSCodium`, `Sublime Text`, `DBeaver`, `Bruno`, `Obsidian`, `Discord`, `Telegram`, `LocalSend`, `RustDesk`, `Bitwarden`, `Tailscale`, `Yazi`, `Lazygit`).
  - Automatically patches Chromium/Electron `.desktop` launchers with `--no-sandbox --disable-dev-shm-usage` so GUI apps work cleanly inside unprivileged Proxmox LXCs.
  - Built-in **APT Search** tab (`apt-cache search`) for installing any Debian package, plus live progress bar, toggleable output log drawer, **Launch**, and **Remove** buttons.
- **Built-in `rustx-wm` & Obsidian Aurora Desktop (`rustx-shell`, 2.8 MB)** — Pure-Rust X11 window manager and desktop shell replacing Openbox, XFCE, and KDE Panels with real SVG/PNG app icons across dock, launcher, top bar, window titlebars, and Settings (`resvg`):
  - Full-width solid KDE-style bottom taskbar with dynamic running-app grouping, focus/multi-window/minimized pills, persistent pinning (`~/.config/rustx-shell/pinned.conf`), and right-click context menus.
  - Centered spawns, edge snapping, 8-edge resize, CSD `_NET_WM_MOVERESIZE` / `WM_CHANGE_STATE`, work-area clamping below/above bars, searchable App Launcher with 1-click pinning, and **RustX Settings** (procedural backdrops, live `100%`–`200%` scaling, resolution switching `1280x720`–`3840x2160`).
- **Custom `rustx-terminal` (1.4 MB)** — Pure-Rust `/dev/ptmx` + `vte` X11 terminal:
  - Enforces `LANG=C.UTF-8` out of the box, 24-bit TrueColor + 256-color palette, procedural Braille/Block/Box Drawing glyphs, DEC synchronized output (`?2026`), SGR/X10 mouse reporting (`?1000`/`?1002`/`?1003`/`?1006`, `Shift` bypass), `CSI b` (`REP`), double-click word selection, 2000-line scrollback, clipboard (`Ctrl+Shift+C/V`), and live DPI/zoom rescaling.
- **2-Gear TurboJPEG Browser Stream (`rustx-web-daemon`, 2.8 MB) & Frosted Web Portal** — MIT-SHM + XDamage dirty-rect capture, pinned 60 FPS active / 1 FPS idle heartbeat, zero-client CPU sleep, bottom-right auto-hiding control pill (clear of panels and window close buttons), clipboard paste modal, FPS pointer-lock mode, and fullscreen keyboard capture.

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

- **Default login:** `desk` / `rustx` for **Proxmox Host TUI installs** *(customizable in the wizard)*, or `desk` / `desk` for standalone `install.sh` installs *(both configured with passwordless `sudo`)*.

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
| Bypass TUI Mouse for Text Select | Hold `Shift` + Drag in `rustx-terminal` |
| Toggle Pointer Lock (FPS Mode) | `Ctrl + Alt + M` *(or browser bottom-right pill)* |

---

## Measured Footprint (Debian 13 LXC)

| Component | Binary Size | Idle / Live RSS | Notes |
|---|---:|---:|---|
| `bin/rustx-shell` *(DE + `rustx-wm`)* | 2.8 MB | ~24 MB | Static `musl` PIE binary (`resvg` icons, 0 external WM/panel deps) |
| `bin/rustx-store` *(95-App Store)* | 3.2 MB | 0 MB closed | Event-driven X11 + self-pipe worker + 115 embedded SVG/PNG icons |
| `bin/rustx-terminal` *(PTY + VTE)* | 1.4 MB | ~22 MB | Static `musl` PIE binary, 0 GTK/VTE deps |
| `bin/rustx-web-daemon` *(Stream + Input)* | 2.8 MB | ~10–17 MB | Static `musl` PIE + static `libturbojpeg` |
| `Xvfb :0` + `systemd` base | System | ~55 MB | Total idle container RAM **~98–130 MB** |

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

### User Shell Files (`~/.config/rustx-shell/`)

- `settings.conf` — Persists `WALLPAPER=` preset (`0`–`5`) and `SCALE=` (`1.00`–`2.00`).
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
├── bin/
│   ├── rustx-shell          # Static x86_64 musl pure-Rust DE + rustx-wm + Settings
│   ├── rustx-store          # Static x86_64 musl bulk 95-app Store & APT Search UI
│   ├── rustx-terminal       # Static x86_64 musl X11/PTY/VTE terminal w/ procedural glyphs
│   └── rustx-web-daemon     # Static x86_64 musl XShm + XDamage + SIMD TurboJPEG server
├── catalog.json             # 95-app + 4-bundle curated registry synced by rustx-store
├── icons/                   # 115 curated SVG/PNG app & system icons (see icons/ATTRIBUTION.md)
├── icons.tar.gz             # Compressed icon pack deployed to /usr/local/share/rustx-icons/
├── daemon/                  # Axum WebSocket server, XDamage capture & binary XTest input
├── shell/                   # Desktop shell, HiDPI canvas renderer, Settings & rustx-wm
├── store/                   # Pure-Rust RustX Store application
├── terminal/                # Pure-Rust X11 terminal emulator (/dev/ptmx + vte + fontdue)
├── web-client/              # Zero-dependency HTML/CSS/JS browser portal
├── docs/                    # GitHub Pages site (index.html, catalog.json, icons/) & screenshots
├── install.sh               # Existing container installer (apt, pacman, dnf, zypper, apk)
├── pve-install.sh           # Proxmox VE host TUI LXC provisioner
└── LICENSE
```

---

## License

MIT
