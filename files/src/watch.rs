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

fn drain(fd: i32) -> Option<bool> {
    let mut buffer = [0u8; 8192];
    let mut changed = false;
    let mut reattach = false;
    let header = std::mem::size_of::<libc::inotify_event>();
    loop {
        let len = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
        if len <= 0 {
            break;
        }
        changed = true;
        let mut offset = 0;
        while offset + header <= len as usize {
            let event = unsafe {
                std::ptr::read_unaligned(buffer.as_ptr().add(offset).cast::<libc::inotify_event>())
            };
            reattach |= event.mask
                & (libc::IN_IGNORED
                    | libc::IN_MOVE_SELF
                    | libc::IN_DELETE_SELF
                    | libc::IN_CREATE
                    | libc::IN_MOVED_TO
                    | libc::IN_Q_OVERFLOW)
                != 0;
            offset += header + event.len as usize;
        }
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
        loop {
            let mut changed = false;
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
                    changed = wd >= 0;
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
                            changed = true;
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
            if changed {
                if let Some(path) = &current {
                    if events_tx.send(path.clone()).is_err() {
                        break;
                    }
                    pipe.wake();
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
}
