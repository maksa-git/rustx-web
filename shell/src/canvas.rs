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
        self.fill_vgradient_rounded_rect(x, y, w, h, radius, color, color, alpha);
    }

    pub fn fill_vgradient_rect(&mut self, x: i32, y: i32, w: i32, h: i32, top_col: u32, bot_col: u32, alpha: u8) {
        if w <= 0 || h <= 0 {
            return;
        }
        let (r0, g0, b0) = unpack_rgb(top_col);
        let (r1, g1, b1) = unpack_rgb(bot_col);
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(self.width as i32);
        let y1 = (y + h).min(self.height as i32);
        let denom = (h - 1).max(1) as f32;
        for py in y0..y1 {
            let t = ((py - y) as f32 / denom).clamp(0.0, 1.0);
            let r = (r0 as f32 + (r1 as f32 - r0 as f32) * t) as u8;
            let g = (g0 as f32 + (g1 as f32 - g0 as f32) * t) as u8;
            let b = (b0 as f32 + (b1 as f32 - b0 as f32) * t) as u8;
            for px in x0..x1 {
                self.blend_pixel(px, py, r, g, b, alpha);
            }
        }
    }

    pub fn fill_vgradient_rounded_rect(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        radius: i32,
        top_col: u32,
        bot_col: u32,
        alpha: u8,
    ) {
        if w <= 0 || h <= 0 {
            return;
        }
        let rad = radius.min(w / 2).min(h / 2) as f32;
        let (r0, g0, b0) = unpack_rgb(top_col);
        let (r1, g1, b1) = unpack_rgb(bot_col);
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(self.width as i32);
        let y1 = (y + h).min(self.height as i32);
        let denom = (h - 1).max(1) as f32;

        for py in y0..y1 {
            let t = ((py - y) as f32 / denom).clamp(0.0, 1.0);
            let r = (r0 as f32 + (r1 as f32 - r0 as f32) * t) as u8;
            let g = (g0 as f32 + (g1 as f32 - g0 as f32) * t) as u8;
            let b = (b0 as f32 + (b1 as f32 - b0 as f32) * t) as u8;
            for px in x0..x1 {
                let cov = rounded_rect_coverage(px - x, py - y, w, h, rad);
                if cov > 0.0 {
                    let a = if cov >= 1.0 {
                        alpha
                    } else {
                        ((alpha as f32) * cov) as u8
                    };
                    self.blend_pixel(px, py, r, g, b, a);
                }
            }
        }
    }

    pub fn draw_top_specular(&mut self, x: i32, y: i32, w: i32, radius: i32, color: u32, alpha: u8) {
        let inset = radius.max(4);
        if w <= inset * 2 + 2 {
            return;
        }
        let (r, g, b) = unpack_rgb(color);
        let start = x + inset;
        let end = x + w - inset;
        for px in start..end {
            let edge_dist = (px - start).min(end - 1 - px);
            let fade = if edge_dist < 6 { (edge_dist as f32 + 1.0) / 6.0 } else { 1.0 };
            self.blend_pixel(px, y, r, g, b, ((alpha as f32) * fade) as u8);
        }
    }

    pub fn blit_canvas_rounded(&mut self, dst_x: i32, dst_y: i32, radius: i32, src: &Canvas) {
        let sw = src.width as i32;
        let sh = src.height as i32;
        if sw <= 0 || sh <= 0 {
            return;
        }
        let rad = radius.min(sw / 2).min(sh / 2) as f32;
        for sy in 0..sh {
            for sx in 0..sw {
                let cov = rounded_rect_coverage(sx, sy, sw, sh, rad);
                if cov <= 0.0 {
                    continue;
                }
                let idx = ((sy as u32 * src.width + sx as u32) * 4) as usize;
                if idx + 3 < src.data.len() {
                    let a = ((src.data[idx + 3] as f32) * cov) as u8;
                    self.blend_pixel(
                        dst_x + sx,
                        dst_y + sy,
                        src.data[idx + 2],
                        src.data[idx + 1],
                        src.data[idx],
                        a,
                    );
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

    /// Render one of 6 modern radial-mesh Obsidian Aurora wallpapers (used for root & Settings thumbnails)
    pub fn draw_wallpaper_preset(&mut self, preset: usize) {
        let w = self.width.max(1) as f32;
        let h = self.height.max(1) as f32;
        for y in 0..self.height {
            let ty = y as f32 / h;
            for x in 0..self.width {
                let tx = x as f32 / w;
                let (r, g, b) = wallpaper_rgb(preset, tx, ty, x, y);
                let idx = ((y * self.width + x) * 4) as usize;
                self.data[idx] = b;
                self.data[idx + 1] = g;
                self.data[idx + 2] = r;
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
fn rounded_rect_coverage(local_x: i32, local_y: i32, w: i32, h: i32, rad: f32) -> f32 {
    let lx = local_x as f32 + 0.5;
    let ly = local_y as f32 + 0.5;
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
        return 1.0;
    }
    let dist = (dx * dx + dy * dy).sqrt();
    if dist <= rad - 0.5 {
        1.0
    } else if dist < rad + 0.5 {
        (rad + 0.5 - dist).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[inline]
fn orb_falloff(tx: f32, ty: f32, cx: f32, cy: f32, k: f32) -> f32 {
    let dx = (tx - cx) * 1.45;
    let dy = ty - cy;
    1.0 / (1.0 + (dx * dx + dy * dy) * k)
}

pub fn wallpaper_rgb(preset: usize, tx: f32, ty: f32, px: u32, py: u32) -> (u8, u8, u8) {
    let (mut r, mut g, mut b) = match preset {
        // 1: Nebula Violet
        1 => {
            let o1 = orb_falloff(tx, ty, 0.25, 0.24, 5.2);
            let o2 = orb_falloff(tx, ty, 0.78, 0.72, 4.6);
            let o3 = orb_falloff(tx, ty, 0.62, 0.22, 6.0);
            (
                13.0 + 78.0 * o1 + 110.0 * o2 + 34.0 * o3,
                8.0 + 36.0 * o1 + 32.0 * o2 + 30.0 * o3,
                27.0 + 148.0 * o1 + 92.0 * o2 + 124.0 * o3,
            )
        }
        // 2: Emerald Aurora
        2 => {
            let o1 = orb_falloff(tx, ty, 0.22, 0.30, 4.8);
            let o2 = orb_falloff(tx, ty, 0.76, 0.68, 5.0);
            let o3 = orb_falloff(tx, ty, 0.52, 0.18, 6.4);
            (
                6.0 + 10.0 * o1 + 16.0 * o2 + 14.0 * o3,
                21.0 + 102.0 * o1 + 96.0 * o2 + 64.0 * o3,
                22.0 + 74.0 * o1 + 104.0 * o2 + 110.0 * o3,
            )
        }
        // 3: Ember Dusk
        3 => {
            let o1 = orb_falloff(tx, ty, 0.28, 0.28, 5.0);
            let o2 = orb_falloff(tx, ty, 0.78, 0.66, 4.8);
            let o3 = orb_falloff(tx, ty, 0.55, 0.16, 6.5);
            (
                22.0 + 132.0 * o1 + 116.0 * o2 + 92.0 * o3,
                11.0 + 54.0 * o1 + 24.0 * o2 + 62.0 * o3,
                18.0 + 26.0 * o1 + 58.0 * o2 + 22.0 * o3,
            )
        }
        // 4: Carbon Obsidian
        4 => {
            let o1 = orb_falloff(tx, ty, 0.50, 0.25, 4.2);
            let o2 = orb_falloff(tx, ty, 0.25, 0.78, 5.5);
            let beam = (((tx * 1.6 + ty * 1.1) * 3.14159).sin() * 0.5 + 0.5).powi(3);
            (
                11.0 + 22.0 * o1 + 14.0 * o2 + 10.0 * beam,
                13.0 + 26.0 * o1 + 17.0 * o2 + 12.0 * beam,
                19.0 + 36.0 * o1 + 26.0 * o2 + 16.0 * beam,
            )
        }
        // 5: Arctic Frost
        5 => {
            let o1 = orb_falloff(tx, ty, 0.24, 0.22, 4.6);
            let o2 = orb_falloff(tx, ty, 0.76, 0.74, 4.8);
            let o3 = orb_falloff(tx, ty, 0.55, 0.42, 6.2);
            (
                10.0 + 34.0 * o1 + 16.0 * o2 + 54.0 * o3,
                21.0 + 92.0 * o1 + 66.0 * o2 + 88.0 * o3,
                36.0 + 132.0 * o1 + 114.0 * o2 + 116.0 * o3,
            )
        }
        // 0: Aurora Cobalt (default)
        _ => {
            let o1 = orb_falloff(tx, ty, 0.24, 0.26, 4.8);
            let o2 = orb_falloff(tx, ty, 0.80, 0.74, 5.0);
            let o3 = orb_falloff(tx, ty, 0.64, 0.22, 5.8);
            (
                9.0 + 36.0 * o1 + 12.0 * o2 + 52.0 * o3,
                14.0 + 74.0 * o1 + 98.0 * o2 + 46.0 * o3,
                28.0 + 136.0 * o1 + 124.0 * o2 + 138.0 * o3,
            )
        }
    };

    // Soft aurora ribbon sweep + subtle vignette for contrast behind chrome
    let wave = ((tx * 3.4 - ty * 2.1 + 0.35).sin() * 0.5 + 0.5).powi(2);
    let band = wave * (1.0 - (ty - 0.48).abs() * 1.4).max(0.0);
    r += 10.0 * band;
    g += 14.0 * band;
    b += 22.0 * band;

    let vx = tx - 0.5;
    let vy = ty - 0.5;
    let vig = (1.0 - (vx * vx + vy * vy) * 0.55).clamp(0.55, 1.0);
    r *= vig;
    g *= vig;
    b *= vig;

    // Tiny deterministic hash dither prevents 8-bit gradient banding
    let h = px.wrapping_mul(374761393).wrapping_add(py.wrapping_mul(668265263));
    let dither = (((h ^ (h >> 13)) & 3) as f32) * 0.25 - 0.375;

    (
        (r + dither).clamp(0.0, 255.0) as u8,
        (g + dither).clamp(0.0, 255.0) as u8,
        (b + dither).clamp(0.0, 255.0) as u8,
    )
}

#[inline]
pub fn scale_i32(v: i32, scale: f32) -> i32 {
    ((v as f32) * scale).round() as i32
}

#[inline]
pub fn scale_u32(v: u32, scale: f32) -> u32 {
    ((v as f32) * scale).round().max(1.0) as u32
}

pub struct ScaledCanvas<'a> {
    pub inner: &'a mut Canvas,
    pub scale: f32,
}

impl<'a> ScaledCanvas<'a> {
    pub fn new(inner: &'a mut Canvas, scale: f32) -> Self {
        Self { inner, scale }
    }

    #[inline]
    pub fn s(&self, v: i32) -> i32 {
        scale_i32(v, self.scale)
    }

    #[inline]
    fn span(&self, pos: i32, len: i32) -> (i32, i32) {
        let p0 = self.s(pos);
        if len <= 0 {
            return (p0, 0);
        }
        let p1 = self.s(pos + len);
        (p0, (p1 - p0).max(1))
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32, alpha: u8) {
        let (sx, sw) = self.span(x, w);
        let (sy, sh) = self.span(y, h);
        self.inner.fill_rect(sx, sy, sw, sh, color, alpha);
    }

    pub fn fill_rounded_rect(&mut self, x: i32, y: i32, w: i32, h: i32, radius: i32, color: u32, alpha: u8) {
        let (sx, sw) = self.span(x, w);
        let (sy, sh) = self.span(y, h);
        let sr = self.s(radius).max(1);
        self.inner.fill_rounded_rect(sx, sy, sw, sh, sr, color, alpha);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_vgradient_rounded_rect(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        radius: i32,
        top_col: u32,
        bot_col: u32,
        alpha: u8,
    ) {
        let (sx, sw) = self.span(x, w);
        let (sy, sh) = self.span(y, h);
        let sr = self.s(radius).max(1);
        self.inner
            .fill_vgradient_rounded_rect(sx, sy, sw, sh, sr, top_col, bot_col, alpha);
    }

    pub fn stroke_rounded_rect(&mut self, x: i32, y: i32, w: i32, h: i32, radius: i32, color: u32, alpha: u8) {
        let (sx, sw) = self.span(x, w);
        let (sy, sh) = self.span(y, h);
        let sr = self.s(radius).max(1);
        self.inner.stroke_rounded_rect(sx, sy, sw, sh, sr, color, alpha);
    }

    pub fn draw_top_specular(&mut self, x: i32, y: i32, w: i32, radius: i32, color: u32, alpha: u8) {
        let (sx, sw) = self.span(x, w);
        let sr = self.s(radius).max(1);
        self.inner.draw_top_specular(sx, self.s(y), sw, sr, color, alpha);
    }

    pub fn fill_circle(&mut self, cx: i32, cy: i32, radius: f32, color: u32, alpha: u8) {
        self.inner
            .fill_circle(self.s(cx), self.s(cy), radius * self.scale, color, alpha);
    }

    pub fn draw_text(&mut self, fonts: &mut FontCache, text: &str, x: i32, baseline_y: i32, px: f32, color: u32) {
        self.inner
            .draw_text(fonts, text, self.s(x), self.s(baseline_y), px * self.scale, color);
    }

    pub fn measure_text(&self, fonts: &mut FontCache, text: &str, px: f32) -> i32 {
        ((fonts.measure_text(text, px * self.scale) as f32) / self.scale).ceil() as i32
    }

    pub fn draw_stroke_dot(&mut self, x: i32, y: i32, color: u32, alpha: u8) {
        let d = self.scale.round().max(1.0) as i32;
        self.inner.fill_rect(self.s(x), self.s(y), d, d, color, alpha);
    }

    pub fn blit_rgba_scaled(&mut self, x: i32, y: i32, w: u32, h: u32, rgba: &[u8]) {
        self.inner.blit_rgba(self.s(x), self.s(y), w, h, rgba);
    }

    pub fn blit_canvas_rounded_scaled(&mut self, x: i32, y: i32, radius: i32, src: &Canvas) {
        let sr = self.s(radius).max(1);
        self.inner.blit_canvas_rounded(self.s(x), self.s(y), sr, src);
    }
}

impl Canvas {
    /// Decodes a local PNG or JPEG image and scales with aspect-fill into this BGRA canvas.
    pub fn draw_custom_wallpaper(&mut self, path: &std::path::Path) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|e| format!("Failed reading image: {}", e))?;
        let lower = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let (src_w, src_h, rgba): (u32, u32, Vec<u8>) = if lower == "png" || bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            let mut dec = png::Decoder::new(std::io::Cursor::new(&bytes));
            dec.set_transformations(png::Transformations::normalize_to_color8());
            let mut reader = dec.read_info().map_err(|e| format!("PNG decode error: {}", e))?;
            let mut buf = vec![0u8; reader.output_buffer_size()];
            let info = reader.next_frame(&mut buf).map_err(|e| format!("PNG frame error: {}", e))?;
            let raw = &buf[..info.buffer_size()];
            let mut out = vec![0u8; (info.width * info.height * 4) as usize];
            match info.color_type {
                png::ColorType::Rgba => out.copy_from_slice(raw),
                png::ColorType::Rgb => {
                    for (i, ch) in raw.chunks_exact(3).enumerate() {
                        out[i * 4..i * 4 + 4].copy_from_slice(&[ch[0], ch[1], ch[2], 255]);
                    }
                }
                png::ColorType::Grayscale => {
                    for (i, &g) in raw.iter().enumerate() {
                        out[i * 4..i * 4 + 4].copy_from_slice(&[g, g, g, 255]);
                    }
                }
                png::ColorType::GrayscaleAlpha => {
                    for (i, ch) in raw.chunks_exact(2).enumerate() {
                        out[i * 4..i * 4 + 4].copy_from_slice(&[ch[0], ch[0], ch[0], ch[1]]);
                    }
                }
                _ => return Err("Unsupported PNG color format".to_string()),
            }
            (info.width, info.height, out)
        } else {
            let mut dec = zune_jpeg::JpegDecoder::new(bytes.as_slice());
            dec.decode_headers().map_err(|e| format!("JPEG header error: {:?}", e))?;
            let (jw, jh) = dec.dimensions().ok_or_else(|| "Missing JPEG dimensions".to_string())?;
            let cs = dec.get_output_colorspace();
            let pixels = dec.decode().map_err(|e| format!("JPEG decode error: {:?}", e))?;
            let n = jw * jh;
            let mut out = vec![0u8; n * 4];
            if cs == Some(zune_jpeg::zune_core::colorspace::ColorSpace::YCbCr)
                || cs == Some(zune_jpeg::zune_core::colorspace::ColorSpace::RGB)
            {
                for (i, ch) in pixels.chunks_exact(3).enumerate() {
                    out[i * 4..i * 4 + 4].copy_from_slice(&[ch[0], ch[1], ch[2], 255]);
                }
            } else if cs == Some(zune_jpeg::zune_core::colorspace::ColorSpace::RGBA) {
                out.copy_from_slice(&pixels[..n * 4]);
            } else {
                // Fallback grayscale / generic 1-ch or 3-ch
                if pixels.len() >= n * 3 {
                    for (i, ch) in pixels[..n * 3].chunks_exact(3).enumerate() {
                        out[i * 4..i * 4 + 4].copy_from_slice(&[ch[0], ch[1], ch[2], 255]);
                    }
                } else if pixels.len() >= n {
                    for (i, &g) in pixels[..n].iter().enumerate() {
                        out[i * 4..i * 4 + 4].copy_from_slice(&[g, g, g, 255]);
                    }
                } else {
                    return Err("Unsupported JPEG colorspace".to_string());
                }
            }
            (jw as u32, jh as u32, out)
        };

        if src_w == 0 || src_h == 0 || self.width == 0 || self.height == 0 {
            return Err("Invalid image dimensions".to_string());
        }

        let dst_w = self.width as f32;
        let dst_h = self.height as f32;
        let scale = (dst_w / src_w as f32).max(dst_h / src_h as f32);
        let crop_w = dst_w / scale;
        let crop_h = dst_h / scale;
        let off_x = (src_w as f32 - crop_w) * 0.5;
        let off_y = (src_h as f32 - crop_h) * 0.5;
        let sw_max = (src_w - 1) as i32;
        let sh_max = (src_h - 1) as i32;

        for dy in 0..self.height {
            let sy = off_y + ((dy as f32 + 0.5) / dst_h) * crop_h - 0.5;
            let y0 = (sy.floor() as i32).clamp(0, sh_max);
            let y1 = (y0 + 1).min(sh_max);
            let fy = (sy - y0 as f32).clamp(0.0, 1.0);

            for dx in 0..self.width {
                let sx = off_x + ((dx as f32 + 0.5) / dst_w) * crop_w - 0.5;
                let x0 = (sx.floor() as i32).clamp(0, sw_max);
                let x1 = (x0 + 1).min(sw_max);
                let fx = (sx - x0 as f32).clamp(0.0, 1.0);

                let i00 = ((y0 as u32 * src_w + x0 as u32) * 4) as usize;
                let i10 = ((y0 as u32 * src_w + x1 as u32) * 4) as usize;
                let i01 = ((y1 as u32 * src_w + x0 as u32) * 4) as usize;
                let i11 = ((y1 as u32 * src_w + x1 as u32) * 4) as usize;

                let w00 = (1.0 - fx) * (1.0 - fy);
                let w10 = fx * (1.0 - fy);
                let w01 = (1.0 - fx) * fy;
                let w11 = fx * fy;

                let r = (rgba[i00] as f32 * w00 + rgba[i10] as f32 * w10 + rgba[i01] as f32 * w01 + rgba[i11] as f32 * w11).round() as u8;
                let g = (rgba[i00 + 1] as f32 * w00 + rgba[i10 + 1] as f32 * w10 + rgba[i01 + 1] as f32 * w01 + rgba[i11 + 1] as f32 * w11).round() as u8;
                let b = (rgba[i00 + 2] as f32 * w00 + rgba[i10 + 2] as f32 * w10 + rgba[i01 + 2] as f32 * w01 + rgba[i11 + 2] as f32 * w11).round() as u8;

                let di = ((dy * self.width + dx) * 4) as usize;
                self.data[di] = b;
                self.data[di + 1] = g;
                self.data[di + 2] = r;
                self.data[di + 3] = 255;
            }
        }
        Ok(())
    }
}

#[inline]
pub fn unpack_rgb(hex: u32) -> (u8, u8, u8) {
    (((hex >> 16) & 0xFF) as u8, ((hex >> 8) & 0xFF) as u8, (hex & 0xFF) as u8)
}
