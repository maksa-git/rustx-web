use crate::classify::command_exists;
use crate::decoder::{input, probe, Decoder};
use crate::pcm_out::PcmSink;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct VideoMeta {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration_secs: f64,
    pub vcodec: String,
    pub acodec: String,
    pub has_audio: bool,
    pub bitrate_kbps: u64,
    pub title: String,
}

#[derive(Deserialize)]
struct ProbeOutput {
    format: Option<ProbeFormat>,
    #[serde(default)]
    streams: Vec<ProbeStream>,
}

#[derive(Deserialize)]
struct ProbeFormat {
    duration: Option<String>,
    bit_rate: Option<String>,
    tags: Option<ProbeTags>,
}

#[derive(Deserialize)]
struct ProbeTags {
    title: Option<String>,
}

#[derive(Deserialize)]
struct ProbeStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    avg_frame_rate: Option<String>,
    r_frame_rate: Option<String>,
}

pub fn has_ffmpeg() -> bool {
    command_exists("ffmpeg") && command_exists("ffprobe")
}

pub fn fit_letterbox(src_w: u32, src_h: u32, box_w: u32, box_h: u32) -> (i32, i32, u32, u32) {
    if src_w == 0 || src_h == 0 || box_w < 16 || box_h < 16 {
        return (0, 0, box_w.max(2) & !1, box_h.max(2) & !1);
    }
    let scale = (box_w as f64 / src_w as f64).min(box_h as f64 / src_h as f64);
    let dw = (((src_w as f64 * scale).round() as u32).clamp(2, box_w)) & !1;
    let dh = (((src_h as f64 * scale).round() as u32).clamp(2, box_h)) & !1;
    let ox = ((box_w.saturating_sub(dw)) / 2) as i32;
    let oy = ((box_h.saturating_sub(dh)) / 2) as i32;
    (ox, oy, dw.max(2), dh.max(2))
}

fn parse_fps_str(s: &str) -> Option<f64> {
    let (a, b) = s.split_once('/').unwrap_or((s, "1"));
    let num: f64 = a.trim().parse().ok()?;
    let den: f64 = b.trim().parse().ok()?;
    let rate = num / den;
    (num > 0.0 && den > 0.0 && rate.is_finite() && rate > 0.0).then(|| rate.clamp(1.0, 240.0))
}

pub fn parse_ffprobe_json(json: &str, fallback_title: &str) -> Result<VideoMeta, String> {
    let parsed: ProbeOutput =
        serde_json::from_str(json).map_err(|e| format!("Invalid ffprobe output: {}", e))?;
    let vstream = parsed
        .streams
        .iter()
        .find(|s| s.codec_type.as_deref() == Some("video"))
        .ok_or_else(|| "No video stream found".to_string())?;
    let astream = parsed
        .streams
        .iter()
        .find(|s| s.codec_type.as_deref() == Some("audio"));

    let width = vstream.width.unwrap_or(1280).max(2);
    let height = vstream.height.unwrap_or(720).max(2);
    let fps = vstream
        .avg_frame_rate
        .as_deref()
        .and_then(parse_fps_str)
        .or_else(|| vstream.r_frame_rate.as_deref().and_then(parse_fps_str))
        .unwrap_or(30.0);
    let vcodec = vstream
        .codec_name
        .clone()
        .unwrap_or_else(|| "unknown".to_string());
    let acodec = astream
        .and_then(|a| a.codec_name.clone())
        .unwrap_or_default();

    let duration_secs = parsed
        .format
        .as_ref()
        .and_then(|f| f.duration.as_deref())
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d >= 0.0)
        .unwrap_or(0.0);
    let bitrate_kbps = parsed
        .format
        .as_ref()
        .and_then(|f| f.bit_rate.as_deref())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0)
        / 1000;
    let title = parsed
        .format
        .as_ref()
        .and_then(|f| f.tags.as_ref())
        .and_then(|t| t.title.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback_title.to_string());

    Ok(VideoMeta {
        width,
        height,
        fps,
        duration_secs,
        vcodec,
        acodec,
        has_audio: astream.is_some(),
        bitrate_kbps,
        title,
    })
}

pub fn probe_video(path: &Path) -> Result<VideoMeta, String> {
    if !has_ffmpeg() {
        return Err("FFmpeg is not installed".to_string());
    }
    let out = probe(path, &[
        "-print_format", "json", "-show_entries",
        "stream=codec_type,codec_name,width,height,avg_frame_rate,r_frame_rate:format=duration,bit_rate:format_tags=title",
    ])?;
    let fallback = path.file_name().and_then(|s| s.to_str()).unwrap_or("Video");
    parse_ffprobe_json(&String::from_utf8_lossy(&out), fallback)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum VideoState {
    Stopped = 0,
    Playing = 1,
    Paused = 2,
}

pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

const NO_SEEK: u64 = u64::MAX;

pub struct VideoPlayer {
    state: Arc<AtomicU8>,
    stop_flag: Arc<AtomicBool>,
    pos_ms: Arc<AtomicU64>,
    dur_ms: Arc<AtomicU64>,
    seek_req_ms: Arc<AtomicU64>,
    step_req: Arc<AtomicBool>,
    resize_req: Arc<AtomicBool>,
    target_w: Arc<AtomicU32>,
    target_h: Arc<AtomicU32>,
    volume: Arc<AtomicU8>,
    muted: Arc<AtomicBool>,
    looping: Arc<AtomicBool>,
    speed_x100: Arc<AtomicU32>,
    ended: Arc<AtomicBool>,
    latest_frame: Arc<Mutex<Option<Arc<VideoFrame>>>>,
    error: Arc<Mutex<Option<String>>>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

impl VideoPlayer {
    pub fn new(volume: u8, muted: bool) -> Self {
        Self {
            state: Arc::new(AtomicU8::new(VideoState::Stopped as u8)),
            stop_flag: Arc::new(AtomicBool::new(false)),
            pos_ms: Arc::new(AtomicU64::new(0)),
            dur_ms: Arc::new(AtomicU64::new(0)),
            seek_req_ms: Arc::new(AtomicU64::new(NO_SEEK)),
            step_req: Arc::new(AtomicBool::new(false)),
            resize_req: Arc::new(AtomicBool::new(false)),
            target_w: Arc::new(AtomicU32::new(960)),
            target_h: Arc::new(AtomicU32::new(540)),
            volume: Arc::new(AtomicU8::new(volume.min(100))),
            muted: Arc::new(AtomicBool::new(muted)),
            looping: Arc::new(AtomicBool::new(false)),
            speed_x100: Arc::new(AtomicU32::new(100)),
            ended: Arc::new(AtomicBool::new(false)),
            latest_frame: Arc::new(Mutex::new(None)),
            error: Arc::new(Mutex::new(None)),
            worker: None,
        }
    }

    pub fn play<F>(&mut self, path: PathBuf, meta: VideoMeta, box_w: u32, box_h: u32, on_wake: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.stop();
        let (_, _, dw, dh) = fit_letterbox(meta.width, meta.height, box_w, box_h);
        self.target_w.store(dw, Ordering::Release);
        self.target_h.store(dh, Ordering::Release);
        self.stop_flag.store(false, Ordering::SeqCst);
        self.ended.store(false, Ordering::Release);
        self.pos_ms.store(0, Ordering::Release);
        self.dur_ms.store(
            (meta.duration_secs * 1000.0).round() as u64,
            Ordering::Release,
        );
        self.seek_req_ms.store(NO_SEEK, Ordering::Release);
        self.resize_req.store(false, Ordering::Release);
        self.step_req.store(false, Ordering::Release);
        self.state
            .store(VideoState::Playing as u8, Ordering::Release);
        *self.error.lock().unwrap() = None;
        *self.latest_frame.lock().unwrap() = None;

        let state = self.state.clone();
        let stop_flag = self.stop_flag.clone();
        let pos_ms = self.pos_ms.clone();
        let seek_req = self.seek_req_ms.clone();
        let step_req = self.step_req.clone();
        let resize_req = self.resize_req.clone();
        let target_w = self.target_w.clone();
        let target_h = self.target_h.clone();
        let volume = self.volume.clone();
        let muted = self.muted.clone();
        let looping = self.looping.clone();
        let speed_x100 = self.speed_x100.clone();
        let ended = self.ended.clone();
        let latest_frame = self.latest_frame.clone();
        let error = self.error.clone();

        self.worker = Some(thread::spawn(move || {
            let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(on_wake);
            run_video_coordinator(
                &path,
                &meta,
                &state,
                &stop_flag,
                &pos_ms,
                &seek_req,
                &step_req,
                &resize_req,
                &target_w,
                &target_h,
                &volume,
                &muted,
                &looping,
                &speed_x100,
                &ended,
                &latest_frame,
                &error,
                &wake,
            );
        }));
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        self.state
            .store(VideoState::Stopped as u8, Ordering::Release);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        self.ended.store(false, Ordering::Release);
        *self.latest_frame.lock().unwrap() = None;
        self.pos_ms.store(0, Ordering::Release);
    }

    pub fn toggle_pause(&self) {
        let _ = self
            .state
            .try_update(Ordering::AcqRel, Ordering::Acquire, |state| match state {
                1 => Some(VideoState::Paused as u8),
                2 => Some(VideoState::Playing as u8),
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

    pub fn step_frame(&self) {
        if self
            .state
            .try_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                (state != VideoState::Stopped as u8).then_some(VideoState::Paused as u8)
            })
            .is_ok()
        {
            self.step_req.store(true, Ordering::Release);
        }
    }

    pub fn update_target_fit(&self, src_w: u32, src_h: u32, box_w: u32, box_h: u32) {
        let (_, _, dw, dh) = fit_letterbox(src_w, src_h, box_w, box_h);
        let cur_w = self.target_w.load(Ordering::Acquire);
        let cur_h = self.target_h.load(Ordering::Acquire);
        if cur_w.abs_diff(dw) > 8 || cur_h.abs_diff(dh) > 8 {
            self.target_w.store(dw, Ordering::Release);
            self.target_h.store(dh, Ordering::Release);
            self.resize_req.store(true, Ordering::Release);
        }
    }

    pub fn set_volume(&self, v: u8) {
        self.volume.store(v.min(100), Ordering::Release);
    }

    pub fn set_muted(&self, m: bool) {
        self.muted.store(m, Ordering::Release);
    }

    pub fn set_looping(&self, lp: bool) {
        self.looping.store(lp, Ordering::Release);
    }

    pub fn set_speed_x100(&self, sx100: u32) {
        self.speed_x100
            .store(sx100.clamp(50, 200), Ordering::Release);
    }

    pub fn state(&self) -> VideoState {
        match self.state.load(Ordering::Acquire) {
            1 => VideoState::Playing,
            2 => VideoState::Paused,
            _ => VideoState::Stopped,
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

    pub fn frame_snapshot(&self) -> Option<(u32, u32, Vec<u8>)> {
        self.shared_frame()
            .map(|f| (f.width, f.height, f.bgra.clone()))
    }

    pub fn shared_frame(&self) -> Option<Arc<VideoFrame>> {
        self.latest_frame.lock().unwrap().clone()
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().unwrap().clone()
    }
}

struct AudioPipe {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for AudioPipe {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn spawn_audio_pipe(
    path: &Path,
    start_ms: u64,
    speed_x100: u32,
    paused: Arc<AtomicBool>,
    volume: Arc<AtomicU8>,
    muted: Arc<AtomicBool>,
) -> Option<AudioPipe> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error"]);
    if start_ms > 0 {
        cmd.args(["-ss", &format!("{:.3}", start_ms as f64 / 1000.0)]);
    }
    input(&mut cmd, path).ok()?;
    cmd.args(["-vn", "-sn", "-dn"]);
    if speed_x100 != 100 {
        let sp = (speed_x100 as f64 / 100.0).clamp(0.5, 2.0);
        cmd.args(["-af", &format!("atempo={:.2}", sp)]);
    }
    cmd.args(["-f", "s16le", "-ar", "48000", "-ac", "2", "-"]);
    let mut decoder = Decoder::spawn(&mut cmd).ok()?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let handle = thread::Builder::new()
        .name("video-audio".into())
        .spawn(move || {
            let mut sink = PcmSink::open(volume, muted);
            let mut buf = [0u8; 4096];
            let mut samples = Vec::with_capacity(buf.len() / 2);
            while !stop_flag.load(Ordering::Acquire) {
                if paused.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(20));
                    continue;
                }
                match decoder.read_aligned(&mut buf, 4, || stop_flag.load(Ordering::Acquire)) {
                    Ok(0) => {
                        sink.finish(&stop_flag);
                        break;
                    }
                    Err(_) => break,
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
                        if sink.write_interruptible(&samples, &stop_flag).is_err() {
                            break;
                        }
                    }
                }
            }
        })
        .ok()?;
    Some(AudioPipe {
        stop,
        worker: Some(handle),
    })
}

#[allow(clippy::too_many_arguments)]
fn run_video_coordinator(
    path: &Path,
    meta: &VideoMeta,
    state: &AtomicU8,
    stop_flag: &AtomicBool,
    pos_ms: &AtomicU64,
    seek_req: &AtomicU64,
    step_req: &AtomicBool,
    resize_req: &AtomicBool,
    target_w: &AtomicU32,
    target_h: &AtomicU32,
    volume: &Arc<AtomicU8>,
    muted: &Arc<AtomicBool>,
    looping: &AtomicBool,
    speed_x100: &AtomicU32,
    ended: &AtomicBool,
    latest_frame: &Mutex<Option<Arc<VideoFrame>>>,
    error: &Mutex<Option<String>>,
    wake: &Arc<dyn Fn() + Send + Sync>,
) {
    let mut start_ms = 0u64;
    let fps = if meta.fps.is_finite() {
        meta.fps.clamp(1.0, 240.0)
    } else {
        30.0
    };

    'session: while !stop_flag.load(Ordering::Acquire) {
        resize_req.store(false, Ordering::Release);
        let dw = target_w.load(Ordering::Acquire).max(2) & !1;
        let dh = target_h.load(Ordering::Acquire).max(2) & !1;
        if u64::from(dw) * u64::from(dh) > 4096 * 2160 * 4 {
            *error.lock().unwrap() = Some("Video frame too large".into());
            break;
        }
        let cur_speed = speed_x100.load(Ordering::Acquire).clamp(50, 200);

        let mut vcmd = Command::new("ffmpeg");
        vcmd.args(["-v", "error"]);
        if start_ms > 0 {
            vcmd.args(["-ss", &format!("{:.3}", start_ms as f64 / 1000.0)]);
        }
        if let Err(err) = input(&mut vcmd, path) {
            *error.lock().unwrap() = Some(err);
            break;
        }
        vcmd.args([
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            &format!("scale={}:{}", dw, dh),
            "-pix_fmt",
            "bgra",
            "-f",
            "rawvideo",
            "-",
        ]);
        let mut video = match Decoder::spawn(&mut vcmd) {
            Ok(c) => c,
            Err(e) => {
                *error.lock().unwrap() = Some(format!("Failed to start FFmpeg: {}", e));
                break;
            }
        };
        let sub_paused = Arc::new(AtomicBool::new(
            state.load(Ordering::Acquire) == VideoState::Paused as u8,
        ));
        let _audio = if meta.has_audio {
            spawn_audio_pipe(
                path,
                start_ms,
                cur_speed,
                sub_paused.clone(),
                volume.clone(),
                muted.clone(),
            )
        } else {
            None
        };

        let Some(frame_bytes) = (dw as usize)
            .checked_mul(dh as usize)
            .and_then(|n| n.checked_mul(4))
        else {
            *error.lock().unwrap() = Some("Video frame too large".into());
            break;
        };
        let mut frame_pool: Vec<Arc<VideoFrame>> = Vec::with_capacity(3);
        let mut frame_idx = 0u64;
        let mut clock_anchor = Instant::now();
        let mut clock_base_ms = 0.0f64;

        let interrupted = || {
            stop_flag.load(Ordering::Acquire)
                || seek_req.load(Ordering::Acquire) != NO_SEEK
                || resize_req.load(Ordering::Acquire)
                || speed_x100.load(Ordering::Acquire) != cur_speed
        };

        loop {
            if stop_flag.load(Ordering::Acquire) {
                break 'session;
            }

            let sk = seek_req.swap(NO_SEEK, Ordering::AcqRel);
            if sk != NO_SEEK {
                start_ms = sk;
                continue 'session;
            }

            if resize_req.swap(false, Ordering::AcqRel) {
                start_ms = pos_ms.load(Ordering::Acquire);
                continue 'session;
            }

            let new_speed = speed_x100.load(Ordering::Acquire).clamp(50, 200);
            if new_speed != cur_speed {
                start_ms = pos_ms.load(Ordering::Acquire);
                continue 'session;
            }

            let is_paused = state.load(Ordering::Acquire) == VideoState::Paused as u8;
            sub_paused.store(is_paused, Ordering::Release);
            if is_paused && !step_req.swap(false, Ordering::AcqRel) && frame_idx != 0 {
                thread::sleep(Duration::from_millis(20));
                clock_anchor = Instant::now();
                clock_base_ms = (frame_idx as f64 * 1000.0) / fps;
                continue;
            }

            let mut frame = frame_pool
                .iter()
                .position(|f| Arc::strong_count(f) == 1)
                .map(|i| frame_pool.swap_remove(i))
                .unwrap_or_else(|| {
                    Arc::new(VideoFrame {
                        width: dw,
                        height: dh,
                        bgra: vec![0u8; frame_bytes],
                    })
                });
            let result = {
                let slot = Arc::get_mut(&mut frame).expect("pooled frame is uniquely owned");
                video.read_aligned(&mut slot.bgra, frame_bytes, interrupted)
            };
            if interrupted() {
                if frame_pool.len() < 3 {
                    frame_pool.push(frame);
                }
                continue;
            }
            if let Err(err) = result {
                *error.lock().unwrap() = Some(err);
                break 'session;
            }
            if result == Ok(0) {
                if frame_idx == 0 && start_ms == 0 {
                    *error.lock().unwrap() = Some("No decodable video frames".into());
                    break 'session;
                }
                if looping.load(Ordering::Acquire) {
                    start_ms = 0;
                    pos_ms.store(0, Ordering::Release);
                    continue 'session;
                }
                break 'session;
            }

            let frame_media_ms = (frame_idx as f64 * 1000.0) / fps;
            if frame_idx == 0 {
                clock_anchor = Instant::now();
            }
            let target = Duration::from_secs_f64(
                (frame_media_ms - clock_base_ms) / (10.0 * cur_speed as f64),
            );
            while !is_paused
                && !interrupted()
                && state.load(Ordering::Acquire) == VideoState::Playing as u8
            {
                let remaining = target.saturating_sub(clock_anchor.elapsed());
                if remaining.is_zero() {
                    break;
                }
                thread::sleep(remaining.min(Duration::from_millis(20)));
            }
            if interrupted() {
                if frame_pool.len() < 3 {
                    frame_pool.push(frame);
                }
                continue;
            }

            let prev = latest_frame.lock().unwrap().replace(frame);
            if let Some(prev) = prev {
                if frame_pool.len() < 3
                    && prev.width == dw
                    && prev.height == dh
                    && prev.bgra.len() == frame_bytes
                {
                    frame_pool.push(prev);
                }
            }
            pos_ms.store(
                start_ms.saturating_add(frame_media_ms.round() as u64),
                Ordering::Release,
            );
            wake();
            frame_idx += 1;
        }
    }

    state.store(VideoState::Stopped as u8, Ordering::Release);
    if !stop_flag.load(Ordering::Acquire) && error.lock().unwrap().is_none() {
        ended.store(true, Ordering::Release);
    }
    wake();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffmpeg_local_file_playback_and_release() {
        if !has_ffmpeg() {
            eprintln!("Skipping local video test: FFmpeg unavailable");
            return;
        }
        let dir = std::env::temp_dir().join(format!("rustx-playback-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("-test clip.mkv");
        let created = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=32x16:r=10:d=0.3",
                "-c:v",
                "ffv1",
                "-threads",
                "1",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(created.success());
        let meta = probe_video(&path).unwrap();
        assert_eq!((meta.width, meta.height), (32, 16));
        let mut player = VideoPlayer::new(0, true);
        player.play(path, meta, 64, 32, || {});
        player.worker.take().unwrap().join().unwrap();
        assert_eq!(player.error(), None);
        assert!(player.take_ended());
        let frame = player.shared_frame().unwrap();
        assert_eq!(frame.bgra.len(), 64 * 32 * 4);
        assert!(frame.bgra[2] > 240);
        assert!(Arc::ptr_eq(&frame, &player.shared_frame().unwrap()));
        player.stop();
        assert!(player.shared_frame().is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_frame_rates_fall_back_and_failed_playback_does_not_loop() {
        let meta = parse_ffprobe_json(
            r#"{"streams":[{"codec_type":"video","avg_frame_rate":"0/0","r_frame_rate":"25/1"}]}"#,
            "bad",
        )
        .unwrap();
        assert_eq!(meta.fps, 25.0);
        assert_eq!(parse_fps_str("NaN"), None);
        let mut player = VideoPlayer::new(50, false);
        player.step_frame();
        assert!(player.state() == VideoState::Stopped);
        player.set_looping(true);
        player.play("/dev/null".into(), meta, 100, 100, || {});
        player.worker.take().unwrap().join().unwrap();
        assert!(player.error().is_some());
        assert!(!player.take_ended());
    }

    #[test]
    fn letterbox_preserves_aspect_and_even_dims() {
        let (ox, oy, w, h) = fit_letterbox(1920, 1080, 800, 600);
        assert_eq!(w, 800);
        assert_eq!(h, 450);
        assert_eq!(ox, 0);
        assert_eq!(oy, 75);
        assert_eq!(w % 2, 0);
        assert_eq!(h % 2, 0);

        let (ox2, oy2, w2, h2) = fit_letterbox(1080, 1920, 800, 600);
        assert_eq!(w2 % 2, 0);
        assert_eq!(h2 % 2, 0);
        assert!(w2 <= 800 && h2 <= 600 && ox2 > 0 && oy2 == 0);
    }

    #[test]
    fn parse_ffprobe_json_extracts_streams_and_duration() {
        let sample = r#"{
            "streams": [
                {"codec_type": "video", "codec_name": "h264", "width": 1920, "height": 1080, "avg_frame_rate": "60000/1001"},
                {"codec_type": "audio", "codec_name": "aac"}
            ],
            "format": {
                "duration": "123.45",
                "bit_rate": "2400000",
                "tags": {"title": "Sample Clip"}
            }
        }"#;
        let meta = parse_ffprobe_json(sample, "fallback.mp4").unwrap();
        assert_eq!(meta.width, 1920);
        assert_eq!(meta.height, 1080);
        assert!((meta.fps - 59.94).abs() < 0.1);
        assert!((meta.duration_secs - 123.45).abs() < 0.01);
        assert_eq!(meta.vcodec, "h264");
        assert_eq!(meta.acodec, "aac");
        assert!(meta.has_audio);
        assert_eq!(meta.bitrate_kbps, 2400);
        assert_eq!(meta.title, "Sample Clip");
    }
}
