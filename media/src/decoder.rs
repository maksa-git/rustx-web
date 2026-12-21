//! Local media helpers. Keep ownership of every child until it has been reaped,
//! including when a seek, cancellation or output limit interrupts the read.
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(15);

pub(crate) fn input(cmd: &mut Command, path: &Path) -> Result<(), String> {
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    if !path.is_file() {
        return Err(format!("Expected a local media file: {}", path.display()));
    }
    cmd.args(["-protocol_whitelist", "file", "-i"]).arg(path);
    Ok(())
}

pub(crate) fn probe(path: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("ffprobe");
    cmd.args(["-v", "error"]).args(args);
    input(&mut cmd, path)?;
    Decoder::spawn(&mut cmd)?.output(1024 * 1024)
}

pub(crate) struct Decoder(Child);

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Decoder {
    pub(crate) fn spawn(cmd: &mut Command) -> Result<Self, String> {
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map(Self)
            .map_err(|e| {
                format!(
                    "Failed to start {}: {e}",
                    cmd.get_program().to_string_lossy()
                )
            })
    }

    fn read_until(
        &mut self,
        buf: &mut [u8],
        deadline: Instant,
        cancel: &impl Fn() -> bool,
    ) -> Result<usize, String> {
        let stdout = self.0.stdout.as_mut().ok_or("No decoder output pipe")?;
        let mut fd = libc::pollfd {
            fd: stdout.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            if cancel() {
                return Err("Cancelled".into());
            }
            if Instant::now() >= deadline {
                return Err("Media decoder timed out".into());
            }
            // There is only one reader. A readable pipe returns even a short
            // chunk immediately; POLLHUP can still have trailing data.
            let ready = unsafe { libc::poll(&mut fd, 1, 25) };
            if ready < 0 {
                let err = io::Error::last_os_error();
                if err.kind() != io::ErrorKind::Interrupted {
                    return Err(err.to_string());
                }
            } else if ready > 0 {
                match stdout.read(buf) {
                    Ok(0) => break,
                    Ok(n) => return Ok(n),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e.to_string()),
                }
            }
        }
        loop {
            if let Some(status) = self.0.try_wait().map_err(|e| e.to_string())? {
                return if status.success() {
                    Ok(0)
                } else {
                    Err(format!("Media decoder failed: {status}"))
                };
            }
            if cancel() || Instant::now() >= deadline {
                return Err("Media decoder did not exit".into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub(crate) fn output(mut self, limit: usize) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        let deadline = Instant::now() + TIMEOUT;
        let mut buf = [0; 16384];
        loop {
            let n = self.read_until(&mut buf, deadline, &|| false)?;
            if n == 0 {
                return Ok(bytes);
            }
            if n > limit - bytes.len() {
                return Err("Media output exceeded its size limit".into());
            }
            bytes.extend_from_slice(&buf[..n]);
        }
    }

    /// Read one or more complete units. A short read may split a stereo
    /// sample or a video frame; retain those bytes until the unit is complete.
    #[cfg(any(feature = "audio", feature = "video"))]
    pub(crate) fn read_aligned(
        &mut self,
        buf: &mut [u8],
        unit: usize,
        cancel: impl Fn() -> bool,
    ) -> Result<usize, String> {
        debug_assert!(unit > 0 && !buf.is_empty() && buf.len().is_multiple_of(unit));
        let deadline = Instant::now() + TIMEOUT;
        let mut filled = 0;
        loop {
            let n = self.read_until(&mut buf[filled..], deadline, &cancel)?;
            if n == 0 && filled != 0 {
                return Err("Incomplete media frame".into());
            }
            filled += n;
            if filled.is_multiple_of(unit) {
                return Ok(filled);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_bounded_and_nonzero_exit_is_an_error() {
        assert_eq!(
            Decoder::spawn(Command::new("printf").arg("ok"))
                .unwrap()
                .output(2)
                .unwrap(),
            b"ok"
        );
        assert!(Decoder::spawn(Command::new("printf").arg("abc"))
            .unwrap()
            .output(2)
            .is_err());
        assert!(Decoder::spawn(&mut Command::new("false"))
            .unwrap()
            .output(2)
            .is_err());
    }

    #[cfg(any(feature = "audio", feature = "video"))]
    #[test]
    fn stalled_decoder_can_be_cancelled_and_reaped() {
        let mut decoder = Decoder::spawn(Command::new("sleep").arg("30")).unwrap();
        let pid = decoder.0.id();
        let start = Instant::now();
        let mut buf = [0; 4];
        assert!(decoder
            .read_aligned(&mut buf, 4, || start.elapsed() > Duration::from_millis(30))
            .is_err());
        drop(decoder);
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(
            unsafe { libc::waitpid(pid as i32, std::ptr::null_mut(), libc::WNOHANG) },
            -1
        );
        assert_eq!(
            io::Error::last_os_error().raw_os_error(),
            Some(libc::ECHILD)
        );
        let mut partial = Decoder::spawn(Command::new("printf").arg("abc")).unwrap();
        assert!(partial.read_aligned(&mut buf, 4, || false).is_err());
    }
}
