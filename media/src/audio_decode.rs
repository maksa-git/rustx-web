use crate::classify::{command_exists, open_regular};
use crate::decoder::{input, probe, Decoder};
use crate::pcm_out::{compute_spectrum_24, resample_stereo_i16, PcmSink, PCM_SAMPLE_RATE};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphError;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, StandardTagKey};
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

#[derive(Clone, Debug)]
pub struct TrackMeta {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_secs: f64,
    pub sample_rate: u32,
    pub channels: u16,
    pub codec: String,
}

impl TrackMeta {
    pub fn from_filename(path: &Path) -> Self {
        let title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Unknown Track")
            .to_string();
        let codec = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("AUDIO")
            .to_ascii_uppercase();
        Self {
            title,
            artist: String::new(),
            album: String::new(),
            duration_secs: 0.0,
            sample_rate: 48_000,
            channels: 2,
            codec,
        }
    }
}

pub fn probe_audio_meta(path: &Path) -> TrackMeta {
    let mut meta = TrackMeta::from_filename(path);
    let Ok(file) = open_regular(path) else {
        return meta;
    };
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
        hint.with_extension(ext);
    }

    if let Ok(mut probed) = symphonia::default::get_probe().format(
        &hint,
        mss,
        &FormatOptions::default(),
        &MetadataOptions::default(),
    ) {
        let mut extract_tags = |tags: &[symphonia::core::meta::Tag]| {
            for t in tags {
                match t.std_key {
                    Some(StandardTagKey::TrackTitle) => {
                        let v = t.value.to_string();
                        if !v.is_empty() {
                            meta.title = v;
                        }
                    }
                    Some(StandardTagKey::Artist) => {
                        let v = t.value.to_string();
                        if !v.is_empty() {
                            meta.artist = v;
                        }
                    }
                    Some(StandardTagKey::Album) => {
                        let v = t.value.to_string();
                        if !v.is_empty() {
                            meta.album = v;
                        }
                    }
                    _ => {}
                }
            }
        };
        if let Some(m) = probed.metadata.get() {
            if let Some(rev) = m.current() {
                extract_tags(rev.tags());
            }
        }
        if let Some(rev) = probed.format.metadata().current() {
            extract_tags(rev.tags());
        }
        if let Some(track) = probed
            .format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        {
            let cp = &track.codec_params;
            if let Some(sr) = cp.sample_rate {
                meta.sample_rate = sr;
            }
            if let Some(ch) = cp.channels {
                meta.channels = ch.count() as u16;
            }
            if let (Some(nf), Some(tb)) = (cp.n_frames, cp.time_base) {
                let t = tb.calc_time(nf);
                meta.duration_secs = t.seconds as f64 + t.frac;
            }
        }
        return meta;
    }

    if command_exists("ffprobe") {
        if let Ok(out) = probe(
            path,
            &[
                "-show_entries",
                "format=duration",
                "-of",
                "default=noprint_wrappers=1:nokey=1",
            ],
        ) {
            if let Ok(d) = String::from_utf8_lossy(&out).trim().parse::<f64>() {
                if d.is_finite() && d > 0.0 {
                    meta.duration_secs = d;
                }
            }
        }
    }
    meta
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    Stopped = 0,
    Playing = 1,
    Paused = 2,
}

const NO_SEEK: u64 = u64::MAX;

pub struct AudioPlayer {
    state: Arc<AtomicU8>,
    stop_flag: Arc<AtomicBool>,
    pos_ms: Arc<AtomicU64>,
    dur_ms: Arc<AtomicU64>,
    seek_req_ms: Arc<AtomicU64>,
    volume: Arc<AtomicU8>,
    muted: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
    spectrum: Arc<Mutex<[f32; 24]>>,
    error: Arc<Mutex<Option<String>>>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

impl AudioPlayer {
    pub fn new(volume: u8, muted: bool) -> Self {
        Self {
            state: Arc::new(AtomicU8::new(PlaybackState::Stopped as u8)),
            stop_flag: Arc::new(AtomicBool::new(false)),
            pos_ms: Arc::new(AtomicU64::new(0)),
            dur_ms: Arc::new(AtomicU64::new(0)),
            seek_req_ms: Arc::new(AtomicU64::new(NO_SEEK)),
            volume: Arc::new(AtomicU8::new(volume.min(100))),
            muted: Arc::new(AtomicBool::new(muted)),
            ended: Arc::new(AtomicBool::new(false)),
            spectrum: Arc::new(Mutex::new([0.04; 24])),
            error: Arc::new(Mutex::new(None)),
            worker: None,
        }
    }

    pub fn play<F>(&mut self, path: PathBuf, known_dur_secs: f64, on_wake: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.stop();
        self.stop_flag.store(false, Ordering::SeqCst);
        self.ended.store(false, Ordering::Release);
        self.pos_ms.store(0, Ordering::Release);
        self.dur_ms.store(
            (known_dur_secs.max(0.0) * 1000.0).round() as u64,
            Ordering::Release,
        );
        self.seek_req_ms.store(NO_SEEK, Ordering::Release);
        self.state
            .store(PlaybackState::Playing as u8, Ordering::Release);
        *self.error.lock().unwrap() = None;

        let state = self.state.clone();
        let stop_flag = self.stop_flag.clone();
        let pos_ms = self.pos_ms.clone();
        let dur_ms = self.dur_ms.clone();
        let seek_req = self.seek_req_ms.clone();
        let volume = self.volume.clone();
        let muted = self.muted.clone();
        let ended = self.ended.clone();
        let spectrum = self.spectrum.clone();
        let error = self.error.clone();

        let handle = thread::spawn(move || {
            let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(on_wake);
            let res = run_symphonia_loop(
                &path, &state, &stop_flag, &pos_ms, &dur_ms, &seek_req, &volume, &muted, &spectrum,
                &wake,
            );
            if let Err(sym_err) = res {
                if !stop_flag.load(Ordering::Acquire) && command_exists("ffmpeg") {
                    if let Err(ff_err) = run_ffmpeg_audio_loop(
                        &path, &state, &stop_flag, &pos_ms, &seek_req, &volume, &muted, &spectrum,
                        &wake,
                    ) {
                        *error.lock().unwrap() = Some(format!("{} / {}", sym_err, ff_err));
                    }
                } else if !stop_flag.load(Ordering::Acquire) {
                    *error.lock().unwrap() = Some(sym_err);
                }
            }
            state.store(PlaybackState::Stopped as u8, Ordering::Release);
            if !stop_flag.load(Ordering::Acquire) && error.lock().unwrap().is_none() {
                ended.store(true, Ordering::Release);
            }
            *spectrum.lock().unwrap() = [0.02; 24];
            wake();
        });
        self.worker = Some(handle);
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        self.state
            .store(PlaybackState::Stopped as u8, Ordering::Release);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        self.ended.store(false, Ordering::Release);
        self.pos_ms.store(0, Ordering::Release);
        *self.spectrum.lock().unwrap() = [0.02; 24];
    }

    pub fn toggle_pause(&self) {
        let _ = self
            .state
            .try_update(Ordering::AcqRel, Ordering::Acquire, |state| match state {
                1 => Some(PlaybackState::Paused as u8),
                2 => Some(PlaybackState::Playing as u8),
                _ => None,
            });
    }

    pub fn seek_ms(&self, ms: u64) {
        let dur = self.dur_ms.load(Ordering::Acquire);
        let ms = ms.min(if dur == 0 {
            NO_SEEK - 1
        } else {
            dur.min(NO_SEEK - 1)
        });
        self.pos_ms.store(ms, Ordering::Release);
        self.seek_req_ms.store(ms, Ordering::Release);
    }

    pub fn set_volume(&self, vol: u8) {
        self.volume.store(vol.min(100), Ordering::Release);
    }

    pub fn set_muted(&self, m: bool) {
        self.muted.store(m, Ordering::Release);
    }

    pub fn state(&self) -> PlaybackState {
        match self.state.load(Ordering::Acquire) {
            1 => PlaybackState::Playing,
            2 => PlaybackState::Paused,
            _ => PlaybackState::Stopped,
        }
    }

    pub fn position_secs(&self) -> f64 {
        self.pos_ms.load(Ordering::Acquire) as f64 / 1000.0
    }

    pub fn duration_secs(&self) -> f64 {
        self.dur_ms.load(Ordering::Acquire) as f64 / 1000.0
    }

    pub fn take_ended(&self) -> bool {
        self.ended.swap(false, Ordering::AcqRel)
    }

    pub fn spectrum_bars(&self) -> [f32; 24] {
        *self.spectrum.lock().unwrap()
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().unwrap().clone()
    }
}

fn needed_samples(frames: usize, ch: usize) -> Result<usize, String> {
    frames
        .checked_mul(ch)
        .ok_or_else(|| "Audio frame size overflow".to_string())
}

#[allow(clippy::too_many_arguments)]
fn run_symphonia_loop(
    path: &Path,
    state: &AtomicU8,
    stop_flag: &AtomicBool,
    pos_ms: &AtomicU64,
    dur_ms: &AtomicU64,
    seek_req: &AtomicU64,
    volume: &Arc<AtomicU8>,
    muted: &Arc<AtomicBool>,
    spectrum: &Mutex<[f32; 24]>,
    wake: &Arc<dyn Fn() + Send + Sync>,
) -> Result<(), String> {
    let file = open_regular(path).map_err(|e| format!("Open failed: {e}"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("Unsupported audio: {}", e))?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| "No playable audio track".to_string())?;
    let track_id = track.id;
    let time_base = track.codec_params.time_base;
    if let (Some(nf), Some(tb)) = (track.codec_params.n_frames, time_base) {
        let t = tb.calc_time(nf);
        let dms = ((t.seconds as f64 + t.frac) * 1000.0).round() as u64;
        if dms > 0 {
            dur_ms.store(dms, Ordering::Release);
        }
    }

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("Decoder init failed: {}", e))?;

    let mut sink = PcmSink::open(volume.clone(), muted.clone());
    let mut sample_buf: Option<SampleBuffer<i16>> = None;
    let mut stereo_scratch = Vec::with_capacity(4096);
    let mut resampled = Vec::with_capacity(8192);
    let mut bars = [0.04f32; 24];

    let mut played = false;
    while !stop_flag.load(Ordering::Acquire) {
        let s = seek_req.swap(NO_SEEK, Ordering::AcqRel);
        if s != NO_SEEK {
            let sec = s / 1000;
            let frac = (s % 1000) as f64 / 1000.0;
            format
                .seek(
                    SeekMode::Coarse,
                    SeekTo::Time {
                        time: Time::new(sec, frac),
                        track_id: Some(track_id),
                    },
                )
                .map_err(|e| format!("Audio seek failed: {e}"))?;
            decoder.reset();
        }
        if state.load(Ordering::Acquire) == PlaybackState::Paused as u8 {
            thread::sleep(Duration::from_millis(25));
            continue;
        }

        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(SymphError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(e) => return Err(format!("Audio read failed: {e}")),
        };
        if packet.track_id() != track_id {
            continue;
        }
        if let Some(tb) = time_base {
            let t = tb.calc_time(packet.ts());
            let ms = ((t.seconds as f64 + t.frac) * 1000.0).round() as u64;
            pos_ms.store(ms, Ordering::Release);
        }

        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphError::DecodeError(_)) => continue,
            Err(e) => return Err(format!("Audio decode failed: {e}")),
        };
        let spec = *decoded.spec();
        let src_rate = spec.rate;
        if !(1000..=768000).contains(&src_rate) {
            return Err("Unsupported audio sample rate".into());
        }
        let ch = spec.channels.count().max(1);
        let frames = decoded.frames();
        if frames == 0 {
            continue;
        }

        let needed = needed_samples(frames, ch)?;
        let sb = sample_buf
            .get_or_insert_with(|| SampleBuffer::<i16>::new(decoded.capacity() as u64, spec));
        if sb.capacity() < needed {
            *sb = SampleBuffer::<i16>::new(decoded.capacity() as u64, spec);
        }
        sb.copy_interleaved_ref(decoded);
        let raw = sb.samples();
        stereo_scratch.clear();
        if ch == 1 {
            for &s in raw {
                stereo_scratch.push(s);
                stereo_scratch.push(s);
            }
        } else if ch == 2 {
            stereo_scratch.extend_from_slice(raw);
        } else {
            for frame in raw.chunks_exact(ch) {
                stereo_scratch.push(frame[0]);
                stereo_scratch.push(frame[1]);
            }
        }
        resample_stereo_i16(&stereo_scratch, src_rate, PCM_SAMPLE_RATE, &mut resampled);
        if resampled.is_empty() {
            return Err("Invalid audio packet size".into());
        }
        compute_spectrum_24(&resampled, &mut bars);
        *spectrum.lock().unwrap() = bars;
        let _ = sink.write_interruptible(&resampled, stop_flag);
        played = true;
        wake();
    }
    if !played && !stop_flag.load(Ordering::Acquire) {
        return Err("No decodable audio frames".into());
    }
    sink.finish(stop_flag);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_ffmpeg_audio_loop(
    path: &Path,
    state: &AtomicU8,
    stop_flag: &AtomicBool,
    pos_ms: &AtomicU64,
    seek_req: &AtomicU64,
    volume: &Arc<AtomicU8>,
    muted: &Arc<AtomicBool>,
    spectrum: &Mutex<[f32; 24]>,
    wake: &Arc<dyn Fn() + Send + Sync>,
) -> Result<(), String> {
    let mut start_ms = pos_ms.load(Ordering::Acquire);
    let mut sink = PcmSink::open(volume.clone(), muted.clone());
    let mut bars = [0.04f32; 24];

    'outer: while !stop_flag.load(Ordering::Acquire) {
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-v", "error"]);
        if start_ms > 0 {
            cmd.args(["-ss", &format!("{:.3}", start_ms as f64 / 1000.0)]);
        }
        input(&mut cmd, path)?;
        cmd.args(["-vn", "-f", "s16le", "-ar", "48000", "-ac", "2", "-"]);
        let mut decoder = Decoder::spawn(&mut cmd)?;
        let mut buf = [0u8; 4096 * 4];
        let mut samples = Vec::with_capacity(4096);
        let mut written_frames = 0u64;

        loop {
            if stop_flag.load(Ordering::Acquire) {
                break 'outer;
            }
            let s = seek_req.swap(NO_SEEK, Ordering::AcqRel);
            if s != NO_SEEK {
                start_ms = s;
                continue 'outer;
            }
            if state.load(Ordering::Acquire) == PlaybackState::Paused as u8 {
                thread::sleep(Duration::from_millis(25));
                continue;
            }
            let interrupted =
                || stop_flag.load(Ordering::Acquire) || seek_req.load(Ordering::Acquire) != NO_SEEK;
            match decoder.read_aligned(&mut buf, 4, interrupted) {
                Ok(0) => {
                    if written_frames == 0 && start_ms == 0 {
                        return Err("No decodable audio frames".into());
                    }
                    sink.finish(stop_flag);
                    break 'outer;
                }
                Ok(n) => {
                    samples.clear();
                    samples.extend(
                        buf[..n]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .copied()
                            .map(i16::from_le_bytes),
                    );
                    written_frames += (samples.len() / 2) as u64;
                    let cur =
                        start_ms.saturating_add((written_frames * 1000) / PCM_SAMPLE_RATE as u64);
                    pos_ms.store(cur, Ordering::Release);
                    compute_spectrum_24(&samples, &mut bars);
                    *spectrum.lock().unwrap() = bars;
                    let _ = sink.write_interruptible(&samples, stop_flag);
                    wake();
                }
                Err(_) if interrupted() => continue,
                Err(err) => return Err(err),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;

    #[test]
    fn playback_errors_do_not_advance_the_queue() {
        let mut player = AudioPlayer::new(50, false);
        player.play(PathBuf::from("/dev/null"), 0.0, || {});
        player.worker.take().unwrap().join().unwrap();
        assert!(player.state() == PlaybackState::Stopped);
        assert!(player.error().is_some());
        assert!(!player.take_ended());
        player.ended.store(true, Ordering::Release);
        player.stop();
        assert!(!player.take_ended());
    }

    #[test]
    fn probe_synthesized_wav_succeeds() {
        let dir = PathBuf::from(format!("/tmp/rustx-wav-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let wav_path = dir.join("tone.wav");

        let sample_rate: u32 = 48_000;
        let num_samples: u32 = 48_000 / 4; // 0.25s
        let data_bytes: u32 = num_samples * 4;
        let mut f = File::create(&wav_path).unwrap();
        f.write_all(b"RIFF").unwrap();
        f.write_all(&(36 + data_bytes).to_le_bytes()).unwrap();
        f.write_all(b"WAVEfmt ").unwrap();
        f.write_all(&16u32.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap(); // PCM
        f.write_all(&2u16.to_le_bytes()).unwrap(); // stereo
        f.write_all(&sample_rate.to_le_bytes()).unwrap();
        f.write_all(&(sample_rate * 4).to_le_bytes()).unwrap();
        f.write_all(&4u16.to_le_bytes()).unwrap();
        f.write_all(&16u16.to_le_bytes()).unwrap();
        f.write_all(b"data").unwrap();
        f.write_all(&data_bytes.to_le_bytes()).unwrap();
        for i in 0..num_samples {
            let v = ((i as f32 * 0.05).sin() * 10_000.0) as i16;
            f.write_all(&v.to_le_bytes()).unwrap();
            f.write_all(&v.to_le_bytes()).unwrap();
        }
        drop(f);

        let meta = probe_audio_meta(&wav_path);
        assert_eq!(meta.sample_rate, 48_000);
        assert_eq!(meta.channels, 2);
        assert!((meta.duration_secs - 0.25).abs() < 0.05);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn needed_samples_checks_multiplication_overflow() {
        assert_eq!(needed_samples(1024, 2).unwrap(), 2048);
        assert!(needed_samples(usize::MAX, 2).is_err());
    }
}
