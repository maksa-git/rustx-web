# Desktop shell, window manager and kiosk

`rustx-shell` requests exclusive `SubstructureRedirect` access on the X11 root
window. Run one instance per display.
Use a separate X server, Xauthority file and D-Bus session for each session, as the
[session runner](../daemon/src/portal/session.rs) does.

## Runtime behavior

- **Desktop:** [wm.rs](src/wm.rs) manages frames, client state and four workspaces.
  `_NET_CLIENT_LIST` follows initial mapping order. The internal client vector
  tracks stacking order. A fullscreen window retains its snap or maximize state;
  leaving fullscreen restores that state before a later unsnap restores normal
  geometry. [layout.rs](src/wm/layout.rs) fits restored frames to the current
  work area, including after a resolution change.
- **Focus:** [focus.rs](src/focus.rs) handles `WM_HINTS` and `WM_TAKE_FOCUS` in
  both modes. A map request has no timestamp, so the WM obtains one from the X
  server and verifies the request sequence and active window before delivery.
- **Kiosk:** `rustx-shell --kiosk --exec 'exec my-app' [--keep-alive]` runs a
  trusted shell command. Keep the application in the foreground. Main windows
  fill the display, dialogs are centered, and popups retain their coordinates.
  With `--keep-alive`, exits before five seconds trigger delays of 1, 2, 5 and 5
  seconds. The fifth rapid exit returns status 75 to the supervisor. A run of
  at least five seconds resets the count.
- **Launcher:** desktop entries and pins are split into arguments. Shell syntax
  in a custom pin requires an explicit shell command. The launcher reaps its own
  children; the screenshot and update workers wait for theirs independently.
- **Memory:** page reclamation for background windows requires X-Resource 1.2
  to confirm the local PID. It is skipped when another visible window has the
  same verified PID. Wallpaper files are limited to 64 MiB, with dimension and
  allocation limits on decoding. The resampler keeps four source rows and three
  output rows of floating-point scratch space.

## Deployment and isolation

Rebuild and deploy the shell, daemon and built-in applications together. The
[shared notification sender](../common/src/notify.rs) uses a private Unix
datagram socket under `/tmp/rustx-notify-<uid>/` keyed by the exact `DISPLAY`
string. Older senders using `/tmp/rustx-notify.sock` cannot reach it. Messages
are best effort and limited to 16 KiB. Desktop mode still handles `SIGUSR1`
and `SIGUSR2`; kiosk mode ignores them. Standard D-Bus notifications use the
session bus independently.

The socket separates displays for routing. Processes sharing a Unix account
can still access that account's sockets and files. Kiosk manages windows and
the launched process group; clients with access to the same X server can
create additional windows. Use separate OS identities or containers for
mutually untrusted sessions. Descendants that create a new process group can
outlive the foreground app; a session cgroup can enforce cleanup across groups.

## Verification

From the repository root:

```sh
RUSTFLAGS="-D warnings" cargo check --workspace --bins --locked
cargo test --workspace --locked
cargo test -p rustx-shell --locked --test x11 -- --nocapture
```

[The X11 tests](tests/x11.rs) start private Xvfb servers with temporary home
directories. Install `xvfb` locally to run them; they skip when the executable
is missing. CI installs it. The live tests exercise client withdrawal, focus
negotiation, workspace and fullscreen transitions, dialog placement, and
notification routing across simultaneous displays.

## Remaining engineering priorities

1. **Session lifetime:** test supervisor shutdown with a real multi-process
   browser, including forced termination, crash loops and X server loss.
   Track all descendants at the session boundary.
2. **UI responsiveness:** [main.rs](src/main.rs) still combines input dispatch,
   overlay state, filesystem access and painting. Move wallpaper decoding,
   icon discovery and application scans off the event loop. Bound the work
   queue and discard results for superseded size or theme requests.
3. **Shared settings:** [shell_files.rs](../common/src/shell_files.rs) publishes
   complete snapshots by rename. Two desktops sharing a home can still overwrite
   each other's changes. Serialize read-modify-write operations or give sessions
   separate configuration directories.
4. **Interoperability:** add live tests for D-Bus reconnection, incremental X11
   clipboard transfers, changing RandR modes during a drag and toolkit-specific
   size hints. The current notification server implements a subset of the
   D-Bus protocol manually.
