# RustX Architecture

`rustx-web` combines a native browser Control Panel with on-demand X11 streaming sessions. The Control Panel, Setup Wizard, App Store UI, and Updater run directly in the browser as static HTML/CSS/JS served by `rustx-web-daemon` — X11 displays are started only when a GUI desktop or pinned app session runs.

## Runtime Modes & Request Flow

1. **Supervisor / Portal entry ([`daemon/src/portal.rs`](daemon/src/portal.rs)):**
   - The system service runs `rustx-web-daemon --portal` on `HTTP_PORT` (default `:8080`).
   - Behavior depends on `MODE` in `/etc/rustx-web/config.conf` (missing `MODE` defaults to `desktop` for backwards compatibility):
     - `setup`: Serves the native Setup Wizard at `/` to pick `portal` or `desktop` mode and optional auth.
     - `portal`: Serves the native Control Panel ([`web-client/portal.html`](web-client/portal.html), [`portal.css`](web-client/portal.css), [`portal.js`](web-client/portal.js)) at `/` and `/control`.
     - `desktop`: Streams the primary full desktop at `/` while keeping the Control Panel reachable at `/control`.
   - [`portal/config.rs`](daemon/src/portal/config.rs) manages `portal.json` (pinned apps, dedicated ports, run policies, secondary desktop port).
   - [`portal/session.rs`](daemon/src/portal/session.rs) binds each enabled app's external port, reverse-proxies HTTP/WebSocket traffic to a loopback stream worker, wakes `on_demand` sessions on first visit, and tears down idle process groups cleanly.
   - [`portal/store.rs`](daemon/src/portal/store.rs) backs the browser App Store by calling `rustx-store`'s headless CLI (`--cli-catalog`, `--cli-install`, `--cli-remove`, `--cli-search`) so package/keyring logic is never duplicated.
   - [`portal/update.rs`](daemon/src/portal/update.rs) runs `/usr/local/bin/rustx-update` for update checks and detached service upgrades.
2. **Streamed X11 sessions ([`daemon/src/main.rs`](daemon/src/main.rs), [`shell/`](shell/)):**
   - Each active GUI session spawns a virtual X11 display (`Xorg` dummy driver preferred for live XRandR resizing, with `Xvfb` fallback), optional PulseAudio pipe-sink, and either:
     - **Full Desktop:** [`rustx-shell`](shell/src/main.rs) (WM in [`wm.rs`](shell/src/wm.rs), top bar/dock in [`panel.rs`](shell/src/panel.rs), app discovery/launcher in [`apps.rs`](shell/src/apps.rs) & [`launcher.rs`](shell/src/launcher.rs), Settings in [`settings.rs`](shell/src/settings.rs)), or
     - **Single-App Kiosk:** `rustx-shell --kiosk --exec <cmd>` ([`shell/src/kiosk.rs`](shell/src/kiosk.rs)), which runs a minimal borderless WM with XRandR resize fitting, centered transient dialog focus, and in-place app reopen on accidental exit.
   - The stream worker [captures X11 `DAMAGE` regions](daemon/src/capture.rs), encodes strips with [TurboJPEG / lossless PNG](daemon/src/turbo.rs), and [forwards input](daemon/src/input.rs), [audio](daemon/src/audio.rs), [clipboard](daemon/src/clipboard.rs), and [file transfers](daemon/src/files.rs) to [`web-client/player.js`](web-client/player.js).
3. **On-demand CLI launcher ([`rustx`](rustx)):**
   - Starts an isolated user X11 desktop session on a free display (`:10+`) and port (`8080+`) without touching a host desktop on `:0`.

## Shared Native UI & Media Crates

| Layer | Responsibility |
| --- | --- |
| [`rustx-common::app`](common/src/app.rs) | `AppWindow` X11 setup, DPI scale, cursor, clipboard, `poll_event`/`wait_for_work`, and `AppFrame` invalidation/redraw lifecycle. |
| [`rustx-common::ui`](common/src/ui.rs) | Shared buttons, inputs, menus, sliders, scrollbars, status bars, modals, `ToolbarLayout`, and [`FileDialog`](common/src/ui/file_dialog.rs). |
| [`rustx-common::gfx`](common/src/gfx.rs), [`theme`](common/src/theme.rs), [`icons`](common/src/icons.rs) | Software canvas, logical-to-physical scaling, embedded Google Sans Flex fonts, dynamic Material 3 palettes, and unified UI symbols. |
| [`rustx-common::trash`](common/src/trash.rs), [`cram`](common/src/cram.rs), [`notify`](common/src/notify.rs), [`xrandr`](common/src/xrandr.rs) | XDG Trash operations, LZ4 scrollback/icon compression, notification socket client, and XRandR helpers. |
| [`rustx-media`](media/src/lib.rs) | Feature-gated file classification, image/audio/video decoding, and PCM audio output. |

When adding a control to a native app, start with `rustx-common::ui` in logical pixels, paint inside `AppFrame::present`, and call `invalidate` on state changes.

## Built-In Application Entry Points

| App | Entry point | Core modules |
| --- | --- | --- |
| Terminal | [`terminal/src/main.rs`](terminal/src/main.rs) | `pty.rs` (pseudoterminal), `grid.rs` (terminal state & cell renderer). |
| Notepad | [`notepad/src/main.rs`](notepad/src/main.rs) | `buffer.rs` (text buffer, syntax highlighting, undo/redo). |
| Files | [`files/src/main.rs`](files/src/main.rs) | `fsops.rs`, `state.rs`, `ui.rs`, `view.rs`, `thumbs.rs`, `jobs.rs`, `watch.rs`, `icons.rs`, `extras.rs`. |
| Archive | [`archive/src/main.rs`](archive/src/main.rs) | `backend.rs` (pure-Rust ZIP/TAR/GZ + `7z`/`unrar` adapters). |
| Monitor | [`monitor/src/main.rs`](monitor/src/main.rs) | `sysstat.rs`, `sysstat/io.rs`, `charts.rs`, `ui_perf.rs`, `ui_procs.rs`, `ui_other.rs`. |
| Photo | [`photo/src/main.rs`](photo/src/main.rs) | Viewer state using `rustx-media` image decoding. |
| Audio | [`audio/src/main.rs`](audio/src/main.rs) | Player state using `rustx-media` audio decoding & PCM sink. |
| Video | [`video/src/main.rs`](video/src/main.rs) | Player state using `rustx-media` `video` feature. |
| Documents | [`documents/src/main.rs`](documents/src/main.rs) | `pdf.rs`, `office.rs`, `ebook.rs`, `model.rs`, `render.rs`. |
| Shot | [`shot/src/main.rs`](shot/src/main.rs) | `capture.rs` (X11 capture overlays), `annotate.rs` (annotation studio). |
| Calculator | [`calc/src/main.rs`](calc/src/main.rs) | `engine.rs` (expression evaluator), `ui.rs` (Basic/Scientific layout). |
| Store | [`store/src/main.rs`](store/src/main.rs) | `catalog.rs`, `installer.rs`, `icons.rs`, `ui.rs` (plus headless `--cli-*` commands). |

## Debugging Guide

- **Single native app bug:** Start in that app's `main.rs`.
- **Issue across multiple native apps:** Check [`common/`](common/src/) and [`shell/`](shell/src/).
- **Display/browser stream mismatch:** Trace [`daemon/src/capture.rs`](daemon/src/capture.rs), [`daemon/src/input.rs`](daemon/src/input.rs), and [`web-client/player.js`](web-client/player.js).
- **Control Panel, app ports, or on-demand lifecycle:** Check [`daemon/src/portal.rs`](daemon/src/portal.rs), [`daemon/src/portal/`](daemon/src/portal/), [`shell/src/kiosk.rs`](shell/src/kiosk.rs), and [`web-client/portal.js`](web-client/portal.js).
