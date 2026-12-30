mod audio;
mod auth;
mod capture;
mod clipboard;
mod files;
mod input;
mod portal;
mod turbo;

use anyhow::{bail, Context, Result};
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
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder as ServerBuilder;
use input::InputManager;
use serde::{Deserialize, Serialize};
use std::ffi::CString;
use std::fs;
use std::net::SocketAddr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tokio::io::unix::AsyncFd;
use tokio::sync::{broadcast, watch, Notify, Semaphore};
use tower::Service;
use tracing::{info, warn};
use turbo::{
    should_use_lossless_png, EncoderPool, RectInput, FLAG_KEYFRAME, FLAG_MOTION, FRAME_MAGIC_HI,
    FRAME_MAGIC_LO, TJSAMP_420, TJSAMP_444,
};

#[derive(Clone)]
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
    pub portal_hosts: String,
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
            portal_hosts: String::new(),
        }
    }
}

const SERVICE_CONFIG_PATH: &str = "/var/lib/rustx-web/config.conf";
const LEGACY_CONFIG_PATH: &str = "/etc/rustx-web/config.conf";

fn resolve_default_config_path(service: &std::path::Path, legacy: &std::path::Path) -> PathBuf {
    if fs::symlink_metadata(service).is_ok_and(|m| m.file_type().is_file()) {
        service.to_path_buf()
    } else {
        legacy.to_path_buf()
    }
}

fn config_path() -> PathBuf {
    std::env::var("RUSTX_CONFIG")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            resolve_default_config_path(
                std::path::Path::new(SERVICE_CONFIG_PATH),
                std::path::Path::new(LEGACY_CONFIG_PATH),
            )
        })
}

fn strip_outer_quotes(s: &str) -> &str {
    let s = s.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn parse_jpeg_quality(contents: &str) -> Option<u8> {
    contents
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let (k, v) = line.split_once('=')?;
            if k.trim() != "JPEG_QUALITY" {
                return None;
            }
            strip_outer_quotes(v)
                .parse::<u32>()
                .ok()
                .map(|q| q.clamp(40, 95) as u8)
        })
        .last()
}

fn quality_tiers(base_quality: u8, preset: u8) -> (u8, u8, u8, bool) {
    let base = base_quality.clamp(40, 95);
    match preset {
        // Crisp (default): honor full 40..=95 JPEG_QUALITY slider without a 70 floor
        // (previous base.max(70) overrode low slider values and inverted motion_q > std_q).
        1 => (
            base,
            base.saturating_add(12).min(95),
            base.saturating_add(16).min(95),
            true,
        ),
        2 => (
            base.saturating_sub(32).max(40),
            base.saturating_sub(14).max(50),
            base.max(64),
            false,
        ),
        _ => (
            base.saturating_sub(24).max(40),
            base,
            base.saturating_add(10).min(95),
            true,
        ),
    }
}

fn reload_quality_from_path(path: &Path, base_quality: &AtomicU8) -> Option<(u8, u8)> {
    let contents = fs::read_to_string(path).ok()?;
    let new_q = parse_jpeg_quality(&contents)?;
    let old_q = base_quality.load(Ordering::Relaxed);
    if new_q != old_q {
        base_quality.store(new_q, Ordering::Relaxed);
        Some((old_q, new_q))
    } else {
        None
    }
}

fn read_theme_seed_from_settings(settings_path: &Path) -> u32 {
    if let Ok(contents) = fs::read_to_string(settings_path) {
        let mut accent_idx = 0usize;
        let mut seed_hex = None;
        for line in contents.lines() {
            let line = line.trim();
            if let Some(v) = line.strip_prefix("THEME_SEED=") {
                seed_hex = rustx_common::theme::parse_seed_hex(v);
            } else if let Some(v) = line.strip_prefix("ACCENT=") {
                if let Ok(idx) = v.trim().parse::<usize>() {
                    accent_idx = idx;
                }
            }
        }
        if accent_idx > 0 {
            return rustx_common::theme::accent_by_idx(accent_idx).seed;
        }
        if let Some(seed) = seed_hex {
            return seed;
        }
    }
    rustx_common::theme::load_saved_theme_seed().unwrap_or(0x7BA3FF)
}

async fn apply_theme_if_changed(settings_path: &Path, state: &AppState) {
    let p = settings_path.to_path_buf();
    let Ok(new_seed) = tokio::task::spawn_blocking(move || read_theme_seed_from_settings(&p)).await
    else {
        return;
    };
    let old_seed = state.theme_seed.load(Ordering::Relaxed);
    if new_seed != old_seed {
        state.theme_seed.store(new_seed, Ordering::Relaxed);
        let _ = state.theme_tx.send(new_seed);
        info!(
            "Live portal theme synced: #{:06x} -> #{:06x}",
            old_seed, new_seed
        );
    }
}

async fn read_file_meta(path: PathBuf) -> Option<(Option<SystemTime>, u64)> {
    tokio::task::spawn_blocking(move || {
        fs::metadata(&path)
            .ok()
            .map(|m| (m.modified().ok(), m.len()))
    })
    .await
    .ok()
    .flatten()
}

fn spawn_theme_watcher(
    settings_path: PathBuf,
    state: Arc<AppState>,
) -> tokio::task::JoinHandle<()> {
    let parent = settings_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let target_name = settings_path
        .file_name()
        .map(|name| name.as_bytes().to_vec());

    tokio::spawn(async move {
        if let Some(target_name) = target_name {
            if parent.is_dir() {
                if let Ok(owned_fd) = open_parent_inotify(&parent) {
                    // SAFETY: `owned_fd` owns a valid non-blocking inotify fd owned by `AsyncFd`.
                    if let Ok(async_fd) = unsafe { AsyncFd::register(owned_fd) } {
                        apply_theme_if_changed(&settings_path, &state).await;
                        let mut buf = [0u8; 4096];
                        loop {
                            let Ok(mut guard) = async_fd.readable().await else {
                                break;
                            };
                            let mut matched = false;
                            loop {
                                match guard
                                    .try_io(|inner| read_inotify_once(inner.as_raw_fd(), &mut buf))
                                {
                                    Ok(Ok(0)) => break,
                                    Ok(Ok(n)) => {
                                        if inotify_buf_matches(&buf[..n], &target_name) {
                                            matched = true;
                                        }
                                    }
                                    Ok(Err(_)) => break,
                                    Err(_would_block) => break,
                                }
                            }
                            if matched {
                                apply_theme_if_changed(&settings_path, &state).await;
                            }
                        }
                        return;
                    }
                }
            }
        }

        let mut last_meta = read_file_meta(settings_path.clone()).await;
        loop {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let meta = read_file_meta(settings_path.clone()).await;
            if meta != last_meta {
                last_meta = meta;
                apply_theme_if_changed(&settings_path, &state).await;
            }
        }
    })
}

fn inotify_buf_matches(buf: &[u8], target_name: &[u8]) -> bool {
    let hdr_size = std::mem::size_of::<libc::inotify_event>();
    let mut off = 0usize;
    while off + hdr_size <= buf.len() {
        // SAFETY: `off + hdr_size <= buf.len()` is checked above and `read_unaligned` handles arbitrary alignment.
        let ev = unsafe {
            std::ptr::read_unaligned(buf.as_ptr().add(off) as *const libc::inotify_event)
        };
        let len = ev.len as usize;
        let name_start = off + hdr_size;
        let Some(next_off) = name_start.checked_add(len) else {
            break;
        };
        if next_off > buf.len() {
            break;
        }
        if len > 0 {
            let raw_name = &buf[name_start..next_off];
            let end = raw_name
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(raw_name.len());
            if &raw_name[..end] == target_name {
                return true;
            }
        }
        off = next_off;
    }
    false
}

fn read_inotify_once(fd: i32, buf: &mut [u8]) -> std::io::Result<usize> {
    loop {
        let n = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
        if n >= 0 {
            return Ok(n as usize);
        }
        let err = std::io::Error::last_os_error();
        match err.raw_os_error() {
            Some(libc::EINTR) => continue,
            Some(e) if e == libc::EAGAIN || e == libc::EWOULDBLOCK => {
                return Err(std::io::Error::from(std::io::ErrorKind::WouldBlock));
            }
            _ => return Err(err),
        }
    }
}

fn open_parent_inotify(parent: &Path) -> std::io::Result<OwnedFd> {
    let raw_fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    if raw_fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `raw_fd >= 0` is a newly created valid file descriptor owned by this function.
    let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
    let c_parent = CString::new(parent.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let mask = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_CREATE;
    let wd = unsafe { libc::inotify_add_watch(fd.as_raw_fd(), c_parent.as_ptr(), mask) };
    if wd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(fd)
}

fn spawn_config_watcher<F>(
    cfg_path: PathBuf,
    base_quality: Arc<AtomicU8>,
    on_update: F,
) -> tokio::task::JoinHandle<()>
where
    F: Fn(u8) + Send + Sync + 'static,
{
    let watch_path = fs::canonicalize(&cfg_path).unwrap_or_else(|_| cfg_path.clone());
    let parent = watch_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let target_name = watch_path.file_name().map(|name| name.as_bytes().to_vec());

    tokio::spawn(async move {
        if let Some(target_name) = target_name {
            if let Ok(owned_fd) = open_parent_inotify(&parent) {
                // SAFETY: `owned_fd` owns a valid non-blocking inotify fd and stays owned by `AsyncFd`.
                if let Ok(async_fd) = unsafe { AsyncFd::register(owned_fd) } {
                    if let Some((old_q, new_q)) =
                        reload_quality_from_path(&watch_path, &base_quality)
                    {
                        info!("Live JPEG_QUALITY updated: {} -> {}", old_q, new_q);
                        on_update(new_q);
                    }
                    let mut buf = [0u8; 4096];
                    loop {
                        let Ok(mut guard) = async_fd.readable().await else {
                            break;
                        };
                        let mut matched = false;
                        loop {
                            match guard
                                .try_io(|inner| read_inotify_once(inner.as_raw_fd(), &mut buf))
                            {
                                Ok(Ok(0)) => break,
                                Ok(Ok(n)) => {
                                    if inotify_buf_matches(&buf[..n], &target_name) {
                                        matched = true;
                                    }
                                }
                                Ok(Err(_)) => break,
                                Err(_would_block) => break,
                            }
                        }
                        if matched {
                            if let Some((old_q, new_q)) =
                                reload_quality_from_path(&watch_path, &base_quality)
                            {
                                info!("Live JPEG_QUALITY updated: {} -> {}", old_q, new_q);
                                on_update(new_q);
                            }
                        }
                    }
                    return;
                }
            }
        }

        let mut last_meta: Option<(Option<SystemTime>, u64)> = fs::metadata(&watch_path)
            .ok()
            .map(|m| (m.modified().ok(), m.len()));
        if let Some((old_q, new_q)) = reload_quality_from_path(&watch_path, &base_quality) {
            info!("Live JPEG_QUALITY updated: {} -> {}", old_q, new_q);
            on_update(new_q);
        }
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let cur_meta = fs::metadata(&watch_path)
                .ok()
                .map(|m| (m.modified().ok(), m.len()));
            if cur_meta != last_meta {
                last_meta = cur_meta;
                if let Some((old_q, new_q)) = reload_quality_from_path(&watch_path, &base_quality) {
                    info!("Live JPEG_QUALITY updated: {} -> {}", old_q, new_q);
                    on_update(new_q);
                }
            }
        }
    })
}

fn load_config(portal: bool) -> Result<(AppConfig, String)> {
    let path = config_path();
    let contents = match fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(err)
            if err.kind() == std::io::ErrorKind::NotFound
                && !portal
                && std::env::var_os("RUSTX_CONFIG").is_none() =>
        {
            String::new()
        }
        Err(err) => {
            return Err(err).with_context(|| format!("Read configuration {}", path.display()))
        }
    };
    Ok((parse_config(&contents)?, contents))
}

fn parse_config(contents: &str) -> Result<AppConfig> {
    let mut config = AppConfig::default();
    for line in contents.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            let val = strip_outer_quotes(v);
            match key {
                "DISPLAY_NUM" => config.display = val.to_string(),
                "HTTP_PORT" => {
                    config.port = val.parse().context("Invalid HTTP_PORT")?;
                    if config.port == 0 {
                        bail!("HTTP_PORT must be nonzero");
                    }
                }
                "FPS_TARGET" => {
                    if let Ok(f) = val.parse::<u64>() {
                        config.fps = f.clamp(15, 120);
                    }
                }
                "JPEG_QUALITY" => {
                    if let Ok(q) = val.parse::<u32>() {
                        config.quality = q.clamp(40, 95) as u8;
                    }
                }
                "AUTH_PASSWORD" => config.auth_password = val.to_string(),
                "PORTAL_HOSTS" => config.portal_hosts = val.to_string(),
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
    Ok(config)
}

struct WakePipe {
    rd: i32,
    wr: i32,
}

impl WakePipe {
    fn new() -> std::io::Result<Self> {
        let mut fds = [-1i32; 2];
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } == -1 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self {
            rd: fds[0],
            wr: fds[1],
        })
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
            let n =
                unsafe { libc::read(self.rd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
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
    pub files_root: PathBuf,
    pub frame_tx: broadcast::Sender<Bytes>,
    pub clipboard_tx: broadcast::Sender<String>,
    pub cursor_css_tx: watch::Sender<&'static str>,
    pub theme_tx: watch::Sender<u32>,
    pub screen_size_tx: watch::Sender<(u16, u16)>,
    pub idle_tx: watch::Sender<u64>,
    pub resize_tx: watch::Sender<Option<(u16, u16)>>,
    pub audio_tx: broadcast::Sender<Bytes>,
    pub need_keyframe: AtomicBool,
    pub need_fast_keyframe: AtomicBool,
    pub active_clients: AtomicU32,
    pub last_acked_seq: AtomicU32,
    pub has_acked_any: AtomicBool,
    pub width: AtomicU16,
    pub height: AtomicU16,
    pub lag_events: AtomicU64,
    pub base_quality: Arc<AtomicU8>,
    pub stream_preset: AtomicU8, // 0=Balanced, 1=Crisp, 2=Fast
    pub theme_seed: AtomicU32,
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

fn main() -> Result<()> {
    if std::env::args_os().len() == 2
        && std::env::args_os().nth(1).as_deref() == Some("--hash-password".as_ref())
    {
        use std::io::Read;
        let mut password = String::new();
        std::io::stdin().take(1025).read_to_string(&mut password)?;
        if password.is_empty() || password.len() > 1024 {
            bail!("Expected 1 to 1024 bytes of password input on stdin");
        }
        println!("{}", auth::password_spec(&password)?);
        return Ok(());
    }
    tracing_subscriber::fmt()
        .with_env_filter("info,rustx_web_daemon=debug")
        .init();

    let mode = std::env::args().nth(1);
    // Consume private environment values before starting threads or helpers.
    let worker_secret = std::env::var("RUSTX_WORKER_SECRET");
    for key in ["RUSTX_WORKER_SECRET", "AUTH_PASSWORD", "RUSTX_PASSWORD"] {
        std::env::remove_var(key);
    }
    if std::env::args_os().len() > 2
        || !matches!(
            mode.as_deref(),
            None | Some("--portal" | "--session" | "--stream")
        )
    {
        bail!("Usage: rustx-web-daemon [--portal]. Set TLS_CERT and TLS_KEY in the configuration file.");
    }
    let current_thread = matches!(mode.as_deref(), Some("--portal" | "--session"));
    let mut runtime = if current_thread {
        tokio::runtime::Builder::new_current_thread()
    } else {
        tokio::runtime::Builder::new_multi_thread()
    };
    if mode.as_deref() == Some("--stream") {
        runtime.worker_threads(2);
    }
    runtime.enable_all().build()?.block_on(async {
        match mode.as_deref() {
            Some("--portal") => {
                let (config, contents) = load_config(true)?;
                portal::run(config, contents).await
            }
            Some("--session") => {
                let code = portal::run_session(worker_secret?).await?;
                if code != 0 {
                    std::process::exit(code);
                }
                Ok(())
            }
            Some("--stream") => run_stream(load_config(false)?.0, Some(worker_secret?)).await,
            _ => run_stream(load_config(false)?.0, None).await,
        }
    })
}

fn spawn_resize_worker(
    display: String,
    mut rx: watch::Receiver<Option<(u16, u16)>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while rx.changed().await.is_ok() {
            let Some((width, height)) = *rx.borrow_and_update() else {
                continue;
            };
            let disp = display.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Err(e) = apply_xrandr_resize(&disp, width, height) {
                    warn!("Live XRandR resize {}x{} skipped: {}", width, height, e);
                }
            })
            .await;
        }
    })
}

async fn run_stream(mut config: AppConfig, worker_secret: Option<String>) -> Result<()> {
    let internal = worker_secret.is_some();
    let listener = if internal {
        let listener = tokio::net::TcpListener::from_std(portal::inherited_listener()?)?;
        config.display = std::env::var("DISPLAY")?;
        config.port = listener.local_addr()?.port();
        config.audio_fifo = std::env::var("RUSTX_AUDIO_FIFO")?;
        config.auth_password.clear();
        config.tls_cert.clear();
        config.tls_key.clear();
        listener
    } else {
        tokio::net::TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], config.port))).await?
    };
    info!("Starting rustx-web streaming daemon (Zero-Copy TurboJPEG + Audio + Files)...");

    let tls_acceptor = auth::tls_acceptor(&config.tls_cert, &config.tls_key)?;

    let files_root =
        fs::canonicalize(&config.files_root).unwrap_or_else(|_| PathBuf::from(&config.files_root));
    let settings_path = files_root.join(".config/rustx-shell/settings.conf");
    let init_theme_seed = read_theme_seed_from_settings(&settings_path);

    let (frame_tx, _) = broadcast::channel::<Bytes>(16);
    // Dedicated reliable broadcast channel passed solely to ClipboardManager so
    // cursor bursts, theme updates, or resize notifications never drop clipboard events.
    let (clipboard_tx, _) = broadcast::channel::<String>(64);
    let (cursor_css_tx, _) = watch::channel::<&'static str>("default");
    let (theme_tx, _) = watch::channel::<u32>(init_theme_seed);
    let (screen_size_tx, _) = watch::channel::<(u16, u16)>((1920, 1080));
    let (idle_tx, _) = watch::channel::<u64>(0);
    let (resize_tx, resize_rx) = watch::channel::<Option<(u16, u16)>>(None);
    let (audio_tx, _) = broadcast::channel::<Bytes>(32);

    let input = Arc::new(InputManager::new(&config.display));
    let clipboard = Arc::new(ClipboardManager::start(
        config.display.clone(),
        clipboard_tx.clone(),
    ));
    audio::spawn_audio_capture(config.audio_fifo.clone(), audio_tx.clone());
    let _resize_worker = spawn_resize_worker(config.display.clone(), resize_rx);

    let auth = Arc::new(AuthManager::new(
        &config.auth_password,
        tls_acceptor.is_some(),
    ));
    config.auth_password.clear();

    let state = Arc::new(AppState {
        config: config.clone(),
        input,
        clipboard,
        files_root,
        frame_tx: frame_tx.clone(),
        clipboard_tx,
        cursor_css_tx,
        theme_tx,
        screen_size_tx,
        idle_tx,
        resize_tx,
        audio_tx: audio_tx.clone(),
        need_keyframe: AtomicBool::new(true),
        need_fast_keyframe: AtomicBool::new(false),
        active_clients: AtomicU32::new(0),
        last_acked_seq: AtomicU32::new(0),
        has_acked_any: AtomicBool::new(false),
        width: AtomicU16::new(1920),
        height: AtomicU16::new(1080),
        lag_events: AtomicU64::new(0),
        base_quality: Arc::new(AtomicU8::new(config.quality.clamp(40, 95))),
        stream_preset: AtomicU8::new(1),
        theme_seed: AtomicU32::new(init_theme_seed),
        wake_pipe: WakePipe::new()?,
    });

    let state_for_cfg = state.clone();
    let _cfg_watcher = spawn_config_watcher(config_path(), state.base_quality.clone(), move |_| {
        state_for_cfg.need_keyframe.store(true, Ordering::SeqCst);
        state_for_cfg.wake_capture();
    });
    let _theme_watcher = spawn_theme_watcher(settings_path, state.clone());

    // Event-driven X11 + XDamage capture loop with parallel strip TurboJPEG + lossless PNG UI tiles
    let state_clone = state.clone();
    let target_display = config.display.clone();
    let fps = config.fps.clamp(15, 120);
    let active_interval = Duration::from_micros(1_000_000 / fps);
    let refine_hold = Duration::from_millis(180);
    let idle_keepalive = Duration::from_millis(1000);

    let (capture_ready, ready) = tokio::sync::oneshot::channel();
    let mut capture_ready = Some(capture_ready);
    std::thread::spawn(move || loop {
        info!("Connecting to X11 on {}...", target_display);
        let mut capture = match ScreenCapture::new(&target_display) {
            Ok(c) => c,
            Err(e) => {
                warn!(
                    "Waiting for X11 on {} ({}). Retrying in 1s...",
                    target_display, e
                );
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        let mut pool: Option<EncoderPool> = None;
        let mut rect_scratch: Vec<Vec<u8>> = (0..8).map(|_| Vec::new()).collect();
        let mut no_client_since: Option<Instant> = Some(Instant::now());

        state_clone.width.store(capture.width, Ordering::Relaxed);
        state_clone.height.store(capture.height, Ordering::Relaxed);
        state_clone.screen_size_tx.send_if_modified(|cur| {
            let next = (capture.width, capture.height);
            if *cur != next {
                *cur = next;
                true
            } else {
                false
            }
        });
        if let Some(ready) = capture_ready.take() {
            let _ = ready.send(());
        }
        info!(
            "Screen capture ACTIVE on {} at {}x{} ({} FPS active, <1ms poll wake, quality {})",
            target_display,
            capture.width,
            capture.height,
            fps,
            state_clone.base_quality.load(Ordering::Relaxed)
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
                state_clone
                    .last_acked_seq
                    .store(frame_seq, Ordering::Release);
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
                        warn!(
                            "Failed to initialize EncoderPool ({}). Retrying in 1s...",
                            e
                        );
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
                    let _ = state_clone.cursor_css_tx.send(css);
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
                state_clone.screen_size_tx.send_replace((nw, nh));
                state_clone.need_keyframe.store(true, Ordering::SeqCst);
                continue;
            }

            let base_quality = state_clone.base_quality.load(Ordering::Relaxed);
            let preset = state_clone.stream_preset.load(Ordering::Relaxed);
            let (motion_q, std_q, crisp_q, allow_444) = quality_tiers(base_quality, preset);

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
                    (
                        crisp_q,
                        if allow_444 { TJSAMP_444 } else { TJSAMP_420 },
                        allow_444,
                    )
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
                        && frame_seq
                            .wrapping_sub(state_clone.last_acked_seq.load(Ordering::Acquire))
                            >= 2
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
                        let is_large =
                            total_pixels > 0 && (r.area() as u64) * 100 > total_pixels * 35;
                        let is_small =
                            total_pixels > 0 && (r.area() as u64) * 100 <= total_pixels * 12;
                        let try_png = should_use_lossless_png(
                            r.w,
                            r.h,
                            preset,
                            no_png_motion,
                            quality_penalty,
                        );
                        let (q, subsamp, acc_dct) = if try_png {
                            (crisp_q, TJSAMP_444, true)
                        } else if is_large || is_motion {
                            (motion_q, TJSAMP_420, false)
                        } else if is_small && allow_444 {
                            (crisp_q, TJSAMP_444, allow_444)
                        } else {
                            (std_q, TJSAMP_420, false)
                        };
                        let eff_q = q.saturating_sub(quality_penalty).max(40);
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
                            let is_large =
                                total_pixels > 0 && (r.area() as u64) * 100 > total_pixels * 35;
                            let is_small =
                                total_pixels > 0 && (r.area() as u64) * 100 <= total_pixels * 12;
                            let try_png = should_use_lossless_png(
                                r.w,
                                r.h,
                                preset,
                                no_png_motion,
                                quality_penalty,
                            );
                            let (q, subsamp, acc_dct) = if try_png {
                                (crisp_q, TJSAMP_444, true)
                            } else if is_large || is_motion {
                                (motion_q, TJSAMP_420, false)
                            } else if is_small && allow_444 {
                                (crisp_q, TJSAMP_444, allow_444)
                            } else {
                                (std_q, TJSAMP_420, false)
                            };
                            let eff_q = q.saturating_sub(quality_penalty).max(40);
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

                    let workers_used =
                        pool.as_ref().map(|p| p.last_workers_used()).unwrap_or(1) as u64;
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
                        state_clone.idle_tx.send_modify(|n| *n = n.wrapping_add(1));
                        last_idle_sent = now;
                    }

                    if state_clone.need_keyframe.load(Ordering::Acquire) {
                        continue;
                    }
                    let timeout_ms = if refine_dirty.is_some() {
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
        .route(
            "/api/auth/login",
            post(auth::auth_login).layer(DefaultBodyLimit::max(8192)),
        )
        .route("/api/auth/logout", post(auth::auth_logout))
        .with_state(auth.clone());

    let kiosk = internal && std::env::var_os("RUSTX_KIOSK").is_some();
    let app = Router::new()
        .route(
            "/",
            get(move || async move { serve_index(kiosk, internal) }),
        )
        .route("/favicon.svg", get(serve_favicon))
        .route("/player.js", get(serve_js))
        .route("/style.css", get(serve_css))
        .route("/adwaita-tokens.css", get(serve_tokens))
        .route("/springs.js", get(serve_springs_js))
        .route("/font-regular.ttf", get(serve_inter_font))
        .route("/mono.ttf", get(serve_mono_font))
        .route("/ui-version", get(serve_ui_version))
        .route("/api/status", get(api_status))
        .route(
            "/api/files",
            get(files::list_files).delete(files::delete_file),
        )
        .route(
            "/api/files/upload",
            post(files::upload_file).layer(DefaultBodyLimit::max(512 * 1024 * 1024)),
        )
        .route("/api/files/download", get(files::download_file))
        .route("/ws", get(ws_handler))
        .route("/ws/audio", get(ws_audio_handler))
        .with_state(state.clone())
        .merge(auth_routes)
        .layer(middleware::from_fn_with_state(
            auth.clone(),
            auth::require_auth,
        ));
    let app = if let Some(secret) = worker_secret {
        if secret.is_empty() {
            bail!("Missing worker secret");
        }
        let app = app.layer(middleware::from_fn(
            move |mut req: axum::extract::Request, next: middleware::Next| {
                let allowed = req
                    .headers()
                    .get("x-rustx-worker")
                    .is_some_and(|value| value == secret.as_str());
                async move {
                    if allowed {
                        let enabled = req
                            .headers()
                            .get(portal::PROTECTION_HEADER)
                            .is_some_and(|v| v == "1");
                        req.extensions_mut().insert(Protection(enabled));
                        next.run(req).await
                    } else {
                        axum::http::StatusCode::FORBIDDEN.into_response()
                    }
                }
            },
        ));
        ready
            .await
            .context("Capture thread stopped during startup")?;
        fs::write(std::env::var("RUSTX_READY_FILE")?, "")?;
        app
    } else {
        let hosts = auth::browser_hosts(&config.portal_hosts);
        app.layer(axum::Extension(Protection(auth.enabled())))
            .layer(middleware::from_fn(
                move |req: axum::extract::Request, next: middleware::Next| {
                    let check = auth::check_origin(&req, &auth, &hosts);
                    async move {
                        match check {
                            Ok(()) => next.run(req).await,
                            Err(reason) => {
                                (axum::http::StatusCode::FORBIDDEN, reason).into_response()
                            }
                        }
                    }
                },
            ))
            .layer(middleware::from_fn(auth::no_store_api))
    };
    info!("rustx-web listening on {}", listener.local_addr()?);
    serve(listener, app, tls_acceptor).await
}

async fn serve(
    listener: tokio::net::TcpListener,
    app: Router,
    tls_acceptor: Option<tokio_rustls::TlsAcceptor>,
) -> Result<()> {
    async fn serve_io<I>(io: TokioIo<I>, svc: Router, peer: SocketAddr)
    where
        I: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let hyper_svc = hyper::service::service_fn(move |mut req: HyperRequest<Incoming>| {
            req.extensions_mut().insert(peer);
            let mut svc = svc.clone();
            async move { svc.call(req).await }
        });
        let mut builder = ServerBuilder::new(TokioExecutor::new());
        builder
            .http1()
            .timer(TokioTimer::new())
            .header_read_timeout(Duration::from_secs(15));
        let _ = builder.serve_connection_with_upgrades(io, hyper_svc).await;
    }

    const MAX_CONCURRENT_CONNECTIONS: usize = 256;
    let conn_limit = Arc::new(Semaphore::new(MAX_CONCURRENT_CONNECTIONS));
    let mut last_limit_warn: Option<Instant> = None;
    let mut connections = tokio::task::JoinSet::new();
    loop {
        let (tcp_stream, peer) = tokio::select! {
            result = listener.accept() => match result {
                Ok(connection) => connection,
                Err(err) => {
                    warn!("Accept failed on {:?}: {err}; retrying", listener.local_addr());
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    continue;
                }
            },
            Some(_) = connections.join_next() => continue,
        };
        let Ok(permit) = conn_limit.clone().try_acquire_owned() else {
            if last_limit_warn.is_none_or(|t| t.elapsed() >= Duration::from_secs(5)) {
                warn!("Connection limit ({MAX_CONCURRENT_CONNECTIONS}) reached; dropping {peer}");
                last_limit_warn = Some(Instant::now());
            }
            drop(tcp_stream);
            continue;
        };
        let _ = tcp_stream.set_nodelay(true);
        let svc = app.clone();
        if let Some(ref acceptor) = tls_acceptor {
            let tls = acceptor.clone();
            connections.spawn(async move {
                let _permit = permit;
                if let Ok(Ok(tls_stream)) =
                    tokio::time::timeout(Duration::from_secs(10), tls.accept(tcp_stream)).await
                {
                    serve_io(TokioIo::new(tls_stream), svc, peer).await;
                }
            });
        } else {
            connections.spawn(async move {
                let _permit = permit;
                serve_io(TokioIo::new(tcp_stream), svc, peer).await;
            });
        }
    }
}

const UI_VERSION: &str = env!("RUSTX_UI_VERSION");

fn serve_index(kiosk: bool, supervised: bool) -> impl IntoResponse {
    let mut html = include_str!("../../web-client/index.html").to_owned();
    for asset in ["adwaita-tokens.css", "style.css", "springs.js", "player.js", "favicon.svg"] {
        html = html.replace(
            &format!("/{asset}\""),
            &format!("/{asset}?v={UI_VERSION}\""),
        );
    }
    (
        [
            ("cache-control", "no-store"),
            (
                "content-security-policy",
                "frame-ancestors 'none'; form-action 'self'",
            ),
        ],
        Html(
            html.replace("__UI_VERSION__", UI_VERSION)
                .replace("__STREAM_MODE__", if kiosk { "kiosk" } else { "desktop" })
                .replace("__PORTAL_LINK__", if supervised { "" } else { " hidden" }),
        ),
    )
}

async fn serve_ui_version() -> impl IntoResponse {
    ([("cache-control", "no-store")], UI_VERSION)
}

async fn serve_tokens() -> impl IntoResponse {
    (
        [("content-type", "text/css"), ("cache-control", "no-cache")],
        include_str!("../../web-client/adwaita-tokens.css"),
    )
}

async fn serve_springs_js() -> impl IntoResponse {
    (
        [
            ("content-type", "application/javascript"),
            ("cache-control", "no-cache"),
        ],
        include_str!("../../web-client/springs.js"),
    )
}

async fn serve_inter_font() -> impl IntoResponse {
    (
        [("content-type", "font/ttf"), ("cache-control", "no-cache")],
        &include_bytes!("../../shell/assets/font-regular.ttf")[..],
    )
}

async fn serve_mono_font() -> impl IntoResponse {
    (
        [("content-type", "font/ttf"), ("cache-control", "no-cache")],
        &include_bytes!("../../terminal/assets/mono.ttf")[..],
    )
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
        [
            ("content-type", "application/javascript"),
            ("cache-control", "no-cache"),
        ],
        include_str!("../../web-client/player.js"),
    )
        .into_response()
}

async fn serve_css() -> Response {
    (
        [("content-type", "text/css"), ("cache-control", "no-cache")],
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
    quality: u8,
    display: String,
    auth_enabled: bool,
    preset: &'static str,
}

#[derive(Clone, Copy)]
struct Protection(bool);

async fn api_status(
    State(state): State<Arc<AppState>>,
    axum::Extension(protection): axum::Extension<Protection>,
) -> Json<StatusResponse> {
    Json(StatusResponse {
        status: "running",
        width: state.width.load(Ordering::Relaxed),
        height: state.height.load(Ordering::Relaxed),
        fps: state.config.fps,
        quality: state.base_quality.load(Ordering::Relaxed),
        display: state.config.display.clone(),
        auth_enabled: protection.0,
        preset: preset_name(state.stream_preset.load(Ordering::Relaxed)),
    })
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
    axum::Extension(grant): axum::Extension<auth::Grant>,
    axum::Extension(protection): axum::Extension<Protection>,
) -> impl IntoResponse {
    ws.max_message_size(4 * 1024 * 1024)
        .on_upgrade(move |socket| handle_ws(socket, state, grant, protection))
}

async fn ws_audio_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
    axum::Extension(grant): axum::Extension<auth::Grant>,
) -> impl IntoResponse {
    ws.max_message_size(1024)
        .on_upgrade(move |socket| async move {
            tokio::select! {
                _ = grant.revoked() => {}
                _ = handle_audio_ws(socket, state) => {}
            }
        })
}

async fn handle_audio_ws(socket: WebSocket, state: Arc<AppState>) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = state.audio_tx.subscribe();

    let send = async move {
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
    };

    let recv = async move {
        while let Some(Ok(msg)) = receiver.next().await {
            if matches!(msg, Message::Close(_)) {
                break;
            }
        }
    };

    tokio::select! {
        _ = send => {}
        _ = recv => {}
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

const MAX_PASTE_BYTES: usize = 64 * 1024;

fn track_client_connect(active: &AtomicU32) -> bool {
    active.fetch_add(1, Ordering::AcqRel) == 0
}

fn track_client_disconnect(active: &AtomicU32) -> bool {
    active.fetch_sub(1, Ordering::AcqRel) == 1
}

struct ClientGuard(Arc<AppState>);

impl ClientGuard {
    fn new(state: Arc<AppState>) -> Self {
        if track_client_connect(&state.active_clients) {
            state.input.reset_state();
        }
        Self(state)
    }
}

impl Drop for ClientGuard {
    fn drop(&mut self) {
        if track_client_disconnect(&self.0.active_clients) {
            self.0.has_acked_any.store(false, Ordering::Release);
            self.0.input.reset_state();
        }
    }
}

async fn handle_ws(
    socket: WebSocket,
    state: Arc<AppState>,
    grant: auth::Grant,
    protection: Protection,
) {
    info!("New browser client connected to stream");
    let _client_guard = ClientGuard::new(state.clone());
    // Subscribe before waking the encoder so we cannot miss the initial keyframe
    // or any concurrent theme/resize/clipboard update.
    let mut frame_rx = state.frame_tx.subscribe();
    let mut clipboard_rx = state.clipboard_tx.subscribe();
    let mut cursor_css_rx = state.cursor_css_tx.subscribe();
    let mut theme_rx = state.theme_tx.subscribe();
    let mut screen_size_rx = state.screen_size_tx.subscribe();
    let mut idle_rx = state.idle_tx.subscribe();
    state.need_keyframe.store(true, Ordering::SeqCst);
    state.wake_capture();

    let (mut sender, mut receiver) = socket.split();

    let (init_w, init_h) = *screen_size_rx.borrow_and_update();
    let init_seed = *theme_rx.borrow_and_update();
    let _ = cursor_css_rx.borrow_and_update();
    let _ = idle_rx.borrow_and_update();
    let init_msg = serde_json::json!({
        "type": "init",
        "width": init_w,
        "height": init_h,
        "fps": state.config.fps,
        "preset": preset_name(state.stream_preset.load(Ordering::Relaxed)),
        "auth_enabled": protection.0,
        "theme_seed": format!("#{:06x}", init_seed),
    });
    if let Ok(msg_str) = serde_json::to_string(&init_msg) {
        let _ = sender.send(Message::Text(msg_str.into())).await;
    }

    let acked_id = Arc::new(AtomicU32::new(0));
    let has_acked = Arc::new(AtomicBool::new(false));
    let ack_notify = Arc::new(Notify::new());

    let state_for_send = state.clone();
    let acked_send = acked_id.clone();
    let has_acked_send = has_acked.clone();
    let ack_notify_send = ack_notify.clone();

    let send = async move {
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
                res = clipboard_rx.recv() => match res {
                    Ok(clip_msg) => {
                        if sender.send(Message::Text(clip_msg.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        warn!("Clipboard stream lagged for client; skipped {skipped} messages");
                        continue;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                res = screen_size_rx.changed() => {
                    if res.is_err() {
                        break;
                    }
                    let (nw, nh) = *screen_size_rx.borrow_and_update();
                    let preset = state_for_send.stream_preset.load(Ordering::Relaxed);
                    let msg = serde_json::json!({
                        "type": "init",
                        "width": nw,
                        "height": nh,
                        "fps": state_for_send.config.fps,
                        "preset": preset_name(preset),
                    })
                    .to_string();
                    if sender.send(Message::Text(msg.into())).await.is_err() {
                        break;
                    }
                },
                res = theme_rx.changed() => {
                    if res.is_err() {
                        break;
                    }
                    let seed = *theme_rx.borrow_and_update();
                    let msg = serde_json::json!({
                        "type": "theme",
                        "seed": format!("#{:06x}", seed),
                    })
                    .to_string();
                    if sender.send(Message::Text(msg.into())).await.is_err() {
                        break;
                    }
                },
                res = cursor_css_rx.changed() => {
                    if res.is_err() {
                        break;
                    }
                    let css = *cursor_css_rx.borrow_and_update();
                    let msg = format!(r#"{{"type":"cursor","cursor":"{}"}}"#, css);
                    if sender.send(Message::Text(msg.into())).await.is_err() {
                        break;
                    }
                },
                res = idle_rx.changed() => {
                    if res.is_err() {
                        break;
                    }
                    let _ = idle_rx.borrow_and_update();
                    if sender.send(Message::Text(r#"{"type":"idle"}"#.into())).await.is_err() {
                        break;
                    }
                }
            }
        }
    };

    let input = state.input.clone();
    let clipboard = state.clipboard.clone();
    let state_for_recv = state.clone();
    let recv = async move {
        while let Some(Ok(msg)) = receiver.next().await {
            match msg {
                Message::Binary(data) => {
                    if data.len() == 5 && data[0] == 1 {
                        let x = u16::from_be_bytes([data[1], data[2]]).min(i16::MAX as u16) as i16;
                        let y = u16::from_be_bytes([data[3], data[4]]).min(i16::MAX as u16) as i16;
                        input.handle_mouse_move(x, y);
                    } else if data.len() == 3 && data[0] == 2 {
                        if (1..=9).contains(&data[1]) {
                            input.handle_mouse_button(data[1], data[2] != 0);
                        }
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
                                if (1..=9).contains(&button) {
                                    input.handle_mouse_button(button, down);
                                }
                            }
                            ClientInputMessage::Key { keycode, down } => {
                                input.handle_key(keycode, down);
                            }
                            ClientInputMessage::Gamepad { axes, buttons } => {
                                input.handle_gamepad(&axes, &buttons);
                            }
                            ClientInputMessage::Paste { text } => {
                                if !text.is_empty() && text.len() <= MAX_PASTE_BYTES {
                                    input.handle_paste(&text);
                                } else if text.len() > MAX_PASTE_BYTES {
                                    warn!(
                                        "Ignoring oversized paste payload ({} bytes > {})",
                                        text.len(),
                                        MAX_PASTE_BYTES
                                    );
                                }
                            }
                            ClientInputMessage::ClipboardSet { text } => {
                                clipboard.set_text(text);
                            }
                            ClientInputMessage::Resize { width, height } => {
                                state_for_recv.resize_tx.send_replace(Some((width, height)));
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
    };

    tokio::select! {
        _ = grant.revoked() => {}
        _ = send => {}
        _ = recv => {}
    };

    info!("Browser client disconnected");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_port_errors_and_auth_settings() {
        assert!(parse_config("HTTP_PORT=65536").is_err());
        assert!(parse_config("HTTP_PORT=0").is_err());
        let config =
            parse_config("HTTP_PORT=8081\nAUTH_PASSWORD=\" secret \"\nPORTAL_HOSTS=desk.test")
                .unwrap();
        assert_eq!(config.port, 8081);
        assert_eq!(config.auth_password, " secret ");
        assert_eq!(config.portal_hosts, "desk.test");
    }

    #[test]
    fn wake_pipe_ends_are_nonblocking_and_close_on_exec() {
        let pipe = WakePipe::new().unwrap();
        for fd in [pipe.rd, pipe.wr] {
            assert_ne!(
                unsafe { libc::fcntl(fd, libc::F_GETFD) } & libc::FD_CLOEXEC,
                0
            );
            assert_ne!(
                unsafe { libc::fcntl(fd, libc::F_GETFL) } & libc::O_NONBLOCK,
                0
            );
        }
        pipe.wake();
        pipe.drain();
    }

    #[test]
    fn quality_tiers_crisp_respects_full_slider_range() {
        assert_eq!(quality_tiers(78, 1), (78, 90, 94, true));
        assert_eq!(quality_tiers(45, 1), (45, 57, 61, true));

        for q in 40..=95u8 {
            let (motion_q, std_q, crisp_q, allow_444) = quality_tiers(q, 1);
            assert!(allow_444);
            assert_eq!(motion_q, q);
            assert!(motion_q <= std_q && std_q <= crisp_q);
            assert!(crisp_q <= 95);

            for preset in [0u8, 2u8] {
                let (m, s, c, _) = quality_tiers(q, preset);
                assert!(m <= s && s <= c);
                assert!(m >= 40 && c <= 95);
            }
        }
    }

    #[test]
    fn parse_jpeg_quality_handles_quotes_and_clamping() {
        assert_eq!(parse_jpeg_quality("JPEG_QUALITY=78\n"), Some(78));
        assert_eq!(parse_jpeg_quality("JPEG_QUALITY=\"64\"\n"), Some(64));
        assert_eq!(
            parse_jpeg_quality("# JPEG_QUALITY=50\nFPS_TARGET=60\nJPEG_QUALITY=82\n"),
            Some(82)
        );
        assert_eq!(parse_jpeg_quality("JPEG_QUALITY=10\n"), Some(40));
        assert_eq!(parse_jpeg_quality("JPEG_QUALITY=120\n"), Some(95));
        assert_eq!(parse_jpeg_quality("JPEG_QUALITY=300\n"), Some(95));
        assert_eq!(parse_jpeg_quality("FPS_TARGET=60\n"), None);
    }

    #[tokio::test]
    async fn live_config_watcher_updates_quality_on_write_and_atomic_rename() {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = PathBuf::from(format!(
            "/tmp/rustx-cfg-test-{}-{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("config.conf");
        fs::write(&cfg_path, "JPEG_QUALITY=78\n").unwrap();

        let base_quality = Arc::new(AtomicU8::new(78));
        let notify = Arc::new(Notify::new());
        let handle = spawn_config_watcher(cfg_path.clone(), base_quality.clone(), {
            let notify = notify.clone();
            move |_| notify.notify_one()
        });

        tokio::time::sleep(Duration::from_millis(50)).await;

        fs::write(&cfg_path, "JPEG_QUALITY=55\n").unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        while base_quality.load(Ordering::Relaxed) != 55 {
            let rem = deadline.saturating_duration_since(Instant::now());
            assert!(
                !rem.is_zero(),
                "timed out waiting for in-place quality update"
            );
            let _ = tokio::time::timeout(rem, notify.notified()).await;
        }

        let tmp_path = dir.join("config.conf.tmp");
        fs::write(&tmp_path, "JPEG_QUALITY=91\n").unwrap();
        fs::rename(&tmp_path, &cfg_path).unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        while base_quality.load(Ordering::Relaxed) != 91 {
            let rem = deadline.saturating_duration_since(Instant::now());
            assert!(
                !rem.is_zero(),
                "timed out waiting for atomic rename quality update"
            );
            let _ = tokio::time::timeout(rem, notify.notified()).await;
        }

        handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_config_path_prefers_real_service_file() {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = PathBuf::from(format!(
            "/tmp/rustx-cfg-resolve-{}-{}",
            std::process::id(),
            nanos
        ));
        let service_dir = dir.join("var-lib");
        let legacy_dir = dir.join("etc");
        fs::create_dir_all(&service_dir).unwrap();
        fs::create_dir_all(&legacy_dir).unwrap();
        let service_path = service_dir.join("config.conf");
        let legacy_path = legacy_dir.join("config.conf");

        // Neither exists yet -> falls back to legacy path.
        assert_eq!(
            resolve_default_config_path(&service_path, &legacy_path),
            legacy_path
        );

        // Regular service file + legacy symlink -> resolves to real service file.
        fs::write(&service_path, "MODE=setup\n").unwrap();
        std::os::unix::fs::symlink(&service_path, &legacy_path).unwrap();
        assert_eq!(
            resolve_default_config_path(&service_path, &legacy_path),
            service_path
        );

        // Symlink at service path -> does not bypass atomic_write symlink guard.
        let other = dir.join("other.conf");
        fs::write(&other, "MODE=setup\n").unwrap();
        fs::remove_file(&service_path).unwrap();
        std::os::unix::fs::symlink(&other, &service_path).unwrap();
        assert_eq!(
            resolve_default_config_path(&service_path, &legacy_path),
            legacy_path
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn strip_outer_quotes_removes_only_one_balanced_pair() {
        assert_eq!(strip_outer_quotes(" \"secret\" "), "secret");
        assert_eq!(strip_outer_quotes("\"\"secret\"\""), "\"secret\"");
        assert_eq!(strip_outer_quotes("\"secret"), "\"secret");
        assert_eq!(strip_outer_quotes("secret\""), "secret\"");
        assert_eq!(strip_outer_quotes("\""), "\"");
        assert_eq!(strip_outer_quotes("\"\""), "");

        let cfg = parse_config("AUTH_PASSWORD=\"\"quoted\"\"").unwrap();
        assert_eq!(cfg.auth_password, "\"quoted\"");
        let cfg = parse_config("AUTH_PASSWORD=\"leading").unwrap();
        assert_eq!(cfg.auth_password, "\"leading");
        let cfg = parse_config("AUTH_PASSWORD=trailing\"").unwrap();
        assert_eq!(cfg.auth_password, "trailing\"");
    }

    #[test]
    fn active_clients_resets_only_on_edge_transitions() {
        let active = AtomicU32::new(0);
        assert!(track_client_connect(&active)); // 0 -> 1
        assert!(!track_client_connect(&active)); // 1 -> 2
        assert!(!track_client_disconnect(&active)); // 2 -> 1
        assert!(track_client_disconnect(&active)); // 1 -> 0
        assert!(track_client_connect(&active)); // 0 -> 1
        assert_eq!(active.load(Ordering::Acquire), 1);
    }

    #[tokio::test]
    async fn resize_watch_coalesces_to_latest_value() {
        let (tx, mut rx) = watch::channel::<Option<(u16, u16)>>(None);
        tx.send_replace(Some((1000, 700)));
        tx.send_replace(Some((1100, 750)));
        tx.send_replace(Some((1280, 720)));
        rx.changed().await.unwrap();
        assert_eq!(*rx.borrow_and_update(), Some((1280, 720)));
    }
}
