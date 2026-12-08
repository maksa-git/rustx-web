use std::ffi::CString;
use std::io;
use std::ptr;

fn is_utf8_locale(val: &str) -> bool {
    let lower = val.to_ascii_lowercase();
    lower.contains("utf-8") || lower.contains("utf8")
}

pub struct Pty {
    pub master_fd: i32,
    pub child_pid: libc::pid_t,
}

impl Pty {
    pub fn spawn(cols: u16, rows: u16, exec_args: Option<&[String]>) -> Result<Self, String> {
        let ptmx = CString::new("/dev/ptmx").unwrap();
        let master_fd = unsafe { libc::open(ptmx.as_ptr(), libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC) };
        if master_fd < 0 {
            return Err(format!("open /dev/ptmx failed: {}", io::Error::last_os_error()));
        }

        let unlock: libc::c_int = 0;
        if unsafe { libc::ioctl(master_fd, libc::TIOCSPTLCK as _, &unlock) } < 0 {
            let err = io::Error::last_os_error();
            unsafe { libc::close(master_fd) };
            return Err(format!("TIOCSPTLCK failed: {}", err));
        }

        let mut ptn: libc::c_int = 0;
        if unsafe { libc::ioctl(master_fd, libc::TIOCGPTN as _, &mut ptn) } < 0 {
            let err = io::Error::last_os_error();
            unsafe { libc::close(master_fd) };
            return Err(format!("TIOCGPTN failed: {}", err));
        }

        let slave_path = CString::new(format!("/dev/pts/{}", ptn)).unwrap();
        let slave_fd = unsafe { libc::open(slave_path.as_ptr(), libc::O_RDWR | libc::O_NOCTTY) };
        if slave_fd < 0 {
            let err = io::Error::last_os_error();
            unsafe { libc::close(master_fd) };
            return Err(format!("open /dev/pts/{} failed: {}", ptn, err));
        }

        let ws = libc::winsize {
            ws_row: rows.max(1),
            ws_col: cols.max(1),
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        unsafe { libc::ioctl(master_fd, libc::TIOCSWINSZ as _, &ws) };

        let pid = unsafe { libc::fork() };
        if pid < 0 {
            let err = io::Error::last_os_error();
            unsafe {
                libc::close(slave_fd);
                libc::close(master_fd);
            }
            return Err(format!("fork failed: {}", err));
        }

        if pid == 0 {
            unsafe {
                libc::setsid();
                libc::ioctl(slave_fd, libc::TIOCSCTTY as _, 0 as libc::c_int);

                libc::dup2(slave_fd, 0);
                libc::dup2(slave_fd, 1);
                libc::dup2(slave_fd, 2);

                libc::close(master_fd);
                if slave_fd > 2 {
                    libc::close(slave_fd);
                }
                for fd in 3..256 {
                    libc::close(fd);
                }

                // Reset signals to default before exec
                libc::signal(libc::SIGPIPE, libc::SIG_DFL);
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                libc::signal(libc::SIGQUIT, libc::SIG_DFL);
                libc::signal(libc::SIGTSTP, libc::SIG_DFL);
                libc::signal(libc::SIGCHLD, libc::SIG_DFL);

                let term_k = CString::new("TERM").unwrap();
                let term_v = CString::new("xterm-256color").unwrap();
                libc::setenv(term_k.as_ptr(), term_v.as_ptr(), 1);

                let cterm_k = CString::new("COLORTERM").unwrap();
                let cterm_v = CString::new("truecolor").unwrap();
                libc::setenv(cterm_k.as_ptr(), cterm_v.as_ptr(), 1);

                let tprog_k = CString::new("TERM_PROGRAM").unwrap();
                let tprog_v = CString::new("rustx-terminal").unwrap();
                libc::setenv(tprog_k.as_ptr(), tprog_v.as_ptr(), 1);

                let c_utf8 = CString::new("C.UTF-8").unwrap();
                if let Ok(lc_all) = std::env::var("LC_ALL") {
                    if !lc_all.is_empty() && !is_utf8_locale(&lc_all) {
                        let lc_all_k = CString::new("LC_ALL").unwrap();
                        libc::unsetenv(lc_all_k.as_ptr());
                    }
                }
                let need_lang = std::env::var("LANG")
                    .ok()
                    .filter(|v| !v.is_empty())
                    .map_or(true, |v| !is_utf8_locale(&v));
                if need_lang {
                    let lang_k = CString::new("LANG").unwrap();
                    libc::setenv(lang_k.as_ptr(), c_utf8.as_ptr(), 1);
                }
                if let Ok(lc_ctype) = std::env::var("LC_CTYPE") {
                    if !lc_ctype.is_empty() && !is_utf8_locale(&lc_ctype) {
                        let lc_ctype_k = CString::new("LC_CTYPE").unwrap();
                        libc::setenv(lc_ctype_k.as_ptr(), c_utf8.as_ptr(), 1);
                    }
                }

                if let Some(args) = exec_args.filter(|a| !a.is_empty()) {
                    let c_args: Vec<CString> = args
                        .iter()
                        .filter_map(|s| CString::new(s.as_str()).ok())
                        .collect();
                    if let Some(prog) = c_args.first() {
                        let mut ptrs: Vec<*const libc::c_char> = c_args.iter().map(|s| s.as_ptr()).collect();
                        ptrs.push(ptr::null());
                        libc::execvp(prog.as_ptr(), ptrs.as_ptr());
                    }
                    libc::_exit(127);
                }

                let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| {
                    if std::path::Path::new("/bin/bash").exists() {
                        "/bin/bash".to_string()
                    } else {
                        "/bin/sh".to_string()
                    }
                });
                let c_prog = CString::new(shell.as_str()).unwrap_or_else(|_| CString::new("/bin/sh").unwrap());
                let ptrs = [c_prog.as_ptr(), ptr::null()];
                libc::execvp(c_prog.as_ptr(), ptrs.as_ptr());
                libc::_exit(127);
            }
        }

        unsafe {
            libc::close(slave_fd);
            let flags = libc::fcntl(master_fd, libc::F_GETFL);
            if flags >= 0 {
                libc::fcntl(master_fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
        }

        Ok(Self {
            master_fd,
            child_pid: pid,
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
            libc::ioctl(self.master_fd, libc::TIOCSWINSZ as _, &ws);
        }
    }

    pub fn write_all(&self, data: &[u8]) {
        let mut off = 0usize;
        while off < data.len() {
            let n = unsafe {
                libc::write(
                    self.master_fd,
                    data[off..].as_ptr() as *const libc::c_void,
                    data.len() - off,
                )
            };
            if n > 0 {
                off += n as usize;
            } else if n < 0 {
                let err = io::Error::last_os_error().raw_os_error().unwrap_or(0);
                if err == libc::EINTR || err == libc::EAGAIN {
                    std::thread::yield_now();
                    continue;
                }
                break;
            } else {
                break;
            }
        }
    }

    /// Reads available bytes from PTY master. Err(true) = child exited/EOF, Err(false) = EAGAIN.
    pub fn read_nonblock(&self, buf: &mut [u8]) -> Result<usize, bool> {
        let n = unsafe {
            libc::read(
                self.master_fd,
                buf.as_mut_ptr() as *mut libc::c_void,
                buf.len(),
            )
        };
        if n > 0 {
            Ok(n as usize)
        } else if n == 0 {
            Err(true)
        } else {
            let err = io::Error::last_os_error().raw_os_error().unwrap_or(0);
            if err == libc::EAGAIN || err == libc::EWOULDBLOCK || err == libc::EINTR {
                Err(false)
            } else {
                Err(true)
            }
        }
    }

    /// Returns the name of a foreground or child process running inside the PTY, if any.
    /// Returns `None` when only an idle interactive shell prompt is active.
    pub fn active_child_process(&self) -> Option<String> {
        if self.child_pid <= 1 {
            return None;
        }
        let mut status: libc::c_int = 0;
        let wp = unsafe { libc::waitpid(self.child_pid, &mut status, libc::WNOHANG) };
        if wp != 0 {
            return None;
        }

        let child_comm = read_proc_comm(self.child_pid).unwrap_or_else(|| "process".to_string());
        if !is_shell_comm(&child_comm) {
            return Some(child_comm);
        }

        let fg_pgid = unsafe { libc::tcgetpgrp(self.master_fd) };
        if fg_pgid > 1 && fg_pgid != self.child_pid {
            if let Some(name) = read_proc_comm(fg_pgid).or_else(|| find_pgid_comm(fg_pgid)) {
                return Some(name);
            }
            return Some("process".to_string());
        }

        if let Some(bg_pid) = find_first_child_pid(self.child_pid) {
            return Some(read_proc_comm(bg_pid).unwrap_or_else(|| "background job".to_string()));
        }

        None
    }

    /// Forcefully terminates the PTY session leader, foreground process group, and any descendants.
    pub fn terminate_all(&self) {
        if self.child_pid <= 1 {
            return;
        }
        let fg_pgid = unsafe { libc::tcgetpgrp(self.master_fd) };
        unsafe {
            if fg_pgid > 1 && fg_pgid != self.child_pid {
                libc::kill(-fg_pgid, libc::SIGHUP);
                libc::kill(-fg_pgid, libc::SIGTERM);
            }
            libc::kill(-self.child_pid, libc::SIGHUP);
            libc::kill(self.child_pid, libc::SIGHUP);
            libc::kill(-self.child_pid, libc::SIGTERM);
            libc::kill(self.child_pid, libc::SIGTERM);
        }

        let mut exited = false;
        for _ in 0..5 {
            let mut st: libc::c_int = 0;
            let rc = unsafe { libc::waitpid(self.child_pid, &mut st, libc::WNOHANG) };
            if rc != 0 {
                exited = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        unsafe {
            if fg_pgid > 1 && fg_pgid != self.child_pid {
                libc::kill(-fg_pgid, libc::SIGKILL);
            }
            if !exited {
                libc::kill(-self.child_pid, libc::SIGKILL);
                libc::kill(self.child_pid, libc::SIGKILL);
                libc::waitpid(self.child_pid, ptr::null_mut(), libc::WNOHANG);
            }
        }
    }
}

fn is_shell_comm(comm: &str) -> bool {
    matches!(comm, "bash" | "sh" | "zsh" | "fish" | "dash" | "ash" | "ksh" | "csh" | "tcsh")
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

impl Drop for Pty {
    fn drop(&mut self) {
        self.terminate_all();
        unsafe {
            libc::close(self.master_fd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_shell_comm;

    #[test]
    fn recognizes_standard_shells() {
        assert!(is_shell_comm("bash"));
        assert!(is_shell_comm("zsh"));
        assert!(!is_shell_comm("btop"));
        assert!(!is_shell_comm("vim"));
    }
}
