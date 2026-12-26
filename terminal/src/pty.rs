use std::collections::VecDeque;
use std::ffi::{CStr, OsStr};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::{ffi::OsStrExt, fs::OpenOptionsExt, process::CommandExt};
use std::path::PathBuf;
use std::process::{Child, Command};

const MAX_PENDING: usize = 1024 * 1024;

fn is_utf8_locale(val: &str) -> bool {
    let lower = val.to_ascii_lowercase();
    lower.contains("utf-8") || lower.contains("utf8")
}

fn pts_slave_path(master_fd: libc::c_int) -> io::Result<PathBuf> {
    let mut buf = vec![0u8; 128];
    loop {
        let rc = unsafe { libc::ptsname_r(master_fd, buf.as_mut_ptr().cast(), buf.len()) };
        if rc == 0 {
            let cstr = CStr::from_bytes_until_nul(&buf).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "ptsname_r returned unterminated path",
                )
            })?;
            return Ok(PathBuf::from(OsStr::from_bytes(cstr.to_bytes())));
        }
        let err = if rc > 0 {
            rc
        } else {
            io::Error::last_os_error()
                .raw_os_error()
                .unwrap_or(libc::EIO)
        };
        if err == libc::ERANGE && buf.len() < 4096 {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        return Err(io::Error::from_raw_os_error(err));
    }
}

pub struct Pty {
    master: File,
    child: Option<Child>,
    pending: VecDeque<u8>,
}

impl Pty {
    pub fn spawn(
        cols: u16,
        rows: u16,
        exec_args: Option<&[std::ffi::OsString]>,
    ) -> io::Result<Self> {
        let master = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
            .open("/dev/ptmx")?;
        let master_fd = master.as_raw_fd();

        let unlock: libc::c_int = 0;
        if unsafe { libc::ioctl(master_fd, libc::TIOCSPTLCK as _, &unlock) } < 0 {
            return Err(io::Error::last_os_error());
        }

        let slave_path = pts_slave_path(master_fd)?;
        let slave = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY)
            .open(slave_path)?;

        let ws = libc::winsize {
            ws_row: rows.max(1),
            ws_col: cols.max(1),
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        if unsafe { libc::ioctl(master_fd, libc::TIOCSWINSZ as _, &ws) } < 0 {
            return Err(io::Error::last_os_error());
        }

        let mut cmd = if let Some((program, args)) = exec_args.and_then(|a| a.split_first()) {
            let mut cmd = Command::new(program);
            cmd.args(args);
            cmd
        } else {
            let fallback = if std::path::Path::new("/bin/bash").exists() {
                "/bin/bash"
            } else {
                "/bin/sh"
            };
            Command::new(
                std::env::var_os("SHELL")
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| fallback.into()),
            )
        };
        cmd.stdin(slave.try_clone()?)
            .stdout(slave.try_clone()?)
            .stderr(slave)
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .env("TERM_PROGRAM", "rustx-terminal");
        if !std::env::var("LC_ALL").is_ok_and(|v| is_utf8_locale(&v)) {
            cmd.env_remove("LC_ALL");
        }
        for key in ["LANG", "LC_CTYPE"] {
            let value = std::env::var(key).unwrap_or_default();
            if (key == "LANG" || !value.is_empty()) && !is_utf8_locale(&value) {
                cmd.env(key, "C.UTF-8");
            }
        }
        // Do all allocation and environment preparation before fork. Stdio
        // has already been redirected by Command when this callback runs.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                for sig in [
                    libc::SIGPIPE,
                    libc::SIGINT,
                    libc::SIGQUIT,
                    libc::SIGTSTP,
                    libc::SIGCHLD,
                ] {
                    libc::signal(sig, libc::SIG_DFL);
                }
                // Also cover inherited descriptors above 255, keeping the
                // Command error pipe available until exec.
                if libc::syscall(
                    libc::SYS_close_range,
                    3u32,
                    u32::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                ) < 0
                {
                    // Older kernels may lack close_range. Keep the exec
                    // error pipe open, but protect inherited low descriptors.
                    for fd in 3..256 {
                        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                    }
                }
                Ok(())
            });
        }
        Ok(Self {
            master,
            child: Some(cmd.spawn()?),
            pending: VecDeque::new(),
        })
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let ws = libc::winsize {
            ws_row: rows.max(1),
            ws_col: cols.max(1),
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        unsafe {
            libc::ioctl(self.master.as_raw_fd(), libc::TIOCSWINSZ as _, &ws);
        }
    }

    pub fn queue(&mut self, data: &[u8]) {
        if data.len() <= MAX_PENDING - self.pending.len() {
            self.pending.extend(data);
        } else {
            eprintln!("Terminal input buffer full; ignoring input");
        }
    }

    pub fn flush_pending(&mut self) -> io::Result<()> {
        while !self.pending.is_empty() {
            match self.master.write(self.pending.as_slices().0) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => {
                    self.pending.drain(..n);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    pub fn poll_fd(&self) -> libc::pollfd {
        libc::pollfd {
            fd: self.master.as_raw_fd(),
            events: libc::POLLIN
                | if self.pending.is_empty() {
                    0
                } else {
                    libc::POLLOUT
                },
            revents: 0,
        }
    }

    pub fn read_nonblock(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.master.read(buf)
    }

    /// Returns the name of a foreground or child process running inside the PTY, if any.
    /// Returns `None` when only an idle interactive shell prompt is active.
    pub fn active_child_process(&mut self) -> Option<String> {
        let child = self.child.as_mut()?;
        if child.try_wait().ok()?.is_some() {
            return None;
        }
        let pid = child.id() as i32;
        let child_comm = read_proc_comm(pid).unwrap_or_else(|| "process".to_string());
        if !is_shell_comm(&child_comm) {
            return Some(child_comm);
        }

        let fg_pgid = unsafe { libc::tcgetpgrp(self.master.as_raw_fd()) };
        if fg_pgid > 1 && fg_pgid != pid {
            if let Some(name) = read_proc_comm(fg_pgid).or_else(|| find_pgid_comm(fg_pgid)) {
                return Some(name);
            }
            return Some("process".to_string());
        }

        if let Some(bg_pid) = find_first_child_pid(pid) {
            return Some(read_proc_comm(bg_pid).unwrap_or_else(|| "background job".to_string()));
        }

        None
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        // Child remembers successful waits. Never signal a reaped PID.
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        let pid = child.id() as i32;
        let own_pgid = unsafe { libc::getpgrp() };
        let fg = unsafe { libc::tcgetpgrp(self.master.as_raw_fd()) };
        let fg_target = (fg > 1 && fg != pid && fg != own_pgid).then_some(fg);
        let pid_target = (pid > 1 && pid != own_pgid).then_some(pid);
        let send_sig = |sig| unsafe {
            if let Some(fg_pgid) = fg_target {
                libc::kill(-fg_pgid, sig);
            }
            if let Some(p) = pid_target {
                libc::kill(-p, sig);
            }
        };
        send_sig(libc::SIGHUP);
        send_sig(libc::SIGTERM);
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        // Reap on a background thread so Drop never stalls the UI thread.
        let spawn_res = std::thread::Builder::new()
            .name("pty-reap".into())
            .spawn(move || {
                for _ in 0..5 {
                    if !matches!(child.try_wait(), Ok(None)) {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                unsafe {
                    if let Some(fg_pgid) = fg_target {
                        libc::kill(-fg_pgid, libc::SIGKILL);
                    }
                    if let Some(p) = pid_target {
                        libc::kill(-p, libc::SIGKILL);
                    }
                }
                let _ = child.wait();
            });
        if spawn_res.is_err() {
            // Fall back to direct kill if spawning a reaper thread fails.
            send_sig(libc::SIGKILL);
        }
    }
}

fn is_shell_comm(comm: &str) -> bool {
    matches!(
        comm,
        "bash" | "sh" | "zsh" | "fish" | "dash" | "ash" | "ksh" | "csh" | "tcsh"
    )
}

fn read_proc_comm(pid: libc::pid_t) -> Option<String> {
    let raw = std::fs::read_to_string(format!("/proc/{}/comm", pid)).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn find_first_child_pid(pid: libc::pid_t) -> Option<libc::pid_t> {
    let entries = std::fs::read_dir(format!("/proc/{}/task", pid)).ok()?;
    for entry in entries.flatten() {
        let path = entry.path().join("children");
        if let Ok(text) = std::fs::read_to_string(path) {
            for tok in text.split_whitespace() {
                if let Ok(cpid) = tok.parse::<libc::pid_t>() {
                    if cpid > 1 {
                        return Some(cpid);
                    }
                }
            }
        }
    }
    None
}

fn find_pgid_comm(pgid: libc::pid_t) -> Option<String> {
    let entries = std::fs::read_dir("/proc").ok()?;
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let Ok(pid) = fname.to_string_lossy().parse::<libc::pid_t>() else {
            continue;
        };
        if let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) {
            if let Some(rp) = stat.rfind(')') {
                let mut fields = stat[rp + 2..].split_whitespace();
                let _state = fields.next();
                let _ppid = fields.next();
                if let Some(pgrp) = fields.next().and_then(|s| s.parse::<libc::pid_t>().ok()) {
                    if pgrp == pgid {
                        return read_proc_comm(pid);
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_reports_exec_failure() {
        assert!(Pty::spawn(80, 25, Some(&["/nonexistent/rustx-shell".into()])).is_err());
    }

    #[test]
    fn backpressure_is_bounded_and_drop_reaps_child() {
        let mut pty = Pty::spawn(80, 25, Some(&["/bin/sleep".into(), "30".into()])).unwrap();
        let pid = pty.child.as_ref().unwrap().id() as i32;
        assert_eq!(unsafe { libc::tcgetpgrp(pty.master.as_raw_fd()) }, pid);
        pty.queue(&vec![b'x'; MAX_PENDING]);
        pty.queue(b"overflow");
        assert_eq!(pty.pending.len(), MAX_PENDING);
        pty.flush_pending().unwrap();
        assert_ne!(pty.poll_fd().events & libc::POLLOUT, 0);
        drop(pty);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let rc = unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) };
            if rc == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "child {pid} was not reaped after Drop (last waitpid rc={rc})"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn recognizes_standard_shells() {
        assert!(is_shell_comm("bash"));
        assert!(is_shell_comm("zsh"));
        assert!(!is_shell_comm("btop"));
        assert!(!is_shell_comm("vim"));
    }
}
