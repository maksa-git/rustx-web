//! Inotify worker for one visible pane. A missing directory is watched through
//! its nearest existing parent so a later creation can reattach the watch.
use rustx_common::app::SelfPipe;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

const MASK: u32 = libc::IN_CREATE
    | libc::IN_DELETE
    | libc::IN_MOVED_FROM
    | libc::IN_MOVED_TO
    | libc::IN_CLOSE_WRITE
    | libc::IN_ATTRIB
    | libc::IN_DELETE_SELF
    | libc::IN_MOVE_SELF;

fn attach(fd: i32, desired: &Path) -> i32 {
    for candidate in desired.ancestors() {
        let Ok(path) = CString::new(candidate.as_os_str().as_bytes()) else {
            continue;
        };
        let watch = unsafe { libc::inotify_add_watch(fd, path.as_ptr(), MASK | libc::IN_ONLYDIR) };
        if watch >= 0 {
            return watch;
        }
    }
    -1
}

fn parse_inotify_events(buf: &[u8]) -> bool {
    let header = std::mem::size_of::<libc::inotify_event>();
    let mut reattach = false;
    let mut offset = 0usize;
    while let Some(end_hdr) = offset.checked_add(header) {
        if end_hdr > buf.len() {
            break;
        }
        let event = unsafe {
            std::ptr::read_unaligned(buf.as_ptr().add(offset).cast::<libc::inotify_event>())
        };
        let Some(next) = end_hdr.checked_add(event.len as usize) else {
            break;
        };
        if next > buf.len() {
            break;
        }
        reattach |= event.mask
            & (libc::IN_IGNORED
                | libc::IN_MOVE_SELF
                | libc::IN_DELETE_SELF
                | libc::IN_CREATE
                | libc::IN_MOVED_TO
                | libc::IN_Q_OVERFLOW)
            != 0;
        offset = next;
    }
    reattach
}

fn drain(fd: i32) -> Option<bool> {
    let mut buffer = [0u8; 8192];
    let mut changed = false;
    let mut reattach = false;
    loop {
        let len = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
        if len <= 0 {
            break;
        }
        changed = true;
        reattach |= parse_inotify_events(&buffer[..len as usize]);
    }
    changed.then_some(reattach)
}

pub fn start(pipe: SelfPipe) -> (Sender<Option<PathBuf>>, Receiver<PathBuf>) {
    let (paths_tx, paths_rx) = mpsc::channel::<Option<PathBuf>>();
    // Inotify coalesces events while the UI handles a previous rescan.
    let (events_tx, events_rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return;
        }
        let mut current = None;
        let mut wd = -1;
        let mut pending_notify = false;
        loop {
            match paths_rx.try_recv() {
                Ok(path) => {
                    if wd >= 0 {
                        unsafe {
                            libc::inotify_rm_watch(fd, wd);
                        }
                        drain(fd);
                    }
                    current = paths_rx.try_iter().last().unwrap_or(path);
                    wd = current.as_deref().map_or(-1, |path| attach(fd, path));
                    pending_notify = wd >= 0;
                }
                Err(mpsc::TryRecvError::Disconnected) => break,
                Err(mpsc::TryRecvError::Empty) => {
                    let mut pollfd = libc::pollfd {
                        fd,
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    if unsafe { libc::poll(&mut pollfd, 1, 150) } > 0 {
                        if let Some(reattach) = drain(fd) {
                            pending_notify = true;
                            if reattach {
                                let next = current.as_deref().map_or(-1, |path| attach(fd, path));
                                if wd >= 0 && next != wd {
                                    unsafe {
                                        libc::inotify_rm_watch(fd, wd);
                                    }
                                }
                                wd = next;
                            }
                        }
                    }
                }
            }
            if pending_notify {
                if let Some(path) = &current {
                    match events_tx.try_send(path.clone()) {
                        Ok(()) => {
                            pending_notify = false;
                            pipe.wake();
                        }
                        Err(mpsc::TrySendError::Full(_)) => {
                            // Keep pending_notify set so a newer path or change is flushed once
                            // the UI drains the queued notification.
                            pipe.wake();
                        }
                        Err(mpsc::TrySendError::Disconnected(_)) => break,
                    }
                } else {
                    pending_notify = false;
                }
            }
        }
        unsafe {
            libc::close(fd);
        }
    });
    (paths_tx, events_rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_changes_after_directory_is_created() {
        let parent = std::env::temp_dir().join(format!("rustx-watch-test-{}", std::process::id()));
        std::fs::create_dir(&parent).unwrap();
        let dir = parent.join("new");
        let (paths, events) = start(SelfPipe::new().unwrap());
        let timeout = std::time::Duration::from_secs(3);
        paths.send(Some(dir.clone())).unwrap();
        assert_eq!(events.recv_timeout(timeout).unwrap(), dir);
        std::fs::create_dir(&dir).unwrap();
        assert_eq!(events.recv_timeout(timeout).unwrap(), dir);
        while events.try_recv().is_ok() {}
        std::fs::write(dir.join("file"), b"new").unwrap();
        assert_eq!(events.recv_timeout(timeout).unwrap(), dir);
        drop(paths);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn parse_inotify_events_checks_bounds_and_overflow() {
        let header = std::mem::size_of::<libc::inotify_event>();
        assert!(!parse_inotify_events(&[]));
        assert!(!parse_inotify_events(&vec![0u8; header - 1]));

        let mut buf = vec![0u8; header + 8];
        let valid = libc::inotify_event {
            wd: 1,
            mask: libc::IN_CREATE,
            cookie: 0,
            len: 8,
        };
        unsafe {
            std::ptr::write_unaligned(buf.as_mut_ptr().cast::<libc::inotify_event>(), valid);
        }
        assert!(parse_inotify_events(&buf));

        // event.len extending beyond buffer must stop without panic or misreading trailing bytes.
        let mut oob = vec![0u8; header * 2];
        let bad = libc::inotify_event {
            wd: 1,
            mask: 0,
            cookie: 0,
            len: u32::MAX,
        };
        let trailing = libc::inotify_event {
            wd: 2,
            mask: libc::IN_CREATE,
            cookie: 0,
            len: 0,
        };
        unsafe {
            std::ptr::write_unaligned(oob.as_mut_ptr().cast::<libc::inotify_event>(), bad);
            std::ptr::write_unaligned(
                oob.as_mut_ptr().add(header).cast::<libc::inotify_event>(),
                trailing,
            );
        }
        assert!(!parse_inotify_events(&oob));
    }
}
