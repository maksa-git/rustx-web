mod audio;
mod auth;
mod capture;
mod clipboard;
mod files;
mod input;
mod turbo;

use anyhow::Result;
use auth::AuthManager;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        DefaultBodyLimit, State,
    },
    middleware,
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use bytes::Bytes;
use capture::{apply_xrandr_resize, merge_dirty_rects, DirtyRect, ScreenCapture};
use clipboard::ClipboardManager;
use futures_util::{SinkExt, StreamExt};
use hyper::body::Incoming;
use hyper::Request as HyperRequest;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as ServerBuilder;
use input::InputManager;
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, Notify};
use tower::Service;
use tower_http::cors::CorsLayer;
use tracing::{info, warn};
use turbo::{
    should_use_lossless_png, EncoderPool, RectInput, FLAG_KEYFRAME, FLAG_MOTION, FRAME_MAGIC_HI,
    FRAME_MAGIC_LO, TJSAMP_420, TJSAMP_444,
};

#[derive(Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub display: String,
    pub port: u16,
    pub fps: u64,
    pub quality: u8,
    pub auth_password: String,
    pub tls_cert: String,
    pub tls_key: String,
    pub audio_fifo: String,
    pub files_root: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/home/desk".to_string());
        Self {
            display: ":0".to_string(),
            port: 8080,
            fps: 60,
            quality: 78,
            auth_password: String::new(),
            tls_cert: String::new(),
            tls_key: String::new(),
            audio_fifo: "/tmp/rustx-audio.fifo".to_string(),
            files_root: home,
        }
    }
}

fn load_config() -> AppConfig {
    let mut config = AppConfig::default();
    let cfg_path = std::env::var("RUSTX_CONFIG")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/etc/rustx-web/config.conf".to_string());
    if let Ok(contents) = fs::read_to_string(&cfg_path) {
        for line in contents.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let key = k.trim();
                let val = v.trim().trim_matches('"');
                match key {
                    "DISPLAY_NUM" => config.display = val.to_string(),
                    "HTTP_PORT" => {
                        if let Ok(p) = val.parse() {
                            config.port = p;
                        }
                    }
                    "FPS_TARGET" => {
                        if let Ok(f) = val.parse::<u64>() {
                            config.fps = f.clamp(15, 120);
                        }
                    }
                    "JPEG_QUALITY" => {
                        if let Ok(q) = val.parse() {
                            config.quality = q;
                        }
                    }
                    "AUTH_PASSWORD" => config.auth_password = val.to_string(),
                    "TLS_CERT" => config.tls_cert = val.to_string(),
                    "TLS_KEY" => config.tls_key = val.to_string(),
                    "AUDIO_FIFO" => {
                        if !val.is_empty() {
                            config.audio_fifo = val.to_string();
                        }
                    }
                    "FILES_ROOT" => {
                        if !val.is_empty() {
                            config.files_root = val.to_string();
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    config
}

struct WakePipe {
    rd: i32,
    wr: i32,
}

impl WakePipe {
    fn new() -> Self {
        let mut fds = [-1i32; 2];
        unsafe {
            if libc::pipe(fds.as_mut_ptr()) == 0 {
                for fd in fds {
                    let fl = libc::fcntl(fd, libc::F_GETFL);
                    libc::fcntl(fd, libc::F_SETFL, fl | libc::O_NONBLOCK | libc::O_CLOEXEC);
                }
            }
        }
        Self { rd: fds[0], wr: fds[1] }
    }

    fn wake(&self) {
        if self.wr >= 0 {
            let b = [1u8; 1];
            unsafe {
                libc::write(self.wr, b.as_ptr() as *const libc::c_void, 1);
            }
        }
    }

    fn drain(&self) {
        if self.rd < 0 {
            return;
        }
        let mut buf = [0u8; 64];
        loop {
            let n = unsafe { libc::read(self.rd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
            if n <= 0 {
                break;
            }
        }
    }
}

impl Drop for WakePipe {
    fn drop(&mut self) {
        unsafe {
            if self.rd >= 0 {
                libc::close(self.rd);
            }
            if self.wr >= 0 {
                libc::close(self.wr);
            }
        }
    }
}

pub struct AppState {
    pub config: AppConfig,
    pub input: Arc<InputManager>,
    pub clipboard: Arc<ClipboardManager>,
    pub auth: Arc<AuthManager>,
    pub files_root: PathBuf,
    pub frame_tx: broadcast::Sender<Bytes>,
    pub cursor_tx: broadcast::Sender<String>,
    pub audio_tx: broadcast::Sender<Bytes>,
    pub need_keyframe: AtomicBool,
    pub need_fast_keyframe: AtomicBool,
    pub active_clients: AtomicU32,
    pub last_acked_seq: AtomicU32,
    pub has_acked_any: AtomicBool,
    pub width: AtomicU16,
    pub height: AtomicU16,
    pub lag_events: AtomicU64,
    pub stream_preset: AtomicU8, // 0=Balanced, 1=Crisp, 2=Fast
    wake_pipe: WakePipe,
}

impl AppState {
    pub fn wake_capture(&self) {
        self.wake_pipe.wake();
    }
}

#[derive(Deserialize, Debug)]
#[serde(tag = "type")]
enum ClientInputMessage {
    #[serde(rename = "mouse_move")]
    MouseMove { x: i16, y: i16 },
    #[serde(rename = "mouse_button")]
    MouseButton { button: u8, down: bool },
    #[serde(rename = "key")]
    Key { keycode: u8, down: bool },
    #[serde(rename = "gamepad")]
    Gamepad { axes: Vec<f32>, buttons: Vec<bool> },
    #[serde(rename = "paste")]
    Paste { text: String },
    #[serde(rename = "clipboard_set")]
    ClipboardSet { text: String },
    #[serde(rename = "resize")]
    Resize { width: u16, height: u16 },
    #[serde(rename = "set_quality")]
    SetQuality { preset: String },
}

fn preset_name(idx: u8) -> &'static str {
    match idx {
        1 => "crisp",
        2 => "fast",
        _ => "balanced",
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter("info,rustx_web_daemon=debug")
        .init();

    info!("Starting rustx-web streaming daemon (Zero-Copy TurboJPEG + Audio + Files)...");
    let config = load_config();

    let tls_acceptor = if !config.tls_cert.is_empty() && !config.tls_key.is_empty() {
        Some(auth::load_tls_acceptor(&config.tls_cert, &config.tls_key)?)
    } else {
        None
    };

    let (frame_tx, _) = broadcast::channel::<Bytes>(16);
    let (cursor_tx, _) = broadcast::channel::<String>(16);
    let (audio_tx, _) = broadcast::channel::<Bytes>(32);

    let input = Arc::new(InputManager::new(&config.display));
    let clipboard = Arc::new(ClipboardManager::start(
        config.display.clone(),
        cursor_tx.clone(),
    ));
    audio::spawn_audio_capture(config.audio_fifo.clone(), audio_tx.clone());

    let auth = Arc::new(AuthManager::new(
        &config.auth_password,
        tls_acceptor.is_some(),
    ));
    let files_root = fs::canonicalize(&config.files_root)
        .unwrap_or_else(|_| PathBuf::from(&config.files_root));

    let state = Arc::new(AppState {
        config: config.clone(),
        input,
        clipboard,
        auth: auth.clone(),
        files_root,
        frame_tx: frame_tx.clone(),
        cursor_tx: cursor_tx.clone(),
        audio_tx: audio_tx.clone(),
        need_keyframe: AtomicBool::new(true),
        need_fast_keyframe: AtomicBool::new(false),
        active_clients: AtomicU32::new(0),
        last_acked_seq: AtomicU32::new(0),
        has_acked_any: AtomicBool::new(false),
        width: AtomicU16::new(1920),
        height: AtomicU16::new(1080),
        lag_events: AtomicU64::new(0),
        stream_preset: AtomicU8::new(0),
        wake_pipe: WakePipe::new(),
    });

    // Event-driven X11 + XDamage capture loop with parallel strip TurboJPEG + lossless PNG UI tiles
    let state_clone = state.clone();
    let target_display = config.display.clone();
    let fps = config.fps.clamp(15, 120);
    let base_quality = config.quality.clamp(40, 95);
    let active_interval = Duration::from_micros(1_000_000 / fps);
    let refine_hold = Duration::from_millis(180);
    let idle_keepalive = Duration::from_millis(1000);

    std::thread::spawn(move || loop {
        info!("Connecting to X11 on {}...", target_display);
        let mut capture = match ScreenCapture::new(&target_display) {
            Ok(c) => c,
            Err(e) => {
                warn!("Waiting for X11 on {} ({}). Retrying in 1s...", target_display, e);
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        let mut pool: Option<EncoderPool> = None;
        let mut rect_scratch: Vec<Vec<u8>> = (0..8).map(|_| Vec::new()).collect();
        let mut no_client_since: Option<Instant> = Some(Instant::now());

        state_clone.width.store(capture.width, Ordering::Relaxed);
        state_clone.height.store(capture.height, Ordering::Relaxed);
        info!(
            "Screen capture ACTIVE on {} at {}x{} ({} FPS active, <1ms poll wake, quality {})",
            target_display, capture.width, capture.height, fps, base_quality
        );

        let mut frame_seq: u32 = 1;
        let mut last_cursor_serial: u32 = 0;
        let mut last_cursor_css: &str = "default";
        let mut last_damage_at = Instant::now();
        let mut last_idle_sent = Instant::now();
        let mut refine_dirty: Option<DirtyRect> = None;
        let mut next_deadline = Instant::now();
        let mut tick: u64 = 0;
        let mut last_lag_seen: u64 = state_clone.lag_events.load(Ordering::Relaxed);
        let mut quality_penalty: u8 = 0;
        let mut last_lag_time = Instant::now();
        let mut motion_streak: u32 = 0;
        let mut ewma_cpu_us: u64 = 0;

        loop {
            state_clone.wake_pipe.drain();

            if state_clone.frame_tx.receiver_count() == 0 {
                let _ = capture.poll_damage_rects();
                if let Ok(Some((nw, nh))) = capture.check_screen_resize(false) {
                    state_clone.width.store(nw, Ordering::Relaxed);
                    state_clone.height.store(nh, Ordering::Relaxed);
                    if let Some(ref mut p) = pool {
                        let _ = p.resize_hint(nw, nh);
                    }
                }
                refine_dirty = None;
                quality_penalty = 0;
                motion_streak = 0;
                ewma_cpu_us = 0;
                state_clone.has_acked_any.store(false, Ordering::Release);
                state_clone.last_acked_seq.store(frame_seq, Ordering::Release);
                last_lag_seen = state_clone.lag_events.load(Ordering::Relaxed);
                let idle_start = *no_client_since.get_or_insert_with(Instant::now);
                if idle_start.elapsed() >= Duration::from_secs(3)
                    && (pool.is_some() || rect_scratch.iter().any(|v| v.capacity() > 0))
                {
                    pool = None;
                    capture.release_shm();
                    for v in &mut rect_scratch {
                        *v = Vec::new();
                    }
                }
                let idle_poll_ms = if pool.is_none() { 2000 } else { 500 };
                capture.wait_for_x11_or_wake(state_clone.wake_pipe.rd, idle_poll_ms);
                next_deadline = Instant::now();
                continue;
            }
            no_client_since = None;
            capture.ensure_shm();
            if pool.is_none() {
                match EncoderPool::new(capture.width, capture.height) {
                    Ok(p) => pool = Some(p),
                    Err(e) => {
                        warn!("Failed to initialize EncoderPool ({}). Retrying in 1s...", e);
                        std::thread::sleep(Duration::from_secs(1));
                        continue;
                    }
                }
            }

            let cur_lag = state_clone.lag_events.load(Ordering::Relaxed);
            if cur_lag != last_lag_seen {
                last_lag_seen = cur_lag;
                last_lag_time = Instant::now();
                quality_penalty = (quality_penalty + 10).min(30);
            } else if quality_penalty > 0 && last_lag_time.elapsed() >= Duration::from_secs(3) {
                quality_penalty = quality_penalty.saturating_sub(5);
                last_lag_time = Instant::now();
            }

            tick = tick.wrapping_add(1);

            let damage_res = capture.poll_damage_rects();

            if let Some(css) = capture.poll_cursor_css(&mut last_cursor_serial) {
                if css != last_cursor_css {
                    last_cursor_css = css;
                    let msg = format!(r#"{{"type":"cursor","cursor":"{}"}}"#, css);
                    let _ = state_clone.cursor_tx.send(msg);
                }
            }

            if let Ok(Some((nw, nh))) = capture.check_screen_resize(tick % 20 == 0) {
                state_clone.width.store(nw, Ordering::Relaxed);
                state_clone.height.store(nh, Ordering::Relaxed);
                if let Some(ref mut p) = pool {
                    if let Err(e) = p.resize_hint(nw, nh) {
                        warn!("EncoderPool resize error: {}. Reconnecting...", e);
                        std::thread::sleep(Duration::from_millis(250));
                        break;
                    }
                }
                refine_dirty = None;
                let preset = state_clone.stream_preset.load(Ordering::Relaxed);
                let msg = serde_json::json!({
                    "type": "init",
                    "width": nw,
                    "height": nh,
                    "fps": fps,
                    "preset": preset_name(preset),
                    "auth_enabled": state_clone.auth.enabled(),
                })
                .to_string();
                let _ = state_clone.cursor_tx.send(msg);
                state_clone.need_keyframe.store(true, Ordering::SeqCst);
                continue;
            }

            let preset = state_clone.stream_preset.load(Ordering::Relaxed);
            let (motion_q, std_q, crisp_q, allow_444) = match preset {
                1 => (
                    base_quality.max(70),
                    base_quality.saturating_add(12).min(92),
                    base_quality.saturating_add(16).min(95),
                    true,
                ),
                2 => (
                    base_quality.saturating_sub(32).max(42),
                    base_quality.saturating_sub(14).max(58),
                    base_quality.max(74),
                    false,
                ),
                _ => (
                    base_quality.saturating_sub(24).max(48),
                    base_quality,
                    base_quality.saturating_add(10).min(89),
                    true,
                ),
            };

            let full_kf = state_clone.need_keyframe.swap(false, Ordering::SeqCst);
            let fast_kf = state_clone.need_fast_keyframe.swap(false, Ordering::SeqCst);
            if full_kf || fast_kf {
                frame_seq = frame_seq.wrapping_add(1);
                let full_rect = DirtyRect {
                    x: 0,
                    y: 0,
                    w: capture.width,
                    h: capture.height,
                };
                let (kf_q, kf_subsamp, kf_acc_dct) = if full_kf {
                    refine_dirty = None;
                    state_clone
                        .last_acked_seq
                        .store(frame_seq.saturating_sub(1), Ordering::Release);
                    (crisp_q, if allow_444 { TJSAMP_444 } else { TJSAMP_420 }, allow_444)
                } else {
                    refine_dirty = Some(full_rect);
                    (motion_q, TJSAMP_420, false)
                };
                let pool_ref = pool.as_mut().expect("EncoderPool initialized");
                let kf_res = capture.with_rect_bgrx(full_rect, |bgrx| {
                    pool_ref.encode_frame(
                        frame_seq,
                        FLAG_KEYFRAME,
                        &[RectInput {
                            x: 0,
                            y: 0,
                            w: full_rect.w,
                            h: full_rect.h,
                            bgrx,
                            pitch: (full_rect.w as usize) * 4,
                            quality: kf_q,
                            subsamp: kf_subsamp,
                            accurate_dct: kf_acc_dct,
                            try_lossless_png: false,
                        }],
                    )
                });
                match kf_res {
                    Ok(kf) => {
                        let _ = state_clone.frame_tx.send(kf);
                        last_idle_sent = Instant::now();
                        next_deadline = Instant::now();
                    }
                    Err(e) => {
                        warn!("Keyframe capture error: {}. Reconnecting...", e);
                        std::thread::sleep(Duration::from_millis(500));
                        break;
                    }
                }
                continue;
            }

            let total_pixels = (capture.width as u64) * (capture.height as u64);

            match damage_res {
                Ok(mut rects) if !rects.is_empty() => {
                    if state_clone.active_clients.load(Ordering::Relaxed) == 1
                        && state_clone.has_acked_any.load(Ordering::Acquire)
                        && frame_seq.wrapping_sub(state_clone.last_acked_seq.load(Ordering::Acquire)) >= 2
                        && last_damage_at.elapsed() < Duration::from_millis(200)
                    {
                        capture.wait_for_x11_or_wake(state_clone.wake_pipe.rd, 16);
                        if let Ok(extra) = capture.poll_damage_rects() {
                            if !extra.is_empty() {
                                let raw: Vec<(u16, u16, u16, u16)> = rects
                                    .iter()
                                    .chain(extra.iter())
                                    .map(|r| (r.x, r.y, r.w, r.h))
                                    .collect();
                                let merged = merge_dirty_rects(&raw, capture.width, capture.height);
                                if !merged.is_empty() {
                                    rects = merged;
                                }
                            }
                        }
                    }

                    let dmg_gap = last_damage_at.elapsed();
                    if dmg_gap <= Duration::from_millis(50) {
                        motion_streak = motion_streak.saturating_add(1);
                    } else if dmg_gap >= Duration::from_millis(90) {
                        motion_streak = 0;
                    }
                    last_damage_at = Instant::now();
                    frame_seq = frame_seq.wrapping_add(1);
                    let dirty_sum: u64 = rects.iter().map(|r| r.area() as u64).sum();
                    let is_motion = (total_pixels > 0 && dirty_sum * 100 > total_pixels * 18)
                        || (motion_streak >= 2 && dirty_sum > 40_000);
                    let no_png_motion = is_motion || motion_streak >= 2;
                    let flags = if is_motion { FLAG_MOTION } else { 0 };

                    let enc_t0 = Instant::now();
                    let pkt_res = if rects.len() == 1 {
                        let r = rects[0];
                        let is_large = total_pixels > 0 && (r.area() as u64) * 100 > total_pixels * 35;
                        let is_small = total_pixels > 0 && (r.area() as u64) * 100 <= total_pixels * 12;
                        let try_png = should_use_lossless_png(r.w, r.h, preset, no_png_motion, quality_penalty);
                        let (q, subsamp, acc_dct) = if try_png {
                            (crisp_q, TJSAMP_444, true)
                        } else if is_large || is_motion {
                            (motion_q, TJSAMP_420, false)
                        } else if is_small && allow_444 {
                            (crisp_q, TJSAMP_444, allow_444)
                        } else {
                            (std_q, TJSAMP_420, false)
                        };
                        let eff_q = q.saturating_sub(quality_penalty).max(42);
                        if !try_png && (subsamp != TJSAMP_444 || eff_q < crisp_q || !acc_dct) {
                            refine_dirty = Some(match refine_dirty {
                                Some(prev) => prev.union(r),
                                None => r,
                            });
                        }
                        let pool_ref = pool.as_mut().expect("EncoderPool initialized");
                        capture.with_rect_bgrx(r, |bgrx| {
                            pool_ref.encode_frame(
                                frame_seq,
                                flags,
                                &[RectInput {
                                    x: r.x,
                                    y: r.y,
                                    w: r.w,
                                    h: r.h,
                                    bgrx,
                                    pitch: (r.w as usize) * 4,
                                    quality: eff_q,
                                    subsamp,
                                    accurate_dct: acc_dct,
                                    try_lossless_png: try_png,
                                }],
                            )
                        })
                    } else {
                        let count = rects.len().min(rect_scratch.len());
                        let mut grab_ok = Ok(());
                        let mut specs = Vec::with_capacity(count);
                        for (i, &r) in rects.iter().take(count).enumerate() {
                            if let Err(e) = capture.grab_rect_bgrx(r, &mut rect_scratch[i]) {
                                grab_ok = Err(e);
                                break;
                            }
                            let is_large = total_pixels > 0 && (r.area() as u64) * 100 > total_pixels * 35;
                            let is_small = total_pixels > 0 && (r.area() as u64) * 100 <= total_pixels * 12;
                            let try_png = should_use_lossless_png(r.w, r.h, preset, no_png_motion, quality_penalty);
                            let (q, subsamp, acc_dct) = if try_png {
                                (crisp_q, TJSAMP_444, true)
                            } else if is_large || is_motion {
                                (motion_q, TJSAMP_420, false)
                            } else if is_small && allow_444 {
                                (crisp_q, TJSAMP_444, allow_444)
                            } else {
                                (std_q, TJSAMP_420, false)
                            };
                            let eff_q = q.saturating_sub(quality_penalty).max(42);
                            if !try_png && (subsamp != TJSAMP_444 || eff_q < crisp_q || !acc_dct) {
                                refine_dirty = Some(match refine_dirty {
                                    Some(prev) => prev.union(r),
                                    None => r,
                                });
                            }
                            specs.push((r, eff_q, subsamp, acc_dct, try_png));
                        }
                        match grab_ok {
                            Ok(()) => {
                                let inputs: Vec<RectInput<'_>> = specs
                                    .iter()
                                    .enumerate()
                                    .map(|(i, &(r, eff_q, subsamp, acc_dct, try_png))| RectInput {
                                        x: r.x,
                                        y: r.y,
                                        w: r.w,
                                        h: r.h,
                                        bgrx: &rect_scratch[i],
                                        pitch: (r.w as usize) * 4,
                                        quality: eff_q,
                                        subsamp,
                                        accurate_dct: acc_dct,
                                        try_lossless_png: try_png,
                                    })
                                    .collect();
                                let pool_ref = pool.as_mut().expect("EncoderPool initialized");
                                pool_ref.encode_frame(frame_seq, flags, &inputs)
                            }
                            Err(e) => Err(e),
                        }
                    };
                    let enc_us = enc_t0.elapsed().as_micros() as u64;

                    match pkt_res {
                        Ok(packet) => {
                            let _ = state_clone.frame_tx.send(packet);
                            last_idle_sent = Instant::now();
                        }
                        Err(e) => {
                            warn!("Capture error: {}. Reconnecting...", e);
                            std::thread::sleep(Duration::from_millis(500));
                            break;
                        }
                    }

                    let workers_used = pool.as_ref().map(|p| p.last_workers_used()).unwrap_or(1) as u64;
                    let cpu_us = enc_us.saturating_mul(workers_used);
                    if is_motion {
                        ewma_cpu_us = if ewma_cpu_us == 0 {
                            cpu_us
                        } else {
                            (ewma_cpu_us * 3 + cpu_us) / 4
                        };
                    } else {
                        ewma_cpu_us = 0;
                    }

                    let pace_interval = if is_motion {
                        // Target <= ~35% of 1 core (2.8x summed worker CPU time) during heavy continuous motion,
                        // clamped between target FPS (16.6ms @ 60Hz) and 33ms (30 FPS smooth floor on Celerons).
                        let budget_us = (ewma_cpu_us.saturating_mul(14)) / 5;
                        let max_pace = active_interval.max(Duration::from_millis(33));
                        Duration::from_micros(budget_us).clamp(active_interval, max_pace)
                    } else {
                        active_interval
                    };

                    next_deadline += pace_interval;
                    let now = Instant::now();
                    if next_deadline > now {
                        let wait_ms = (next_deadline - now).as_millis() as i32;
                        if wait_ms > 0 {
                            std::thread::sleep(next_deadline - now);
                        }
                    } else if now.duration_since(next_deadline) > pace_interval * 2 {
                        next_deadline = now;
                    }
                }
                Ok(_) => {
                    let now = Instant::now();
                    if refine_dirty.is_some()
                        && now.duration_since(last_damage_at) >= refine_hold
                        && quality_penalty < 15
                    {
                        if let Some(raw_r) = refine_dirty.take() {
                            if let Some(r) = raw_r.clamp(capture.width, capture.height) {
                                frame_seq = frame_seq.wrapping_add(1);
                                let ref_subsamp = if allow_444 { TJSAMP_444 } else { TJSAMP_420 };
                                let try_png = preset != 2 && r.area() <= 200_000;
                                let pool_ref = pool.as_mut().expect("EncoderPool initialized");
                                if let Ok(crisp) = capture.with_rect_bgrx(r, |bgrx| {
                                    pool_ref.encode_frame(
                                        frame_seq,
                                        0,
                                        &[RectInput {
                                            x: r.x,
                                            y: r.y,
                                            w: r.w,
                                            h: r.h,
                                            bgrx,
                                            pitch: (r.w as usize) * 4,
                                            quality: crisp_q,
                                            subsamp: ref_subsamp,
                                            accurate_dct: allow_444,
                                            try_lossless_png: try_png,
                                        }],
                                    )
                                }) {
                                    let _ = state_clone.frame_tx.send(crisp);
                                    last_idle_sent = now;
                                }
                            }
                        }
                    } else if now.duration_since(last_idle_sent) >= idle_keepalive
                        && refine_dirty.is_none()
                    {
                        let _ = state_clone.cursor_tx.send(r#"{"type":"idle"}"#.to_string());
                        last_idle_sent = now;
                    }

                    if state_clone.need_keyframe.load(Ordering::Acquire) {
                        continue;
                    }
                    let timeout_ms = if let Some(_) = refine_dirty {
                        (refine_hold
                            .saturating_sub(now.duration_since(last_damage_at))
                            .as_millis() as i32)
                            .clamp(1, 180)
                    } else {
                        (idle_keepalive
                            .saturating_sub(now.duration_since(last_idle_sent))
                            .as_millis() as i32)
                            .clamp(10, 1000)
                    };
                    capture.wait_for_x11_or_wake(state_clone.wake_pipe.rd, timeout_ms);
                    next_deadline = Instant::now();
                }
                Err(e) => {
                    warn!("XDamage poll error: {}. Reconnecting...", e);
                    std::thread::sleep(Duration::from_millis(500));
                    break;
                }
            }
        }
    });

    let auth_routes = Router::new()
        .route("/api/auth/status", get(auth::auth_status))
        .route("/api/auth/login", post(auth::auth_login))
        .route("/api/auth/logout", post(auth::auth_logout))
        .with_state(auth.clone());

    let app = Router::new()
        .route("/", get(serve_index))
        .route("/favicon.svg", get(serve_favicon))
        .route("/player.js", get(serve_js))
        .route("/style.css", get(serve_css))
        .route("/api/status", get(api_status))
        .route("/api/files", get(files::list_files).delete(files::delete_file))
        .route(
            "/api/files/upload",
            post(files::upload_file).layer(DefaultBodyLimit::max(512 * 1024 * 1024)),
        )
        .route("/api/files/download", get(files::download_file))
        .route("/ws", get(ws_handler))
        .route("/ws/audio", get(ws_audio_handler))
        .with_state(state.clone())
        .merge(auth_routes)
        .layer(middleware::from_fn_with_state(auth.clone(), auth::require_auth))
        .layer(CorsLayer::permissive());

    let addr = SocketAddr::from(([0, 0, 0, 0], config.port));
    let listener = tokio::net::TcpListener::bind(addr).await?;

    info!(
        "rustx-web {} server listening on {}://0.0.0.0:{}",
        if tls_acceptor.is_some() { "HTTPS/WSS" } else { "HTTP/WS" },
        if tls_acceptor.is_some() { "https" } else { "http" },
        config.port
    );

    async fn serve_io<I>(io: TokioIo<I>, svc: Router)
    where
        I: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let hyper_svc = hyper::service::service_fn(move |req: HyperRequest<Incoming>| {
            let mut svc = svc.clone();
            async move { svc.call(req).await }
        });
        let builder = ServerBuilder::new(TokioExecutor::new());
        let _ = builder.serve_connection_with_upgrades(io, hyper_svc).await;
    }

    loop {
        let (tcp_stream, _) = match listener.accept().await {
            Ok(pair) => pair,
            Err(_) => continue,
        };
        let _ = tcp_stream.set_nodelay(true);
        let svc = app.clone();
        if let Some(ref acceptor) = tls_acceptor {
            let tls = acceptor.clone();
            tokio::spawn(async move {
                if let Ok(tls_stream) = tls.accept(tcp_stream).await {
                    serve_io(TokioIo::new(tls_stream), svc).await;
                }
            });
        } else {
            tokio::spawn(async move {
                serve_io(TokioIo::new(tcp_stream), svc).await;
            });
        }
    }
}

async fn serve_index() -> Html<&'static str> {
    Html(include_str!("../../web-client/index.html"))
}

async fn serve_favicon() -> Response {
    (
        [("content-type", "image/svg+xml")],
        include_str!("../../web-client/favicon.svg"),
    )
        .into_response()
}

async fn serve_js() -> Response {
    (
        [("content-type", "application/javascript")],
        include_str!("../../web-client/player.js"),
    )
        .into_response()
}

async fn serve_css() -> Response {
    (
        [("content-type", "text/css")],
        include_str!("../../web-client/style.css"),
    )
        .into_response()
}

#[derive(Serialize)]
struct StatusResponse {
    status: &'static str,
    width: u16,
    height: u16,
    fps: u64,
    display: String,
    auth_enabled: bool,
    preset: &'static str,
}

async fn api_status(State(state): State<Arc<AppState>>) -> Json<StatusResponse> {
    Json(StatusResponse {
        status: "running",
        width: state.width.load(Ordering::Relaxed),
        height: state.height.load(Ordering::Relaxed),
        fps: state.config.fps,
        display: state.config.display.clone(),
        auth_enabled: state.auth.enabled(),
        preset: preset_name(state.stream_preset.load(Ordering::Relaxed)),
    })
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    ws.on_upgrade(|socket| handle_ws(socket, state))
}

async fn ws_audio_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    ws.on_upgrade(|socket| handle_audio_ws(socket, state))
}

async fn handle_audio_ws(socket: WebSocket, state: Arc<AppState>) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = state.audio_tx.subscribe();

    let mut send_task = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(pkt) => {
                    if sender.send(Message::Binary(pkt)).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    let mut recv_task = tokio::spawn(async move {
        while let Some(Ok(msg)) = receiver.next().await {
            if matches!(msg, Message::Close(_)) {
                break;
            }
        }
    });

    tokio::select! {
        _ = (&mut send_task) => recv_task.abort(),
        _ = (&mut recv_task) => send_task.abort(),
    };
}

#[inline]
fn extract_v2_frame_header(pkt: &[u8]) -> Option<(u32, u8)> {
    if pkt.len() >= 8 && pkt[0] == FRAME_MAGIC_HI && pkt[1] == FRAME_MAGIC_LO {
        let fid = u32::from_be_bytes([pkt[2], pkt[3], pkt[4], pkt[5]]);
        Some((fid, pkt[6]))
    } else {
        None
    }
}

struct ClientGuard(Arc<AppState>);

impl ClientGuard {
    fn new(state: Arc<AppState>) -> Self {
        state.active_clients.fetch_add(1, Ordering::AcqRel);
        Self(state)
    }
}

impl Drop for ClientGuard {
    fn drop(&mut self) {
        if self.0.active_clients.fetch_sub(1, Ordering::AcqRel) <= 1 {
            self.0.has_acked_any.store(false, Ordering::Release);
        }
    }
}

async fn handle_ws(socket: WebSocket, state: Arc<AppState>) {
    info!("New browser client connected to stream");
    let _client_guard = ClientGuard::new(state.clone());
    state.input.reset_state();
    state.need_keyframe.store(true, Ordering::SeqCst);
    state.wake_capture();

    let (mut sender, mut receiver) = socket.split();

    let init_msg = serde_json::json!({
        "type": "init",
        "width": state.width.load(Ordering::Relaxed),
        "height": state.height.load(Ordering::Relaxed),
        "fps": state.config.fps,
        "preset": preset_name(state.stream_preset.load(Ordering::Relaxed)),
        "auth_enabled": state.auth.enabled(),
    });
    if let Ok(msg_str) = serde_json::to_string(&init_msg) {
        let _ = sender.send(Message::Text(msg_str.into())).await;
    }

    let acked_id = Arc::new(AtomicU32::new(0));
    let has_acked = Arc::new(AtomicBool::new(false));
    let ack_notify = Arc::new(Notify::new());

    let mut frame_rx = state.frame_tx.subscribe();
    let mut cursor_rx = state.cursor_tx.subscribe();
    let state_for_send = state.clone();
    let acked_send = acked_id.clone();
    let has_acked_send = has_acked.clone();
    let ack_notify_send = ack_notify.clone();

    let mut send_task = tokio::spawn(async move {
        let mut last_sent_id: u32 = 0;
        let mut sent_any = false;

        loop {
            tokio::select! {
                res = frame_rx.recv() => match res {
                    Ok(frame_bytes) => {
                        let hdr = extract_v2_frame_header(&frame_bytes);
                        let is_kf = hdr.is_some_and(|(_, fl)| (fl & FLAG_KEYFRAME) != 0);

                        if !is_kf && sent_any && has_acked_send.load(Ordering::Acquire) {
                            let w0 = Instant::now();
                            let deadline = w0 + Duration::from_millis(45);
                            while last_sent_id.wrapping_sub(acked_send.load(Ordering::Acquire)) >= 2 {
                                let now = Instant::now();
                                if now >= deadline {
                                    break;
                                }
                                let _ = tokio::time::timeout(deadline - now, ack_notify_send.notified()).await;
                            }
                            if w0.elapsed() > Duration::from_millis(40) {
                                state_for_send.lag_events.fetch_add(1, Ordering::Relaxed);
                            }
                        }

                        let t0 = Instant::now();
                        if sender.send(Message::Binary(frame_bytes)).await.is_err() {
                            break;
                        }
                        if let Some((fid, _)) = hdr {
                            last_sent_id = fid;
                            sent_any = true;
                        }
                        if t0.elapsed() > Duration::from_millis(80) {
                            state_for_send.lag_events.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        state_for_send.lag_events.fetch_add(1, Ordering::Relaxed);
                        state_for_send.need_fast_keyframe.store(true, Ordering::SeqCst);
                        state_for_send.wake_capture();
                        continue;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                res = cursor_rx.recv() => match res {
                    Ok(cursor_msg) => {
                        if sender.send(Message::Text(cursor_msg.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    });

    let input = state.input.clone();
    let clipboard = state.clipboard.clone();
    let state_for_recv = state.clone();
    let mut recv_task = tokio::spawn(async move {
        while let Some(Ok(msg)) = receiver.next().await {
            match msg {
                Message::Binary(data) => {
                    if data.len() == 5 && data[0] == 1 {
                        let x = u16::from_be_bytes([data[1], data[2]]).min(i16::MAX as u16) as i16;
                        let y = u16::from_be_bytes([data[3], data[4]]).min(i16::MAX as u16) as i16;
                        input.handle_mouse_move(x, y);
                    } else if data.len() == 3 && data[0] == 2 {
                        input.handle_mouse_button(data[1], data[2] != 0);
                    } else if data.len() == 3 && data[0] == 3 {
                        input.handle_key(data[1], data[2] != 0);
                    } else if data.len() == 2 && data[0] == 4 {
                        input.handle_wheel(data[1]);
                    } else if data.len() == 5 && data[0] == 5 {
                        let fid = u32::from_be_bytes([data[1], data[2], data[3], data[4]]);
                        let prev = acked_id.load(Ordering::Acquire);
                        if fid > prev || prev.wrapping_sub(fid) > 0x7fff_ffff {
                            acked_id.store(fid, Ordering::Release);
                            has_acked.store(true, Ordering::Release);
                            ack_notify.notify_one();
                        }
                        let g_prev = state_for_recv.last_acked_seq.load(Ordering::Acquire);
                        if fid > g_prev || g_prev.wrapping_sub(fid) > 0x7fff_ffff {
                            state_for_recv.last_acked_seq.store(fid, Ordering::Release);
                            state_for_recv.has_acked_any.store(true, Ordering::Release);
                            state_for_recv.wake_capture();
                        }
                    }
                }
                Message::Text(text) => {
                    if let Ok(event) = serde_json::from_str::<ClientInputMessage>(&text) {
                        match event {
                            ClientInputMessage::MouseMove { x, y } => {
                                input.handle_mouse_move(x, y);
                            }
                            ClientInputMessage::MouseButton { button, down } => {
                                input.handle_mouse_button(button, down);
                            }
                            ClientInputMessage::Key { keycode, down } => {
                                input.handle_key(keycode, down);
                            }
                            ClientInputMessage::Gamepad { axes, buttons } => {
                                input.handle_gamepad(&axes, &buttons);
                            }
                            ClientInputMessage::Paste { text } => {
                                input.handle_paste(&text);
                            }
                            ClientInputMessage::ClipboardSet { text } => {
                                clipboard.set_text(text);
                            }
                            ClientInputMessage::Resize { width, height } => {
                                let disp = state_for_recv.config.display.clone();
                                tokio::task::spawn_blocking(move || {
                                    if let Err(e) = apply_xrandr_resize(&disp, width, height) {
                                        warn!("Live XRandR resize {}x{} skipped: {}", width, height, e);
                                    }
                                });
                            }
                            ClientInputMessage::SetQuality { preset } => {
                                let code = match preset.as_str() {
                                    "crisp" => 1,
                                    "fast" => 2,
                                    _ => 0,
                                };
                                state_for_recv.stream_preset.store(code, Ordering::Relaxed);
                                state_for_recv.need_keyframe.store(true, Ordering::SeqCst);
                                state_for_recv.wake_capture();
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    });

    tokio::select! {
        _ = (&mut send_task) => recv_task.abort(),
        _ = (&mut recv_task) => send_task.abort(),
    };

    state.input.reset_state();
    info!("Browser client disconnected");
}
