use rustx_common::gfx::{unpack_rgb, Canvas};
use x11rb::protocol::shape::{ConnectionExt as ShapeExt, SK, SO};
use x11rb::protocol::xproto::{ClipOrdering, Rectangle, Window};
use x11rb::rust_connection::RustConnection;

#[allow(dead_code)]
pub const GLASS_RIM: u32 = 0xFFFFFF;
pub const GLASS_RIM_ALPHA: u8 = 20;

/// Generates `YX_BANDED`-sorted bounding rectangles for a rounded rectangle window mask.
pub fn rounded_shape_rects(w: u32, h: u32, radius: i32) -> Vec<Rectangle> {
    if radius <= 0 || w < 4 || h < 4 {
        return vec![Rectangle {
            x: 0,
            y: 0,
            width: w.min(u16::MAX as u32) as u16,
            height: h.min(u16::MAX as u32) as u16,
        }];
    }
    let wi = w as i32;
    let hi = h as i32;
    let r = radius.min(wi / 2).min(hi / 2);
    if r <= 0 {
        return vec![Rectangle {
            x: 0,
            y: 0,
            width: wi as u16,
            height: hi as u16,
        }];
    }

    let rf = r as f32;
    let mut rects = Vec::with_capacity((r as usize) * 2 + 1);

    for row in 0..r {
        let dy = rf - (row as f32 + 0.5);
        let dx = (rf * rf - dy * dy).max(0.0).sqrt();
        let inset = (rf - dx).floor().max(0.0) as i32;
        let rw = (wi - inset * 2).max(1);
        rects.push(Rectangle {
            x: inset as i16,
            y: row as i16,
            width: rw as u16,
            height: 1,
        });
    }

    let mid_h = hi - r * 2;
    if mid_h > 0 {
        rects.push(Rectangle {
            x: 0,
            y: r as i16,
            width: wi as u16,
            height: mid_h as u16,
        });
    }

    for row in 0..r {
        let dy = (row as f32 + 0.5).min(rf);
        let dx = (rf * rf - dy * dy).max(0.0).sqrt();
        let inset = (rf - dx).floor().max(0.0) as i32;
        let rw = (wi - inset * 2).max(1);
        rects.push(Rectangle {
            x: inset as i16,
            y: (hi - r + row) as i16,
            width: rw as u16,
            height: 1,
        });
    }

    rects
}

pub fn apply_rounded_shape(conn: &RustConnection, win: Window, w: u32, h: u32, radius: i32) {
    let rects = rounded_shape_rects(w, h, radius);
    let _ = conn.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::YX_BANDED, win, 0, 0, &rects);
}

#[allow(dead_code)]
pub fn desktop_tint_alpha(transparency: bool) -> u8 {
    if transparency { 177 } else { 255 }
}

#[allow(dead_code)]
pub fn desktop_tint_alpha_for(transparency: bool, is_light: bool) -> u8 {
    if !transparency {
        255
    } else if is_light {
        238
    } else {
        232
    }
}

/// Returns `(outer_col, outer_alpha, inner_col, inner_alpha)` neutral hairline rim colors.
pub fn rim_colors(is_light: bool) -> (u32, u8, u32, u8) {
    if is_light {
        (0x000000, 24, 0xFFFFFF, 40)
    } else {
        (0x000000, 56, 0xFFFFFF, GLASS_RIM_ALPHA)
    }
}

/// Cached 1/4-resolution Gaussian-blurred wallpaper backdrop.
pub struct BackdropBlur {
    sw: u32,
    sh: u32,
    bw: u32,
    bh: u32,
    data: Vec<u8>,
}

impl BackdropBlur {
    pub fn from_wallpaper(src: &Canvas) -> Self {
        let sw = src.width.max(1);
        let sh = src.height.max(1);
        let bw = sw.div_ceil(4).max(1);
        let bh = sh.div_ceil(4).max(1);
        let mut buf = vec![0u8; (bw * bh * 4) as usize];

        for by in 0..bh {
            let sy0 = (by * 4).min(sh - 1);
            let sy1 = (sy0 + 4).min(sh);
            for bx in 0..bw {
                let sx0 = (bx * 4).min(sw - 1);
                let sx1 = (sx0 + 4).min(sw);
                let mut rb = 0u32;
                let mut gb = 0u32;
                let mut bb = 0u32;
                let mut cnt = 0u32;
                for sy in sy0..sy1 {
                    for sx in sx0..sx1 {
                        let si = ((sy * sw + sx) * 4) as usize;
                        bb += src.data[si] as u32;
                        gb += src.data[si + 1] as u32;
                        rb += src.data[si + 2] as u32;
                        cnt += 1;
                    }
                }
                let di = ((by * bw + bx) * 4) as usize;
                let c = cnt.max(1);
                buf[di] = (bb / c) as u8;
                buf[di + 1] = (gb / c) as u8;
                buf[di + 2] = (rb / c) as u8;
                buf[di + 3] = 255;
            }
        }

        // 3-pass separable box blur (radius = 9 at 1/4 res) approximates a wide Gaussian frosted blur.
        let mut tmp = vec![0u8; buf.len()];
        let r = 9i32;
        for _ in 0..3 {
            box_blur_h(&buf, &mut tmp, bw as i32, bh as i32, r);
            box_blur_v(&tmp, &mut buf, bw as i32, bh as i32, r);
        }

        Self {
            sw,
            sh,
            bw,
            bh,
            data: buf,
        }
    }

    #[inline]
    pub fn sample_rgb(&self, sx: i32, sy: i32) -> (u8, u8, u8) {
        let fx = (sx as f32 / self.sw.max(1) as f32 * self.bw as f32 - 0.5)
            .clamp(0.0, (self.bw - 1) as f32);
        let fy = (sy as f32 / self.sh.max(1) as f32 * self.bh as f32 - 0.5)
            .clamp(0.0, (self.bh - 1) as f32);
        let x0 = fx.floor() as u32;
        let y0 = fy.floor() as u32;
        let x1 = (x0 + 1).min(self.bw - 1);
        let y1 = (y0 + 1).min(self.bh - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        let i00 = ((y0 * self.bw + x0) * 4) as usize;
        let i10 = ((y0 * self.bw + x1) * 4) as usize;
        let i01 = ((y1 * self.bw + x0) * 4) as usize;
        let i11 = ((y1 * self.bw + x1) * 4) as usize;

        let w00 = (1.0 - tx) * (1.0 - ty);
        let w10 = tx * (1.0 - ty);
        let w01 = (1.0 - tx) * ty;
        let w11 = tx * ty;

        let b = (self.data[i00] as f32 * w00
            + self.data[i10] as f32 * w10
            + self.data[i01] as f32 * w01
            + self.data[i11] as f32 * w11) as u8;
        let g = (self.data[i00 + 1] as f32 * w00
            + self.data[i10 + 1] as f32 * w10
            + self.data[i01 + 1] as f32 * w01
            + self.data[i11 + 1] as f32 * w11) as u8;
        let r = (self.data[i00 + 2] as f32 * w00
            + self.data[i10 + 2] as f32 * w10
            + self.data[i01 + 2] as f32 * w01
            + self.data[i11 + 2] as f32 * w11) as u8;
        (r, g, b)
    }

    pub fn fill_frosted_bar(
        &self,
        dst: &mut Canvas,
        win_x: i32,
        win_y: i32,
        tint_top: u32,
        tint_bot: u32,
        tint_alpha: u8,
    ) {
        if tint_alpha == 255 {
            dst.fill_vgradient_rect(0, 0, dst.width as i32, dst.height as i32, tint_top, tint_bot, 255);
            return;
        }
        let w = dst.width as i32;
        let h = dst.height as i32;
        if w <= 0 || h <= 0 {
            return;
        }
        let (r0, g0, b0) = unpack_rgb(tint_top);
        let (r1, g1, b1) = unpack_rgb(tint_bot);
        let af = tint_alpha as f32 / 255.0;
        let inv = 1.0 - af;
        let denom = (h - 1).max(1) as f32;

        for py in 0..h {
            let t = py as f32 / denom;
            let tr = r0 as f32 + (r1 as f32 - r0 as f32) * t;
            let tg = g0 as f32 + (g1 as f32 - g0 as f32) * t;
            let tb = b0 as f32 + (b1 as f32 - b0 as f32) * t;
            for px in 0..w {
                let (sr, sg, sb) = self.sample_rgb(win_x + px, win_y + py);
                let hash = ((win_x + px) as u32)
                    .wrapping_mul(374761393)
                    .wrapping_add(((win_y + py) as u32).wrapping_mul(668265263));
                let dither = ((((hash ^ (hash >> 13)) & 3) as f32) * 0.5) - 0.75;

                let rr = (sr as f32 * inv + tr * af + dither).clamp(0.0, 255.0) as u8;
                let gg = (sg as f32 * inv + tg * af + dither).clamp(0.0, 255.0) as u8;
                let bb = (sb as f32 * inv + tb * af + dither).clamp(0.0, 255.0) as u8;

                let di = ((py as u32 * dst.width + px as u32) * 4) as usize;
                dst.data[di] = bb;
                dst.data[di + 1] = gg;
                dst.data[di + 2] = rr;
                dst.data[di + 3] = 255;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_frosted_panel(
        &self,
        dst: &mut Canvas,
        win_x: i32,
        win_y: i32,
        radius: i32,
        tint_top: u32,
        tint_bot: u32,
        tint_alpha: u8,
        border_col: u32,
        border_alpha: u8,
        _spec_alpha: u8,
    ) {
        self.fill_frosted_bar(dst, win_x, win_y, tint_top, tint_bot, tint_alpha);
        let w = dst.width as i32;
        let h = dst.height as i32;
        if w <= 4 || h <= 4 {
            return;
        }
        let (r, g, b) = unpack_rgb(tint_top);
        let is_light = (r as u16 + g as u16 + b as u16) > 384;
        let (outer_col, outer_alpha, _, _) = rim_colors(is_light);
        dst.stroke_rounded_rect(0, 0, w, h, radius, outer_col, outer_alpha);
        dst.stroke_rounded_rect(1, 1, w - 2, h - 2, (radius - 1).max(1), border_col, border_alpha);
    }
}

fn box_blur_h(src: &[u8], dst: &mut [u8], w: i32, h: i32, r: i32) {
    let win = (r * 2 + 1) as u32;
    for y in 0..h {
        let mut rb = 0u32;
        let mut gb = 0u32;
        let mut bb = 0u32;
        for dx in -r..=r {
            let sx = dx.clamp(0, w - 1);
            let idx = ((y * w + sx) * 4) as usize;
            bb += src[idx] as u32;
            gb += src[idx + 1] as u32;
            rb += src[idx + 2] as u32;
        }
        for x in 0..w {
            let di = ((y * w + x) * 4) as usize;
            dst[di] = (bb / win) as u8;
            dst[di + 1] = (gb / win) as u8;
            dst[di + 2] = (rb / win) as u8;
            dst[di + 3] = 255;

            let rem_x = (x - r).clamp(0, w - 1);
            let add_x = (x + r + 1).clamp(0, w - 1);
            let ri = ((y * w + rem_x) * 4) as usize;
            let ai = ((y * w + add_x) * 4) as usize;
            bb = bb + src[ai] as u32 - src[ri] as u32;
            gb = gb + src[ai + 1] as u32 - src[ri + 1] as u32;
            rb = rb + src[ai + 2] as u32 - src[ri + 2] as u32;
        }
    }
}

fn box_blur_v(src: &[u8], dst: &mut [u8], w: i32, h: i32, r: i32) {
    let win = (r * 2 + 1) as u32;
    for x in 0..w {
        let mut rb = 0u32;
        let mut gb = 0u32;
        let mut bb = 0u32;
        for dy in -r..=r {
            let sy = dy.clamp(0, h - 1);
            let idx = ((sy * w + x) * 4) as usize;
            bb += src[idx] as u32;
            gb += src[idx + 1] as u32;
            rb += src[idx + 2] as u32;
        }
        for y in 0..h {
            let di = ((y * w + x) * 4) as usize;
            dst[di] = (bb / win) as u8;
            dst[di + 1] = (gb / win) as u8;
            dst[di + 2] = (rb / win) as u8;
            dst[di + 3] = 255;

            let rem_y = (y - r).clamp(0, h - 1);
            let add_y = (y + r + 1).clamp(0, h - 1);
            let ri = ((rem_y * w + x) * 4) as usize;
            let ai = ((add_y * w + x) * 4) as usize;
            bb = bb + src[ai] as u32 - src[ri] as u32;
            gb = gb + src[ai + 1] as u32 - src[ri + 1] as u32;
            rb = rb + src[ai + 2] as u32 - src[ri + 2] as u32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_rects_zero_radius_is_single_rect() {
        let r = rounded_shape_rects(400, 120, 0);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].x, r[0].y, r[0].width, r[0].height), (0, 0, 400, 120));
    }

    #[test]
    fn rounded_rects_yx_banded_and_symmetric() {
        let rects = rounded_shape_rects(300, 100, 14);
        assert_eq!(rects.len(), 14 * 2 + 1);
        assert!(rects.first().unwrap().x > 0);
        assert_eq!(rects[14].x, 0);
        assert_eq!(rects[14].width, 300);
        assert_eq!(rects[14].height, 72);
        assert_eq!(rects.first().unwrap().width, rects.last().unwrap().width);
        for pair in rects.windows(2) {
            assert!(pair[0].y < pair[1].y);
        }
    }
}
