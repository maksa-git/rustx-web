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
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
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
            quality: 65, // Sweet-spot: sharp text, low latency, ~40KB per frame
        }
    }
}

fn load_config() -> AppConfig {
    let mut config = AppConfig::default();
    if let Ok(contents) = fs::read_to_string("/etc/headless-gaming/headless.conf") {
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
    pub width: AtomicU16,
    pub height: AtomicU16,
    pub active_until_ms: AtomicU64,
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
        .with_env_filter("info,headless_gaming_daemon=debug")
        .init();

    info!("Starting lightweight headless-gaming streaming daemon (Zero-Copy TurboJPEG)...");
    let config = load_config();

    let input = Arc::new(InputManager::new(&config.display));
    // Small broadcast buffer to prevent latency accumulation / lag buildup
    let (frame_tx, _) = broadcast::channel::<Bytes>(2);

    let state = Arc::new(AppState {
        config: config.clone(),
        input,
        frame_tx: frame_tx.clone(),
        width: AtomicU16::new(1920),
        height: AtomicU16::new(1080),
        active_until_ms: AtomicU64::new(0),
    });

    // Spawn non-blocking TurboJPEG screen capture loop
    let state_clone = state.clone();
    let target_display = config.display.clone();
    let fps = config.fps.max(30).min(60);
    let quality = config.quality;
    let active_interval = Duration::from_millis(1000 / fps);
    let idle_interval = Duration::from_millis(66); // Relaxed 15 FPS polling when idle to save CPU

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
            info!(
                "Screen capture ACTIVE on {} at {}x{} ({} FPS capped, mid-quality {})",
                target_display, capture.width, capture.height, fps, quality
            );

            loop {
                let start = Instant::now();
                let was_dirty = match capture.capture_jpeg(quality) {
                    Ok(Some(jpeg_bytes)) => {
                        let _ = state_clone.frame_tx.send(jpeg_bytes);
                        true
                    }
                    Ok(None) => false,
                    Err(e) => {
                        warn!("Frame capture error: {}. Reconnecting...", e);
                        std::thread::sleep(Duration::from_millis(500));
                        break;
                    }
                };

                let now_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                let is_active = was_dirty || (now_ms < state_clone.active_until_ms.load(Ordering::Relaxed));
                let target_interval = if is_active { active_interval } else { idle_interval };

                let elapsed = start.elapsed();
                if elapsed < target_interval {
                    std::thread::sleep(target_interval - elapsed);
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
    info!("headless-gaming server listening on http://0.0.0.0:{}", config.port);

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

    // Outgoing video frame streaming task (zero-copy Bytes transmission)
    let mut send_task = tokio::spawn(async move {
        loop {
            match frame_rx.recv().await {
                Ok(frame_bytes) => {
                    if sender
                        .send(Message::Binary(frame_bytes))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    // Frame dropped due to client network buffer: continue streaming latest
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => {
                    break;
                }
            }
        }
    });

    // Incoming input events task (mouse, keyboard, gamepad)
    let input = state.input.clone();
    let state_for_input = state.clone();
    let mut recv_task = tokio::spawn(async move {
        while let Some(Ok(msg)) = receiver.next().await {
            if let Message::Text(text) = msg {
                if let Ok(event) = serde_json::from_str::<ClientInputMessage>(&text) {
                    // Touch active timestamp to burst capture to 60 FPS on user interaction
                    let now_ms = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as u64;
                    state_for_input.active_until_ms.store(now_ms + 1200, Ordering::Relaxed);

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
        }
    });

    tokio::select! {
        _ = (&mut send_task) => recv_task.abort(),
        _ = (&mut recv_task) => send_task.abort(),
    };

    state.input.reset_state();
    info!("Browser client disconnected");
}
