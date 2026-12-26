//! `rustx-cram`: lightweight in-memory LZ4 buffer compression and
//! Linux `process_madvise(MADV_PAGEOUT / MADV_COLD)` cold-page reclamation.

use std::fs;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};

const MADV_COLD: libc::c_int = 20;
const MADV_PAGEOUT: libc::c_int = 21;

/// Compact LZ4-compressed byte blob (falls back to raw storage if incompressible).
#[derive(Clone)]
pub struct CramBlob {
    raw_len: usize,
    compressed: bool,
    payload: Vec<u8>,
}

impl CramBlob {
    /// Compresses `raw` using LZ4, keeping raw bytes only if compression does not shrink them.
    pub fn compress(raw: &[u8]) -> Self {
        if raw.len() < 64 || raw.len() > u32::MAX as usize {
            return Self {
                raw_len: raw.len(),
                compressed: false,
                payload: raw.to_vec(),
            };
        }
        let enc = lz4_flex::compress_prepend_size(raw);
        if enc.len() < raw.len() {
            Self {
                raw_len: raw.len(),
                compressed: true,
                payload: enc,
            }
        } else {
            Self {
                raw_len: raw.len(),
                compressed: false,
                payload: raw.to_vec(),
            }
        }
    }

    /// Decompresses the stored bytes back into an owned `Vec<u8>`, returning an
    /// error if the LZ4 payload is corrupt, truncated, or mismatches `raw_len`.
    pub fn try_decompress(&self) -> Result<Vec<u8>, String> {
        if !self.compressed {
            return Ok(self.payload.clone());
        }
        let out = lz4_flex::decompress_size_prepended(&self.payload)
            .map_err(|e| format!("LZ4 decompression failed: {e}"))?;
        if out.len() != self.raw_len {
            return Err(format!(
                "LZ4 decompression size mismatch: expected {}, got {}",
                self.raw_len,
                out.len()
            ));
        }
        Ok(out)
    }

    /// Decompresses the stored bytes back into an owned `Vec<u8>`.
    ///
    /// Prefer [`Self::try_decompress`] to observe decompression errors.
    /// Returns an empty `Vec` on failure rather than zero-filled fabricated bytes.
    pub fn decompress(&self) -> Vec<u8> {
        self.try_decompress().unwrap_or_default()
    }

    pub fn raw_len(&self) -> usize {
        self.raw_len
    }

    pub fn stored_len(&self) -> usize {
        self.payload.len()
    }
}

/// Advises the kernel to page out (or mark cold) anonymous private RW pages of `pid`
/// via `pidfd_open` + `process_madvise(2)`. Silently returns `0` if unsupported/denied.
pub fn reclaim_pid_cold(pid: u32) -> usize {
    if pid <= 1 || pid == std::process::id() {
        return 0;
    }

    // Pin the target before reading its map so a recycled PID cannot receive
    // advice about its predecessor's mappings. Close it on every early return.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::c_int, 0 as libc::c_uint) };
    if fd < 0 {
        return 0;
    }
    let pidfd = unsafe { OwnedFd::from_raw_fd(fd as libc::c_int) };
    let Ok(maps) = fs::read_to_string(format!("/proc/{}/maps", pid)) else {
        return 0;
    };

    let mut regions: Vec<libc::iovec> = Vec::with_capacity(64);
    let mut total_bytes: usize = 0;
    const MIN_REGION: usize = 64 * 1024;
    const MAX_PASS_BYTES: usize = 128 * 1024 * 1024;

    for line in maps.lines() {
        let mut cols = line.split_whitespace();
        let (Some(range), Some(perms), _off, _dev, _inode) = (
            cols.next(),
            cols.next(),
            cols.next(),
            cols.next(),
            cols.next(),
        ) else {
            continue;
        };
        if !perms.starts_with("rw-p") {
            continue;
        }
        let path = cols.next().unwrap_or("");
        if !path.is_empty() && path != "[heap]" && !path.starts_with("[anon") {
            continue;
        }
        let Some((s_hex, e_hex)) = range.split_once('-') else {
            continue;
        };
        let (Ok(start), Ok(end)) = (
            usize::from_str_radix(s_hex, 16),
            usize::from_str_radix(e_hex, 16),
        ) else {
            continue;
        };
        let len = end.saturating_sub(start).min(MAX_PASS_BYTES - total_bytes);
        if len < MIN_REGION {
            continue;
        }
        regions.push(libc::iovec {
            iov_base: start as *mut libc::c_void,
            iov_len: len,
        });
        total_bytes = total_bytes.saturating_add(len);
        if regions.len() >= 64 || total_bytes >= MAX_PASS_BYTES {
            break;
        }
    }

    if regions.is_empty() {
        return 0;
    }

    unsafe {
        let mut rc = libc::syscall(
            libc::SYS_process_madvise,
            pidfd.as_raw_fd(),
            regions.as_ptr(),
            regions.len() as libc::size_t,
            MADV_PAGEOUT,
            0 as libc::c_uint,
        );
        if rc < 0 {
            rc = libc::syscall(
                libc::SYS_process_madvise,
                pidfd.as_raw_fd(),
                regions.as_ptr(),
                regions.len() as libc::size_t,
                MADV_COLD,
                0 as libc::c_uint,
            );
        }
        if rc > 0 {
            rc as usize
        } else {
            0
        }
    }
}

static RECLAIM_BUSY: AtomicBool = AtomicBool::new(false);

/// Runs `reclaim_pid_cold` on a background thread with at most one pass in flight.
pub fn spawn_reclaim_pids(pids: Vec<u32>) {
    if pids.is_empty() {
        return;
    }
    if RECLAIM_BUSY
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    if std::thread::Builder::new()
        .name("memory-reclaim".into())
        .spawn(move || {
            for pid in pids {
                let _ = reclaim_pid_cold(pid);
            }
            RECLAIM_BUSY.store(false, Ordering::Release);
        })
        .is_err()
    {
        RECLAIM_BUSY.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cram_blob_compresses_and_roundtrips_repetitive_data() {
        let raw = vec![0x2Au8; 16 * 1024];
        let blob = CramBlob::compress(&raw);
        assert_eq!(blob.raw_len(), raw.len());
        assert!(blob.stored_len() < raw.len() / 10);
        assert_eq!(blob.decompress(), raw);
    }

    #[test]
    fn cram_blob_preserves_tiny_or_incompressible_inputs() {
        let tiny = b"abc";
        let blob = CramBlob::compress(tiny);
        assert_eq!(blob.try_decompress().unwrap(), tiny);
        assert_eq!(blob.decompress(), tiny);
    }

    #[test]
    fn cram_blob_reports_corrupt_lz4_error() {
        let corrupt = CramBlob {
            raw_len: 1024,
            compressed: true,
            payload: vec![0xFF, 0x01, 0x02],
        };
        assert!(corrupt.try_decompress().is_err());
        assert!(corrupt.decompress().is_empty());

        let raw = vec![0x2Au8; 1024];
        let mut mismatch = CramBlob::compress(&raw);
        mismatch.raw_len = 2048;
        assert!(mismatch.try_decompress().is_err());
        assert!(mismatch.decompress().is_empty());
    }
}
