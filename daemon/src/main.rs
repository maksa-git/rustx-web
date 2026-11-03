mod h264;
mod input;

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
use futures_util::{SinkExt, StreamExt};
use h264::H264EncoderStream;
use input::InputManager;
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
use tokio::sync::broadcast;
use tower_http::cors::CorsLayer;
use tracing::info;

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
            quality: 75,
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
                        if let Ok(f) = val.parse() {
                            config.fps = f;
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
    pub frame_tx: broadcast::Sender<Arc<Vec<u8>>>,
    pub width: AtomicU16,
    pub height: AtomicU16,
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
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter("info,headless_gaming_daemon=debug")
        .init();

    info!("Starting headless-gaming streaming daemon with Hardware GPU Encoding...");
    let config = load_config();

    let input = Arc::new(InputManager::new(&config.display));
    let (frame_tx, _) = broadcast::channel::<Arc<Vec<u8>>>(32);

    let width = 1920;
    let height = 1080;
    let fps = config.fps.max(30).min(144);

    let state = Arc::new(AppState {
        config: config.clone(),
        input,
        frame_tx: frame_tx.clone(),
        width: AtomicU16::new(width),
        height: AtomicU16::new(height),
    });

    // Start hardware H.264 video encoder stream
    let _encoder = H264EncoderStream::start(
        config.display.clone(),
        width,
        height,
        fps,
        frame_tx.clone(),
    )?;

    // Build the Axum router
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
    codec: &'static str,
    display: String,
}

async fn api_status(State(state): State<Arc<AppState>>) -> Json<StatusResponse> {
    Json(StatusResponse {
        status: "running",
        width: state.width.load(Ordering::Relaxed),
        height: state.height.load(Ordering::Relaxed),
        fps: state.config.fps,
        codec: "h264_hardware",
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
    info!("New browser client connected to GPU H.264 stream");

    let (mut sender, mut receiver) = socket.split();

    // Send initial configuration handshake
    let init_msg = serde_json::json!({
        "type": "init",
        "width": state.width.load(Ordering::Relaxed),
        "height": state.height.load(Ordering::Relaxed),
        "fps": state.config.fps,
        "codec": "h264"
    });
    if let Ok(msg_str) = serde_json::to_string(&init_msg) {
        let _ = sender.send(Message::Text(msg_str.into())).await;
    }

    let mut frame_rx = state.frame_tx.subscribe();

    // Outgoing video frame streaming task
    let mut send_task = tokio::spawn(async move {
        while let Ok(frame_data) = frame_rx.recv().await {
            if sender
                .send(Message::Binary((*frame_data).clone().into()))
                .await
                .is_err()
            {
                break;
            }
        }
    });

    // Incoming input events task (mouse, keyboard, gamepad)
    let input = state.input.clone();
    let mut recv_task = tokio::spawn(async move {
        while let Some(Ok(msg)) = receiver.next().await {
            if let Message::Text(text) = msg {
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
                    }
                }
            }
        }
    });

    // If either task finishes, terminate connection cleanly
    tokio::select! {
        _ = (&mut send_task) => recv_task.abort(),
        _ = (&mut recv_task) => send_task.abort(),
    };

    info!("Browser client disconnected");
}
