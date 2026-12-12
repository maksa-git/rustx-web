use crate::classify::command_exists;
use crate::pcm_out::PcmSink;
use serde::Deserialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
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

fn parse_fps_str(s: &str) -> f64 {
    if let Some((a, b)) = s.split_once('/') {
        let num: f64 = a.trim().parse().unwrap_or(0.0);
        let den: f64 = b.trim().parse().unwrap_or(1.0);
        if den > 0.0 && num > 0.0 {
            return (num / den).clamp(1.0, 240.0);
        }
    }
    s.trim().parse::<f64>().unwrap_or(30.0).clamp(1.0, 240.0)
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
        .or(vstream.r_frame_rate.as_deref())
        .map(parse_fps_str)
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
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Failed to run ffprobe: {}", e))?;
    if !out.status.success() {
        return Err("ffprobe could not inspect this media file".to_string());
    }
    let fallback = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Video");
    parse_ffprobe_json(&String::from_utf8_lossy(&out.stdout), fallback)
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
    latest_frame: Arc<Mutex<Option<VideoFrame>>>,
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
        self.dur_ms.store((meta.duration_secs * 1000.0).round() as u64, Ordering::Release);
        self.seek_req_ms.store(NO_SEEK, Ordering::Release);
        self.resize_req.store(false, Ordering::Release);
        self.step_req.store(false, Ordering::Release);
        self.state.store(VideoState::Playing as u8, Ordering::Release);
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
        self.state.store(VideoState::Stopped as u8, Ordering::Release);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        self.pos_ms.store(0, Ordering::Release);
    }

    pub fn toggle_pause(&self) {
        match self.state() {
            VideoState::Playing => self.state.store(VideoState::Paused as u8, Ordering::Release),
            VideoState::Paused => self.state.store(VideoState::Playing as u8, Ordering::Release),
            VideoState::Stopped => {}
        }
    }

    pub fn seek_ms(&self, ms: u64) {
        self.seek_req_ms.store(ms, Ordering::Release);
        self.pos_ms.store(ms, Ordering::Release);
    }

    pub fn step_frame(&self) {
        self.state.store(VideoState::Paused as u8, Ordering::Release);
        self.step_req.store(true, Ordering::Release);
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
        self.speed_x100.store(sx100.clamp(50, 200), Ordering::Release);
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
        let guard = self.latest_frame.lock().unwrap();
        guard.as_ref().map(|f| (f.width, f.height, f.bgra.clone()))
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().unwrap().clone()
    }
}

fn read_exact_or_stop(r: &mut impl Read, dst: &mut [u8], stop: &AtomicBool) -> bool {
    let mut off = 0usize;
    while off < dst.len() {
        if stop.load(Ordering::Acquire) {
            return false;
        }
        match r.read(&mut dst[off..]) {
            Ok(0) => return false,
            Ok(n) => off += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return false,
        }
    }
    true
}

fn spawn_audio_pipe(
    path: &Path,
    start_ms: u64,
    speed_x100: u32,
    stop_flag: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    volume: Arc<AtomicU8>,
    muted: Arc<AtomicBool>,
) -> Option<(Child, JoinHandle<()>)> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error"]);
    if start_ms > 0 {
        cmd.args(["-ss", &format!("{:.3}", start_ms as f64 / 1000.0)]);
    }
    cmd.arg("-i").arg(path).args(["-vn", "-sn", "-dn"]);
    if speed_x100 != 100 {
        let sp = (speed_x100 as f64 / 100.0).clamp(0.5, 2.0);
        cmd.args(["-af", &format!("atempo={:.2}", sp)]);
    }
    let mut child = cmd
        .args(["-f", "s16le", "-ar", "48000", "-ac", "2", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;

    let handle = thread::spawn(move || {
        let mut sink = PcmSink::open(volume, muted);
        let mut buf = [0u8; 4096];
        while !stop_flag.load(Ordering::Acquire) {
            if paused.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(20));
                continue;
            }
            match stdout.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let aligned = n & !3;
                    if aligned > 0 && sink.write_raw_s16le(&buf[..aligned]).is_err() {
                        break;
                    }
                }
            }
        }
    });
    Some((child, handle))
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
    latest_frame: &Mutex<Option<VideoFrame>>,
    error: &Mutex<Option<String>>,
    wake: &Arc<dyn Fn() + Send + Sync>,
) {
    let mut start_ms = 0u64;
    let fps = meta.fps.max(1.0);

    'session: while !stop_flag.load(Ordering::Acquire) {
        let dw = target_w.load(Ordering::Acquire).max(2) & !1;
        let dh = target_h.load(Ordering::Acquire).max(2) & !1;
        let cur_speed = speed_x100.load(Ordering::Acquire).clamp(50, 200);
        resize_req.store(false, Ordering::Release);

        let mut vcmd = Command::new("ffmpeg");
        vcmd.args(["-v", "error"]);
        if start_ms > 0 {
            vcmd.args(["-ss", &format!("{:.3}", start_ms as f64 / 1000.0)]);
        }
        let mut vchild = match vcmd
            .arg("-i")
            .arg(path)
            .args([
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
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                *error.lock().unwrap() = Some(format!("Failed to start FFmpeg: {}", e));
                break;
            }
        };
        let Some(mut vout) = vchild.stdout.take() else {
            let _ = vchild.kill();
            let _ = vchild.wait();
            break;
        };

        let sub_stop = Arc::new(AtomicBool::new(false));
        let sub_paused = Arc::new(AtomicBool::new(state.load(Ordering::Acquire) == VideoState::Paused as u8));
        let mut audio_proc = if meta.has_audio {
            spawn_audio_pipe(
                path,
                start_ms,
                cur_speed,
                sub_stop.clone(),
                sub_paused.clone(),
                volume.clone(),
                muted.clone(),
            )
        } else {
            None
        };

        let frame_bytes = (dw as usize) * (dh as usize) * 4;
        let mut frame_idx = 0u64;
        let mut clock_anchor = Instant::now();
        let mut clock_base_ms = 0.0f64;

        let cleanup = |vch: &mut Child, ap: &mut Option<(Child, JoinHandle<()>)>, ss: &AtomicBool| {
            ss.store(true, Ordering::SeqCst);
            let _ = vch.kill();
            let _ = vch.wait();
            if let Some((mut ach, ah)) = ap.take() {
                let _ = ach.kill();
                let _ = ach.wait();
                let _ = ah.join();
            }
        };

        loop {
            if stop_flag.load(Ordering::Acquire) {
                cleanup(&mut vchild, &mut audio_proc, &sub_stop);
                break 'session;
            }

            let sk = seek_req.swap(NO_SEEK, Ordering::AcqRel);
            if sk != NO_SEEK {
                start_ms = sk;
                cleanup(&mut vchild, &mut audio_proc, &sub_stop);
                continue 'session;
            }

            if resize_req.swap(false, Ordering::AcqRel) {
                start_ms = pos_ms.load(Ordering::Acquire);
                cleanup(&mut vchild, &mut audio_proc, &sub_stop);
                continue 'session;
            }

            let new_speed = speed_x100.load(Ordering::Acquire).clamp(50, 200);
            if new_speed != cur_speed {
                start_ms = pos_ms.load(Ordering::Acquire);
                cleanup(&mut vchild, &mut audio_proc, &sub_stop);
                continue 'session;
            }

            let is_paused = state.load(Ordering::Acquire) == VideoState::Paused as u8;
            sub_paused.store(is_paused, Ordering::Release);
            if is_paused {
                if !step_req.swap(false, Ordering::AcqRel) {
                    thread::sleep(Duration::from_millis(20));
                    clock_anchor = Instant::now();
                    clock_base_ms = (frame_idx as f64 * 1000.0) / fps;
                    continue;
                }
            }

            let mut bgra = vec![0u8; frame_bytes];
            if !read_exact_or_stop(&mut vout, &mut bgra, stop_flag) {
                cleanup(&mut vchild, &mut audio_proc, &sub_stop);
                if looping.load(Ordering::Acquire) && !stop_flag.load(Ordering::Acquire) {
                    start_ms = 0;
                    pos_ms.store(0, Ordering::Release);
                    continue 'session;
                }
                break 'session;
            }

            let frame_media_ms = (frame_idx as f64 * 1000.0) / fps;
            let wall_ms = clock_anchor.elapsed().as_secs_f64() * 1000.0 * (cur_speed as f64 / 100.0);
            let target_rel_ms = frame_media_ms - clock_base_ms;
            if target_rel_ms > wall_ms + 2.0 && !is_paused {
                let wait_ms = (target_rel_ms - wall_ms).min(100.0);
                thread::sleep(Duration::from_secs_f64(wait_ms / 1000.0));
            }

            *latest_frame.lock().unwrap() = Some(VideoFrame {
                width: dw,
                height: dh,
                bgra,
            });
            pos_ms.store(start_ms + frame_media_ms.round() as u64, Ordering::Release);
            wake();
            frame_idx += 1;
        }
    }

    if !stop_flag.load(Ordering::Acquire) {
        ended.store(true, Ordering::Release);
    }
    state.store(VideoState::Stopped as u8, Ordering::Release);
    wake();
}

#[cfg(test)]
mod tests {
    use super::*;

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
