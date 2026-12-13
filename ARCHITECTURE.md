# RustX application architecture

RustX apps run as native X11 processes on the host. The browser displays and controls the shared desktop through `rustx-web-daemon`; opening an app does not start a separate browser frontend.

## From launcher to browser

1. The [`rustx` script](rustx) starts a virtual X11 display (preferring Xorg with the dummy driver, with Xvfb as a fallback), then starts the shell and daemon on that display.
2. [`rustx-shell`](shell/src/main.rs) manages the desktop and its windows. Start with [`apps.rs`](shell/src/apps.rs) for app discovery, [`launcher.rs`](shell/src/launcher.rs) for the launcher UI, and [`wm.rs`](shell/src/wm.rs) for window management.
3. Each app draws into its own X11 window. Eleven bundled apps use the same window, event, and redraw infrastructure in `rustx-common`. Terminal shares scale and keyboard mapping but has a PTY-driven event loop and its own cell renderer.
4. The daemon [captures the display](daemon/src/capture.rs) and [forwards input](daemon/src/input.rs). The [browser player](web-client/player.js) renders the stream and sends user input back. Audio, clipboard, and file transfer also have daemon-side modules.

## Shared native UI

| Layer | Responsibility |
| --- | --- |
| [`rustx-common::app`](common/src/app.rs) | `AppWindow` sets up the X11 window, palette, scale, cursor, and clipboard. `poll_event` and `wait_for_work` keep queued X11 events and worker notifications flowing. `AppFrame` handles expose, resize, theme changes, and window lifecycle events. It redraws on invalidation and reuses the current canvas for expose-only updates. |
| [`rustx-common::ui`](common/src/ui.rs) | Shared buttons, inputs, menus, sliders, scrollbars, status bars, and modal surfaces. Use the same logical `Rect` or `ToolbarButton` for drawing and hit testing. `ToolbarLayout` handles spacing and fitting controls within the available width. [`FileDialog`](common/src/ui/file_dialog.rs) owns its own navigation, selection, and confirmation behavior. |
| [`rustx-common::gfx`](common/src/gfx.rs), [`theme`](common/src/theme.rs), and [`icons`](common/src/icons.rs) | Software canvas, logical-to-physical drawing scale, fonts, palettes, and symbols. |
| App crates | Choose and arrange controls, handle their actions, and render specialized content such as the editor, playback viewport, or document pages. Apps still decide when to process worker messages and timers. |
| [`rustx-media`](media/src/lib.rs) | Shared file classification, decoding, and audio output for file managers and viewers. Optional codecs and output support are feature-gated. |

When adding a control to a native app, start with `rustx-common::ui` and express its bounds in logical pixels. Keep content painting in the `AppFrame::present` closure, and call `invalidate` when an action, timer, or worker result changes what the app displays. Use `WindowEvent` for app-specific window behavior: for example, Photo refits its image after a resize, and Notepad can intercept a close request to save unsaved edits.

## Application entry points

| App | Start here | Where the app-specific logic lives |
| --- | --- | --- |
| Terminal | [`terminal/src/main.rs`](terminal/src/main.rs) | `pty.rs` manages the pseudoterminal; `grid.rs` handles terminal state. |
| Notepad | [`notepad/src/main.rs`](notepad/src/main.rs) | `buffer.rs` holds the editable text model. |
| Files | [`files/src/main.rs`](files/src/main.rs) | `fsops.rs` handles filesystem operations; file classification is shared with `rustx-media`. |
| Archive | [`archive/src/main.rs`](archive/src/main.rs) | `backend.rs` handles archive operations. |
| Monitor | [`monitor/src/main.rs`](monitor/src/main.rs) | `sysstat.rs` collects system metrics. |
| Photo | [`photo/src/main.rs`](photo/src/main.rs) | The app owns viewer state and uses `rustx-media` for image decoding. |
| Audio | [`audio/src/main.rs`](audio/src/main.rs) | The app owns player state and uses `rustx-media` for decoding and PCM output. |
| Video | [`video/src/main.rs`](video/src/main.rs) | The app owns player state and uses the `rustx-media` video feature. |
| Documents | [`documents/src/main.rs`](documents/src/main.rs) | `pdf.rs`, `office.rs`, and `ebook.rs` handle formats; `model.rs` and `render.rs` handle document representation and presentation. |
| Shot | [`shot/src/main.rs`](shot/src/main.rs) | `capture.rs` handles screenshot capture; `annotate.rs` handles annotation. |
| Calculator | [`calc/src/main.rs`](calc/src/main.rs) | `engine.rs` handles computation; `ui.rs` handles presentation. |
| Store | [`store/src/main.rs`](store/src/main.rs) | `catalog.rs` handles catalog data, `installer.rs` handles installation, and `ui.rs` draws the interface. |

For a rendering or input bug limited to one app, start in that app's entry point. For a problem reproduced in multiple native apps, check the shared helpers and shell. If behavior differs between the X11 display and the browser, trace the daemon and browser player.
