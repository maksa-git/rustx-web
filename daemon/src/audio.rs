use bytes::{BufMut, Bytes, BytesMut};
use std::ffi::CString;
use std::os::unix::{
    fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    io::IntoRawFd,
};
use tokio::sync::broadcast;
use tracing::{info, warn};

const SAMPLE_RATE: u16 = 48_000;
const CHANNELS: u8 = 2;
const FRAMES_PER_PKT: usize = 960; // 20ms @ 48 kHz
const PCM_BYTES_PER_PKT: usize = FRAMES_PER_PKT * 4;

const IMA_INDEX_TABLE: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

const IMA_STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

struct ImaState {
    predictor: i32,
    index: usize,
}

impl ImaState {
    fn encode_nibble(&mut self, sample: i16) -> u8 {
        let step = IMA_STEP_TABLE[self.index];
        let mut diff = (sample as i32) - self.predictor;
        let mut code = 0u8;
        if diff < 0 {
            code = 8;
            diff = -diff;
        }
        let mut delta = 0i32;
        if diff >= step {
            code |= 4;
            diff -= step;
            delta += step;
        }
        if diff >= (step >> 1) {
            code |= 2;
            diff -= step >> 1;
            delta += step >> 1;
        }
        if diff >= (step >> 2) {
            code |= 1;
            delta += step >> 2;
        }
        delta += step >> 3;

        if (code & 8) != 0 {
            self.predictor = (self.predictor - delta).clamp(-32768, 32767);
        } else {
            self.predictor = (self.predictor + delta).clamp(-32768, 32767);
        }

        let next_idx = (self.index as i32) + IMA_INDEX_TABLE[code as usize];
        self.index = next_idx.clamp(0, 88) as usize;
        code
    }
}

fn encode_stereo_adpcm(pcm: &[u8], l_idx: &mut usize, r_idx: &mut usize) -> Bytes {
    let l0 = i16::from_le_bytes([pcm[0], pcm[1]]);
    let r0 = i16::from_le_bytes([pcm[2], pcm[3]]);

    let mut l_state = ImaState {
        predictor: l0 as i32,
        index: (*l_idx).min(88),
    };
    let mut r_state = ImaState {
        predictor: r0 as i32,
        index: (*r_idx).min(88),
    };

    let mut out = BytesMut::with_capacity(12 + (FRAMES_PER_PKT - 1));
    out.put_u8(0xA1);
    out.put_u16(SAMPLE_RATE);
    out.put_u8(CHANNELS);
    out.put_i16_le(l0);
    out.put_u8(l_state.index as u8);
    out.put_u8(0);
    out.put_i16_le(r0);
    out.put_u8(r_state.index as u8);
    out.put_u8(0);

    for f in 1..FRAMES_PER_PKT {
        let off = f * 4;
        let ls = i16::from_le_bytes([pcm[off], pcm[off + 1]]);
        let rs = i16::from_le_bytes([pcm[off + 2], pcm[off + 3]]);
        let ln = l_state.encode_nibble(ls);
        let rn = r_state.encode_nibble(rs);
        out.put_u8((ln & 0x0F) | ((rn & 0x0F) << 4));
    }

    *l_idx = l_state.index;
    *r_idx = r_state.index;
    out.freeze()
}

fn ensure_and_open_fifo(path: &str) -> Option<i32> {
    let c_path = CString::new(path).ok()?;
    if unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) } != 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::AlreadyExists {
            warn!("Audio FIFO mkfifo('{}') failed: {}", path, err);
            return None;
        }
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.file_type().is_fifo() || meta.uid() != unsafe { libc::geteuid() } {
        return None;
    }
    file.set_permissions(std::fs::Permissions::from_mode(0o600))
        .ok()?;
    Some(file.into_raw_fd())
}

#[cfg(test)]
#[test]
fn audio_accepts_only_a_private_owned_fifo() {
    let dir = std::env::temp_dir().join(crate::auth::random_token().unwrap());
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("audio");
    let fd = ensure_and_open_fifo(path.to_str().unwrap()).unwrap();
    unsafe { libc::close(fd) };
    assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
    let other = dir.join("other");
    std::os::unix::fs::symlink(&path, &other).unwrap();
    assert!(ensure_and_open_fifo(other.to_str().unwrap()).is_none());
    std::fs::remove_file(&other).unwrap();
    std::fs::write(&other, "existing").unwrap();
    assert!(ensure_and_open_fifo(other.to_str().unwrap()).is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

pub fn spawn_audio_capture(fifo_path: String, audio_tx: broadcast::Sender<Bytes>) {
    std::thread::Builder::new()
        .name("rustx-audio".to_string())
        .spawn(move || {
            let mut fd = ensure_and_open_fifo(&fifo_path);
            if fd.is_some() {
                info!(
                    "Audio capture listening on '{}' (48kHz stereo IMA-ADPCM)",
                    fifo_path
                );
            } else {
                warn!(
                    "Audio FIFO '{}' unavailable initially; retrying on demand",
                    fifo_path
                );
            }

            let mut pcm_buf: Vec<u8> = Vec::with_capacity(PCM_BYTES_PER_PKT * 4);
            let mut read_tmp = [0u8; 8192];
            let mut l_idx = 0usize;
            let mut r_idx = 0usize;

            loop {
                let cur_fd = match fd {
                    Some(f) => f,
                    None => {
                        std::thread::sleep(std::time::Duration::from_secs(2));
                        fd = ensure_and_open_fifo(&fifo_path);
                        continue;
                    }
                };

                let mut pfd = libc::pollfd {
                    fd: cur_fd,
                    events: libc::POLLIN,
                    revents: 0,
                };
                let poll_ms = if audio_tx.receiver_count() > 0 {
                    250
                } else {
                    2000
                };
                let prc = unsafe { libc::poll(&mut pfd, 1, poll_ms) };
                if prc < 0 {
                    let err = std::io::Error::last_os_error();
                    if err.kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    unsafe { libc::close(cur_fd) };
                    fd = None;
                    continue;
                }

                if prc == 0 {
                    // Prevent stale audio backlog when FIFO went idle
                    if audio_tx.receiver_count() == 0 && !pcm_buf.is_empty() {
                        pcm_buf.clear();
                    }
                    continue;
                }

                if (pfd.revents & (libc::POLLERR | libc::POLLNVAL)) != 0 {
                    unsafe { libc::close(cur_fd) };
                    fd = None;
                    pcm_buf.clear();
                    continue;
                }

                let has_listeners = audio_tx.receiver_count() > 0;
                loop {
                    let n = unsafe {
                        libc::read(
                            cur_fd,
                            read_tmp.as_mut_ptr() as *mut libc::c_void,
                            read_tmp.len(),
                        )
                    };
                    if n > 0 {
                        if has_listeners {
                            pcm_buf.extend_from_slice(&read_tmp[..n as usize]);
                            if pcm_buf.len() > PCM_BYTES_PER_PKT * 8 {
                                let drop_n = pcm_buf.len() - PCM_BYTES_PER_PKT * 2;
                                let aligned = (drop_n / 4) * 4;
                                pcm_buf.drain(..aligned);
                            }
                            while pcm_buf.len() >= PCM_BYTES_PER_PKT {
                                let pkt = encode_stereo_adpcm(
                                    &pcm_buf[..PCM_BYTES_PER_PKT],
                                    &mut l_idx,
                                    &mut r_idx,
                                );
                                pcm_buf.drain(..PCM_BYTES_PER_PKT);
                                let _ = audio_tx.send(pkt);
                            }
                        } else {
                            pcm_buf.clear();
                        }
                    } else if n == 0 {
                        // With O_RDWR this won't happen unless pipe broken; break to re-poll
                        break;
                    } else {
                        let err = std::io::Error::last_os_error();
                        if err.kind() == std::io::ErrorKind::WouldBlock {
                            break;
                        }
                        if err.kind() == std::io::ErrorKind::Interrupted {
                            continue;
                        }
                        unsafe { libc::close(cur_fd) };
                        fd = None;
                        pcm_buf.clear();
                        break;
                    }
                }
            }
        })
        .expect("Failed to spawn audio thread");
}
