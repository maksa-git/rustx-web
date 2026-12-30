# Changelog

All notable changes to `rustx-web` are documented in this file.

## v2.4.2 — Exact GNOME 47/48 Dark Libadwaita Polish

- **Two-Pane Split Views & Seamless Headerbars (`common/`, `shell/`, `files/`, `store/`, `monitor/`, `archive/`, `documents/`, `shot/`):** Full-height `#2e2e32` sidebars with integrated headerbars and crisp `1px` dark (`#18181b`) vertical split dividers, horizontal section hairlines, soft neutral translucent active pills (`rgba(255,255,255,0.11)`, `9px` radius — no solid blue fills or left accent bars), and seamless `#222226`/`#1d1d20` content headerbars with no unscrolled bottom borders.
- **Borderless Tonal Cards & GNOME 47/48 Controls (`common/src/ui.rs`, `common/src/theme.rs`, `shell/src/settings.rs`, `shell/src/wm.rs`):** Borderless `#303034` `12px` `AdwPreferencesGroup` cards with bold headings above and `1px` subtle internal row dividers, `46×26` `#525256`/`#3584e4` pill switches, neutral segmented toggles (`#3a3a3e` track, `#555559` active), thin `3–4px` sliders with crisp light circular knobs, `#3584e4` radio dots, circular `#343438` `24px` monochrome WM window buttons (no colored close button), and `#303034` info banners with circled `i` icons.
- **Pitch-Black Top Bar, Floating Dock & `24px` Quick Settings (`shell/src/panel.rs`, `shell/src/popups.rs`, `shell/src/launcher.rs`):** Thin `30px` `#000000` top bar with white active workspace pill and monochrome symbolic status cluster, `#222226` `22px` floating dock capsule with crisp 3×3 Show Apps dots, `24px` `#2a2a2e` Quick Settings popover (4 circular `34px` action buttons, white-filled live scale slider, 2×2 full-pill quick toggles), and centered `#3a3a3e` pill launcher search bar.
- **Nautilus-Style Files, Refreshed Icons & Media OSD (`files/`, `icons/`, `docs/icons/`, `photo/`, `audio/`, `video/`):** Upgraded `rustx-files.svg` and `files/src/icons.rs` to authentic GNOME 47/48 two-tone blue folders (`#3584e4`/`#438de6` back tab + `#99c1f1` sky-blue front flap + engraved darker-blue symbolic emblems), wide `#36363a` `9px` pill pathbar, decluttered 32 icon pairs synced to `icons.tar.gz`, and `#2a2a2e` rounded pill OSDs with thin white sliders across `video/`, `audio/`, `photo/`, and `shot/`.
- **Web Client Parity (`web-client/`):** Aligned `adwaita-tokens.css` (`--headerbar-bg-color: #222226`, `--card-bg-color: #303034`, `--popover-bg-color: #2a2a2e`, `--dialog-bg-color: #2a2a2e`), `portal.css`, and `style.css` to borderless `#303034` `12px` cards, neutral segmented switches, `#525256`/`#3584e4` switches, `#36363a` pill inputs, pitch-dark floating control bar, and Quick-Settings-style white-filled volume slider while keeping `65–120ms` adaptive motion intact.
- **Release & Verification:** Removed unused `adwaita` import in `monitor/src/ui_other.rs`, rebuilt all 14 stripped static `x86_64-unknown-linux-musl` binaries, regenerated deterministic `icons.tar.gz` and `SHA256SUMS`, and passed packaging checks.

## v2.4.1 — Fix First-Run Setup Config Persistence

- Fixed `Save service configuration` failing with `Operation failed. See the service log.` when finishing setup or saving mode/password on fresh installations where `/etc/rustx-web/config.conf` is a symlink to `/var/lib/rustx-web/config.conf`.
- `rustx-web-daemon` now resolves its default config path to `/var/lib/rustx-web/config.conf` when it is a regular file while keeping `atomic_write()` symlink refusal intact, so both existing installs upgraded via `rustx-update` and fresh installs work seamlessly.
- `install.sh` now explicitly sets `RUSTX_CONFIG=/var/lib/rustx-web/config.conf` in `rustx-web-session`, the systemd unit, and the OpenRC init script.
- Logged full error cause chains (`{error:#}`) in `ApiError::internal` so service journal entries show the exact underlying failure.
- Rebuilt static `x86_64-unknown-linux-musl` `bin/rustx-web-daemon` and updated `SHA256SUMS`.

## v2.4.0 — Dark Libadwaita Unification & Analytical Micro-Motion

- **Analytical Few-Frame Micro-Motion Engine (`common/src/motion.rs`):** Replaced multi-step Euler integration with exact closed-form damped harmonic oscillator stepping (underdamped, critically damped, and overdamped regimes) that stays unconditionally stable and frame-rate independent under dropped frames or low FPS. Tightened presets (`MICRO`, `PRESS`, `SNAPPY`, `SETTLE`, `SMOOTH`, `BOUNCY`) to crisp ~75–155 ms micro-animations, lowered active tick rate to `ACTIVE_TICK_MS = 24` (~41 Hz while animating, strictly asleep when idle), and raised `MAX_DT_SECS = 0.120` so frame drops converge in 1–2 ticks.
- **Adaptive Low-FPS Web Client (`web-client/`):** Tightened CSS motion tokens to 65–120 ms, added `[data-motion="low-fps"]` / `[data-motion="reduced"]` modes, switched `springs.js` to analytical stepping with zero reflow stagger, and wired `player.js` to detect low active stream FPS / evicted batches / rAF gaps and gracefully throttle decorative transitions and blur (ignoring idle 1 FPS ticks). Unified viewer OSD bar, portal cards, dialogs, and favicon to restrained dark GNOME Libadwaita.
- **GNOME / Libadwaita Dark UI Across Shell & All 12 Native Apps (`shell/`, `store/`, `files/`, `monitor/`, `archive/`, `terminal/`, `notepad/`, `calc/`, `shot/`, `photo/`, `audio/`, `video/`, `documents/`):** Unified dark surfaces, hairline borders, status-page empty states, linked headerbar/toolbar groups, pill/slider geometry, GNOME Console ANSI palette, anti-aliased WM window button symbols, and restrained translucent tint alphas with crisp 2–5 frame hover/press/reveal feedback and zero idle CPU spin.
- **Refreshed SVG Icon Set (`icons/`, `docs/icons/`, `icons.tar.gz`):** Rebuilt 36 icon pairs (72 SVGs) — all 16 `rustx-*`, 12 `cat-*` rounded-squircle badges, 5 system icons, and 3 dark-mode logo visibility fixes (`docker`, `rust`, `tailscale`) — synced across `icons/`, `docs/icons/`, and `icons.tar.gz`, with zero SVG filters or embedded rasters for faster `resvg` rendering.
- **Compile & Release Verification:** Fixed two borrow-checker errors caught during workspace compilation (`photo/src/main.rs`, `files/src/main.rs`), rebuilt all 14 stripped static `x86_64-unknown-linux-musl` binaries, and updated `SHA256SUMS`.

## Unreleased — Provisioning and packaging

- New Linux service accounts have locked passwords and, by default, receive only scoped passwordless sudo rules for validated Store package operations, `rustx-update --apply` and container reboot. Unrestricted sudo requires `--allow-sudo`. Review [existing installations](SECURITY.md#existing-installations) for legacy credentials and permissions.
- The Proxmox wizard asks for a browser password and leaves host ZRAM disabled by default. Use `pct enter` for guest administration.
- Docker builds the source checkout. Compose publishes ports on loopback and persists the configuration and home directory. Back up older container data before recreating containers.
- Installers and updates share bundle checks and staging. ARM64 downloads require a release checksum manifest. See [building from source](README.md#building-from-source) for local builds on either architecture.

## v2.3.2 — Pixel-inspired Material 3 Expressive

- Added twilight-indigo surfaces, periwinkle controls, and pastel icon badges to the native desktop and apps, with opaque app canvases and more visible wallpaper blur behind the top bar, dock, calendar, and launcher.
- Refined the shared window controls, Settings card groups and scale slider, and compact vector toolbars in Shot, Files, Store, and Notepad.
- Kept the seven v2.3.1 snap zones and rebuilt the static x86-64 and ARM64 bundles.

## v2.3.1 — Window Snapping & Native Expressive Polish

- Preserved the native half, quarter, and maximize snap zones and restored reliable drag-to-snap previews and drops, including when dragging an already snapped window.
- Added segmented rows to Settings and the Launcher, connected Notepad toolbar groups, and more prominent headings and borderless tonal cards in Store. Fixed the clipped titlebar icon visible when opening Notepad over another app.
- Added **Desktop transparency** in **RustX Settings → Appearance**, on by default. The top bar, dock, calendar, and launcher sample the cached wallpaper blur.

## v2.3.0 — Twilight Material 3 Expressive

- Shared the twilight-blue and sunrise-amber palette between the browser client and native tools. Updated the desktop chrome, launcher, Settings, Files, Store, and shared controls.
- Added **Browser settings** with a light theme and a **Transparency & Blur** switch. Frosted browser overlays are on by default; turning them off makes those surfaces opaque.
- Embedded revisioned browser assets in the daemon. An already-open tab from v2.2 or earlier may need one normal reload after updating; newer clients detect asset changes on reconnect.
- Rebuilt the x86-64 binaries used by existing installations on `master` and packaged both architectures as release artifacts.

## v2.2.0 — Material 3 Expressive Redesign, Dynamic Wallpaper Palette & Google Sans Flex

- **Dynamic Wallpaper-Driven Palette (`common/src/theme.rs`, `shell/src/main.rs`):** Added `extract_wallpaper_seed` and full Material 3 dark tonal generation (`AccentPalette::from_seed`) with WCAG-calibrated bright pastel accents (`primary` / `tertiary`), matching dark `on_primary` / `on_tertiary` foreground ink, and tinted surface hierarchy (`bg_deep`..`surface_active`). Defaults to `Auto` alongside 5 curated presets (`Cobalt`, `Orchid`, `Sage`, `Coral`, `Sky`), broadcast live over X11 `RESOURCE_MANAGER` (`RustX.seed: #RRGGBB`) and persisted via `THEME_SEED=`.
- **Google Sans Flex Typography & Expressive Primitives (`shell/assets/`, `common/src/gfx.rs`, `common/src/app.rs`):** Bundled `Google Sans Flex` Regular & SemiBold with transparent per-glyph `Inter Regular` fallback; added asymmetric `fill_rounded_rect_corners` (for connected segmented pills), thick pill `draw_slider`, animated `draw_wavy_slider`, and flat tonal full-pill/squircle buttons & modals across the entire shared toolkit.
- **WM, Shell & All 12 Pure-Rust Apps Overhauled:**
  - `rustx-wm` (`20 px` X11 `SHAPE` corners, `42 px` header, circular window controls), `rustx-shell` (`38 px` pill top bar, `66 px` floating dock, flat `BackdropBlur`), and 4-tab `rustx-settings` (pill Navigation Drawer, `Auto` wallpaper seed preview, `rustx-web 2.2`).
  - `rustx-calc` (connected `Basic|Scientific` segmented pill, `22 px` readout card, pill/squircle morphing keys, `accent.on_primary` equals), `rustx-audio` & `rustx-video` (animated wavy timeline scrubbers, morphing Play/Pause squircles), `rustx-monitor` (connected segmented tabs, `20 px` flat metric cards), `rustx-store`, `rustx-files`, `rustx-archive`, `rustx-notepad`, `rustx-photo`, `rustx-documents`, `rustx-shot` (`capture.rs` HUDs + Studio), and live-synced `rustx-terminal`.
- **README Visual Refresh & `rustx-notepad` Tokenizer Fix (`README.md`, `docs/screenshots/`, `notepad/src/buffer.rs`):** Simplified `README.md` with 3 live `1440×900` desktop/Store/app screenshots ([desktop.png](docs/screenshots/desktop.png), [store.png](docs/screenshots/store.png), [apps.png](docs/screenshots/apps.png)) and fixed a 100% CPU hang in `tokenize_line` whenever Rust/C/JS lines contained `#` (e.g., `#[inline]`, `#include`) or `/` (`bin/rustx-notepad`: `2.12 MB`, `46.05 MB` total across all 14 stripped static `musl` binaries).
- **Unified `docs/logo.svg` Brand Identity (`icons/rustx-logo.svg`, `shell/`, `web-client/`, `docs/`):** Replaced the legacy blue portal/favicon/OG-card icon and misplaced settings/about icons with `docs/logo.svg` (converting the `rustx` wordmark to exact `Google Sans Flex` `<path>` outlines in `rustx-logo.svg` for `resvg`) across `web-client/favicon.svg`, `docs/favicon.svg`, `web-client/index.html` (Login Modal + Connection Overlay), `docs/og-card.png`, `docs/index.html`, the top-bar **Activities** pill, **Settings → About System** (`TabAbout`, hero card, version pill), and default system notifications (`136` icons in `icons.tar.gz`, `bin/rustx-shell`: `3.99 MB`, `bin/rustx-web-daemon`: `5.33 MB`, `bin/rustx-store`: `3.27 MB`, `46.05 MB` total across all 14 stripped static `musl` binaries).
- **Helium Browser in RustX Store (`catalog.json`, `docs/catalog.json`, `icons/helium.svg`):** Added **Helium** (`id: helium`, `browsers` category, `103` total Store apps, `135` icons in `icons.tar.gz`), wired to the official `imputnet/helium-linux` APT repository (`pkg.helium.computer/deb`, `helium-bin`), Arch AUR (`helium-browser-bin`), Fedora (`helium-bin`), and container `--no-sandbox` `.desktop` fixups (`bin/rustx-store`: `3.26 MB`, `46.04 MB` total across all 14 stripped static `musl` binaries).
- **Crisp Custom Wallpaper Pipeline (`shell/src/wallpaper.rs`):** Replaced 2×2 bilinear scaling in `draw_custom` with separable Catmull-Rom (bicubic) scaling, a soft-thresholded 3×3 unsharp mask (`amount = 0.28`, `threshold = 5.0`), and ordered dithering (`±0.375`) to keep edges sharp while preserving smooth mist/sky gradients without banding or Core-2-Duo runtime overhead (`bin/rustx-shell`: `3.99 MB`, `46.08 MB` total across all 14 stripped static `musl` binaries).
- **Live Portal Theme Propagation (`daemon/src/main.rs`, `web-client/`):** Added `inotify` watcher (`spawn_theme_watcher`) emitting WebSocket `type: "theme"` + `init.theme_seed`, mirrored in `web-client/player.js` (`applyM3Theme`) and Material 3 CSS custom properties across `#control-bar` pill, circular FAB toggle, thick `#audio-vol` slider, `24 px` Files drawer, and `28 px` modals (`46.08 MB` across all 14 stripped static `musl` binaries).

## v2.1.0 — RustX Documents, RustX Shot & RustX Calc (`14` Static `musl` Binaries)

- **RustX Documents ([documents/](documents/)):** Universal pure-Rust document, office, spreadsheet, presentation, e-book, comic & markup reader (`11.25 MB` static `musl`):
  - **PDF Engine ([documents/src/pdf.rs](documents/src/pdf.rs)):** Pure-Rust `hayro` PDF rasterizer with embedded fonts/CMaps, lazy async LRU page cache via `SelfPipe`, password-protected PDF unlock modal, rotation (`0°`/`90°`/`180°`/`270°`), Night Invert slate filter, `Fit W` / `Fit P` / `100%` / zoom, AND pure-Rust `Device` text extraction for full cross-page `Find` & `Copy` without `poppler`.
  - **Office & Spreadsheets ([documents/src/office.rs](documents/src/office.rs)):** Native `zip` + `quick-xml` readers for `DOCX`, `ODT`, `PPTX` (with speaker notes & embedded images), `ODP`, pure-Rust `RTF`, plus `calamine` workbooks (`XLSX`, `XLSM`, `XLSB`, `XLS`, `ODS`) and RFC-4180 `CSV`/`TSV` with frozen row/col headers, formula/cell inspector bar, sheet tabs & CSV export.
  - **E-Books, Comics & Markup ([documents/src/ebook.rs](documents/src/ebook.rs)):** `EPUB` (spine chapters, images & TOC), `FB2`, `CBZ`/`CBT`/`CBR` comic archives with natural page ordering, `XPS`/`OXPS`, `pulldown-cmark` GFM Markdown (tables, tasklists, code blocks), tolerant `HTML`/`XHTML`, plus 1-click helper installers (`ddjvu`/`gs`/`libreoffice`) for legacy `.djvu`/`.ps`/`.doc`/`.ppt`.
  - **Sidebar, Bookmarks & Desktop Integration:** Collapsible `TOC` / `Pages` / `Marks` sidebar (`~/.config/rustx-documents/`), recent files history, `--info` CLI flag, `FileKind::Document` double-click routing in [`media/src/classify.rs`](media/src/classify.rs), and `Open in Documents` context menu entry in [`rustx-files`](files/src/main.rs).
- **RustX Shot ([shot/](shot/)):** Pure-Rust X11 screenshot utility & non-destructive annotation studio (`4.08 MB` static `musl`):
  - **Freeze-Frame Capture ([shot/src/capture.rs](shot/src/capture.rs)):** Banded X11 `GetImage` supporting arbitrary visual masks and optional `XFixes` cursor compositing, EWMH `_NET_CLIENT_LIST_STACKING` window enumeration, fullscreen `override_redirect` Window Picker, and Region Selector overlay with 8 resize handles, live dimensions pill, and a **4× Pixel Loupe** with `#RRGGBB` swatch.
  - **Non-Destructive Annotation Studio ([shot/src/annotate.rs](shot/src/annotate.rs), [shot/src/main.rs](shot/src/main.rs)):** Arrows, lines, rects, rounded boxes, filled boxes, ellipses, freehand pen, non-compounding highlighter, inline text labels, auto-incrementing Step badges `#1..#N`, Pixelate mosaic blur, Redact boxes, Crop, Color Eyedropper, Beautify gradient frames (5 presets), Undo/Redo stacks, Session Captures strip, `Copy Image` via native X11 `image/png` clipboard ([common/src/app.rs](common/src/app.rs)), PNG/JPEG/WEBP/BMP/QOI/PPM export ([media/src/image_decode.rs](media/src/image_decode.rs)), `Set Wallpaper`, and CLI flags (`--full`, `--region`, `--window`, `--delay`, `--cursor`, `--save`).
- **RustX Calc ([calc/](calc/)):** Pure-Rust classic desktop calculator (`1.68 MB` static `musl`):
  - **Minimal Basic & Expanded Scientific Modes ([calc/src/engine.rs](calc/src/engine.rs), [calc/src/ui.rs](calc/src/ui.rs), [calc/src/main.rs](calc/src/main.rs)):** Launches in clean **Basic** (`340×480`) mode with 4×5 keypad, smart sign/operator ergonomics, forgiving live preview, and persistent **History** popover; switches cleanly via `AppWindow::resize_logical` to expanded **Scientific** (`580×480`) mode adding `DEG`/`RAD`, `2nd` alternate functions (`sin⁻¹`/`cos⁻¹`/`tan⁻¹`/`x³`/`10ˣ`/`³√`/`eˣ`/`log₂`/`mod`/`ans`), and `MC`/`MR`/`M+`/`M−` memory, plus X11 numpad, `Ctrl+C`/`Ctrl+V`/`Ctrl+H`, and `--eval` CLI support.
- **Icons, Shell & Installers:** Added [`rustx-documents.svg`](icons/rustx-documents.svg), [`rustx-shot.svg`](icons/rustx-shot.svg), and [`rustx-calc.svg`](icons/rustx-calc.svg) (`134` icons total across `icons.tar.gz` & `docs/icons/`), embedded in `rustx-shell` & `rustx-store`, and wired into `install.sh`, `arch-install.sh`, `pve-install.sh`, `rustx-update`, and GitHub Actions workflows.

## v2.0.2 — Simplified Display Settings (Auto-Fit Only)

- **Removed Manual Resolution & Quality Sliders ([shell/src/settings.rs](shell/src/settings.rs), [shell/src/main.rs](shell/src/main.rs)):** Streamlined **Settings → Display** to show the continuous **Display Scale** (`100%–200%`, live on release) slider and a read-only **Auto-Fit Active** resolution status card, removing manual resolution and JPEG quality sliders now that browser Auto-Fit and automatic Crisp stream tuning handle viewport sizing and quality seamlessly.

## v2.0.1 — Trash Can, Custom Wallpaper Picker & Top-Bar Language Switcher

- **Shared FreeDesktop XDG Trash ([common/src/trash.rs](common/src/trash.rs), [icons/rustx-trash.svg](icons/rustx-trash.svg)):**
  - Added XDG `$XDG_DATA_HOME/Trash` support (`trash_list`, `trash_move`, `trash_restore` with collision uniquifying, `trash_delete_permanent`, `trash_empty`, `%XX` `.trashinfo` metadata) plus empty/full Trash SVG icons (`131` total icons in `icons.tar.gz`).
  - Added the **Trash** tile next to **Applications** in the floating dock ([shell/src/panel.rs](shell/src/panel.rs)) with empty/full state icon, badge dot, left-click launch (`rustx-files --trash`), and right-click `Open Trash` / `Empty Trash (N)`.
  - Added `Trash` sidebar place and Trash view to [`rustx-files`](files/src/main.rs) (`Restore`, `Delete Permanently...`, `Empty Trash...`, `Original Location` & `Deleted` columns), switched default `Delete` / `KEY_DELETE` in Files and `rustx-photo` to recoverable **Move to Trash**, and added right-click `Set as Wallpaper` on images in Files.
- **Custom Chosen Wallpaper Picker & Live `SIGUSR2` Reload ([shell/src/settings.rs](shell/src/settings.rs), [shell/src/wallpaper.rs](shell/src/wallpaper.rs), [common/src/notify.rs](common/src/notify.rs)):**
  - Switched `rustx-shell` wallpaper decoding to pure-Rust `image` (`PNG`, `JPEG`, `WEBP`, `BMP`, `GIF`), added a **"Choose Image..."** native file picker in **Settings → Appearance** alongside removable saved wallpaper chips (`CUSTOM_WALLPAPERS`) and **Use Aurora** reset, and wired `SIGUSR2` live reload (`notify_shell_reload`) when setting wallpapers from `rustx-files` or `rustx-photo`.
- **Languages Manager & GNOME-Style Top-Bar Switcher ([shell/src/popups.rs](shell/src/popups.rs), [shell/src/settings.rs](shell/src/settings.rs), [shell/src/panel.rs](shell/src/panel.rs)):**
  - Replaced the fixed keyboard grid with a compact **Keyboard & Languages** manager supporting **+ Add Language** (26 layouts in a scrollable popover), one **Primary** row (`Set Primary` promotion), safe removal (keeps at least 1 layout), persisted `KEYBOARD_LAYOUTS`, and a GNOME-style right-side top-bar **`[US ▾]`** dropdown switcher with zero hotkeys.

## v2.0.0 — Full Pure-Rust Desktop App Suite, Shared `rustx-media` & Live Stream Controls

- **7 New Pure-Rust Default Desktop Apps:**
  - **`rustx-notepad` ([notepad/](notepad/)):** Multi-tab text & code editor with syntax highlighting, line numbers, undo/redo, Find & Replace, X11 clipboard, native file picker, and unsaved-close guard.
  - **`rustx-files` ([files/](files/)):** File manager with Places & mounts sidebar, disk free bar, clickable breadcrumbs, sorting/filtering, multi-select, double-click app routing, Open Terminal Here, clipboard copy/cut/paste/rename/duplicate/delete/properties, and integrated archive extraction & compression.
  - **`rustx-archive` ([archive/](archive/)):** Archive manager supporting ZIP, TAR, TAR.GZ, and GZ in pure Rust plus `7z`/`unrar`/`tar`/`bsdtar` backends for 7Z, RAR, and extra formats, zip-slip protection, encrypted entry badges, double-click preview, integrity verification, `--extract-here` / `--extract-to-subfolder` / `--compress` CLI integration, and 1-click `7z`/RAR install.
  - **`rustx-monitor` ([monitor/](monitor/)):** System monitor with CPU, RAM, Network & Disk overview cards, 60 s sparklines, per-core bars, searchable/sortable process table (`SIGTERM`/`SIGKILL` confirm + details), storage mounts, and system summary.
  - **`rustx-photo` ([photo/](photo/)):** Async image viewer (`image`, `resvg`, `ffmpeg` fallback) with sibling gallery navigation, cursor-centered wheel zoom, drag pan, rotate/flip/Save Copy, Set as Wallpaper, slideshow, EXIF/dimension info, and delete confirmation.
  - **`rustx-audio` ([audio/](audio/)):** Music & audio player (`symphonia` + `ffmpeg` fallback) with 24-band Goertzel spectrum visualizer, transport/seek/volume controls, shuffle/repeat, and searchable playlist queue.
  - **`rustx-video` ([video/](video/)):** Theater video player (`ffprobe` + dual-pipe `ffmpeg` + PulseAudio) with seek/frame-step/speed/loop controls, media info overlay, and 1-click FFmpeg install card when absent.
- **Shared App & Media Infrastructure ([common/src/app.rs](common/src/app.rs), [media/](media/)):**
  - Added `rustx-common::app` X11 widget toolkit (DPI scaling, `AppWindow` with `CLIPBOARD`/`PRIMARY` selection server, sliders, scrollbars, context menus, modal `FileDialog`) and shared `MonoFontCache`.
  - Added `rustx-media` crate handling file classification, app dispatch (`open_file_in_rustx`), `PcmSink` (`pacat`/`paplay`/`aplay`/timer fallback + Goertzel spectrum), and unified image/audio/video decoders.
- **Stream Defaults, Continuous Settings Sliders & Live `JPEG_QUALITY` Reload ([web-client/](web-client/), [shell/src/settings.rs](shell/src/settings.rs), [daemon/src/](daemon/src/)):**
  - Enabled Auto-Fit, Crisp mode (`set_quality: crisp`), and Smart WebGL1 deband/deblock filter immediately on connect and removed redundant HUD toggles.
  - Replaced discrete Settings presets with continuous **Display Scale** (`100%–200%`), **Resolution** (`1280x720–3840x2160` 16:9), and live **Quality** (`40–95`) sliders, wired to `inotify`-watched live `JPEG_QUALITY` reload in `rustx-web-daemon` (removing the `.max(88)` Crisp ceiling clamp).
- **Shell Integration, OpenCode 2, 129 Icons & Static `musl` Packaging:**
  - Added **OpenCode 2** to [`catalog.json`](catalog.json) & [`docs/catalog.json`](docs/catalog.json) (102 apps), created 7 matching Papirus-style SVGs (`129` total icons in `icons.tar.gz`), integrated all apps into `rustx-shell` launcher/dock + `.desktop` mime entries across `rustx-update`, `install.sh`, `arch-install.sh`, `pve-install.sh`, CI, and Release workflows, and shipped all 11 stripped `x86_64` static `musl` binaries (`29.52 MB` total).

## v1.4.5 — Arch Linux / CachyOS One-Liner & `rustx` Terminal CLI Launcher

- **Dedicated Arch / CachyOS Installer ([arch-install.sh](arch-install.sh), [install.sh](install.sh)):** Added `arch-install.sh` one-liner for CachyOS / Arch desktops (auto-uses `sudo`, avoids `pipewire-pulse` vs `pulseaudio` `pacman --noconfirm` conflicts, configures rootless `Xwrapper.config` + `xorg-rustx-dummy.conf`, and installs `rustx` without touching `:0`).
- **On-Demand `rustx` CLI Launcher ([rustx](rustx), [rustx-update](rustx-update)):** Launches `rustx-web` cleanly from any user terminal (`rustx`, `rustx --open`, `rustx --bg`, `rustx status`, `rustx stop`, `rustx update`), auto-selects a free X11 display (`:10+`) and free HTTP port (`8080+`), attaches a temporary PipeWire/PulseAudio pipe-sink if active, and prints the exact local + LAN browser URLs & port.
- **`RUSTX_CONFIG` Override Support ([daemon/src/main.rs](daemon/src/main.rs), [shell/src/settings.rs](shell/src/settings.rs)):** Honors `RUSTX_CONFIG` (default `/etc/rustx-web/config.conf`) so per-user `rustx` CLI sessions never require root to read or update display configuration.

## v1.4.4 — Dock-Anchored Applications Menu, Scrollbar & Outside-Click Dismiss

- **Windows/KDE-Style Dock-Anchored Launcher ([shell/src/main.rs](shell/src/main.rs)):** Anchors the Applications launcher directly above the floating dock's Apps button (`compute_launcher_pos`) while preserving its frosted Obsidian Glass design.
- **Scrollable App List & Right-Side Scrollbar ([shell/src/launcher.rs](shell/src/launcher.rs), [shell/src/main.rs](shell/src/main.rs)):** Added independent `launch_scroll` state, mouse-wheel scrolling, clickable/draggable right-hand scrollbar (`launcher_scrollbar_thumb`), and full keyboard navigation (`Up`, `Down`, `PageUp`, `PageDown`, `Home`, `End`).
- **Outside-Click Auto-Close (Preserving Top Bar):** Grabbing pointer with `owner_events: true` closes the launcher whenever clicking outside the menu and top bar, while keeping top-bar interactions intact.

## v1.4.3 — Terminal Arrow-Key Navigation (`evdev` XKB), Close Confirmation & Orphan Process Cleanup

- **Fix Browser Arrow / Nav Keys Across X11 Apps ([shell/src/settings.rs](shell/src/settings.rs)):** Updated `apply_keyboard_layout` to invoke `setxkbmap -rules evdev -model pc105 -layout <code>` so Xorg dummy's keymap matches `web-client/player.js`'s evdev keycodes (`Up`/`Down` history in `bash`, `Left`/`Right`, `Home`/`End`, `PageUp`/`PageDown`, `Insert`/`Delete`).
- **Terminal Close Confirmation Modal & Process-Group Cleanup ([terminal/src/pty.rs](terminal/src/pty.rs), [terminal/src/main.rs](terminal/src/main.rs)):** Added `Pty::active_child_process` (`tcgetpgrp` + `/proc` child inspection) and `Pty::terminate_all` (`SIGHUP`/`SIGTERM` + `SIGKILL` fallback across the session and foreground process groups + `Drop` cleanup) paired with an Obsidian Glass **"Close Terminal?"** dialog (`Cancel` / `Exit`) whenever closing a terminal with an active foreground or background job (e.g., `btop`).

## v1.4.2 — Celeron-Class Idle & Window-Drag CPU Optimizations

- **Zero-Redraw `Expose` Blitting (`common/src/gfx.rs`, `store/src/main.rs`, `shell/src/main.rs`):** Added `Canvas::put_subrect_to_x11`, `union_expose_rect`, and `Gravity::NORTH_WEST` bit gravity across `rustx-store`, `rustx-terminal`, `rustx-shell` overlays, and `rustx-wm` frames so window exposes blit only uncovered rectangles directly from the cached framebuffer instead of re-rasterizing full UIs (`rustx-store` drag CPU: `28.0%` -> **`0.0%`**).
- **Partial-Row `Expose` in `rustx-terminal` (`terminal/src/main.rs`):** Marked and repainted only grid rows and padding strips actually uncovered by X11 `Expose` events (plus intersecting context menus) instead of calling `mark_all_dirty()`.
- **Region-Aware WM Frames & Gated Shell/Idle Wakeups (`shell/src/wm.rs`, `shell/src/main.rs`):** Restricted vertical border/rim `Expose` repaints to skip redundant titlebar and rounded-corner redraws, gated per-frame icon/dock sync behind `wm.take_meta_dirty()`, aligned WM drag moves to `16 ms` (`60 Hz`) with `flush_pending_drag`, and replaced fixed `1s` shell polling with event-driven minute/10s wakeups (`0.0%` idle CPU).
- **Persistent `EncoderPool` Workers & CPU-Budget Motion Pacing (`daemon/src/turbo.rs`, `daemon/src/main.rs`, `daemon/src/audio.rs`):** Replaced per-frame `std::thread::scope` thread spawns with persistent background worker threads, disabled heavy lossless PNG compression during active window motion (while keeping crisp `4:4:4`/PNG `180 ms` idle refine), added worker-aware CPU-budget adaptive motion pacing (`30–60 FPS`, cutting total `2560x1440` Store drag CPU from `102.8%` to **`36.7%`** of 1 core and `rustx-web-daemon` from `51.6%` to **`27.3%`**), and lengthened zero-client audio/capture idle timeouts (`2000 ms`, `0.0%` idle total CPU).

## v1.4.1 — Zero-Spin RustX Store, Glitch-Free WebGL1, Smooth Dragging & ACK Backpressure

- **Fix `rustx-store` 100% Core CPU Spin ([store/src/installer.rs](store/src/installer.rs), [store/src/main.rs](store/src/main.rs)):** Ref-counted `SelfPipe` with `Arc<SelfPipeInner>` so worker thread exit no longer closes the main `poll()` FD (`POLLNVAL` spin eliminated: `50.5%` -> `0.0%` idle CPU), and expanded hot icon LRU capacity to `48`.
- **Eliminate WebGL1 Black Blink & Sync Freeze ([web-client/player.js](web-client/player.js)):** Switched WebGL1 context to `preserveDrawingBuffer: true` (removing `desynchronized: true`), skipped no-op `resizeRenderer` texture clears, deduplicated cursor style updates, enforced monotonic `highestAckSent`, pruned stale pre-keyframe batches immediately on keyframe arrival, and tuned drag pointer cadence (`12 ms`).
- **Daemon Capture Backpressure & Motion Tuning ([daemon/src/main.rs](daemon/src/main.rs)):** Added `active_clients` RAII tracking, capture-side in-flight backpressure (`>= 2` frames ahead with `16 ms` damage coalescing), `RecvError::Lagged` fast `4:2:0` recovery (`need_fast_keyframe`) instead of heavy `4:4:4` keyframe storms, `broadcast::channel(16)`, and streak-based `FLAG_MOTION` detection (`>18%` area or `motion_streak >= 2`).
- **Smooth `rustx-wm` Window Dragging ([shell/src/wm.rs](shell/src/wm.rs)):** Throttled live move configures (`12 ms`) and resizes (`16 ms`) with final geometry commit on `ButtonRelease`, stopped redundant `ConfigureNotify` spam per pointer pixel, and deduplicated `change_window_attributes` cursor updates.

## v1.4.0 — `rustx-cram` In-Memory LZ4 Compression, `process_madvise` Reclaimer & Default PVE ZRAM

- **`common/src/cram.rs` (`rustx-cram`):** Added pure-Rust `lz4_flex` `CramBlob` buffer compression and non-blocking `pidfd_open` + `process_madvise(MADV_PAGEOUT / MADV_COLD)` cold-page reclamation with graceful no-op fallback on unsupported kernels/seccomp.
- **Compressed Scrollback & Icon Cache (`terminal/src/grid.rs`, `store/src/icons.rs`):** Packs `rustx-terminal` scrollback older than 128 lines into 32-row LZ4 chunks (expanding history to `4,000` lines at minimal RAM) and compresses off-screen `rustx-store` icons beyond the `28`-icon hot cache.
- **WM Minimize / Workspace Reclaim (`shell/src/wm.rs`):** Triggers `spawn_reclaim_pids` on `_NET_WM_PID` whenever windows are minimized or moved/hidden across Workspaces `1`–`4`.
- **Proxmox Host ZRAM Default (`pve-install.sh`):** Enabled Host ZRAM (`lz4` on `<= 2` CPU cores, `zstd` on `4+`, `1024 MB` CT swap, `--zram` / `--no-zram` CLI + wizard toggle) to compress cold background container apps in RAM.

## v1.3.1 — Low-RAM Idle Buffer Release & Slimmer Xorg/LXC Profile

- **Zero-Idle Streaming Buffers (`daemon/src/capture.rs`, `daemon/src/main.rs`):** Detaches the 14.4 MB X11 MIT-SHM segment and releases TurboJPEG `EncoderPool` + scratch buffers after 3 seconds with zero connected browser viewers (`rustx-web-daemon` drops from ~26 MB to **4.6–5.4 MB** idle; lazily re-attaches in ~29 ms on first WebSocket connect).
- **Transient UI Canvas Release (`shell/src/main.rs`):** Frees closed Launcher, Settings, Wallpaper Thumbnail, Context Menu, Popup, and Tooltip canvases immediately on hide.
- **Slim Xorg Dummy & Debian LXC Tuning (`install.sh`):** Disabled unused Mesa/LLVM `glx`/`dri`/`dri2` modules in `xorg-rustx-dummy.conf` (`Xorg` RSS dropped from `87.7 MB` to `58.1 MB`), capped `VideoRam` (`40960`), set `MALLOC_ARENA_MAX=2`, capped `systemd-journald` (`RuntimeMaxUse=4M`), and disabled unused `postfix`, reducing idle Debian 13 LXC memory at `2560x1440` from `163 MB` to **`118 MB`** (`free -m`).

## v1.3.0 — AI Coding Suite & 101-App RustX Store

- **Codex, Claude & Antigravity (CLI + GUI) in RustX Store ([`catalog.json`](catalog.json)):** Added **Codex CLI**, **Codex Desktop** (`chatgpt_amd64/arm64.deb`), **Claude Code CLI**, **Claude Desktop** (official Anthropic APT repository + GPG key), **Antigravity CLI** (`agy`), and **Antigravity** desktop (`Antigravity.tar.gz` x64/arm64) with clean unprivileged user CLI wrappers (`/usr/local/bin/` + `.desktop` launchers), LXC `--no-sandbox` GUI patches, and full uninstallation recipes.
- **1-Click `AI Coding Suite` Bundle & 121 Embedded SVG/PNG Icons ([`icons/`](icons/), [`store/src/ui.rs`](store/src/ui.rs)):** Added a 5th starter bundle (**AI Coding Suite**), 6 custom crisp SVG vector icons, `$HOME/.local/bin` fallback detection in `store/src/catalog.rs`, `canonical_icon_aliases` mappings in `shell/src/apps.rs`, dynamic catalog-count search hints, and a remote catalog version check preventing stale remote `catalog.json` downgrades.

## v1.2.0 — Event-Driven Low-Latency Streaming, Hybrid Lossless PNG Tiles & WebGL1 Deband Filter

- **Sub-4 ms Event-Driven Capture & Low-Latency Input (`daemon/`):** Replaced idle poll sleeps with `libc::poll()` across the X11 socket FD and a non-blocking wakeup pipe (`3.66 ms` measured idle-wakeup RTT over LAN), switched cursors to event-driven `XFixesSelectCursorInput`, enabled `TCP_NODELAY` on all HTTP/HTTPS sockets, lifted `FPS_TARGET` cap to `120`, and added atomic XTest scroll wheel packets (`[4, dir]`).
- **Disjoint Multi-Rect Batching & Parallel Strip TurboJPEG (`daemon/src/capture.rs`, `daemon/src/turbo.rs`):** Clustered dirty XDamage areas into up to `8` disjoint MCU-aligned rects, encoded large regions across multi-threaded horizontal strips into atomic `0xFFFE` v2 packets, added **Hybrid Lossless PNG** encoding (`Compression::Fast`, automatic photographic fallback) for crisp small/medium UI text updates, fixed medium-rect `4:2:0` stagnation via exact dirty-union accurate-DCT `4:4:4` progressive refine (`180 ms`), and added per-client ACK credit pacing (`<= 3` frames in flight).
- **Celeron-Safe WebGL1 Deband/Deblock Filter & Fast Browser Pipeline (`web-client/`):** Added a single-pass WebGL1 GPU fragment shader (`Filter: Smart` / `Filter: Off` toggle) with edge-aware 4-tap debanding, `8x8` JPEG seam smoothing, and IGN dithering plus automatic `2D Mode` fallback when hardware WebGL is unavailable, `ResizeObserver`-cached bounds, leading-edge pointer coalescing (`5 ms`), 1:1 `devicePixelRatio` Auto-Fit, and zero-copy parallel `createImageBitmap` + single-`rAF` atomic uploads.

## v1.1.0 — Frosted Wallpaper Glass, Floating Pill Dock & X11 `SHAPE` Rounded Windows

- **True X11 `SHAPE` Rounded Geometry (`shell/src/glass.rs`, `shell/src/wm.rs`):** Added non-composited X11 `SHAPE` bounding masks (`WIN_RADIUS = 10` outer frame with curved bottom corner rims via `Canvas::put_to_x11_at`) plus matching rounded masks across the floating pill dock (`DOCK_RADIUS = 18`), hover tooltips (`TOOLTIP_RADIUS = 9`), Spotlight launcher (`LAUNCHER_RADIUS = 16`), context menus (`CTX_RADIUS = 12`), popups (`POPUP_RADIUS = 14`), and notification toasts (`TOAST_RADIUS = 14`).
- **Precomputed Frosted Wallpaper Glass (`BackdropBlur`):** Computes a 1/4-resolution 3-pass Gaussian blur of the active wallpaper once on wallpaper or resize changes (zero per-frame blur overhead) and blends smooth frosted glass across the top bar, pill dock, tooltips, Spotlight launcher, Clock/Switcher/Power/WinMenu popups, context menus, and toasts.
- **Floating Auto-Sizing Pill Dock & Hover Tooltips (`shell/src/panel.rs`):** Compact centered floating pill dock that resizes dynamically as apps launch/close, paired with frosted label tooltips hovering above tiles and borderless-at-rest top-bar pills.
- **Antialiased Hollow Ring Glyphs (`common/src/gfx.rs`):** Added `Canvas::stroke_ring_arc` and `ScaledCanvas::stroke_ring_arc` so top-bar Power and Power-menu icons stay crisp over frosted glass without opaque cutout fills.
- **Studio Silk-Ribbon Mesh Wallpapers (`shell/src/wallpaper.rs`):** Upgraded presets `0..=5` (`Aurora Cobalt`, `Nebula Violet`, `Emerald Aurora`, `Ember Dusk`, `Carbon Obsidian`, `Arctic Frost`) with sweeping dual-octave silk ribbons and deep obsidian vignette framing.

## v1.0.0 — Obsidian Graphite UI, Inter Typography & Workspace Polish

- **Obsidian Graphite Design System (`common/src/theme.rs`):** Unified surface, border, and semantic colors across `rustx-wm`, `rustx-shell`, `rustx-store`, `rustx-terminal`, and the browser portal (`web-client/`).
- **Dual-Weight Typography (`Inter` v4.0 Regular + SemiBold):** Embedded official Inter Regular and SemiBold fonts in `common/src/gfx.rs` (`FontCache`) with crisp weight hierarchy across window titles, top panel, Store cards, Settings, launcher, and toast alerts.
- **Live 5-Preset Accent Themes:** Added user-selectable Accent Color presets (`Cobalt`, `Emerald`, `Indigo`, `Amber`, `Graphite`) in RustX Settings (`Appearance`) with instant live syncing across `rustx-wm`, top bar, dock, Settings, notifications, and `rustx-store`.
- **Sleeker Window Chrome & Panel Refinement:** Refined `rustx-wm` border widths and hover-revealed titlebar buttons, segmented top-bar workspace capsule (`1`–`4`), vector icon quick actions (`>_` Terminal, `3x3` Apps, Power), and Obsidian Floating Dock indicators.
- **Web Portal & Brand Identity:** Added geometric SVG brand mark (`web-client/favicon.svg`, `docs/favicon.svg`, `docs/logo.svg`, OpenGraph `docs/og-card.png`), Obsidian Graphite CSS variables, per-entry file/folder SVG icons, and live XHR upload progress bar.
- **GitHub Repository & CI Polish:** Added `.github/workflows/ci.yml`, GitHub Issue/App Request templates, `CONTRIBUTING.md`, `SECURITY.md`, and flagship `docs/index.html` with container RAM comparison and device-framed showcase.

## v0.9.0 — Cargo Workspace & Modular Architecture

- Unified crates under a root Cargo workspace with shared [`common/`](common/) (`rustx-common`) deduplicating 2D BGRA rendering, SVG/PNG icon scaling, XRandR live modeline switching, and toast IPC.
- Modularized `rustx-shell` into `wallpaper.rs`, `panel.rs`, and `launcher.rs`, trimmed `web-client/player.js`, and simplified multi-arch musl release CI.

## v0.8.0 — Mouse-First Workflow & XRandR Live Scaling

- Enforced mouse-first UX with zero global key combos and zero touch-mode handlers across `rustx-wm`, `rustx-shell`, `rustx-store`, `rustx-terminal`, and `web-client/`.
- Added live `100%`–`200%` DPI scaling and live XRandR CVT-RB resolution switching (`720p` to `4K`) preserving running X11 sessions.

## v0.7.0 — Curated 95-App RustX Store & Real Icon Theme

- Launched standalone `rustx-store` backed by `catalog.json` (95 curated desktop/TUI/dev apps, 4 starter bundles, APT search, System Updates tab, and 115 embedded pure-Rust `resvg`/`png` icons).
- Added D-Bus `org.freedesktop.Notifications` + `/tmp/rustx-notify.sock` desktop toast stack, sandboxed `/api/files*` transfers, two-way X11 clipboard bridge, and stereo IMA-ADPCM `/ws/audio` streaming.
