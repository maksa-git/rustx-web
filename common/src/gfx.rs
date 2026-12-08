use fontdue::{Font, FontSettings};
use std::collections::HashMap;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, Drawable, Gcontext, ImageFormat};
use x11rb::rust_connection::RustConnection;

const FONT_REG_BYTES: &[u8] = include_bytes!("../../shell/assets/font-regular.ttf");
const FONT_BOLD_BYTES: &[u8] = include_bytes!("../../shell/assets/font-semibold.ttf");

pub struct FontCache {
    reg: Font,
    bold: Font,
    glyphs: HashMap<(char, u32, bool), (fontdue::Metrics, Vec<u8>)>,
}

impl Default for FontCache {
    fn default() -> Self {
        Self::new()
    }
}

impl FontCache {
    pub fn new() -> Self {
        let reg = Font::from_bytes(FONT_REG_BYTES, FontSettings::default())
            .expect("Failed to load embedded regular font");
        let bold = Font::from_bytes(FONT_BOLD_BYTES, FontSettings::default())
            .expect("Failed to load embedded semibold font");
        Self {
            reg,
            bold,
            glyphs: HashMap::new(),
        }
    }

    pub fn rasterize_w(&mut self, ch: char, px: f32, bold: bool) -> &(fontdue::Metrics, Vec<u8>) {
        let key = (ch, (px * 10.0) as u32, bold);
        let font = if bold { &self.bold } else { &self.reg };
        self.glyphs
            .entry(key)
            .or_insert_with(|| font.rasterize(ch, px))
    }

    pub fn rasterize(&mut self, ch: char, px: f32) -> &(fontdue::Metrics, Vec<u8>) {
        self.rasterize_w(ch, px, false)
    }

    pub fn measure_text_w(&mut self, text: &str, px: f32, bold: bool) -> i32 {
        let mut w = 0.0f32;
        for ch in text.chars() {
            let (m, _) = self.rasterize_w(ch, px, bold);
            w += m.advance_width;
        }
        w.ceil() as i32
    }

    pub fn measure_text_bold(&mut self, text: &str, px: f32) -> i32 {
        self.measure_text_w(text, px, true)
    }

    pub fn measure_text(&mut self, text: &str, px: f32) -> i32 {
        self.measure_text_w(text, px, false)
    }
}

/// 32-bit BGRA software canvas matching X11 24-bit TrueColor ZPixmap layout.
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

    pub fn fill_rounded_rect(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        radius: i32,
        color: u32,
        alpha: u8,
    ) {
        self.fill_vgradient_rounded_rect(x, y, w, h, radius, color, color, alpha);
    }

    pub fn fill_vgradient_rect(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        top_col: u32,
        bot_col: u32,
        alpha: u8,
    ) {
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

    pub fn stroke_rounded_rect(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        radius: i32,
        color: u32,
        alpha: u8,
    ) {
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

    /// Draws an antialiased circular annulus `[r_in, r_out]` with an optional top or top-right notch.
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_ring_arc(
        &mut self,
        cx: i32,
        cy: i32,
        r_in: f32,
        r_out: f32,
        gap_top: bool,
        gap_top_right: bool,
        color: u32,
        alpha: u8,
    ) {
        let (r, g, b) = unpack_rgb(color);
        let r_ceil = r_out.ceil() as i32 + 1;
        let gap_half = ((r_out - r_in).max(1.2) * 1.15).max(1.8);
        for dy in -r_ceil..=r_ceil {
            for dx in -r_ceil..=r_ceil {
                let fx = dx as f32;
                let fy = dy as f32;
                if gap_top && fy < 0.0 && fx.abs() < gap_half {
                    continue;
                }
                if gap_top_right && fy < 0.5 && fx > 0.5 && fy > -gap_half * 1.8 {
                    continue;
                }
                let dist = (fx * fx + fy * fy).sqrt();
                let cov_out = (r_out + 0.5 - dist).clamp(0.0, 1.0);
                let cov_in = (dist - (r_in - 0.5)).clamp(0.0, 1.0);
                let cov = cov_out.min(cov_in);
                if cov > 0.0 {
                    self.blend_pixel(cx + dx, cy + dy, r, g, b, ((alpha as f32) * cov) as u8);
                }
            }
        }
    }

    pub fn draw_text_w(
        &mut self,
        fonts: &mut FontCache,
        text: &str,
        x: i32,
        baseline_y: i32,
        px: f32,
        color: u32,
        bold: bool,
    ) {
        let (r, g, b) = unpack_rgb(color);
        let mut cursor_x = x as f32;
        for ch in text.chars() {
            let (metrics, bitmap) = {
                let entry = fonts.rasterize_w(ch, px, bold);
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

    pub fn draw_text_bold(
        &mut self,
        fonts: &mut FontCache,
        text: &str,
        x: i32,
        baseline_y: i32,
        px: f32,
        color: u32,
    ) {
        self.draw_text_w(fonts, text, x, baseline_y, px, color, true);
    }

    pub fn draw_text(
        &mut self,
        fonts: &mut FontCache,
        text: &str,
        x: i32,
        baseline_y: i32,
        px: f32,
        color: u32,
    ) {
        self.draw_text_w(fonts, text, x, baseline_y, px, color, false);
    }

    /// Alpha-blends a straight RGBA8888 bitmap onto the canvas.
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

    /// Blits canvas to X11 drawable at `(0, 0)` in <= 128 KB strips.
    pub fn put_to_x11(&self, conn: &RustConnection, drawable: Drawable, gc: Gcontext, depth: u8) {
        self.put_to_x11_at(conn, drawable, gc, depth, 0, 0);
    }

    /// Blits a clamped sub-rectangle `(rx, ry, rw, rh)` of the canvas to an X11 drawable in <= 128 KB strips.
    #[allow(clippy::too_many_arguments)]
    pub fn put_subrect_to_x11(
        &self,
        conn: &RustConnection,
        drawable: Drawable,
        gc: Gcontext,
        depth: u8,
        rx: i32,
        ry: i32,
        rw: i32,
        rh: i32,
    ) {
        if rw <= 0 || rh <= 0 || self.width == 0 || self.height == 0 {
            return;
        }
        let x0 = rx.clamp(0, self.width as i32);
        let y0 = ry.clamp(0, self.height as i32);
        let x1 = rx.saturating_add(rw).clamp(0, self.width as i32);
        let y1 = ry.saturating_add(rh).clamp(0, self.height as i32);
        let w = (x1 - x0) as usize;
        let h = (y1 - y0) as usize;
        if w == 0 || h == 0 {
            return;
        }

        let full_row_bytes = (self.width as usize) * 4;
        let sub_row_bytes = w * 4;
        let max_rows = (131_072 / sub_row_bytes).max(1);

        if x0 == 0 && w == self.width as usize {
            let mut dy = 0usize;
            while dy < h {
                let chunk_h = (h - dy).min(max_rows);
                let start = (y0 as usize + dy) * full_row_bytes;
                let end = start + chunk_h * full_row_bytes;
                if end > self.data.len() {
                    break;
                }
                let _ = conn.put_image(
                    ImageFormat::Z_PIXMAP,
                    drawable,
                    gc,
                    w as u16,
                    chunk_h as u16,
                    0,
                    (y0 as usize + dy) as i16,
                    0,
                    depth,
                    &self.data[start..end],
                );
                dy += chunk_h;
            }
        } else {
            let max_chunk_rows = h.min(max_rows);
            let mut chunk_buf = vec![0u8; max_chunk_rows * sub_row_bytes];
            let x_off = (x0 as usize) * 4;
            let mut dy = 0usize;
            while dy < h {
                let chunk_h = (h - dy).min(max_chunk_rows);
                for r in 0..chunk_h {
                    let src_start = (y0 as usize + dy + r) * full_row_bytes + x_off;
                    let src_end = src_start + sub_row_bytes;
                    if src_end > self.data.len() {
                        break;
                    }
                    let dst_start = r * sub_row_bytes;
                    chunk_buf[dst_start..dst_start + sub_row_bytes]
                        .copy_from_slice(&self.data[src_start..src_end]);
                }
                let chunk_len = chunk_h * sub_row_bytes;
                let _ = conn.put_image(
                    ImageFormat::Z_PIXMAP,
                    drawable,
                    gc,
                    w as u16,
                    chunk_h as u16,
                    x0 as i16,
                    (y0 as usize + dy) as i16,
                    0,
                    depth,
                    &chunk_buf[..chunk_len],
                );
                dy += chunk_h;
            }
        }
        let _ = conn.flush();
    }

    /// Blits canvas to X11 drawable at `(dst_x, dst_y)` in <= 128 KB strips to respect max request size limits.
    pub fn put_to_x11_at(
        &self,
        conn: &RustConnection,
        drawable: Drawable,
        gc: Gcontext,
        depth: u8,
        dst_x: i16,
        dst_y: i16,
    ) {
        let row_bytes = (self.width * 4) as usize;
        if row_bytes == 0 {
            return;
        }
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
                dst_x,
                dst_y.saturating_add(y as i16),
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

    pub fn fill_rounded_rect(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        radius: i32,
        color: u32,
        alpha: u8,
    ) {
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

    pub fn stroke_rounded_rect(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        radius: i32,
        color: u32,
        alpha: u8,
    ) {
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

    #[allow(clippy::too_many_arguments)]
    pub fn stroke_ring_arc(
        &mut self,
        cx: i32,
        cy: i32,
        r_in: f32,
        r_out: f32,
        gap_top: bool,
        gap_top_right: bool,
        color: u32,
        alpha: u8,
    ) {
        self.inner.stroke_ring_arc(
            self.s(cx),
            self.s(cy),
            r_in * self.scale,
            r_out * self.scale,
            gap_top,
            gap_top_right,
            color,
            alpha,
        );
    }

    pub fn draw_text_w(
        &mut self,
        fonts: &mut FontCache,
        text: &str,
        x: i32,
        baseline_y: i32,
        px: f32,
        color: u32,
        bold: bool,
    ) {
        self.inner
            .draw_text_w(fonts, text, self.s(x), self.s(baseline_y), px * self.scale, color, bold);
    }

    pub fn draw_text_bold(
        &mut self,
        fonts: &mut FontCache,
        text: &str,
        x: i32,
        baseline_y: i32,
        px: f32,
        color: u32,
    ) {
        self.draw_text_w(fonts, text, x, baseline_y, px, color, true);
    }

    pub fn draw_text(
        &mut self,
        fonts: &mut FontCache,
        text: &str,
        x: i32,
        baseline_y: i32,
        px: f32,
        color: u32,
    ) {
        self.draw_text_w(fonts, text, x, baseline_y, px, color, false);
    }

    pub fn measure_text_w(&self, fonts: &mut FontCache, text: &str, px: f32, bold: bool) -> i32 {
        ((fonts.measure_text_w(text, px * self.scale, bold) as f32) / self.scale).ceil() as i32
    }

    pub fn measure_text_bold(&self, fonts: &mut FontCache, text: &str, px: f32) -> i32 {
        self.measure_text_w(fonts, text, px, true)
    }

    pub fn measure_text(&self, fonts: &mut FontCache, text: &str, px: f32) -> i32 {
        self.measure_text_w(fonts, text, px, false)
    }

    pub fn truncate_text_w(&self, fonts: &mut FontCache, text: &str, px: f32, max_w: i32, bold: bool) -> String {
        if self.measure_text_w(fonts, text, px, bold) <= max_w {
            return text.to_string();
        }
        let mut out = String::new();
        for ch in text.chars() {
            let mut cand = out.clone();
            cand.push(ch);
            cand.push('…');
            if self.measure_text_w(fonts, &cand, px, bold) > max_w {
                break;
            }
            out.push(ch);
        }
        if out.is_empty() {
            "…".to_string()
        } else {
            out.push('…');
            out
        }
    }

    pub fn truncate_text_bold(&self, fonts: &mut FontCache, text: &str, px: f32, max_w: i32) -> String {
        self.truncate_text_w(fonts, text, px, max_w, true)
    }

    pub fn truncate_text(&self, fonts: &mut FontCache, text: &str, px: f32, max_w: i32) -> String {
        self.truncate_text_w(fonts, text, px, max_w, false)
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

#[inline]
pub fn unpack_rgb(hex: u32) -> (u8, u8, u8) {
    (((hex >> 16) & 0xFF) as u8, ((hex >> 8) & 0xFF) as u8, (hex & 0xFF) as u8)
}

/// Unions two optional `(x, y, w, h)` pixel rectangles, ignoring non-positive sizes.
pub fn union_expose_rect(
    cur: Option<(i32, i32, i32, i32)>,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> Option<(i32, i32, i32, i32)> {
    if w <= 0 || h <= 0 {
        return cur;
    }
    match cur {
        None => Some((x, y, w, h)),
        Some((cx, cy, cw, ch)) => {
            let nx0 = cx.min(x);
            let ny0 = cy.min(y);
            let nx1 = cx.saturating_add(cw).max(x.saturating_add(w));
            let ny1 = cy.saturating_add(ch).max(y.saturating_add(h));
            Some((nx0, ny0, nx1 - nx0, ny1 - ny0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn union_expose_rect_merges_and_ignores_empty() {
        assert_eq!(union_expose_rect(None, 10, 20, 0, 30), None);
        assert_eq!(union_expose_rect(None, 10, 20, 50, -5), None);
        let r1 = union_expose_rect(None, 10, 20, 50, 40);
        assert_eq!(r1, Some((10, 20, 50, 40)));
        let r2 = union_expose_rect(r1, 0, 0, 0, 0);
        assert_eq!(r2, Some((10, 20, 50, 40)));
        let r3 = union_expose_rect(r2, 40, 10, 30, 80);
        assert_eq!(r3, Some((10, 10, 60, 80)));
    }
}
