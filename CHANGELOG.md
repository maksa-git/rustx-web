# Changelog

All notable changes to `rustx-web` are documented in this file.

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
