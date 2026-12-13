# rustx-web Roadmap

## 1. Default Desktop Apps (Pure Rust)
- [x] **`rustx-notepad`**: Lightweight pure-Rust multi-tab text/code editor (`notepad/` — syntax highlighting, line numbers, undo/redo, Find & Replace, X11 clipboard, unsaved guard, Obsidian Glass UI).
- [x] **`rustx-files`**: Pure-Rust file manager (`files/` — Places & storage mounts sidebar, disk free bar, clickable breadcrumbs, filter/sort, multi-select, double-click app routing, Open Terminal Here, copy/cut/paste/rename/duplicate/delete/properties, and integrated archive actions).
- [x] **`rustx-archive`**: Archive manager (`archive/` — `zip`, `tar`, `tar.gz`, `gz` in pure Rust plus `7z`/`unrar`/`bsdtar` for `7z`/`rar`/extra formats, zip-slip protection, `--extract-here` / `--extract-to-subfolder` / `--compress` CLI flags integrated into `rustx-files`, preview, integrity test, and 1-click tool installer).
- [x] **`rustx-monitor`**: Pure-Rust system monitor (`monitor/` — CPU/RAM/Network/Disk overview cards with 60 s sparklines and per-core bars, searchable/sortable process manager with `SIGTERM`/`SIGKILL` confirm, storage mounts, and system specs).
- [x] **`rustx-video`**: Lightweight video player (`video/` — `rustx-media` `ffprobe` + dual-pipe `ffmpeg` + `PulseAudio` audio, transport/seek/step/speed/loop, Info overlay, and 1-click FFmpeg installer card).
- [x] **`rustx-photo`**: Lightweight image viewer (`photo/` — `image` crate + `resvg` + `ffmpeg` fallback via `rustx-media`, sibling folder navigation, cursor-centered wheel zoom, drag pan, rotate/flip/Save Copy, Set as Wallpaper, and slideshow).
- [x] **`rustx-audio`**: Lightweight audio player (`audio/` — `symphonia` + `ffmpeg` fallback via `rustx-media`, 24-band Goertzel spectrum visualizer, seek/volume, shuffle/repeat, and searchable playlist queue).
- [x] **`rustx-documents`**: Universal pure-Rust document suite (`documents/` — `hayro` PDF rasterizer + `Device` text search/copy/password/Night Invert, `DOCX`/`ODT`/`PPTX`/`ODP`/`RTF`, `calamine` `XLSX`/`XLSM`/`XLSB`/`XLS`/`ODS`/`CSV`/`TSV`, `EPUB`/`FB2`/`CBZ`/`CBT`/`CBR`/`XPS`/`pulldown-cmark` Markdown/`HTML` + legacy helper installer).
- [x] **`rustx-shot`**: Pure-Rust X11 screenshot utility & non-destructive annotation studio (`shot/` — Fullscreen/Region with 4× Loupe/Window capture overlays, Arrows/Shapes/Highlight/Text/Steps `#1..#N`/Pixelate/Redact/Crop/Beautify, native X11 `image/png` clipboard & multi-format export).
- [x] **`rustx-calc`**: Pure-Rust classic desktop calculator (`calc/` — compact Basic `340×480` + expanded Scientific `580×480` w/ `DEG`/`RAD`, `2nd` functions, memory, forgiving live preview, History popover, numpad/clipboard support, plus `--eval` CLI).
- [x] **Shared Media & UI Infrastructure**: Shared `rustx-media` crate (`media/`) for classification/app routing, PCM sink, image/audio/video decoding, plus `rustx-common::app` (`common/src/app.rs`) shared X11 UI toolkit.
- [x] **App Store Additions**: Added **OpenCode 2** to `rustx-store` (`catalog.json`, `docs/catalog.json`, and SVG icons).
- [ ] **Later**: Additional core DE utilities as needed.

## 2. Stream Defaults & Simplified Web Client
- [x] Enable **Crisp mode** (`set_quality: crisp`), **Smart filter** (WebGL1 deband/deblock), and **Auto-Fit** by default and immediately on connect (`web-client/player.js`).
- [x] Remove the browser HUD overlay/menu toggles for Crisp mode, Smart filter, and Auto-Fit (`web-client/index.html`, `web-client/player.js`).

## 3. `rustx-settings` Sliders
- [x] Replace the discrete scaling presets in `rustx-settings` with a continuous **Display Scale slider** (`100%–200%`, applied live on release).
- [x] Replace the discrete resolution/quality presets with continuous **Resolution** (`1280x720–3840x2160` 16:9 slider + Apply) and **Quality** (`40–95` slider writing live `JPEG_QUALITY` reloaded by `rustx-web-daemon` without overriding the slider).

## 4. Bug Fixes & Polish
- [x] Wired live `JPEG_QUALITY` reload in `daemon/src/main.rs` (`inotify` + `.max(88)` Crisp ceiling removal in `daemon/src/turbo.rs` + initial-connect Auto-Fit guard in `web-client/player.js`), added matching Papirus-style SVGs (`129` total icons), integrated all apps into `rustx-shell` launcher/dock & multi-distro installers/CI, rebuilt all 11 static `musl` binaries (`29.52 MB`), and verified live under `Xvfb`.

## 5. Material 3 Expressive UI Language Overhaul
- [x] Embedded `Google Sans Flex` Regular + SemiBold fonts with `Inter Regular` per-glyph fallback (`common/src/gfx.rs`, `shell/assets/`).
- [x] Built dynamic wallpaper color extractor (`extract_wallpaper_seed`) + contrast-calibrated Material 3 dark tonal palette (`AccentPalette::from_seed`, `Auto` + 5 presets, `RustX.seed` X11 broadcast & live `THEME_SEED=` persistence in `common/src/theme.rs`).
- [x] Overhauled shared toolkit (`common/src/app.rs`), `rustx-wm`, `rustx-shell`, `rustx-settings`, all 12 pure-Rust desktop apps (connected segmented pills, wavy scrubbers, thick gap sliders, morphing Play/Calc buttons, `20–24 px` flat tonal cards), and `web-client/` + `rustx-web-daemon` live theme sync (`46.11 MB` across 14 static `musl` binaries).
