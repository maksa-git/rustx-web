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
   - [`portal/store.rs`](daemon/src/portal/store.rs) backs the browser App Store by calling `rustx-store`'s headless CLI (`--cli-catalog`, `--cli-install`, `--cli-remove`, `--cli-search`) so package/keyring logic is never duplicated. Non-root mutations re-enter the fixed `rustx-store --privileged` helper with a bounded JSON request over stdin.
   - [`portal/update.rs`](daemon/src/portal/update.rs) runs `/usr/local/bin/rustx-update` for update checks and detached service upgrades. Applying an update re-execs through the scoped `rustx-update --apply` sudo rule when the daemon is not root.
2. **Streamed X11 sessions ([`daemon/src/main.rs`](daemon/src/main.rs), [`shell/`](shell/)):**
   - Each active GUI session spawns a virtual X11 display (`Xorg` dummy driver preferred for live XRandR resizing, with `Xvfb` fallback), optional PulseAudio pipe-sink, and either:
     - **Full Desktop:** [`rustx-shell`](shell/src/main.rs) (WM in [`wm.rs`](shell/src/wm.rs), top bar/dock in [`panel.rs`](shell/src/panel.rs), app discovery/launcher in [`apps.rs`](shell/src/apps.rs) & [`launcher.rs`](shell/src/launcher.rs), Settings in [`settings.rs`](shell/src/settings.rs)), or
     - **Single-App Kiosk:** `rustx-shell --kiosk --exec <cmd>` ([`shell/src/kiosk.rs`](shell/src/kiosk.rs)), which runs a minimal borderless WM with XRandR resize fitting, centered transient dialog focus, and in-place app reopen on accidental exit.
   - The stream worker [captures X11 `DAMAGE` regions](daemon/src/capture.rs), encodes strips with [TurboJPEG / lossless PNG](daemon/src/turbo.rs), and [forwards input](daemon/src/input.rs), [audio](daemon/src/audio.rs), [clipboard](daemon/src/clipboard.rs), and [file transfers](daemon/src/files.rs) to [`web-client/player.js`](web-client/player.js).
3. **On-demand CLI launcher ([`rustx`](rustx)):**
   - Starts an isolated user X11 desktop session on a free display (`:10+`) and port (`8080+`) without touching a host desktop on `:0`.

## Daemon and supervisor lifecycle

- Both public entry points share the origin, passwordless host, TLS, login and cookie rules in [`auth.rs`](daemon/src/auth.rs). The portal uses one login manager for every port. Each authorized request gets a session grant. Management handlers recheck it after reading the request body, and WebSocket tasks watch for revocation and expiry.
- A worker inherits a loopback listener and requires a per-run secret. The portal strips browser credentials before forwarding. The worker publishes readiness after connecting to X11. Audio and video both prevent idle teardown; the connected count represents video connections.
- The supervisor retains a cleanup task for each stopping instance. The HTTP request can finish with `202 Accepted` while the runner exits. A queued restart waits for cleanup, and shutdown joins outstanding tasks. Missing app listeners are retried on the supervisor tick. Name, icon and idle-timeout edits preserve the running desktop.
- Failed on-demand starts with automatic restart enabled get three retries (5, 10 and 20 seconds). Always-on sessions continue with a maximum delay of 80 seconds. Explicit stop and the kiosk's repeated-close exit cancel pending retries.

### Remaining engineering priorities

1. **Isolation:** Service, workers and applications share a Unix identity and home. Separate identities or containers are needed before hosting mutually untrusted users. Linux session IDs also cannot contain descendants that create a new session; per-run cgroups would provide stronger accounting and cleanup.
2. **Responsiveness:** The supervisor uses a single Tokio thread. Config persistence still calls `fsync` under the state lock, and teardown walks `/proc`. A serialized configuration writer and shared process snapshots would reduce stalls on slow storage or busy hosts. Preserve the current rule that failed writes leave live settings unchanged.
3. **Resource limits:** Add deployment-specific connection and transfer budgets, including limits for slow clients. Test interrupted uploads and large simultaneous downloads under load. File operations still use path-based checks; descriptor-relative operations would strengthen handling of concurrent filesystem changes.
4. **Packaging:** `install.sh` provisions the host and delegates staging, validation, executable replacement and desktop entries to `rustx-update`. `arch-install.sh` uses the same path in CLI-only mode. Docker and release CI build the locked workspace from source. The x86_64 checkout bundle is still refreshed separately. Per-file renames protect running executables, but a crash can leave a mixed version. Future work includes signed manifests, a single versioned installation directory with rollback, and service-manager upgrade tests.

## Shared Native UI & Media Crates

| Layer | Responsibility |
| --- | --- |
| [`rustx-common::app`](common/src/app.rs) | `AppWindow` X11 setup, DPI scale, cursor, clipboard, `poll_event`/`wait_for_work`, and `AppFrame` invalidation/redraw lifecycle. |
| [`rustx-common::ui`](common/src/ui.rs) | Shared buttons, inputs, menus, sliders, scrollbars, status bars, modals, `ToolbarLayout`, and [`FileDialog`](common/src/ui/file_dialog.rs). |
| [`rustx-common::gfx`](common/src/gfx.rs), [`theme`](common/src/theme.rs), [`icons`](common/src/icons.rs) | Software canvas, logical-to-physical scaling, embedded Inter/Adwaita-compatible fonts, dynamic Libadwaita palettes, and unified symbolic UI icons. |
| [`rustx-common::transfer`](common/src/transfer.rs), [`shell_files`](common/src/shell_files.rs) | Shared no-overwrite transfers for Files and Trash; bounded reads and atomic publication of desktop settings. |
| [`rustx-common::trash`](common/src/trash.rs), [`cram`](common/src/cram.rs), [`notify`](common/src/notify.rs), [`xrandr`](common/src/xrandr.rs) | XDG Trash operations, LZ4 scrollback/icon compression, notification socket client, and XRandR helpers. |
| [`rustx-media`](media/src/lib.rs) | Feature-gated file classification, image/audio/video decoding, and PCM audio output. |

When adding a control to a native app, start with `rustx-common::ui` in logical pixels, paint inside `AppFrame::present`, and call `invalidate` on state changes.

### Shared library contracts

- `rustx-common` builds without X11 by default. `gfx` adds the window and widget APIs, `mono` includes `gfx`, and `icons` can decode images independently. Keep the daemon on the default feature set. The build still reads CSS tokens from `web-client/` and embeds fonts from the shell and terminal when enabled.
- `transfer` uses Linux `renameat2(RENAME_NOREPLACE)`. Only `EXDEV` switches a move to a staged copy. If cleanup fails after publication, preserve the destination and the Trash metadata: deleting a partially removed source tree cannot be rolled back. Trash refuses symlinked, foreign-owned or group/world-writable storage directories.
- Save dialogs require confirmation before replacing a file. Image exports stage a private file in the destination directory and rename it after encoding and flushing succeed. This replaces the directory entry, so hard links keep the previous contents. Atomic visibility does not guarantee crash durability.
- `rustx-media` has independent `image`, `audio` and `video` features. Images are limited to 16,384 pixels per axis and 256 MiB for the decoded buffer; uncompressed SVG input is limited to 16 MiB. SVG rendering ignores external file references. These limits do not cover the entire process or concurrent decodes.
- [`decoder.rs`](media/src/decoder.rs) owns FFmpeg children and restricts inputs to local files. Probes have a 1 MiB output limit. Each probe, image capture or complete playback read has a 15-second deadline. Players distinguish errors, explicit stops and natural completion; only the last should advance an audio queue. Render from `VideoPlayer::shared_frame` to avoid copying the entire frame on each repaint.

### Remaining shared-library work

1. **Filesystem consistency:** RustX Trash writers take an advisory directory lock and return an error when busy. Other programs may ignore it. Paths and source contents can change after the copy checks; descriptor-relative traversal would reduce that risk. Cross-device copies preserve permissions and symlinks; they do not preserve ACLs, extended attributes or hard-link relationships.
2. **Media responsiveness:** Audio metadata scans and Shot image loads still happen on the UI thread. Move them to cancellable workers with a bounded queue. FFmpeg handles audio and video in separate processes; use presentation timestamps and a common playback clock to improve variable-frame-rate playback and seeking.
3. **UI boundaries:** `app` re-exports `ui` while the file dialog imports key constants from `app`. Move input types to a neutral module and migrate callers before removing compatibility exports. Consolidate the remaining long drawing signatures around `Rect`. The X11 clipboard supports direct property transfers; large incremental (`INCR`) transfers still need a state machine.

Run the shared tests with `cargo test --locked -p rustx-common -p rustx-media --all-features`. Install `ffmpeg` and `ffprobe` for the real decoder tests. Run `xvfb-run -a cargo test --locked -p rustx-common --features gfx private_display_clipboard_roundtrip -- --ignored` on a private display. CI checks the individual feature builds because workspace feature unification can hide missing dependencies.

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

## Document, productivity and media apps

### File handling and resource limits

- **Documents, Photo and Video** use [`LatestWorker`](common/src/worker.rs) for opening documents, rendering pages, decoding photos and probing videos. Each worker runs one job and retains only the latest pending request. A new request discards older results even for the same path. Cancellation suppresses delivery; running work finishes before the worker exits. Use this for reads only.
- **Notepad and Documents** use [`save_document`](common/src/shell_files.rs) for text and CSV writes. It checks write access, stages beside the destination, preserves ordinary mode bits and syncs before rename. Replacement needs write access to the parent directory. Other hard links retain the old contents. Notepad resolves an existing symlink before saving. Calculator history, recent documents and bookmarks use private settings files, limited to 1 MiB each.
- **Notepad** opens up to 32 MiB and one million lines per file. Search lists the first 250,000 matches plus an overflow indicator. Replace All refuses larger sets or more than 32 MiB of replacement text. Undo keeps up to 200 snapshots with an estimated 64 MiB budget, retaining at least the latest edit.
- **Documents** limits text and individual ZIP parts to 32 MiB and PDF inputs to 256 MiB. CBZ/CBT retain up to 10,000 images and 256 MiB of encoded pages. The rendered cache keeps up to eight pages within 128 MiB, always retaining the newest page. CSV import accepts up to 25,000 rows, 200 columns and two million cells. Legacy converters have a 60-second deadline for the direct child.
- **Archive** refuses existing destinations for newly created archives and extracted files. Append works on a private copy. Extraction publishes each file separately; a later error can leave earlier files in place. External tools unpack into a private directory before selection and publication, so even a single-file preview can require space for the entire archive. Preview files are removed when Archive closes normally.
- **Shot** retains up to 12 captures and 256 MiB of base pixels. It evicts saved images first and refuses an addition that would discard unsaved work. Scroll the capture strip to reach older images. Undo covers 40 edits per capture, including crop, frame and badge counter changes. `--clipboard` keeps the studio open to own the X11 clipboard. `IMAGE --save PATH` exports the supplied image.

### Remaining risks and priorities

1. **External tools and resource accounting.** A private directory does not isolate a converter or extractor from the user's files. Restrict subprocess access and apply time, memory, output and disk quotas across process trees. Archive limits external listings to 32 MiB, but its helpers still lack deadlines. Archive path checks can race concurrent directory changes; use descriptor-relative traversal.
2. **Large documents.** Per-part limits leave aggregate allocations in document parsers, workbook ranges, embedded images and reflow layouts. Optional parts can be skipped when a read fails or exceeds its limit. Report skipped content and load workbook ranges and comic pages on demand. Move PDF search out of the UI event loop.
3. **Editing and persistence.** Notepad still copies the buffer per edit and its Wrap control does not lay out continuation rows. Shot copies annotation lists and closes without prompting about unsaved captures. Use incremental undo records and add close confirmation. Concurrent settings writers can lose updates, and some persistence failures are silent.
4. **Playback and navigation.** Audio scans folders synchronously. Photo and Video still enumerate sibling files on the UI thread. Keep playlist additions ordered when moving these operations to workers. Test playback, seeking and cancellation with real media and audio output in addition to the headless tests.

Run `cargo test --locked -p rustx-common -p rustx-archive -p rustx-notepad -p rustx-documents -p rustx-calc -p rustx-shot -p rustx-photo -p rustx-audio -p rustx-video`. Include `tar` and `xz` for selected extraction and `7z` for the 7-Zip create, append and extract test.

## Debugging Guide

- **Single native app bug:** Start in that app's `main.rs`.
- **Issue across multiple native apps:** Check [`common/`](common/src/) and [`shell/`](shell/src/).
- **Display/browser stream mismatch:** Trace [`daemon/src/capture.rs`](daemon/src/capture.rs), [`daemon/src/input.rs`](daemon/src/input.rs), and [`web-client/player.js`](web-client/player.js).
- **Control Panel, app ports, or on-demand lifecycle:** Check [`daemon/src/portal.rs`](daemon/src/portal.rs), [`daemon/src/portal/`](daemon/src/portal/), [`shell/src/kiosk.rs`](shell/src/kiosk.rs), and [`web-client/portal.js`](web-client/portal.js).
