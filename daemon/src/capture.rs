use crate::turbo::TurboJpegCompressor;
use anyhow::{anyhow, Result};
use std::process::Command;
use std::sync::Mutex;
use tracing::info;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, ImageFormat};
use x11rb::rust_connection::RustConnection;

enum CaptureBackend {
    Wayland,
    X11 {
        conn: Mutex<RustConnection>,
        root: u32,
    },
}

pub struct ScreenCapture {
    backend: CaptureBackend,
    compressor: Mutex<TurboJpegCompressor>,
    pub width: u16,
    pub height: u16,
}

impl ScreenCapture {
    pub fn new(display_name: &str) -> Result<Self> {
        let compressor = TurboJpegCompressor::new()?;

        // If WAYLAND_DISPLAY is set and grim is available, use native Wayland capture!
        if std::env::var("WAYLAND_DISPLAY").is_ok() {
            if let Ok(output) = Command::new("grim").args(["-t", "ppm", "-"]).output() {
                if output.status.success() && output.stdout.starts_with(b"P6\n") {
                    if let Some((w, h, _)) = parse_ppm_header(&output.stdout) {
                        info!(
                            "Connected to Wayland compositor via wlr-screencopy (Resolution: {}x{})",
                            w, h
                        );
                        return Ok(Self {
                            backend: CaptureBackend::Wayland,
                            compressor: Mutex::new(compressor),
                            width: w,
                            height: h,
                        });
                    }
                }
            }
        }

        // Fallback to X11
        let (conn, screen_num) = x11rb::connect(Some(display_name))
            .map_err(|e| anyhow!("Failed to connect to display {}: {}", display_name, e))?;

        let setup = conn.setup();
        let screen = &setup.roots[screen_num];
        let root = screen.root;
        let width = screen.width_in_pixels;
        let height = screen.height_in_pixels;

        info!(
            "Connected to X11 display '{}' (Resolution: {}x{}) with SIMD TurboJPEG",
            display_name, width, height
        );

        Ok(Self {
            backend: CaptureBackend::X11 {
                conn: Mutex::new(conn),
                root,
            },
            compressor: Mutex::new(compressor),
            width,
            height,
        })
    }

    pub fn capture_jpeg(&self, quality: u8) -> Result<Vec<u8>> {
        match &self.backend {
            CaptureBackend::Wayland => {
                let output = Command::new("grim")
                    .args(["-t", "ppm", "-"])
                    .output()
                    .map_err(|e| anyhow!("grim execution failed: {}", e))?;

                if !output.status.success() {
                    return Err(anyhow!("grim returned exit code {:?}", output.status.code()));
                }

                if let Some((w, h, data_offset)) = parse_ppm_header(&output.stdout) {
                    let rgb_data = &output.stdout[data_offset..];
                    let compressor = self.compressor.lock().unwrap();
                    compressor.compress_rgb(rgb_data, w, h, quality)
                } else {
                    Err(anyhow!("Failed to parse PPM header from grim"))
                }
            }
            CaptureBackend::X11 { conn, root } => {
                let conn = conn.lock().unwrap();
                let cookie = conn.get_image(
                    ImageFormat::Z_PIXMAP,
                    *root,
                    0,
                    0,
                    self.width,
                    self.height,
                    !0,
                )?;
                let reply = cookie.reply()?;
                let compressor = self.compressor.lock().unwrap();
                compressor.compress_bgrx(&reply.data, self.width, self.height, quality)
            }
        }
    }
}

/// Parses standard binary PPM (P6\n<width> <height>\n255\n<data>)
fn parse_ppm_header(bytes: &[u8]) -> Option<(u16, u16, usize)> {
    if !bytes.starts_with(b"P6") {
        return None;
    }

    let mut i = 2;
    // Skip whitespaces/comments
    let mut tokens = Vec::new();

    while i < bytes.len() && tokens.len() < 3 {
        // Skip whitespace
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t' || bytes[i] == b'\n' || bytes[i] == b'\r') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        // Skip comments
        if bytes[i] == b'#' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if let Ok(token_str) = std::str::from_utf8(&bytes[start..i]) {
            tokens.push(token_str.to_string());
        }
    }

    if tokens.len() == 3 && i < bytes.len() && bytes[i] == b'\n' {
        i += 1; // skip final newline after 255
    }

    if tokens.len() == 3 {
        let width = tokens[0].parse::<u16>().ok()?;
        let height = tokens[1].parse::<u16>().ok()?;
        Some((width, height, i))
    } else {
        None
    }
}
