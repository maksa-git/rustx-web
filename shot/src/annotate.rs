use rustx_common::gfx::{unpack_rgb, Canvas, FontCache};
use rustx_common::theme::adwaita;
use rustx_media::image_decode::DecodedImage;

#[derive(Clone, Debug)]
pub enum Annotation {
    Arrow {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        color: u32,
        width: f32,
    },
    Line {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        color: u32,
        width: f32,
    },
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: u32,
        width: f32,
        filled: bool,
    },
    RoundedRect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: u32,
        width: f32,
    },
    Ellipse {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        color: u32,
        width: f32,
    },
    Freehand {
        points: Vec<(f32, f32)>,
        color: u32,
        width: f32,
    },
    Highlight {
        points: Vec<(f32, f32)>,
        color: u32,
        width: f32,
    },
    Text {
        x: f32,
        y: f32,
        text: String,
        color: u32,
        size: f32,
        backdrop: bool,
    },
    StepBadge {
        x: f32,
        y: f32,
        number: u32,
        color: u32,
        radius: f32,
    },
    Pixelate {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        block_size: u32,
    },
    Redact {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct BeautifyOpts {
    pub enabled: bool,
    pub padding: u32,
    pub radius: u32,
    pub shadow: bool,
    pub preset: usize,
}

impl Default for BeautifyOpts {
    fn default() -> Self {
        Self {
            enabled: false,
            padding: 36,
            radius: 14,
            shadow: true,
            preset: 0,
        }
    }
}

pub const BEAUTIFY_PRESETS: &[(&str, u32, u32)] = &[
    ("Adwaita Blue", 0x1C71D8, 0x102038),
    ("GNOME Teal", 0x1B7384, 0x0E2429),
    ("Deep Emerald", 0x26A269, 0x10261D),
    ("Royal Purple", 0x613583, 0x1E1429),
    ("Graphite Dark", adwaita::dark::CARD_BG_COLOR, adwaita::dark::VIEW_BG_COLOR),
];

pub fn sample_pixel_hex(img: &DecodedImage, x: u32, y: u32) -> (u8, u8, u8, String) {
    if x >= img.width || y >= img.height {
        return (0, 0, 0, "#000000".into());
    }
    let idx = ((y * img.width + x) * 4) as usize;
    let r = img.rgba[idx];
    let g = img.rgba[idx + 1];
    let b = img.rgba[idx + 2];
    (r, g, b, format!("#{:02X}{:02X}{:02X}", r, g, b))
}

fn canvas_from_rgba(w: u32, h: u32, rgba: &[u8]) -> Canvas {
    let mut c = Canvas::new(w, h);
    for (dst, src) in c.data.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = src[3];
    }
    c
}

fn canvas_to_rgba(c: &Canvas) -> Vec<u8> {
    let mut out = vec![0u8; c.data.len()];
    for (dst, src) in out.chunks_exact_mut(4).zip(c.data.chunks_exact(4)) {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = src[3];
    }
    out
}

fn draw_thick_aa_segment(
    canvas: &mut Canvas,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    thickness: f32,
    color: u32,
    alpha: u8,
) {
    let radius = (thickness * 0.5).max(0.75);
    let min_x = ((x0.min(x1) - radius - 1.5).floor() as i32).max(0);
    let max_x = ((x0.max(x1) + radius + 1.5).ceil() as i32).min(canvas.width as i32 - 1);
    let min_y = ((y0.min(y1) - radius - 1.5).floor() as i32).max(0);
    let max_y = ((y0.max(y1) + radius + 1.5).ceil() as i32).min(canvas.height as i32 - 1);
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len2 = dx * dx + dy * dy;
    let (r, g, b) = unpack_rgb(color);

    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let pxf = px as f32 + 0.5;
            let pyf = py as f32 + 0.5;
            let t = if len2 > 1e-4 {
                (((pxf - x0) * dx + (pyf - y0) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let cx = x0 + t * dx;
            let cy = y0 + t * dy;
            let dist = ((pxf - cx) * (pxf - cx) + (pyf - cy) * (pyf - cy)).sqrt();
            let cov = (radius + 0.6 - dist).clamp(0.0, 1.0);
            if cov > 0.01 {
                let a = ((alpha as f32) * cov).round() as u8;
                canvas.blend_pixel(px, py, r, g, b, a);
            }
        }
    }
}

fn fill_triangle_aa(canvas: &mut Canvas, p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), color: u32) {
    let min_x = (p0.0.min(p1.0).min(p2.0).floor() as i32).max(0);
    let max_x = (p0.0.max(p1.0).max(p2.0).ceil() as i32).min(canvas.width as i32 - 1);
    let min_y = (p0.1.min(p1.1).min(p2.1).floor() as i32).max(0);
    let max_y = (p0.1.max(p1.1).max(p2.1).ceil() as i32).min(canvas.height as i32 - 1);
    let edge = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| -> f32 {
        (c.0 - a.0) * (b.1 - a.1) - (c.1 - a.1) * (b.0 - a.0)
    };
    let area = edge(p0, p1, p2);
    if area.abs() < 1e-3 {
        return;
    }
    let sign = if area > 0.0 { 1.0 } else { -1.0 };
    let (r, g, b) = unpack_rgb(color);
    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let pt = (px as f32 + 0.5, py as f32 + 0.5);
            let e0 = edge(p0, p1, pt) * sign;
            let e1 = edge(p1, p2, pt) * sign;
            let e2 = edge(p2, p0, pt) * sign;
            if e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0 {
                canvas.blend_pixel(px, py, r, g, b, 255);
            }
        }
    }
}

fn draw_arrow(canvas: &mut Canvas, x0: f32, y0: f32, x1: f32, y1: f32, color: u32, width: f32) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let ux = dx / len;
    let uy = dy / len;
    let head_len = (width * 4.2).clamp(14.0, 34.0).min(len * 0.7);
    let head_w = head_len * 0.55;
    let bx = x1 - ux * head_len;
    let by = y1 - uy * head_len;
    draw_thick_aa_segment(canvas, x0, y0, bx, by, width, color, 255);
    let left = (bx - uy * head_w, by + ux * head_w);
    let right = (bx + uy * head_w, by - ux * head_w);
    fill_triangle_aa(canvas, (x1, y1), left, right, color);
}

fn draw_rect_outline(canvas: &mut Canvas, x: f32, y: f32, w: f32, h: f32, width: f32, color: u32) {
    let (rx, rw) = if w >= 0.0 { (x, w) } else { (x + w, -w) };
    let (ry, rh) = if h >= 0.0 { (y, h) } else { (y + h, -h) };
    draw_thick_aa_segment(canvas, rx, ry, rx + rw, ry, width, color, 255);
    draw_thick_aa_segment(canvas, rx + rw, ry, rx + rw, ry + rh, width, color, 255);
    draw_thick_aa_segment(canvas, rx + rw, ry + rh, rx, ry + rh, width, color, 255);
    draw_thick_aa_segment(canvas, rx, ry + rh, rx, ry, width, color, 255);
}

fn draw_ellipse_outline(
    canvas: &mut Canvas,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    width: f32,
    color: u32,
) {
    let rx = rx.abs().max(1.0);
    let ry = ry.abs().max(1.0);
    let half_w = (width * 0.5).max(0.8);
    let min_x = ((cx - rx - half_w - 2.0).floor() as i32).max(0);
    let max_x = ((cx + rx + half_w + 2.0).ceil() as i32).min(canvas.width as i32 - 1);
    let min_y = ((cy - ry - half_w - 2.0).floor() as i32).max(0);
    let max_y = ((cy + ry + half_w + 2.0).ceil() as i32).min(canvas.height as i32 - 1);
    let (r, g, b) = unpack_rgb(color);

    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let k = ((dx / rx) * (dx / rx) + (dy / ry) * (dy / ry)).sqrt();
            let grad = ((dx / (rx * rx)) * (dx / (rx * rx)) + (dy / (ry * ry)) * (dy / (ry * ry))).sqrt().max(1e-5);
            let approx_dist = ((k - 1.0) * k / grad).abs();
            let cov = (half_w + 0.6 - approx_dist).clamp(0.0, 1.0);
            if cov > 0.01 {
                canvas.blend_pixel(px, py, r, g, b, (255.0 * cov).round() as u8);
            }
        }
    }
}

fn draw_highlight_stroke(canvas: &mut Canvas, pts: &[(f32, f32)], width: f32, color: u32) {
    if pts.is_empty() {
        return;
    }
    let radius = (width * 0.5).max(4.0);
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(px, py) in pts {
        min_x = min_x.min(px);
        min_y = min_y.min(py);
        max_x = max_x.max(px);
        max_y = max_y.max(py);
    }
    let x0 = ((min_x - radius - 2.0).floor() as i32).max(0);
    let y0 = ((min_y - radius - 2.0).floor() as i32).max(0);
    let x1 = ((max_x + radius + 2.0).ceil() as i32).min(canvas.width as i32 - 1);
    let y1 = ((max_y + radius + 2.0).ceil() as i32).min(canvas.height as i32 - 1);
    if x1 < x0 || y1 < y0 {
        return;
    }
    let (r, g, b) = unpack_rgb(color);
    for py in y0..=y1 {
        for px in x0..=x1 {
            let pxf = px as f32 + 0.5;
            let pyf = py as f32 + 0.5;
            let mut min_d = f32::MAX;
            for win in pts.windows(2) {
                let (ax, ay) = win[0];
                let (bx, by) = win[1];
                let dx = bx - ax;
                let dy = by - ay;
                let l2 = dx * dx + dy * dy;
                let t = if l2 > 1e-4 {
                    (((pxf - ax) * dx + (pyf - ay) * dy) / l2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let d = ((pxf - (ax + t * dx)).powi(2) + (pyf - (ay + t * dy)).powi(2)).sqrt();
                min_d = min_d.min(d);
            }
            if pts.len() == 1 {
                let d = ((pxf - pts[0].0).powi(2) + (pyf - pts[0].1).powi(2)).sqrt();
                min_d = d;
            }
            let cov = (radius + 0.5 - min_d).clamp(0.0, 1.0);
            if cov > 0.01 {
                canvas.blend_pixel(px, py, r, g, b, (96.0 * cov).round() as u8);
            }
        }
    }
}

fn apply_pixelate(canvas: &mut Canvas, x: f32, y: f32, w: f32, h: f32, block: u32) {
    let bs = block.max(4) as i32;
    let rx0 = (if w >= 0.0 { x } else { x + w }).floor() as i32;
    let ry0 = (if h >= 0.0 { y } else { y + h }).floor() as i32;
    let rx1 = (if w >= 0.0 { x + w } else { x }).ceil() as i32;
    let ry1 = (if h >= 0.0 { y + h } else { y }).ceil() as i32;
    let x0 = rx0.max(0);
    let y0 = ry0.max(0);
    let x1 = rx1.min(canvas.width as i32);
    let y1 = ry1.min(canvas.height as i32);
    let mut ty = y0;
    while ty < y1 {
        let bh = (ty + bs).min(y1) - ty;
        let mut tx = x0;
        while tx < x1 {
            let bw = (tx + bs).min(x1) - tx;
            let (mut sb, mut sg, mut sr, mut count) = (0u64, 0u64, 0u64, 0u64);
            for py in ty..ty + bh {
                for px in tx..tx + bw {
                    let idx = ((py as u32 * canvas.width + px as u32) * 4) as usize;
                    sb += canvas.data[idx] as u64;
                    sg += canvas.data[idx + 1] as u64;
                    sr += canvas.data[idx + 2] as u64;
                    count += 1;
                }
            }
            if count > 0 {
                let ab = (sb / count) as u8;
                let ag = (sg / count) as u8;
                let ar = (sr / count) as u8;
                for py in ty..ty + bh {
                    for px in tx..tx + bw {
                        let idx = ((py as u32 * canvas.width + px as u32) * 4) as usize;
                        canvas.data[idx] = ab;
                        canvas.data[idx + 1] = ag;
                        canvas.data[idx + 2] = ar;
                        canvas.data[idx + 3] = 255;
                    }
                }
            }
            tx += bs;
        }
        ty += bs;
    }
}

pub fn render_annotation(canvas: &mut Canvas, ann: &Annotation, fonts: &mut FontCache) {
    match ann {
        Annotation::Arrow { x0, y0, x1, y1, color, width } => {
            draw_arrow(canvas, *x0, *y0, *x1, *y1, *color, *width);
        }
        Annotation::Line { x0, y0, x1, y1, color, width } => {
            draw_thick_aa_segment(canvas, *x0, *y0, *x1, *y1, *width, *color, 255);
        }
        Annotation::Rect { x, y, w, h, color, width, filled } => {
            if *filled {
                let rx = if *w >= 0.0 { *x } else { *x + *w } as i32;
                let ry = if *h >= 0.0 { *y } else { *y + *h } as i32;
                canvas.fill_rect(rx, ry, w.abs() as i32, h.abs() as i32, *color, 200);
            } else {
                draw_rect_outline(canvas, *x, *y, *w, *h, *width, *color);
            }
        }
        Annotation::RoundedRect { x, y, w, h, radius, color, width } => {
            let rx = if *w >= 0.0 { *x } else { *x + *w } as i32;
            let ry = if *h >= 0.0 { *y } else { *y + *h } as i32;
            let rw = w.abs() as i32;
            let rh = h.abs() as i32;
            let rad = (*radius as i32).max(2);
            let t = (*width as i32).clamp(1, 10);
            for off in 0..t {
                canvas.stroke_rounded_rect(rx + off, ry + off, rw - off * 2, rh - off * 2, (rad - off).max(1), *color, 255);
            }
        }
        Annotation::Ellipse { cx, cy, rx, ry, color, width } => {
            draw_ellipse_outline(canvas, *cx, *cy, *rx, *ry, *width, *color);
        }
        Annotation::Freehand { points, color, width } => {
            if points.len() == 1 {
                canvas.fill_circle(points[0].0 as i32, points[0].1 as i32, width * 0.5, *color, 255);
            } else {
                for seg in points.windows(2) {
                    draw_thick_aa_segment(canvas, seg[0].0, seg[0].1, seg[1].0, seg[1].1, *width, *color, 255);
                }
            }
        }
        Annotation::Highlight { points, color, width } => {
            draw_highlight_stroke(canvas, points, *width, *color);
        }
        Annotation::Text { x, y, text, color, size, backdrop } => {
            if !text.is_empty() {
                let px = (*size).clamp(10.0, 64.0);
                let tw = fonts_measure(fonts, text, px);
                if *backdrop {
                    canvas.fill_rounded_rect(*x as i32 - 6, (*y - px * 0.9) as i32 - 4, tw + 12, (px * 1.35) as i32 + 6, adwaita::RADIUS_XS, adwaita::dark::VIEW_BG_COLOR, 215);
                }
                canvas.draw_text_bold(fonts, text, *x as i32, *y as i32, px, *color);
            }
        }
        Annotation::StepBadge { x, y, number, color, radius } => {
            let cx = *x as i32;
            let cy = *y as i32;
            let rad = (*radius).clamp(10.0, 32.0);
            canvas.fill_circle(cx, cy + 2, rad + 1.5, 0x000000, 130);
            canvas.fill_circle(cx, cy, rad, *color, 255);
            canvas.fill_circle(cx, cy, (rad - 2.0).max(6.0), *color, 255);
            let lbl = number.to_string();
            let px = (rad * 1.1).clamp(11.0, 26.0);
            let tw = fonts_measure(fonts, &lbl, px);
            canvas.draw_text_bold(fonts, &lbl, cx - tw / 2, cy + (px * 0.36) as i32, px, 0xFFFFFF);
        }
        Annotation::Pixelate { x, y, w, h, block_size } => {
            apply_pixelate(canvas, *x, *y, *w, *h, *block_size);
        }
        Annotation::Redact { x, y, w, h, color } => {
            let rx = if *w >= 0.0 { *x } else { *x + *w } as i32;
            let ry = if *h >= 0.0 { *y } else { *y + *h } as i32;
            canvas.fill_rect(rx, ry, w.abs() as i32, h.abs() as i32, *color, 255);
        }
    }
}

fn fonts_measure(fonts: &mut FontCache, text: &str, px: f32) -> i32 {
    let mut w = 0.0f32;
    for ch in text.chars() {
        let (m, _) = fonts.rasterize_w(ch, px, true);
        w += m.advance_width;
    }
    w.ceil() as i32
}

pub fn composite_screenshot(
    base: &DecodedImage,
    annotations: &[Annotation],
    crop: Option<CropRect>,
    beautify: Option<&BeautifyOpts>,
    fonts: &mut FontCache,
) -> DecodedImage {
    let mut work = canvas_from_rgba(base.width, base.height, &base.rgba);
    for ann in annotations {
        render_annotation(&mut work, ann, fonts);
    }

    if let Some(cr) = crop {
        let cx = cr.x.min(work.width.saturating_sub(1));
        let cy = cr.y.min(work.height.saturating_sub(1));
        let cw = cr.w.max(1).min(work.width - cx);
        let ch = cr.h.max(1).min(work.height - cy);
        let mut cropped = Canvas::new(cw, ch);
        for row in 0..ch {
            let s0 = (((cy + row) * work.width + cx) * 4) as usize;
            let d0 = ((row * cw) * 4) as usize;
            let bytes = (cw * 4) as usize;
            cropped.data[d0..d0 + bytes].copy_from_slice(&work.data[s0..s0 + bytes]);
        }
        work = cropped;
    }

    if let Some(b) = beautify {
        if b.enabled {
            let pad = b.padding.clamp(8, 120) as i32;
            let rad = b.radius.clamp(0, 32) as i32;
            let out_w = (work.width as i32 + pad * 2) as u32;
            let out_h = (work.height as i32 + pad * 2) as u32;
            let (_, c_top, c_bot) = BEAUTIFY_PRESETS[b.preset % BEAUTIFY_PRESETS.len()];
            let mut framed = Canvas::new(out_w, out_h);
            framed.fill_vgradient_rect(0, 0, out_w as i32, out_h as i32, c_top, c_bot, 255);
            if b.shadow {
                framed.fill_rounded_rect(
                    pad + 2,
                    pad + 8,
                    work.width as i32,
                    work.height as i32,
                    rad + 2,
                    0x000000,
                    140,
                );
            }
            if rad > 0 {
                framed.blit_canvas_rounded(pad, pad, rad, &work);
            } else {
                framed.blit_bgra_rect(pad, pad, work.width, work.height, &work.data);
            }
            work = framed;
        }
    }

    DecodedImage {
        width: work.width,
        height: work.height,
        rgba: canvas_to_rgba(&work),
        format: base.format.clone(),
        file_bytes: base.file_bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compositing_annotations_crop_and_beautify() {
        let base = DecodedImage {
            width: 100,
            height: 80,
            rgba: vec![240u8; 100 * 80 * 4].into_iter().enumerate().map(|(i, v)| if i % 4 == 3 { 255 } else { v }).collect(),
            format: "PNG".into(),
            file_bytes: 0,
        };
        let mut fonts = FontCache::new();
        let anns = vec![
            Annotation::Arrow {
                x0: 10.0,
                y0: 10.0,
                x1: 60.0,
                y1: 50.0,
                color: 0xEF4444,
                width: 4.0,
            },
            Annotation::StepBadge {
                x: 25.0,
                y: 25.0,
                number: 1,
                color: 0x3B82F6,
                radius: 12.0,
            },
            Annotation::Redact {
                x: 70.0,
                y: 10.0,
                w: 20.0,
                h: 20.0,
                color: 0x000000,
            },
        ];
        let b = BeautifyOpts {
            enabled: true,
            padding: 16,
            radius: 8,
            shadow: true,
            preset: 1,
        };
        let crop = CropRect { x: 0, y: 0, w: 92, h: 60 };
        let out = composite_screenshot(&base, &anns, Some(crop), Some(&b), &mut fonts);
        assert_eq!((out.width, out.height), (92 + 32, 60 + 32));
        let (_, _, _, hex) = sample_pixel_hex(&out, 16 + 75, 16 + 15);
        assert_eq!(hex, "#000000");
    }
}
