use fontdue::{Font, FontSettings};
use std::collections::HashMap;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, Drawable, Gcontext, ImageFormat};
use x11rb::rust_connection::RustConnection;

const FONT_REG_BYTES: &[u8] = include_bytes!("../../shell/assets/font-regular.ttf");
const FONT_BOLD_BYTES: &[u8] = include_bytes!("../../shell/assets/font-regular.ttf");
const FONT_FALLBACK_BYTES: &[u8] = include_bytes!("../../shell/assets/font-regular.ttf");
#[cfg(feature = "mono")]
const MONO_REG_BYTES: &[u8] = include_bytes!("../../terminal/assets/mono.ttf");
#[cfg(feature = "mono")]
const MONO_BOLD_BYTES: &[u8] = include_bytes!("../../terminal/assets/mono-bold.ttf");

type Glyph = (fontdue::Metrics, Vec<u8>);

#[derive(Default)]
struct GlyphCache {
    entries: HashMap<(char, u32, bool), Glyph>,
    bytes: usize,
}

impl GlyphCache {
    fn get(&mut self, ch: char, px: f32, bold: bool, render: impl FnOnce(f32) -> Glyph) -> &Glyph {
        // Limit both the number of tiny glyphs and the bitmap storage used by
        // large zoom levels. A new generation is filled lazily after eviction.
        let px = if px.is_finite() {
            px.clamp(0.0, 512.0)
        } else {
            0.0
        };
        let key = (ch, px.to_bits(), bold);
        if (self.entries.len() >= 8192 || self.bytes >= 8 * 1024 * 1024)
            && !self.entries.contains_key(&key)
        {
            self.entries.clear();
            self.bytes = 0;
        }
        self.entries.entry(key).or_insert_with(|| {
            let glyph = render(px);
            self.bytes += glyph.1.capacity();
            glyph
        })
    }
}

#[cfg(feature = "mono")]
pub struct MonoFontCache {
    reg: Font,
    bold: Font,
    glyphs: GlyphCache,
}

#[cfg(feature = "mono")]
impl Default for MonoFontCache {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "mono")]
impl MonoFontCache {
    pub fn new() -> Self {
        let reg = Font::from_bytes(MONO_REG_BYTES, FontSettings::default())
            .expect("Failed to load embedded mono regular font");
        let bold = Font::from_bytes(MONO_BOLD_BYTES, FontSettings::default())
            .expect("Failed to load embedded mono bold font");
        Self {
            reg,
            bold,
            glyphs: GlyphCache::default(),
        }
    }

    pub fn rasterize(&mut self, ch: char, px: f32, bold: bool) -> &(fontdue::Metrics, Vec<u8>) {
        let font = if bold { &self.bold } else { &self.reg };
        self.glyphs.get(ch, px, bold, |px| font.rasterize(ch, px))
    }

    pub fn cell_w(&mut self, px: f32) -> i32 {
        let (m, _) = self.rasterize('M', px, false);
        m.advance_width.round().max(4.0) as i32
    }

    pub fn line_metrics(&self, px: f32) -> (i32, i32) {
        if let Some(lm) = self.reg.horizontal_line_metrics(px) {
            let asc = lm.ascent.ceil() as i32;
            let lh = (lm.ascent - lm.descent + lm.line_gap).ceil() as i32;
            (asc, lh.max(asc + 3))
        } else {
            ((px * 0.85).ceil() as i32, (px * 1.35).ceil() as i32)
        }
    }

    pub fn draw_mono_char(
        &mut self,
        canvas: &mut Canvas,
        ch: char,
        x: i32,
        baseline_y: i32,
        px: f32,
        color: u32,
        bold: bool,
    ) {
        let (r, g, b) = unpack_rgb(color);
        let (metrics, bitmap) = self.rasterize(ch, px, bold);
        let gx = x + metrics.xmin;
        let gy = baseline_y - metrics.height as i32 - metrics.ymin;
        for row in 0..metrics.height {
            for col in 0..metrics.width {
                let a = bitmap[row * metrics.width + col];
                if a > 0 {
                    canvas.blend_pixel(gx + col as i32, gy + row as i32, r, g, b, a);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_mono_text(
        &mut self,
        canvas: &mut Canvas,
        text: &str,
        x: i32,
        baseline_y: i32,
        px: f32,
        color: u32,
        bold: bool,
    ) {
        let cw = self.cell_w(px);
        let mut cx = x;
        for ch in text.chars() {
            if ch != ' ' && ch != '\t' {
                self.draw_mono_char(canvas, ch, cx, baseline_y, px, color, bold);
            }
            cx += cw;
        }
    }
}

pub struct FontCache {
    reg: Font,
    bold: Font,
    fallback: Font,
    glyphs: GlyphCache,
}

impl Default for FontCache {
    fn default() -> Self {
        Self::new()
    }
}

impl FontCache {
    pub fn new() -> Self {
        let reg = Font::from_bytes(FONT_REG_BYTES, FontSettings::default())
            .expect("Failed to load embedded Inter regular font");
        let bold = Font::from_bytes(FONT_BOLD_BYTES, FontSettings::default())
            .expect("Failed to load embedded UI semibold font");
        let fallback = Font::from_bytes(FONT_FALLBACK_BYTES, FontSettings::default())
            .expect("Failed to load embedded fallback font");
        Self {
            reg,
            bold,
            fallback,
            glyphs: GlyphCache::default(),
        }
    }

    pub fn rasterize_w(&mut self, ch: char, px: f32, bold: bool) -> &(fontdue::Metrics, Vec<u8>) {
        let primary = if bold { &self.bold } else { &self.reg };
        let fallback = &self.fallback;
        self.glyphs.get(ch, px, bold, |px| {
            if primary.lookup_glyph_index(ch) != 0 {
                primary.rasterize(ch, px)
            } else {
                fallback.rasterize(ch, px)
            }
        })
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
        let mut canvas = Self {
            width: 0,
            height: 0,
            data: Vec::new(),
        };
        canvas.resize(width, height);
        canvas
    }

    /// Ignore invalid or unaffordable resizes and keep the previous frame.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width > i16::MAX as u32
            || height > i16::MAX as u32
            || u64::from(width) * u64::from(height) > 64 * 1024 * 1024
        {
            return;
        }
        let needed = width as usize * height as usize * 4;
        if self
            .data
            .try_reserve_exact(needed.saturating_sub(self.data.len()))
            .is_err()
        {
            return;
        }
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
        self.data.as_chunks_mut::<4>().0.fill([b, g, r, 255]);
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32, alpha: u8) {
        let (r, g, b) = unpack_rgb(color);
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = x.saturating_add(w).min(self.width as i32);
        let y1 = y.saturating_add(h).min(self.height as i32);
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

    #[allow(clippy::too_many_arguments)]
    pub fn fill_rounded_rect_corners(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        r_tl: i32,
        r_tr: i32,
        r_br: i32,
        r_bl: i32,
        color: u32,
        alpha: u8,
    ) {
        if w <= 0 || h <= 0 || alpha == 0 {
            return;
        }
        let max_r = (w / 2).min(h / 2).max(0);
        let tl = r_tl.clamp(0, max_r) as f32;
        let tr = r_tr.clamp(0, max_r) as f32;
        let br = r_br.clamp(0, max_r) as f32;
        let bl = r_bl.clamp(0, max_r) as f32;
        let (r, g, b) = unpack_rgb(color);
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(self.width as i32);
        let y1 = (y + h).min(self.height as i32);

        for py in y0..y1 {
            for px in x0..x1 {
                let cov = rounded_rect_corners_coverage(px - x, py - y, w, h, tl, tr, br, bl);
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

    #[allow(clippy::too_many_arguments)]
    pub fn draw_wavy_segment(
        &mut self,
        x0: i32,
        x1: i32,
        cy: i32,
        amp: f32,
        wavelength: f32,
        phase: f32,
        thickness: f32,
        color: u32,
        alpha: u8,
    ) {
        if x1 <= x0 || alpha == 0 {
            return;
        }
        let (r, g, b) = unpack_rgb(color);
        let wl = wavelength.max(4.0);
        let k = std::f32::consts::TAU / wl;
        let half_t = (thickness * 0.5).max(0.5);
        let pad_y = (amp.abs() + half_t + 2.0).ceil() as i32;
        let px_start = x0.max(0);
        let px_end = x1.min(self.width as i32 - 1);
        let py_start = (cy - pad_y).max(0);
        let py_end = (cy + pad_y).min(self.height as i32 - 1);

        for px in px_start..=px_end {
            let dx = (px - x0) as f32 + 0.5;
            let ang = phase + dx * k;
            let wy = cy as f32 + 0.5 + amp * ang.sin();
            let slope = amp * k * ang.cos();
            let norm = (1.0 + slope * slope).sqrt();
            // Round endcaps at x0 and x1
            let cap_dx = if dx < half_t {
                half_t - dx
            } else if px as f32 + 0.5 > x1 as f32 - half_t {
                (px as f32 + 0.5) - (x1 as f32 - half_t)
            } else {
                0.0
            };
            for py in py_start..=py_end {
                let dy = (py as f32 + 0.5 - wy) / norm;
                let dist = (dy * dy + cap_dx * cap_dx).sqrt();
                let cov = (half_t + 0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, r, g, b, ((alpha as f32) * cov) as u8);
                }
            }
        }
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

    pub fn draw_top_specular(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        radius: i32,
        color: u32,
        alpha: u8,
    ) {
        let inset = radius.max(4);
        if w <= inset * 2 + 2 {
            return;
        }
        let (r, g, b) = unpack_rgb(color);
        let start = x + inset;
        let end = x + w - inset;
        for px in start..end {
            let edge_dist = (px - start).min(end - 1 - px);
            let fade = if edge_dist < 6 {
                (edge_dist as f32 + 1.0) / 6.0
            } else {
                1.0
            };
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
                let in_corner =
                    (lx < rad || lx > w as f32 - rad) && (ly < rad || ly > h as f32 - rad);
                if in_corner {
                    let dx = if lx < rad {
                        rad - lx
                    } else {
                        lx - (w as f32 - rad)
                    };
                    let dy = if ly < rad {
                        rad - ly
                    } else {
                        ly - (h as f32 - rad)
                    };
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

    /// Draws an antialiased circular arc segment `[r_in, r_out]` from `start_angle` spanning `sweep`
    /// radians with rounded capsule endcaps (used for `AdwSpinner`).
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_arc_segment(
        &mut self,
        cx: i32,
        cy: i32,
        r_in: f32,
        r_out: f32,
        start_angle: f32,
        sweep: f32,
        color: u32,
        alpha: u8,
    ) {
        if !r_in.is_finite()
            || !r_out.is_finite()
            || !start_angle.is_finite()
            || !sweep.is_finite()
            || sweep <= 0.0
            || alpha == 0
            || self.width == 0
            || self.height == 0
        {
            return;
        }
        let r_in = r_in.max(0.0);
        if r_out <= r_in {
            return;
        }
        let max_r = (self.width.max(self.height) as f32).max(1.0) + 4.0;
        if r_out > max_r && r_in > max_r {
            return;
        }
        let tau = std::f32::consts::TAU;
        let sweep = sweep.min(tau);
        let start = start_angle.rem_euclid(tau);
        let mid_r = (r_in + r_out) * 0.5;
        let cap_r = (r_out - r_in) * 0.5;
        let (sx, sy) = (start.cos() * mid_r, start.sin() * mid_r);
        let end = start + sweep;
        let (ex, ey) = (end.cos() * mid_r, end.sin() * mid_r);
        let (r, g, b) = unpack_rgb(color);
        let pad = r_out.ceil() + 2.0;
        let max_x = (self.width - 1) as f32;
        let max_y = (self.height - 1) as f32;
        let x0_f = ((cx as f32) - pad).max(0.0);
        let x1_f = ((cx as f32) + pad).min(max_x);
        let y0_f = ((cy as f32) - pad).max(0.0);
        let y1_f = ((cy as f32) + pad).min(max_y);
        if x0_f > x1_f || y0_f > y1_f {
            return;
        }
        let x0 = x0_f.floor() as i32;
        let x1 = x1_f.ceil().min(max_x) as i32;
        let y0 = y0_f.floor() as i32;
        let y1 = y1_f.ceil().min(max_y) as i32;

        for py in y0..=y1 {
            let fy = (py as f32) - (cy as f32);
            for px in x0..=x1 {
                let fx = (px as f32) - (cx as f32);
                let ang = fy.atan2(fx).rem_euclid(tau);
                let rel = (ang - start).rem_euclid(tau);
                let cov = if rel <= sweep {
                    let dist = (fx * fx + fy * fy).sqrt();
                    let cov_out = (r_out + 0.5 - dist).clamp(0.0, 1.0);
                    let cov_in = (dist - (r_in - 0.5)).clamp(0.0, 1.0);
                    cov_out.min(cov_in)
                } else {
                    let d_start = ((fx - sx) * (fx - sx) + (fy - sy) * (fy - sy)).sqrt();
                    let d_end = ((fx - ex) * (fx - ex) + (fy - ey) * (fy - ey)).sqrt();
                    let cap_d = d_start.min(d_end);
                    (cap_r + 0.5 - cap_d).clamp(0.0, 1.0)
                };
                if cov > 0.0 {
                    self.blend_pixel(px, py, r, g, b, ((alpha as f32) * cov) as u8);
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
            let (metrics, bitmap) = fonts.rasterize_w(ch, px, bold);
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
        if u64::from(src_w) * u64::from(src_h) > (rgba.len() / 4) as u64 {
            return;
        }
        let x1 = (i64::from(dst_x) + i64::from(src_w)).min(i64::from(self.width)) as i32;
        let y1 = (i64::from(dst_y) + i64::from(src_h)).min(i64::from(self.height)) as i32;
        for y in dst_y.max(0)..y1 {
            for x in dst_x.max(0)..x1 {
                let idx =
                    (y.abs_diff(dst_y) as usize * src_w as usize + x.abs_diff(dst_x) as usize) * 4;
                self.blend_pixel(x, y, rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]);
            }
        }
    }

    pub fn draw_line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: u32, alpha: u8) {
        let (r, g, b) = unpack_rgb(color);
        let dx = (x1 - x0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let dy = -(y1 - y0).abs();
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        let mut cx = x0;
        let mut cy = y0;
        loop {
            self.blend_pixel(cx, cy, r, g, b, alpha);
            if cx == x1 && cy == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                cx += sx;
            }
            if e2 <= dx {
                err += dx;
                cy += sy;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_sparkline(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        samples: &[f32],
        max_val: f32,
        stroke_col: u32,
        fill_col: u32,
    ) {
        if w <= 1 || h <= 2 || samples.is_empty() {
            return;
        }
        let max_v = max_val.max(0.001);
        let (fr, fg, fb) = unpack_rgb(fill_col);
        let mut prev_pt: Option<(i32, i32)> = None;
        for col in 0..w {
            let pos = if samples.len() == 1 {
                0.0
            } else {
                (col as f32) * ((samples.len() - 1) as f32) / ((w - 1).max(1) as f32)
            };
            let idx0 = (pos.floor() as usize).min(samples.len() - 1);
            let idx1 = (idx0 + 1).min(samples.len() - 1);
            let frac = pos - idx0 as f32;
            let val = samples[idx0] * (1.0 - frac) + samples[idx1] * frac;
            let norm = (val / max_v).clamp(0.0, 1.0);
            let top_y = y + h - 1 - ((norm * (h - 2) as f32).round() as i32);
            let px = x + col;
            let span_h = (y + h - 1 - top_y).max(1);
            for py in top_y..(y + h) {
                let fade = 1.0 - ((py - top_y) as f32 / span_h as f32).clamp(0.0, 1.0);
                let a = (14.0 + fade * 74.0) as u8;
                self.blend_pixel(px, py, fr, fg, fb, a);
            }
            if let Some((lx, ly)) = prev_pt {
                self.draw_line(lx, ly, px, top_y, stroke_col, 255);
                self.draw_line(lx, ly + 1, px, top_y + 1, stroke_col, 140);
            }
            prev_pt = Some((px, top_y));
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn blit_rgba_scaled_fit(
        &mut self,
        dst_x: i32,
        dst_y: i32,
        dst_w: i32,
        dst_h: i32,
        src_w: u32,
        src_h: u32,
        rgba: &[u8],
        checkerboard: bool,
    ) {
        self.blit_rgba_scaled_clipped(
            dst_x,
            dst_y,
            dst_w,
            dst_h,
            src_w,
            src_h,
            rgba,
            checkerboard,
            0,
            0,
            self.width as i32,
            self.height as i32,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn blit_rgba_scaled_clipped(
        &mut self,
        dst_x: i32,
        dst_y: i32,
        dst_w: i32,
        dst_h: i32,
        src_w: u32,
        src_h: u32,
        rgba: &[u8],
        checkerboard: bool,
        clip_x: i32,
        clip_y: i32,
        clip_w: i32,
        clip_h: i32,
    ) {
        if dst_w <= 0 || dst_h <= 0 || src_w == 0 || src_h == 0 || clip_w <= 0 || clip_h <= 0 {
            return;
        }
        if u64::from(src_w) * u64::from(src_h) > (rgba.len() / 4) as u64
            || src_w > i32::MAX as u32
            || src_h > i32::MAX as u32
        {
            return;
        }
        let cx0 = clip_x.max(0);
        let cy0 = clip_y.max(0);
        let cx1 = clip_x.saturating_add(clip_w).min(self.width as i32);
        let cy1 = clip_y.saturating_add(clip_h).min(self.height as i32);
        let x0 = dst_x.max(cx0);
        let y0 = dst_y.max(cy0);
        let x1 = dst_x.saturating_add(dst_w).min(cx1);
        let y1 = dst_y.saturating_add(dst_h).min(cy1);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let x_ratio = src_w as f32 / dst_w as f32;
        let y_ratio = src_h as f32 / dst_h as f32;

        for py in y0..y1 {
            let fy = ((py - dst_y) as f32 + 0.5) * y_ratio - 0.5;
            let sy0 = (fy.floor() as i32).clamp(0, src_h as i32 - 1) as u32;
            let sy1 = (sy0 + 1).min(src_h - 1);
            let wy = (fy - sy0 as f32).clamp(0.0, 1.0);
            for px in x0..x1 {
                if checkerboard {
                    let light = ((px / 10) + (py / 10)) & 1 == 0;
                    let (cr, cg, cb) = if light { (36, 42, 54) } else { (24, 28, 36) };
                    self.blend_pixel(px, py, cr, cg, cb, 255);
                }
                let fx = ((px - dst_x) as f32 + 0.5) * x_ratio - 0.5;
                let sx0 = (fx.floor() as i32).clamp(0, src_w as i32 - 1) as u32;
                let sx1 = (sx0 + 1).min(src_w - 1);
                let wx = (fx - sx0 as f32).clamp(0.0, 1.0);

                let offset = |x, y| (y as usize * src_w as usize + x as usize) * 4;
                let ch = crate::pixels::bilinear(
                    rgba,
                    [
                        offset(sx0, sy0),
                        offset(sx1, sy0),
                        offset(sx0, sy1),
                        offset(sx1, sy1),
                    ],
                    wx,
                    wy,
                );
                if ch[3] > 0 {
                    self.blend_pixel(px, py, ch[0], ch[1], ch[2], ch[3]);
                }
            }
        }
    }

    pub fn blit_bgra_rect(&mut self, dst_x: i32, dst_y: i32, w: u32, h: u32, bgra: &[u8]) {
        if w == 0 || h == 0 || self.width == 0 || self.height == 0 {
            return;
        }
        if u64::from(w) * u64::from(h) > (bgra.len() / 4) as u64 {
            return;
        }
        let src_row_bytes = (w as usize) * 4;
        let x0 = dst_x.max(0);
        let y0 = dst_y.max(0);
        let x1 = dst_x.saturating_add(w as i32).min(self.width as i32);
        let y1 = dst_y.saturating_add(h as i32).min(self.height as i32);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let copy_w = (x1 - x0) as usize;
        let copy_bytes = copy_w * 4;
        let sx0 = (x0 - dst_x) as usize;
        let dst_row_bytes = (self.width as usize) * 4;

        for py in y0..y1 {
            let sy = (py - dst_y) as usize;
            let src_off = sy * src_row_bytes + sx0 * 4;
            let dst_off = (py as usize) * dst_row_bytes + (x0 as usize) * 4;
            self.data[dst_off..dst_off + copy_bytes]
                .copy_from_slice(&bgra[src_off..src_off + copy_bytes]);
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
fn rounded_rect_corners_coverage(
    local_x: i32,
    local_y: i32,
    w: i32,
    h: i32,
    r_tl: f32,
    r_tr: f32,
    r_br: f32,
    r_bl: f32,
) -> f32 {
    let lx = local_x as f32 + 0.5;
    let ly = local_y as f32 + 0.5;
    let (dx, dy, rad) = if lx < r_tl && ly < r_tl {
        (r_tl - lx, r_tl - ly, r_tl)
    } else if lx > w as f32 - r_tr && ly < r_tr {
        (lx - (w as f32 - r_tr), r_tr - ly, r_tr)
    } else if lx < r_bl && ly > h as f32 - r_bl {
        (r_bl - lx, ly - (h as f32 - r_bl), r_bl)
    } else if lx > w as f32 - r_br && ly > h as f32 - r_br {
        (lx - (w as f32 - r_br), ly - (h as f32 - r_br), r_br)
    } else {
        return 1.0;
    };
    if rad <= 0.0 {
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
fn rounded_rect_coverage(local_x: i32, local_y: i32, w: i32, h: i32, rad: f32) -> f32 {
    rounded_rect_corners_coverage(local_x, local_y, w, h, rad, rad, rad, rad)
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
        let p1 = self.s(pos.saturating_add(len));
        (p0, p1.saturating_sub(p0).max(1))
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
        let sr = if radius <= 0 { 0 } else { self.s(radius).max(1) };
        self.inner
            .fill_rounded_rect(sx, sy, sw, sh, sr, color, alpha);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_rounded_rect_corners(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        r_tl: i32,
        r_tr: i32,
        r_br: i32,
        r_bl: i32,
        color: u32,
        alpha: u8,
    ) {
        let (sx, sw) = self.span(x, w);
        let (sy, sh) = self.span(y, h);
        self.inner.fill_rounded_rect_corners(
            sx,
            sy,
            sw,
            sh,
            self.s(r_tl),
            self.s(r_tr),
            self.s(r_br),
            self.s(r_bl),
            color,
            alpha,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_wavy_segment(
        &mut self,
        x0: i32,
        x1: i32,
        cy: i32,
        amp: f32,
        wavelength: f32,
        phase: f32,
        thickness: f32,
        color: u32,
        alpha: u8,
    ) {
        self.inner.draw_wavy_segment(
            self.s(x0),
            self.s(x1),
            self.s(cy),
            amp * self.scale,
            wavelength * self.scale,
            phase,
            thickness * self.scale,
            color,
            alpha,
        );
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
        self.inner
            .stroke_rounded_rect(sx, sy, sw, sh, sr, color, alpha);
    }

    pub fn draw_top_specular(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        radius: i32,
        color: u32,
        alpha: u8,
    ) {
        let (sx, sw) = self.span(x, w);
        let sr = self.s(radius).max(1);
        self.inner
            .draw_top_specular(sx, self.s(y), sw, sr, color, alpha);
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

    #[allow(clippy::too_many_arguments)]
    pub fn stroke_arc_segment(
        &mut self,
        cx: i32,
        cy: i32,
        r_in: f32,
        r_out: f32,
        start_angle: f32,
        sweep: f32,
        color: u32,
        alpha: u8,
    ) {
        self.inner.stroke_arc_segment(
            self.s(cx),
            self.s(cy),
            r_in * self.scale,
            r_out * self.scale,
            start_angle,
            sweep,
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
        self.inner.draw_text_w(
            fonts,
            text,
            self.s(x),
            self.s(baseline_y),
            px * self.scale,
            color,
            bold,
        );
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

    pub fn truncate_text_w(
        &self,
        fonts: &mut FontCache,
        text: &str,
        px: f32,
        max_w: i32,
        bold: bool,
    ) -> String {
        let px = px * self.scale;
        let fits = |width: f32| (width.ceil() / self.scale).ceil() <= max_w as f32;
        let ellipsis = fonts.rasterize_w('…', px, bold).0.advance_width;
        let mut width = 0.0;
        let mut end = 0;
        for (i, ch) in text.char_indices() {
            width += fonts.rasterize_w(ch, px, bold).0.advance_width;
            if !fits(width) {
                return if fits(ellipsis) {
                    format!("{}…", &text[..end])
                } else {
                    String::new()
                };
            }
            if fits(width + ellipsis) {
                end = i + ch.len_utf8();
            }
        }
        text.to_owned()
    }

    pub fn truncate_text_bold(
        &self,
        fonts: &mut FontCache,
        text: &str,
        px: f32,
        max_w: i32,
    ) -> String {
        self.truncate_text_w(fonts, text, px, max_w, true)
    }

    pub fn truncate_text(&self, fonts: &mut FontCache, text: &str, px: f32, max_w: i32) -> String {
        self.truncate_text_w(fonts, text, px, max_w, false)
    }

    pub fn draw_stroke_dot(&mut self, x: i32, y: i32, color: u32, alpha: u8) {
        let d = self.scale.round().max(1.0) as i32;
        self.inner
            .fill_rect(self.s(x), self.s(y), d, d, color, alpha);
    }

    pub fn blit_rgba_scaled(&mut self, x: i32, y: i32, w: u32, h: u32, rgba: &[u8]) {
        self.inner.blit_rgba(self.s(x), self.s(y), w, h, rgba);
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
        let (sx, sw) = self.span(x, w);
        let (sy, sh) = self.span(y, h);
        self.inner
            .fill_vgradient_rect(sx, sy, sw, sh, top_col, bot_col, alpha);
    }

    pub fn draw_line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: u32, alpha: u8) {
        self.inner
            .draw_line(self.s(x0), self.s(y0), self.s(x1), self.s(y1), color, alpha);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_sparkline(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        samples: &[f32],
        max_val: f32,
        stroke_col: u32,
        fill_col: u32,
    ) {
        let (sx, sw) = self.span(x, w);
        let (sy, sh) = self.span(y, h);
        self.inner
            .fill_sparkline(sx, sy, sw, sh, samples, max_val, stroke_col, fill_col);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn blit_rgba_scaled_fit(
        &mut self,
        dst_x: i32,
        dst_y: i32,
        dst_w: i32,
        dst_h: i32,
        src_w: u32,
        src_h: u32,
        rgba: &[u8],
        checkerboard: bool,
    ) {
        let (sx, sw) = self.span(dst_x, dst_w);
        let (sy, sh) = self.span(dst_y, dst_h);
        self.inner
            .blit_rgba_scaled_fit(sx, sy, sw, sh, src_w, src_h, rgba, checkerboard);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn blit_rgba_scaled_clipped(
        &mut self,
        dst_x: i32,
        dst_y: i32,
        dst_w: i32,
        dst_h: i32,
        src_w: u32,
        src_h: u32,
        rgba: &[u8],
        checkerboard: bool,
        clip_x: i32,
        clip_y: i32,
        clip_w: i32,
        clip_h: i32,
    ) {
        let (sx, sw) = self.span(dst_x, dst_w);
        let (sy, sh) = self.span(dst_y, dst_h);
        let (cx, cw) = self.span(clip_x, clip_w);
        let (cy, ch) = self.span(clip_y, clip_h);
        self.inner.blit_rgba_scaled_clipped(
            sx,
            sy,
            sw,
            sh,
            src_w,
            src_h,
            rgba,
            checkerboard,
            cx,
            cy,
            cw,
            ch,
        );
    }

    pub fn blit_bgra_rect(&mut self, dst_x: i32, dst_y: i32, w: u32, h: u32, bgra: &[u8]) {
        self.inner
            .blit_bgra_rect(self.s(dst_x), self.s(dst_y), w, h, bgra);
    }

    pub fn blit_canvas_rounded_scaled(&mut self, x: i32, y: i32, radius: i32, src: &Canvas) {
        let sr = self.s(radius).max(1);
        self.inner
            .blit_canvas_rounded(self.s(x), self.s(y), sr, src);
    }
}

#[inline]
pub fn unpack_rgb(hex: u32) -> (u8, u8, u8) {
    (
        ((hex >> 16) & 0xFF) as u8,
        ((hex >> 8) & 0xFF) as u8,
        (hex & 0xFF) as u8,
    )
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
            Some((nx0, ny0, nx1.saturating_sub(nx0), ny1.saturating_sub(ny0)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_cache_is_bounded_across_zoom_changes() {
        let mut cache = GlyphCache::default();
        for i in 0..10_000 {
            cache.get('a', i as f32 / 100.0, false, |_| {
                (Default::default(), Vec::new())
            });
        }
        assert!(cache.entries.len() < 8192);
        cache.get('a', 250.0, false, |_| {
            (Default::default(), vec![0; 8 * 1024 * 1024])
        });
        cache.get('b', 10.0, false, |_| (Default::default(), vec![0; 2]));
        assert_eq!(cache.bytes, 2);
    }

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

    #[test]
    fn impossible_dimensions_leave_last_frame_intact() {
        let mut canvas = Canvas::new(2, 2);
        canvas.resize(65535, 65535);
        canvas.blit_rgba(0, 0, u32::MAX, u32::MAX, &[]);
        canvas.blit_rgba_scaled_fit(0, 0, 2, 2, u32::MAX, u32::MAX, &[], false);
        canvas.blit_bgra_rect(0, 0, u32::MAX, u32::MAX, &[]);
        assert_eq!((canvas.width, canvas.height), (2, 2));
        assert_eq!(canvas.data, [0; 16]);
    }

    #[test]
    fn ui_fonts_and_fallback_glyphs_load() {
        let mut fc = FontCache::new();
        let mut canvas = Canvas::new(1, 1);
        let sc = ScaledCanvas::new(&mut canvas, 1.25);
        assert_eq!(sc.truncate_text(&mut fc, "éΩ", 16.0, 0), "");
        let text = sc.truncate_text(&mut fc, "éΩ…abcdefg", 16.0, 42);
        assert!(text.ends_with('…'));
        assert!(sc.measure_text(&mut fc, &text, 16.0) <= 42);
        let (ma, ba) = fc.rasterize_w('A', 16.0, false);
        assert!(ma.advance_width > 0.0 && !ba.is_empty());
        let (mb, bb) = fc.rasterize_w('9', 24.0, true);
        assert!(mb.advance_width > 0.0 && !bb.is_empty());
        // Symbols outside small subset fall back to Inter cleanly
        let (mpi, bpi) = fc.rasterize_w('π', 16.0, false);
        assert!(mpi.advance_width > 0.0 && !bpi.is_empty());
        let (mbs, bbs) = fc.rasterize_w('⌫', 16.0, true);
        assert!(mbs.advance_width > 0.0 && !bbs.is_empty());
    }

    #[test]
    fn stroke_arc_segment_handles_edge_cases() {
        let mut canvas = Canvas::new(48, 48);
        let tau = std::f32::consts::TAU;
        // All non-finite, zero-sweep, or out-of-range inputs must be no-ops without panic/overflow.
        canvas.stroke_arc_segment(24, 24, f32::NAN, 10.0, 0.0, 1.5, 0x3584E4, 255);
        canvas.stroke_arc_segment(24, 24, 6.0, f32::NAN, 0.0, 1.5, 0x3584E4, 255);
        canvas.stroke_arc_segment(24, 24, 6.0, f32::INFINITY, 0.0, 1.5, 0x3584E4, 255);
        canvas.stroke_arc_segment(24, 24, 6.0, 10.0, f32::NAN, 1.5, 0x3584E4, 255);
        canvas.stroke_arc_segment(24, 24, 6.0, 10.0, 0.0, f32::NAN, 0x3584E4, 255);
        canvas.stroke_arc_segment(24, 24, 6.0, 10.0, 0.0, f32::INFINITY, 0x3584E4, 255);
        canvas.stroke_arc_segment(24, 24, 6.0, 10.0, 0.0, 0.0, 0x3584E4, 255);
        canvas.stroke_arc_segment(24, 24, 1e9, 1e10, 0.0, 1.5, 0x3584E4, 255);
        canvas.stroke_arc_segment(i32::MAX, i32::MAX, 6.0, 1e10, 0.0, 1.5, 0x3584E4, 255);
        canvas.stroke_arc_segment(i32::MIN, i32::MIN, 6.0, 10.0, 0.0, 1.5, 0x3584E4, 255);
        assert!(canvas.data.iter().all(|&b| b == 0));

        // Negative r_in clamps to 0 and draws safely; extreme r_out with r_in=0 does not overflow.
        canvas.stroke_arc_segment(24, 24, -4.0, 1e10, 0.0, 1.5, 0x3584E4, 255);
        assert!(canvas.data.iter().any(|&b| b != 0));

        // Valid full-circle sweep writes expected pixels around radius mid-point.
        let mut clean = Canvas::new(48, 48);
        clean.stroke_arc_segment(24, 24, 8.0, 12.0, 0.0, tau, 0x3584E4, 255);
        let right_idx = (24 * 48 + 34) * 4;
        assert_eq!(
            &clean.data[right_idx..right_idx + 4],
            &[0xE4, 0x84, 0x35, 0xFF],
            "expected exact BGRA blue arc pixel to be drawn"
        );
        let center_idx = (24 * 48 + 24) * 4;
        assert_eq!(clean.data[center_idx + 3], 0, "center of hollow ring must stay empty");
    }
}
