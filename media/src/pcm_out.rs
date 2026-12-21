use crate::classify::command_exists;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const PCM_SAMPLE_RATE: u32 = 48_000;
pub const PCM_CHANNELS: usize = 2;

pub struct PcmSink {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    volume: Arc<AtomicU8>,
    muted: Arc<AtomicBool>,
    byte_buf: Vec<u8>,
}

impl Drop for PcmSink {
    fn drop(&mut self) {
        self.stdin.take();
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl PcmSink {
    pub fn open(volume: Arc<AtomicU8>, muted: Arc<AtomicBool>) -> Self {
        let mut child = None;
        let mut stdin = None;

        let candidates: [(&str, &[&str]); 3] = [
            (
                "pacat",
                &[
                    "--playback",
                    "--format=s16le",
                    "--rate=48000",
                    "--channels=2",
                    "--latency-msec=45",
                ],
            ),
            (
                "paplay",
                &["--raw", "--format=s16le", "--rate=48000", "--channels=2"],
            ),
            (
                "aplay",
                &["-q", "-f", "S16_LE", "-r", "48000", "-c", "2", "-t", "raw"],
            ),
        ];

        for (bin, args) in candidates {
            if !command_exists(bin) {
                continue;
            }
            if let Ok(mut ch) = Command::new(bin)
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                stdin = ch.stdin.take();
                child = Some(ch);
                break;
            }
        }

        Self {
            child,
            stdin,
            volume,
            muted,
            byte_buf: Vec::with_capacity(8192),
        }
    }

    pub fn has_backend(&self) -> bool {
        self.stdin.is_some()
    }

    /// Allow queued audio to drain at natural EOF. Explicit stops still kill
    /// and reap the backend promptly in Drop.
    #[cfg(any(feature = "audio", feature = "video"))]
    pub(crate) fn finish(&mut self, stop: &AtomicBool) {
        self.stdin.take();
        let Some(child) = self.child.as_mut() else {
            return;
        };
        let start = Instant::now();
        while !stop.load(Ordering::Acquire) && start.elapsed() < Duration::from_secs(2) {
            if !matches!(child.try_wait(), Ok(None)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn write_stereo_i16(&mut self, samples: &[i16]) -> Result<(), String> {
        self.write_interruptible(samples, &AtomicBool::new(false))
    }

    pub(crate) fn write_interruptible(
        &mut self,
        samples: &[i16],
        stop: &AtomicBool,
    ) -> Result<(), String> {
        if !samples.len().is_multiple_of(PCM_CHANNELS) {
            return Err("Incomplete stereo frame".into());
        }
        for chunk in samples.chunks(2048) {
            if stop.load(Ordering::Acquire) {
                break;
            }
            if let Err(err) = self.write_chunk(chunk, stop) {
                // Retire a broken backend. Subsequent writes use paced silence
                // instead of decoding the remaining track at full CPU speed.
                self.stdin.take();
                if let Some(mut child) = self.child.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                return Err(err);
            }
        }
        Ok(())
    }

    fn write_chunk(&mut self, samples: &[i16], stop: &AtomicBool) -> Result<(), String> {
        let muted = self.muted.load(Ordering::Relaxed);
        let vol = self.volume.load(Ordering::Relaxed).min(100) as f32 / 100.0;
        let gain = if muted { 0.0 } else { vol * vol };

        let Some(ref mut stdin) = self.stdin else {
            let frames = samples.len() / PCM_CHANNELS;
            let us = (frames as u64 * 1_000_000) / PCM_SAMPLE_RATE as u64;
            if us > 0 {
                std::thread::sleep(Duration::from_micros(us));
            }
            return Ok(());
        };

        self.byte_buf.clear();
        self.byte_buf.reserve(samples.len() * 2);
        for &s in samples {
            let scaled = if gain == 0.0 {
                0i16
            } else if (gain - 1.0).abs() < 0.001 {
                s
            } else {
                ((s as f32) * gain).round().clamp(-32768.0, 32767.0) as i16
            };
            self.byte_buf.extend_from_slice(&scaled.to_le_bytes());
        }

        // One writer, at most Linux PIPE_BUF bytes per write. Never block a
        // player join on a backend that stopped consuming audio.
        let mut fd = libc::pollfd {
            fd: stdin.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        let start = Instant::now();
        while !stop.load(Ordering::Acquire) {
            let ready = unsafe { libc::poll(&mut fd, 1, 25) };
            if ready > 0 {
                return stdin
                    .write_all(&self.byte_buf)
                    .map_err(|e| format!("Audio pipe write error: {e}"));
            }
            if ready < 0
                && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
            {
                return Err("Audio pipe poll failed".into());
            }
            if start.elapsed() >= Duration::from_secs(2) {
                return Err("Audio backend timed out".into());
            }
        }
        Ok(())
    }

    pub fn write_raw_s16le(&mut self, bytes: &[u8]) -> Result<(), String> {
        if !bytes.len().is_multiple_of(4) {
            return Err("Incomplete stereo frame".into());
        }
        let mut samples = Vec::with_capacity(bytes.len() / 2);
        for &pair in bytes.as_chunks::<2>().0 {
            samples.push(i16::from_le_bytes(pair));
        }
        self.write_stereo_i16(&samples)
    }
}

/// Resamples interleaved stereo `i16` PCM from `src_rate` to `dst_rate`.
pub fn resample_stereo_i16(src: &[i16], src_rate: u32, dst_rate: u32, out: &mut Vec<i16>) {
    out.clear();
    let in_frames = src.len() / 2;
    if in_frames == 0 || src_rate == 0 || dst_rate == 0 {
        return;
    }
    if src_rate == dst_rate {
        out.extend_from_slice(&src[..in_frames * 2]);
        return;
    }
    let out_frames = ((in_frames as u128 * dst_rate as u128) / src_rate as u128).max(1);
    if out_frames > 16 * 1024 * 1024 || out.try_reserve(out_frames as usize * 2).is_err() {
        return;
    }
    let out_frames = out_frames as usize;
    let ratio = src_rate as f64 / dst_rate as f64;
    for i in 0..out_frames {
        let pos = (i as f64) * ratio;
        let idx0 = (pos.floor() as usize).min(in_frames - 1);
        let idx1 = (idx0 + 1).min(in_frames - 1);
        let frac = (pos - idx0 as f64) as f32;
        let l0 = src[idx0 * 2] as f32;
        let r0 = src[idx0 * 2 + 1] as f32;
        let l1 = src[idx1 * 2] as f32;
        let r1 = src[idx1 * 2 + 1] as f32;
        out.push((l0 + (l1 - l0) * frac).round().clamp(-32768.0, 32767.0) as i16);
        out.push((r0 + (r1 - r0) * frac).round().clamp(-32768.0, 32767.0) as i16);
    }
}

/// Updates 24 smoothed spectrum bars (`0.0..=1.0`) across 55 Hz .. 11 kHz using Goertzel filters.
pub fn compute_spectrum_24(stereo_i16: &[i16], bars: &mut [f32; 24]) {
    let frames = (stereo_i16.len() / 2).min(512);
    if frames < 16 {
        return;
    }
    let mut mono = [0.0f32; 512];
    for (i, pair) in stereo_i16
        .as_chunks::<2>()
        .0
        .iter()
        .take(frames)
        .enumerate()
    {
        let w = 0.5 - 0.5 * ((2.0 * std::f32::consts::PI * i as f32) / frames as f32).cos();
        mono[i] = ((pair[0] as f32 + pair[1] as f32) * (0.5 / 32768.0)) * w;
    }

    for (b_idx, bar) in bars.iter_mut().enumerate() {
        let frac = b_idx as f32 / 23.0;
        let freq = 55.0 * (200.0f32).powf(frac); // 55 Hz .. 11,000 Hz
        let omega = 2.0 * std::f32::consts::PI * freq / (PCM_SAMPLE_RATE as f32);
        let coeff = 2.0 * omega.cos();
        let mut q1 = 0.0f32;
        let mut q2 = 0.0f32;
        for &s in &mono[..frames] {
            let q0 = coeff * q1 - q2 + s;
            q2 = q1;
            q1 = q0;
        }
        let power = (q1 * q1 + q2 * q2 - q1 * q2 * coeff).max(0.0).sqrt();
        let mag = ((power / (frames as f32 * 0.14)).sqrt()).clamp(0.0, 1.0);
        *bar = (*bar * 0.58 + mag * 0.42).clamp(0.02, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unresponsive_backend_does_not_block_stop() {
        let mut child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut sink = PcmSink {
            stdin: child.stdin.take(),
            child: Some(child),
            volume: Arc::new(AtomicU8::new(100)),
            muted: Arc::new(AtomicBool::new(false)),
            byte_buf: Vec::new(),
        };
        assert!(sink.write_raw_s16le(&[0; 3]).is_err());
        let stop = Arc::new(AtomicBool::new(false));
        let signal = stop.clone();
        let timer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            signal.store(true, Ordering::Release);
        });
        let start = Instant::now();
        sink.write_interruptible(&vec![0; 1024 * 1024], &stop)
            .unwrap();
        drop(sink);
        timer.join().unwrap();
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn resampler_rejects_impossible_expansion() {
        let mut out = vec![1];
        resample_stereo_i16(&[1, 2], 1, u32::MAX, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn resampler_doubles_length_and_interpolates() {
        let src = vec![0i16, 0, 1000, -1000, 2000, -2000];
        let mut out = Vec::new();
        resample_stereo_i16(&src, 24_000, 48_000, &mut out);
        assert_eq!(out.len(), 12);
        assert_eq!(out[0], 0);
        assert_eq!(out[2], 500);
        assert_eq!(out[3], -500);
    }

    #[test]
    fn spectrum_responds_to_sine_tone() {
        let mut pcm = Vec::with_capacity(512 * 2);
        for i in 0..512 {
            let t = i as f32 / 48_000.0;
            let v = ((2.0 * std::f32::consts::PI * 440.0 * t).sin() * 20000.0) as i16;
            pcm.push(v);
            pcm.push(v);
        }
        let mut bars = [0.0f32; 24];
        compute_spectrum_24(&pcm, &mut bars);
        assert!(bars.iter().any(|&b| b > 0.2));
    }
}
