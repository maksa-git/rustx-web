use fontdue::{Font, FontSettings};
use std::collections::HashMap;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, Drawable, Gcontext, ImageFormat};
use x11rb::rust_connection::RustConnection;

const FONT_BYTES: &[u8] = include_bytes!("../assets/font.ttf");

pub struct FontCache {
    font: Font,
    glyphs: HashMap<(char, u32), (fontdue::Metrics, Vec<u8>)>,
}

impl FontCache {
    pub fn new() -> Self {
        let font = Font::from_bytes(FONT_BYTES, FontSettings::default())
            .expect("Failed to load embedded font");
        Self {
            font,
            glyphs: HashMap::new(),
        }
    }

    pub fn rasterize(&mut self, ch: char, px: f32) -> &(fontdue::Metrics, Vec<u8>) {
        let key = (ch, (px * 10.0) as u32);
        self.glyphs
            .entry(key)
            .or_insert_with(|| self.font.rasterize(ch, px))
    }

    pub fn measure_text(&mut self, text: &str, px: f32) -> i32 {
        let mut w = 0.0f32;
        for ch in text.chars() {
            let (m, _) = self.rasterize(ch, px);
            w += m.advance_width;
        }
        w.ceil() as i32
    }
}

/// 32-bit BGRA software canvas (matches X11 24-bit TrueColor ZPixmap layout)
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![0u8; (width * height * 4) as usize],
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let needed = (width * height * 4) as usize;
        self.width = width;
        self.height = height;
        if self.data.len() != needed {
            self.data.resize(needed, 0);
        }
    }

    #[inline]
    pub fn blend_pixel(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 || a == 0 {
            return;
        }
        let idx = ((y as u32 * self.width + x as u32) * 4) as usize;
        if a == 255 {
            self.data[idx] = b;
            self.data[idx + 1] = g;
            self.data[idx + 2] = r;
            self.data[idx + 3] = 255;
        } else {
            let af = a as u32;
            let inv = 255 - af;
            self.data[idx] = ((b as u32 * af + self.data[idx] as u32 * inv) / 255) as u8;
            self.data[idx + 1] = ((g as u32 * af + self.data[idx + 1] as u32 * inv) / 255) as u8;
            self.data[idx + 2] = ((r as u32 * af + self.data[idx + 2] as u32 * inv) / 255) as u8;
            self.data[idx + 3] = 255;
        }
    }

    pub fn clear(&mut self, color: u32) {
        let (r, g, b) = unpack_rgb(color);
        for chunk in self.data.chunks_exact_mut(4) {
            chunk[0] = b;
            chunk[1] = g;
            chunk[2] = r;
            chunk[3] = 255;
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32, alpha: u8) {
        let (r, g, b) = unpack_rgb(color);
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(self.width as i32);
        let y1 = (y + h).min(self.height as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                self.blend_pixel(px, py, r, g, b, alpha);
            }
        }
    }

    pub fn fill_rounded_rect(&mut self, x: i32, y: i32, w: i32, h: i32, radius: i32, color: u32, alpha: u8) {
        if w <= 0 || h <= 0 {
            return;
        }
        let rad = radius.min(w / 2).min(h / 2) as f32;
        let (r, g, b) = unpack_rgb(color);
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(self.width as i32);
        let y1 = (y + h).min(self.height as i32);

        for py in y0..y1 {
            for px in x0..x1 {
                let lx = (px - x) as f32 + 0.5;
                let ly = (py - y) as f32 + 0.5;
                let dx = if lx < rad {
                    rad - lx
                } else if lx > w as f32 - rad {
                    lx - (w as f32 - rad)
                } else {
                    0.0
                };
                let dy = if ly < rad {
                    rad - ly
                } else if ly > h as f32 - rad {
                    ly - (h as f32 - rad)
                } else {
                    0.0
                };
                if dx == 0.0 && dy == 0.0 {
                    self.blend_pixel(px, py, r, g, b, alpha);
                } else {
                    let dist = (dx * dx + dy * dy).sqrt();
                    if dist <= rad - 0.5 {
                        self.blend_pixel(px, py, r, g, b, alpha);
                    } else if dist < rad + 0.5 {
                        let cov = (rad + 0.5 - dist).clamp(0.0, 1.0);
                        let a = ((alpha as f32) * cov) as u8;
                        self.blend_pixel(px, py, r, g, b, a);
                    }
                }
            }
        }
    }

    pub fn stroke_rounded_rect(&mut self, x: i32, y: i32, w: i32, h: i32, radius: i32, color: u32, alpha: u8) {
        if w <= 2 || h <= 2 {
            return;
        }
        let rad = radius.min(w / 2).min(h / 2) as f32;
        let (r, g, b) = unpack_rgb(color);
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(self.width as i32);
        let y1 = (y + h).min(self.height as i32);

        for py in y0..y1 {
            for px in x0..x1 {
                let lx = (px - x) as f32 + 0.5;
                let ly = (py - y) as f32 + 0.5;
                let on_edge = lx < 1.2 || lx > w as f32 - 1.2 || ly < 1.2 || ly > h as f32 - 1.2;
                let in_corner = (lx < rad || lx > w as f32 - rad) && (ly < rad || ly > h as f32 - rad);
                if in_corner {
                    let dx = if lx < rad { rad - lx } else { lx - (w as f32 - rad) };
                    let dy = if ly < rad { rad - ly } else { ly - (h as f32 - rad) };
                    let dist = (dx * dx + dy * dy).sqrt();
                    if (dist - (rad - 0.5)).abs() <= 0.85 {
                        let cov = (1.0 - (dist - (rad - 0.5)).abs() / 0.85).clamp(0.0, 1.0);
                        self.blend_pixel(px, py, r, g, b, ((alpha as f32) * cov) as u8);
                    }
                } else if on_edge {
                    self.blend_pixel(px, py, r, g, b, alpha);
                }
            }
        }
    }

    pub fn fill_circle(&mut self, cx: i32, cy: i32, radius: f32, color: u32, alpha: u8) {
        let (r, g, b) = unpack_rgb(color);
        let r_ceil = radius.ceil() as i32 + 1;
        for dy in -r_ceil..=r_ceil {
            for dx in -r_ceil..=r_ceil {
                let dist = ((dx * dx + dy * dy) as f32).sqrt();
                if dist <= radius - 0.5 {
                    self.blend_pixel(cx + dx, cy + dy, r, g, b, alpha);
                } else if dist < radius + 0.5 {
                    let cov = (radius + 0.5 - dist).clamp(0.0, 1.0);
                    self.blend_pixel(cx + dx, cy + dy, r, g, b, ((alpha as f32) * cov) as u8);
                }
            }
        }
    }

    pub fn draw_text(&mut self, fonts: &mut FontCache, text: &str, x: i32, baseline_y: i32, px: f32, color: u32) {
        let (r, g, b) = unpack_rgb(color);
        let mut cursor_x = x as f32;
        for ch in text.chars() {
            let (metrics, bitmap) = {
                let entry = fonts.rasterize(ch, px);
                (entry.0, entry.1.clone())
            };
            let gx = cursor_x.round() as i32 + metrics.xmin;
            let gy = baseline_y - metrics.height as i32 - metrics.ymin;
            for row in 0..metrics.height {
                for col in 0..metrics.width {
                    let a = bitmap[row * metrics.width + col];
                    if a > 0 {
                        self.blend_pixel(gx + col as i32, gy + row as i32, r, g, b, a);
                    }
                }
            }
            cursor_x += metrics.advance_width;
        }
    }

    /// Alpha-blend an RGBA8888 icon image onto the canvas
    pub fn blit_rgba(&mut self, dst_x: i32, dst_y: i32, src_w: u32, src_h: u32, rgba: &[u8]) {
        for sy in 0..src_h {
            for sx in 0..src_w {
                let idx = ((sy * src_w + sx) * 4) as usize;
                if idx + 3 < rgba.len() {
                    let a = rgba[idx + 3];
                    if a > 0 {
                        self.blend_pixel(
                            dst_x + sx as i32,
                            dst_y + sy as i32,
                            rgba[idx],
                            rgba[idx + 1],
                            rgba[idx + 2],
                            a,
                        );
                    }
                }
            }
        }
    }

    /// Render one of 6 modern GNOME-style dark wallpapers (also used for Settings thumbnails)
    pub fn draw_wallpaper_preset(&mut self, preset: usize) {
        let w = self.width.max(1) as f32;
        let h = self.height.max(1) as f32;
        for y in 0..self.height {
            let ty = y as f32 / h;
            for x in 0..self.width {
                let tx = x as f32 / w;
                let (mut r, mut g, mut b) = match preset {
                    // 1: Midnight Purple
                    1 => (
                        24.0 + 28.0 * (1.0 - ty) + 34.0 * tx * (1.0 - ty),
                        16.0 + 18.0 * (1.0 - ty) + 14.0 * tx,
                        46.0 + 48.0 * (1.0 - ty) + 42.0 * tx,
                    ),
                    // 2: Emerald Forest
                    2 => (
                        12.0 + 14.0 * (1.0 - ty) + 10.0 * tx,
                        32.0 + 36.0 * (1.0 - ty) + 28.0 * tx * (1.0 - ty),
                        34.0 + 32.0 * (1.0 - ty) + 26.0 * tx,
                    ),
                    // 3: Sunset Ember
                    3 => (
                        42.0 + 54.0 * (1.0 - ty) + 36.0 * tx * (1.0 - ty),
                        18.0 + 24.0 * (1.0 - ty) + 18.0 * tx,
                        28.0 + 22.0 * (1.0 - ty) + 16.0 * tx,
                    ),
                    // 4: Obsidian Minimal
                    4 => (
                        20.0 + 12.0 * (1.0 - ty),
                        21.0 + 12.0 * (1.0 - ty),
                        24.0 + 14.0 * (1.0 - ty),
                    ),
                    // 5: Nordic Frost
                    5 => (
                        22.0 + 22.0 * (1.0 - ty) + 18.0 * tx,
                        34.0 + 40.0 * (1.0 - ty) + 30.0 * tx,
                        50.0 + 52.0 * (1.0 - ty) + 36.0 * tx,
                    ),
                    // 0: Adwaita Blue (default)
                    _ => (
                        18.0 + 18.0 * (1.0 - ty) + 16.0 * tx * (1.0 - ty),
                        28.0 + 26.0 * (1.0 - ty) + 22.0 * tx,
                        46.0 + 44.0 * (1.0 - ty) + 38.0 * tx,
                    ),
                };

                if preset == 4 {
                    // Subtle dark geometric diagonal highlight for Obsidian Minimal
                    let diag = ((tx * 2.0 + ty * 1.4) * 3.14159).sin();
                    if diag > 0.4 {
                        let s = (diag - 0.4) * 14.0;
                        r += s;
                        g += s;
                        b += s + 2.0;
                    }
                } else {
                    let wave1 = (tx * 3.14159 * 1.15 - ty * 2.2 + 0.4).sin();
                    if wave1 > 0.15 {
                        let s = ((wave1 - 0.15) * 0.45).min(0.35);
                        r += 26.0 * s;
                        g += 42.0 * s;
                        b += 72.0 * s;
                    }
                    let wave2 = (tx * 2.4 + ty * 1.9 - 1.1).cos();
                    if wave2 > 0.35 {
                        let s = ((wave2 - 0.35) * 0.35).min(0.25);
                        r += 18.0 * s;
                        g += 28.0 * s;
                        b += 50.0 * s;
                    }
                }

                let idx = ((y * self.width + x) * 4) as usize;
                self.data[idx] = b.clamp(0.0, 255.0) as u8;
                self.data[idx + 1] = g.clamp(0.0, 255.0) as u8;
                self.data[idx + 2] = r.clamp(0.0, 255.0) as u8;
                self.data[idx + 3] = 255;
            }
        }
    }

    /// Blit canvas to X11 drawable in safe horizontal strips (avoids max request size limits)
    pub fn put_to_x11(&self, conn: &RustConnection, drawable: Drawable, gc: Gcontext, depth: u8) {
        let row_bytes = (self.width * 4) as usize;
        if row_bytes == 0 {
            return;
        }
        // Keep each PutImage chunk <= 128 KB so X11 never rejects it at 2560x1440+
        let max_rows = (131_072 / row_bytes).max(1) as u32;
        let mut y = 0u32;
        while y < self.height {
            let chunk_h = (self.height - y).min(max_rows);
            let start = (y as usize) * row_bytes;
            let end = ((y + chunk_h) as usize) * row_bytes;
            let _ = conn.put_image(
                ImageFormat::Z_PIXMAP,
                drawable,
                gc,
                self.width as u16,
                chunk_h as u16,
                0,
                y as i16,
                0,
                depth,
                &self.data[start..end],
            );
            y += chunk_h;
        }
        let _ = conn.flush();
    }
}

#[inline]
pub fn unpack_rgb(hex: u32) -> (u8, u8, u8) {
    (((hex >> 16) & 0xFF) as u8, ((hex >> 8) & 0xFF) as u8, (hex & 0xFF) as u8)
}
