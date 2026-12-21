use std::io::Cursor;

#[cfg(feature = "gfx")]
mod ui;
#[cfg(feature = "gfx")]
pub use ui::{
    draw_icon_badge, draw_icon_btn, draw_icon_input, draw_icon_label, draw_symbol,
    draw_symbol_state, Symbol,
};

#[derive(Clone)]
pub struct RgbaIcon {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Rasterizes an SVG byte slice cleanly centered at `target x target` straight RGBA8888.
pub fn rasterize_svg(bytes: &[u8], target: u32) -> Option<RgbaIcon> {
    if !(1..=4096).contains(&target) || bytes.len() > 16 * 1024 * 1024 {
        return None;
    }
    let mut opt = resvg::usvg::Options::default();
    // An icon must never initiate filesystem reads through an image href.
    opt.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let tree = resvg::usvg::Tree::from_str(std::str::from_utf8(bytes).ok()?, &opt).ok()?;
    let sz = tree.size();
    let w = sz.width().max(1.0);
    let h = sz.height().max(1.0);
    let scale = (target as f32 / w).min(target as f32 / h);
    let dx = (target as f32 - w * scale) * 0.5;
    let dy = (target as f32 - h * scale) * 0.5;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(target, target)?;
    let xf = resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(dx, dy);
    resvg::render(&tree, xf, &mut pixmap.as_mut());
    let mut data = pixmap.take();
    for px in data.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            px[0] = ((px[0] as u32 * 255 + a / 2) / a).min(255) as u8;
            px[1] = ((px[1] as u32 * 255 + a / 2) / a).min(255) as u8;
            px[2] = ((px[2] as u32 * 255 + a / 2) / a).min(255) as u8;
        }
    }
    Some(RgbaIcon {
        width: target,
        height: target,
        data,
    })
}

/// Decodes PNG bytes and bilinearly scales to `target x target` RGBA8888.
pub fn decode_scale_png(bytes: &[u8], target: u32) -> Option<RgbaIcon> {
    if !(1..=4096).contains(&target) {
        return None;
    }
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    // Icon dimensions are independent of the size of the compressed PNG.
    if reader.info().width > 4096 || reader.info().height > 4096 {
        return None;
    }
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let raw = &buf[..info.buffer_size()];
    let sw = info.width;
    let sh = info.height;
    if sw == 0 || sh == 0 {
        return None;
    }

    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => {
            buf.truncate(info.buffer_size());
            buf
        }
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((sw * sh * 4) as usize);
            for c in raw.as_chunks::<3>().0 {
                out.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((sw * sh * 4) as usize);
            for c in raw.as_chunks::<2>().0 {
                out.extend_from_slice(&[c[0], c[0], c[0], c[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((sw * sh * 4) as usize);
            for &g in raw {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        _ => return None,
    };

    if sw == target && sh == target {
        return Some(RgbaIcon {
            width: sw,
            height: sh,
            data: rgba,
        });
    }

    let mut dst = vec![0u8; (target * target * 4) as usize];
    let x_ratio = sw as f32 / target as f32;
    let y_ratio = sh as f32 / target as f32;
    for dy in 0..target {
        let fy = (dy as f32 + 0.5) * y_ratio - 0.5;
        let y0 = (fy.floor() as i32).clamp(0, sh as i32 - 1) as u32;
        let y1 = (y0 + 1).min(sh - 1);
        let wy = (fy - y0 as f32).clamp(0.0, 1.0);
        for dx in 0..target {
            let fx = (dx as f32 + 0.5) * x_ratio - 0.5;
            let x0 = (fx.floor() as i32).clamp(0, sw as i32 - 1) as u32;
            let x1 = (x0 + 1).min(sw - 1);
            let wx = (fx - x0 as f32).clamp(0.0, 1.0);

            let i00 = ((y0 * sw + x0) * 4) as usize;
            let i10 = ((y0 * sw + x1) * 4) as usize;
            let i01 = ((y1 * sw + x0) * 4) as usize;
            let i11 = ((y1 * sw + x1) * 4) as usize;
            let di = ((dy * target + dx) * 4) as usize;

            dst[di..di + 4].copy_from_slice(&crate::pixels::bilinear(
                &rgba,
                [i00, i10, i01, i11],
                wx,
                wy,
            ));
        }
    }

    Some(RgbaIcon {
        width: target,
        height: target,
        data: dst,
    })
}
