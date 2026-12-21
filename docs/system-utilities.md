# System and core utilities

This review covers `rustx-terminal`, `rustx-files`, `rustx-monitor` and `rustx-store`. It applies to builds from source. Installers that copy release binaries need matching artifacts.

## Behavior and regression checks

| App | What changed | How to check it |
| --- | --- | --- |
| Terminal | `Pty` owns the master file and child. Writes resume on `POLLOUT` instead of spinning when the terminal is full. A reaped child cannot be signaled again by cleanup. | Run `rustx-terminal -e /bin/sleep 30`, paste a large block of text, then open the context menu and close the window. It should remain responsive. |
| Terminal | Paste accepts a requested, complete UTF-8 reply and strips control keys except tabs and line breaks. Scrollback stays anchored during output. Erasing saved lines preserves the visible screen, and alternate-screen cursor saves are independent. | Scroll up while output continues. Type to return to live output. Check `grid::tests` for cursor and history cases. |
| Files | Permanent deletion checks device, inode and change time against the selected entry. Empty Trash uses the list captured when opening confirmation. Double-click and multi-selection gestures track paths across directory refreshes. | In a disposable folder, open permanent-delete confirmation, replace the entry from another window, then confirm. The replacement should remain. Repeat with a newly trashed file while Empty Trash is open. |
| Files | Bookmark saves use private, exclusively created files. Reads skip symlinks and cap input at 1 MiB. Mount parsing preserves non-UTF-8 bytes. Copy suffixes fit 255-byte names. Watch notifications are bounded and Terminal launches are reaped. | See `state::tests`, `fsops::tests`, `watch::tests` and `jobs::tests`. |
| Monitor | Process actions require Linux `pidfd_open` and `pidfd_send_signal`, plus a start-time check. Monitor excludes itself and PID 1. Process previews use the first 4 KiB of argv and mask common password, token and key flags. History retains at most 241 samples over 60 seconds. | Inspect an expendable process, pause sampling, let it exit and try an action. The stale selection should be rejected. On kernels or sandboxes without pidfds, signaling reports an error. |
| Store | Only the compiled catalog defines commands, packages, bundles and app identities. Explicit refresh can update descriptions of known apps. Opening the native window no longer contacts GitHub. New recipes require a new Store binary. | Check `catalog::tests` and `rustx-store --cli-catalog`. The browser and native UI use the same package metadata lookup. |
| Store | Removal needs confirmation in the native UI. APT removal skips global autoremove. Native Pacman installs use the current sync database without a full system upgrade. Mixed batches run selected upgrades separately from installations. Failed checks report an error. | Test real package changes in disposable machines for each distribution. On Arch, maintain a fully updated system separately; avoid refreshing databases without a full upgrade. |
| Store | Installer logs, search output, catalog reads and icon caches have limits. Invalid UTF-8 in a log no longer stops pipe draining. Non-root package mutations run through the fixed `rustx-store --privileged` helper with bounded JSON stdin. | See `installer::tests`, `icons::missing_package_icons_are_bounded`, `ui::confirmation_and_loading_block_underlying_actions` and `rustx-store --privileged` rejection of malformed requests. |

## Remaining risks and priorities

1. **Store privileges and lifecycle.** `store/src/installer.rs` still executes trusted upstream shell recipes, some of which download third-party software. Desktop compatibility fixes can disable Chromium sandboxing. Review these recipes and scope compatibility flags to deployments that need them. A supervised installer with a single queue shared by native and portal clients could serialize package mutations and report completion after a window closes. Current checks cover parsing and dispatch, not every distribution or upstream installer.
2. **Filesystem races.** `files/src/fsops.rs` checks the top-level entry before deletion. Another process can still change paths after validation, or change descendants of a selected directory. Descriptor-relative traversal and explicit handling of mount boundaries would strengthen recursive operations. Trash and file transfers share the limitations described in [the architecture notes](../ARCHITECTURE.md).
3. **Main-thread I/O.** `FilesApp::reload`, `SysMonitorState::refresh` and Store package inventory queries can delay input on large directories, slow mounts or busy hosts. Move read-only collection to bounded workers, tag snapshots with the location or request generation, and discard obsolete results. Preserve the selected path or `(pid, start)` when applying results.
4. **Terminal limits.** Direct clipboard reads are limited to 256 KiB. Larger X11 incremental transfers need an `INCR` state machine. The 1 MiB pending input queue rejects whole new writes when full. A visible warning would help users whose terminal logs are unavailable. Closing a PTY signals the session leader's group and foreground group; it cannot guarantee cleanup of detached jobs.
5. **Privacy.** Monitor's flag matching is best effort. Positional secrets, URLs and nested shell commands may still appear. Avoid credentials in command lines. The four apps share the desktop user's account and X11 display.

## Automated checks

```sh
cargo test --locked -p rustx-terminal -p rustx-files -p rustx-monitor -p rustx-store
RUSTFLAGS="-D warnings" cargo check --locked --workspace --bins
cargo test --locked --workspace
```

The tests need Linux `/proc` and `/dev/ptmx`. Store unit tests do not install, remove or upgrade packages.
