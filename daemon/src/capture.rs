use anyhow::{anyhow, Result};
use image::codecs::jpeg::JpegEncoder;
use image::{ColorType, ImageEncoder};
use std::sync::Mutex;
use tracing::info;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, ImageFormat};
use x11rb::rust_connection::RustConnection;

pub struct ScreenCapture {
    conn: Mutex<RustConnection>,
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

        info!(
            "Connected to X11 display '{}' (Resolution: {}x{})",
            display_name, width, height
        );

        Ok(Self {
            conn: Mutex::new(conn),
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
        let data = reply.data;

        // X11 returns BGRA or BGR0 format (32 bits per pixel)
        // Convert BGRA to RGB for JPEG encoding
        let mut rgb_buf = Vec::with_capacity((self.width as usize) * (self.height as usize) * 3);

        for chunk in data.chunks_exact(4) {
            let b = chunk[0];
            let g = chunk[1];
            let r = chunk[2];
            rgb_buf.push(r);
            rgb_buf.push(g);
            rgb_buf.push(b);
        }

        let mut jpeg_bytes = Vec::new();
        let encoder = JpegEncoder::new_with_quality(&mut jpeg_bytes, quality);
        encoder.write_image(
            &rgb_buf,
            self.width as u32,
            self.height as u32,
            ColorType::Rgb8.into(),
        )?;

        Ok(jpeg_bytes)
    }
}
