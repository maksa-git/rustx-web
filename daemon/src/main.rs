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
use capture::{apply_xrandr_resize, ScreenCapture};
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
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use tower::Service;
use tower_http::cors::CorsLayer;
use tracing::{info, warn};
use turbo::{TJSAMP_420, TJSAMP_444};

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
    if let Ok(contents) = fs::read_to_string("/etc/rustx-web/config.conf") {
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
                            config.fps = f.min(60);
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
    pub width: AtomicU16,
    pub height: AtomicU16,
    pub lag_events: AtomicU64,
    pub stream_preset: AtomicU8, // 0=Balanced, 1=Crisp, 2=Fast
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

    let (frame_tx, _) = broadcast::channel::<Bytes>(8);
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
        width: AtomicU16::new(1920),
        height: AtomicU16::new(1080),
        lag_events: AtomicU64::new(0),
        stream_preset: AtomicU8::new(0),
    });

    // Spawn 2-gear XDamage + dirty-rect TurboJPEG capture loop
    let state_clone = state.clone();
    let target_display = config.display.clone();
    let fps = config.fps.clamp(15, 60);
    let base_quality = config.quality.clamp(40, 95);
    let active_interval = Duration::from_micros(1_000_000 / fps);
    let idle_hold = Duration::from_millis(300);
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

        state_clone.width.store(capture.width, Ordering::Relaxed);
        state_clone.height.store(capture.height, Ordering::Relaxed);
        info!(
            "Screen capture ACTIVE on {} at {}x{} ({} FPS active / 1 FPS idle, quality {})",
            target_display, capture.width, capture.height, fps, base_quality
        );

        let mut last_cursor_serial: u32 = 0;
        let mut last_cursor_css: &str = "default";
        let mut last_damage_at = Instant::now();
        let mut last_idle_sent = Instant::now();
        let mut needs_crisp_refine = false;
        let mut next_deadline = Instant::now();
        let mut tick: u64 = 0;
        let mut last_lag_seen: u64 = state_clone.lag_events.load(Ordering::Relaxed);
        let mut quality_penalty: u8 = 0;
        let mut last_lag_time = Instant::now();

        loop {
            if state_clone.frame_tx.receiver_count() == 0 {
                let _ = capture.poll_damage();
                let _ = capture.check_screen_resize(true);
                state_clone.width.store(capture.width, Ordering::Relaxed);
                state_clone.height.store(capture.height, Ordering::Relaxed);
                quality_penalty = 0;
                last_lag_seen = state_clone.lag_events.load(Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(100));
                next_deadline = Instant::now();
                continue;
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

            if tick % 3 == 0 {
                if let Some(css) = capture.poll_cursor_css(&mut last_cursor_serial) {
                    if css != last_cursor_css {
                        last_cursor_css = css;
                        let msg = format!(r#"{{"type":"cursor","cursor":"{}"}}"#, css);
                        let _ = state_clone.cursor_tx.send(msg);
                    }
                }
            }

            let preset = state_clone.stream_preset.load(Ordering::Relaxed);
            let (motion_q, std_q, crisp_q, allow_444) = match preset {
                1 => (
                    base_quality.max(76),
                    base_quality.saturating_add(12).min(92),
                    base_quality.saturating_add(16).min(95),
                    true,
                ),
                2 => (
                    base_quality.saturating_sub(28).max(46),
                    base_quality.saturating_sub(14).max(58),
                    base_quality.max(74),
                    false,
                ),
                _ => (
                    base_quality.saturating_sub(16).max(50),
                    base_quality,
                    base_quality.saturating_add(10).min(89),
                    true,
                ),
            };

            if state_clone.need_keyframe.swap(false, Ordering::SeqCst) {
                let _ = capture.poll_damage();
                let kf_subsamp = if allow_444 { TJSAMP_444 } else { TJSAMP_420 };
                match capture.capture_full(crisp_q, kf_subsamp) {
                    Ok(kf) => {
                        let _ = state_clone.frame_tx.send(kf);
                        last_idle_sent = Instant::now();
                        needs_crisp_refine = false;
                    }
                    Err(e) => {
                        warn!("Keyframe capture error: {}. Reconnecting...", e);
                        std::thread::sleep(Duration::from_millis(500));
                        break;
                    }
                }
            }

            let total_pixels = (capture.width as u32) * (capture.height as u32);
            let damage_res = capture.poll_damage();

            if let Ok(Some((nw, nh))) = capture.check_screen_resize(tick % 15 == 0) {
                state_clone.width.store(nw, Ordering::Relaxed);
                state_clone.height.store(nh, Ordering::Relaxed);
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

            match damage_res {
                Ok(Some((x, y, w, h))) => {
                    last_damage_at = Instant::now();
                    let rect_pixels = (w as u32) * (h as u32);
                    let is_large = rect_pixels * 100 > total_pixels * 35;
                    let is_small = rect_pixels * 100 <= total_pixels * 12;

                    let (q, subsamp) = if is_large {
                        needs_crisp_refine = true;
                        (motion_q, TJSAMP_420)
                    } else if is_small && allow_444 {
                        (crisp_q, TJSAMP_444)
                    } else {
                        (std_q, TJSAMP_420)
                    };

                    let eff_q = q.saturating_sub(quality_penalty).max(42);
                    match capture.capture_rect(x, y, w, h, eff_q, subsamp) {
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

                    next_deadline += active_interval;
                    let now = Instant::now();
                    if next_deadline > now {
                        std::thread::sleep(next_deadline - now);
                    } else if now.duration_since(next_deadline) > active_interval * 2 {
                        next_deadline = now;
                    }
                }
                Ok(None) => {
                    let now = Instant::now();
                    if now.duration_since(last_damage_at) < idle_hold {
                        next_deadline += active_interval;
                        if next_deadline > now {
                            std::thread::sleep(next_deadline - now);
                        } else {
                            next_deadline = now;
                        }
                    } else {
                        if needs_crisp_refine && quality_penalty < 15 {
                            let ref_subsamp = if allow_444 { TJSAMP_444 } else { TJSAMP_420 };
                            if let Ok(crisp) = capture.capture_full(crisp_q, ref_subsamp) {
                                let _ = state_clone.frame_tx.send(crisp);
                                last_idle_sent = now;
                            }
                            needs_crisp_refine = false;
                        } else if now.duration_since(last_idle_sent) >= idle_keepalive {
                            let _ = state_clone.cursor_tx.send(r#"{"type":"idle"}"#.to_string());
                            last_idle_sent = now;
                        }
                        std::thread::sleep(Duration::from_millis(40));
                        next_deadline = Instant::now();
                    }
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

    if let Some(acceptor) = tls_acceptor {
        info!("rustx-web HTTPS/WSS server listening on https://0.0.0.0:{}", config.port);
        loop {
            let (tcp_stream, _) = match listener.accept().await {
                Ok(pair) => pair,
                Err(_) => continue,
            };
            let tls = acceptor.clone();
            let svc = app.clone();
            tokio::spawn(async move {
                let Ok(tls_stream) = tls.accept(tcp_stream).await else {
                    return;
                };
                let io = TokioIo::new(tls_stream);
                let hyper_svc = hyper::service::service_fn(move |req: HyperRequest<Incoming>| {
                    let mut svc = svc.clone();
                    async move { svc.call(req).await }
                });
                let builder = ServerBuilder::new(TokioExecutor::new());
                let _ = builder.serve_connection_with_upgrades(io, hyper_svc).await;
            });
        }
    } else {
        info!("rustx-web HTTP/WS server listening on http://0.0.0.0:{}", config.port);
        axum::serve(listener, app).await?;
    }

    Ok(())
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

async fn handle_ws(socket: WebSocket, state: Arc<AppState>) {
    info!("New browser client connected to stream");
    state.input.reset_state();
    state.need_keyframe.store(true, Ordering::SeqCst);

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

    let mut frame_rx = state.frame_tx.subscribe();
    let mut cursor_rx = state.cursor_tx.subscribe();
    let state_for_send = state.clone();

    let mut send_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                res = frame_rx.recv() => match res {
                    Ok(frame_bytes) => {
                        let t0 = Instant::now();
                        if sender.send(Message::Binary(frame_bytes)).await.is_err() {
                            break;
                        }
                        if t0.elapsed() > Duration::from_millis(80) {
                            state_for_send.lag_events.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        state_for_send.lag_events.fetch_add(1, Ordering::Relaxed);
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
