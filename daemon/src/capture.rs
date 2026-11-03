use crate::turbo::TurboJpegCompressor;
use anyhow::{anyhow, Result};
use std::sync::Mutex;
use tracing::info;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, ImageFormat};
use x11rb::rust_connection::RustConnection;

pub struct ScreenCapture {
    conn: Mutex<RustConnection>,
    compressor: Mutex<TurboJpegCompressor>,
    root: u32,
    pub width: u16,
    pub height: u16,
}

impl ScreenCapture {
    pub fn new(display_name: &str) -> Result<Self> {
        let (conn, screen_num) = x11rb::connect(Some(display_name))
            .map_err(|e| anyhow!("Failed to connect to X11 on {}: {}", display_name, e))?;

        let setup = conn.setup();
        let screen = &setup.roots[screen_num];
        let root = screen.root;
        let width = screen.width_in_pixels;
        let height = screen.height_in_pixels;

        let compressor = TurboJpegCompressor::new()?;

        info!(
            "Connected to X11 display '{}' (Resolution: {}x{}) with SIMD TurboJPEG",
            display_name, width, height
        );

        Ok(Self {
            conn: Mutex::new(conn),
            compressor: Mutex::new(compressor),
            root,
            width,
            height,
        })
    }

    pub fn capture_jpeg(&self, quality: u8) -> Result<Vec<u8>> {
        let conn = self.conn.lock().unwrap();

        let cookie = conn.get_image(
            ImageFormat::Z_PIXMAP,
            self.root,
            0,
            0,
            self.width,
            self.height,
            !0,
        )?;

        let reply = cookie.reply()?;
        // X11 returns 32-bit BGR0 / BGRX data directly matching TJPF_BGRX!
        let compressor = self.compressor.lock().unwrap();
        compressor.compress_bgrx(&reply.data, self.width, self.height, quality)
    }
}
