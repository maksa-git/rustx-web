mod capture;
mod input;
mod turbo;

use anyhow::Result;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    response::{Html, IntoResponse, Response},
    routing::get,
    Json, Router,
};
use bytes::Bytes;
use capture::ScreenCapture;
use futures_util::{SinkExt, StreamExt};
use input::InputManager;
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use tower_http::cors::CorsLayer;
use tracing::{info, warn};

#[derive(Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub display: String,
    pub port: u16,
    pub fps: u64,
    pub quality: u8,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            display: ":0".to_string(),
            port: 8080,
            fps: 60,
            quality: 78, // High crisp quality: zero ringing on fonts, fast decode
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
    pub frame_tx: broadcast::Sender<Bytes>,
    pub cursor_tx: broadcast::Sender<String>,
    pub need_keyframe: AtomicBool,
    pub width: AtomicU16,
    pub height: AtomicU16,
    pub lag_events: AtomicU64,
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
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter("info,rustx_web_daemon=debug")
        .init();

    info!("Starting rustx-web streaming daemon (Zero-Copy TurboJPEG)...");
    let config = load_config();

    let input = Arc::new(InputManager::new(&config.display));
    // Broadcast channel (small buffer so slow WiFi clients never build up latency)
    let (frame_tx, _) = broadcast::channel::<Bytes>(8);
    let (cursor_tx, _) = broadcast::channel::<String>(8);

    let state = Arc::new(AppState {
        config: config.clone(),
        input,
        frame_tx: frame_tx.clone(),
        cursor_tx: cursor_tx.clone(),
        need_keyframe: AtomicBool::new(true),
        width: AtomicU16::new(1920),
        height: AtomicU16::new(1080),
        lag_events: AtomicU64::new(0),
    });

    // Spawn 2-gear XDamage + dirty-rect TurboJPEG capture loop
    let state_clone = state.clone();
    let target_display = config.display.clone();
    let fps = config.fps.clamp(15, 60);
    let base_quality = config.quality.clamp(40, 95);
    let motion_quality = base_quality.saturating_sub(16).max(50);
    let crisp_quality = base_quality.saturating_add(8).min(88);
    let active_interval = Duration::from_micros(1_000_000 / fps);
    let idle_hold = Duration::from_millis(300);
    let idle_keepalive = Duration::from_millis(1000); // Exact 1.0 FPS when idle

    std::thread::spawn(move || {
        loop {
            info!("Connecting to X11 on {}...", target_display);
            let capture = match ScreenCapture::new(&target_display) {
                Ok(c) => c,
                Err(e) => {
                    warn!("Waiting for X11 on {} ({}). Retrying in 1s...", target_display, e);
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
            };

            state_clone.width.store(capture.width, Ordering::Relaxed);
            state_clone.height.store(capture.height, Ordering::Relaxed);
            let total_pixels = (capture.width as u32) * (capture.height as u32);
            info!(
                "Screen capture ACTIVE on {} at {}x{} (2-Gear: {} FPS active / 1 FPS idle, quality {})",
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
                // 0-client power save: sleep at 0.0% CPU when no browser is connected
                if state_clone.frame_tx.receiver_count() == 0 {
                    let _ = capture.poll_damage();
                    quality_penalty = 0;
                    last_lag_seen = state_clone.lag_events.load(Ordering::Relaxed);
                    std::thread::sleep(Duration::from_millis(100));
                    next_deadline = Instant::now();
                    continue;
                }

                // Adapt JPEG quality downward when slow Wi-Fi / client send stalls or lags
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

                // Poll XFixes cursor (~20 Hz in active mode, ~25 Hz in idle)
                if tick % 3 == 0 {
                    if let Some(css) = capture.poll_cursor_css(&mut last_cursor_serial) {
                        if css != last_cursor_css {
                            last_cursor_css = css;
                            let msg = format!(r#"{{"type":"cursor","cursor":"{}"}}"#, css);
                            let _ = state_clone.cursor_tx.send(msg);
                        }
                    }
                }

                // New browser client needs an immediate full-screen keyframe
                if state_clone.need_keyframe.swap(false, Ordering::SeqCst) {
                    let _ = capture.poll_damage();
                    match capture.capture_full(crisp_quality) {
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

                // Check XDamage for changed screen region (zero bytes copied if idle!)
                match capture.poll_damage() {
                    Ok(Some((x, y, w, h))) => {
                        last_damage_at = Instant::now();
                        let rect_pixels = (w as u32) * (h as u32);
                        let is_large = rect_pixels * 100 > total_pixels * 35;
                        let q = if is_large {
                            needs_crisp_refine = true;
                            motion_quality
                        } else {
                            base_quality
                        };

                        let eff_q = q.saturating_sub(quality_penalty).max(42);
                        match capture.capture_rect(x, y, w, h, eff_q) {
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

                        // Deadline-paced active gear (pinned smooth FPS, zero drift)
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
                            // Still in active hold window: stay responsive at target FPS
                            next_deadline += active_interval;
                            if next_deadline > now {
                                std::thread::sleep(next_deadline - now);
                            } else {
                                next_deadline = now;
                            }
                        } else {
                            // Idle gear: send one crisp refinement frame if motion was downscaled
                            // and the link isn't throttled, then 1.0 FPS zero-bandwidth heartbeat
                            if needs_crisp_refine && quality_penalty < 15 {
                                if let Ok(crisp) = capture.capture_full(crisp_quality) {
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
        }
    });

    // Build Axum router
    let app = Router::new()
        .route("/", get(serve_index))
        .route("/player.js", get(serve_js))
        .route("/style.css", get(serve_css))
        .route("/api/status", get(api_status))
        .route("/ws", get(ws_handler))
        .layer(CorsLayer::permissive())
        .with_state(state.clone());

    let addr = SocketAddr::from(([0, 0, 0, 0], config.port));
    info!("rustx-web server listening on http://0.0.0.0:{}", config.port);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}

async fn serve_index() -> Html<&'static str> {
    Html(include_str!("../../web-client/index.html"))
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
}

async fn api_status(State(state): State<Arc<AppState>>) -> Json<StatusResponse> {
    Json(StatusResponse {
        status: "running",
        width: state.width.load(Ordering::Relaxed),
        height: state.height.load(Ordering::Relaxed),
        fps: state.config.fps,
        display: state.config.display.clone(),
    })
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    ws.on_upgrade(|socket| handle_ws(socket, state))
}

async fn handle_ws(socket: WebSocket, state: Arc<AppState>) {
    info!("New browser client connected to stream");
    state.input.reset_state();
    state.need_keyframe.store(true, Ordering::SeqCst);

    let (mut sender, mut receiver) = socket.split();

    // Send initial configuration handshake
    let init_msg = serde_json::json!({
        "type": "init",
        "width": state.width.load(Ordering::Relaxed),
        "height": state.height.load(Ordering::Relaxed),
        "fps": state.config.fps
    });
    if let Ok(msg_str) = serde_json::to_string(&init_msg) {
        let _ = sender.send(Message::Text(msg_str.into())).await;
    }

    let mut frame_rx = state.frame_tx.subscribe();
    let mut cursor_rx = state.cursor_tx.subscribe();
    let state_for_send = state.clone();

    // Outgoing video frame + live cursor streaming task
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

    // Incoming input events task (compact binary mouse/key + JSON fallback for paste/gamepad)
    let input = state.input.clone();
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
