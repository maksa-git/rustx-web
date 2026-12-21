use rustx_common::gfx::Canvas;
use std::io::Cursor;
use std::path::Path;

#[inline]
fn orb_falloff(tx: f32, ty: f32, cx: f32, cy: f32, k: f32) -> f32 {
    let dx = (tx - cx) * 1.45;
    let dy = ty - cy;
    1.0 / (1.0 + (dx * dx + dy * dy) * k)
}

pub fn wallpaper_rgb(preset: usize, tx: f32, ty: f32, px: u32, py: u32) -> (u8, u8, u8) {
    // Sweeping curved silk-ribbon crest & dual-octave caustic sheen
    let bend = tx * 3.1 - ty * 2.25 + 0.42 * ((tx * 2.1 + ty * 1.4) * std::f32::consts::PI).sin();
    let ribbon1 = ((bend * 2.2).sin() * 0.5 + 0.5).powi(3);
    let ribbon2 = (((tx * 1.8 + ty * 3.1 - 0.6).cos() * 0.5 + 0.5).powi(4))
        * (1.0 - (ty - 0.52).abs() * 1.35).max(0.0);
    let silk = ribbon1 * (1.0 - (ty - 0.48).abs() * 1.25).max(0.0);

    let (mut r, mut g, mut b) = match preset {
        1 => {
            // Nebula Violet — deep obsidian perimeter, velvety violet-magenta aurora ribbons
            let o1 = orb_falloff(tx, ty, 0.24, 0.28, 5.2);
            let o2 = orb_falloff(tx, ty, 0.78, 0.72, 4.8);
            let o3 = orb_falloff(tx, ty, 0.56, 0.22, 6.2);
            (
                8.0 + 62.0 * o1 + 98.0 * o2 + 32.0 * o3 + 34.0 * silk + 20.0 * ribbon2,
                5.0 + 22.0 * o1 + 26.0 * o2 + 24.0 * o3 + 16.0 * silk + 14.0 * ribbon2,
                16.0 + 132.0 * o1 + 88.0 * o2 + 114.0 * o3 + 48.0 * silk + 36.0 * ribbon2,
            )
        }
        2 => {
            // Emerald Aurora — deep forest obsidian with luminous jade-teal sweep
            let o1 = orb_falloff(tx, ty, 0.22, 0.30, 5.0);
            let o2 = orb_falloff(tx, ty, 0.76, 0.68, 5.0);
            let o3 = orb_falloff(tx, ty, 0.52, 0.18, 6.4);
            (
                5.0 + 8.0 * o1 + 14.0 * o2 + 10.0 * o3 + 8.0 * silk + 10.0 * ribbon2,
                12.0 + 88.0 * o1 + 86.0 * o2 + 58.0 * o3 + 38.0 * silk + 32.0 * ribbon2,
                14.0 + 64.0 * o1 + 92.0 * o2 + 96.0 * o3 + 32.0 * silk + 26.0 * ribbon2,
            )
        }
        3 => {
            // Ember Dusk — warm dark mahogany slate with coral-amber ribbon glow
            let o1 = orb_falloff(tx, ty, 0.28, 0.28, 5.2);
            let o2 = orb_falloff(tx, ty, 0.78, 0.66, 5.0);
            let o3 = orb_falloff(tx, ty, 0.55, 0.18, 6.5);
            (
                12.0 + 116.0 * o1 + 98.0 * o2 + 78.0 * o3 + 42.0 * silk + 28.0 * ribbon2,
                7.0 + 42.0 * o1 + 22.0 * o2 + 48.0 * o3 + 18.0 * silk + 14.0 * ribbon2,
                11.0 + 22.0 * o1 + 48.0 * o2 + 20.0 * o3 + 14.0 * silk + 16.0 * ribbon2,
            )
        }
        4 => {
            // Carbon Obsidian — architectural neutral graphite satin wave
            let o1 = orb_falloff(tx, ty, 0.50, 0.24, 4.4);
            let o2 = orb_falloff(tx, ty, 0.24, 0.78, 5.2);
            (
                7.0 + 18.0 * o1 + 10.0 * o2 + 16.0 * silk + 11.0 * ribbon2,
                8.0 + 19.0 * o1 + 11.0 * o2 + 17.0 * silk + 12.0 * ribbon2,
                10.0 + 22.0 * o1 + 13.0 * o2 + 20.0 * silk + 14.0 * ribbon2,
            )
        }
        5 => {
            // Arctic Frost — deep glacial midnight with icy cyan-azure fold
            let o1 = orb_falloff(tx, ty, 0.24, 0.22, 4.8);
            let o2 = orb_falloff(tx, ty, 0.76, 0.74, 5.0);
            let o3 = orb_falloff(tx, ty, 0.55, 0.42, 6.2);
            (
                7.0 + 26.0 * o1 + 14.0 * o2 + 42.0 * o3 + 20.0 * silk + 14.0 * ribbon2,
                13.0 + 78.0 * o1 + 58.0 * o2 + 74.0 * o3 + 38.0 * silk + 24.0 * ribbon2,
                22.0 + 116.0 * o1 + 98.0 * o2 + 102.0 * o3 + 48.0 * silk + 32.0 * ribbon2,
            )
        }
        _ => {
            // Aurora Cobalt — studio royal cobalt + cyan silk ribbon with deep obsidian framing
            let o1 = orb_falloff(tx, ty, 0.24, 0.26, 5.0);
            let o2 = orb_falloff(tx, ty, 0.78, 0.72, 5.0);
            let o3 = orb_falloff(tx, ty, 0.62, 0.20, 6.0);
            (
                6.0 + 24.0 * o1 + 10.0 * o2 + 38.0 * o3 + 18.0 * silk + 14.0 * ribbon2,
                10.0 + 60.0 * o1 + 82.0 * o2 + 38.0 * o3 + 36.0 * silk + 26.0 * ribbon2,
                20.0 + 122.0 * o1 + 108.0 * o2 + 124.0 * o3 + 52.0 * silk + 36.0 * ribbon2,
            )
        }
    };

    let vx = tx - 0.5;
    let vy = ty - 0.5;
    let vig = (1.0 - (vx * vx + vy * vy) * 0.72).clamp(0.42, 1.0);
    r *= vig;
    g *= vig;
    b *= vig;

    let h = px.wrapping_mul(374761393).wrapping_add(py.wrapping_mul(668265263));
    let dither = (((h ^ (h >> 13)) & 3) as f32) * 0.25 - 0.375;

    (
        (r + dither).clamp(0.0, 255.0) as u8,
        (g + dither).clamp(0.0, 255.0) as u8,
        (b + dither).clamp(0.0, 255.0) as u8,
    )
}

/// Renders Dawn Lake or one of the procedural wallpaper presets into `canvas`.
pub fn draw_preset(canvas: &mut Canvas, preset: usize) {
    if preset == 0 && draw_image(canvas, include_bytes!("../../wallpaper.jpg")).is_ok() {
        return;
    }
    let w = canvas.width.max(1) as f32;
    let h = canvas.height.max(1) as f32;
    for y in 0..canvas.height {
        let ty = y as f32 / h;
        for x in 0..canvas.width {
            let tx = x as f32 / w;
            let (r, g, b) = wallpaper_rgb(preset, tx, ty, x, y);
            let idx = ((y * canvas.width + x) * 4) as usize;
            canvas.data[idx] = b;
            canvas.data[idx + 1] = g;
            canvas.data[idx + 2] = r;
            canvas.data[idx + 3] = 255;
        }
    }
}

#[inline]
fn catmull_rom_weights(t: f32) -> [f32; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [
        -0.5 * t + t2 - 0.5 * t3,
        1.0 - 2.5 * t2 + 1.5 * t3,
        0.5 * t + 2.0 * t2 - 1.5 * t3,
        -0.5 * t2 + 0.5 * t3,
    ]
}

/// Separable Catmull-Rom aspect-fill + soft-thresholded 3x3 unsharp mask + ordered dithering.
fn resample_and_sharpen_bgra(
    rgba: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    out_bgra: &mut [u8],
) {
    let dw_f = dst_w as f32;
    let dh_f = dst_h as f32;
    let scale = (dw_f / src_w as f32).max(dh_f / src_h as f32);
    let crop_w = dw_f / scale;
    let crop_h = dh_f / scale;
    let off_x = (src_w as f32 - crop_w) * 0.5;
    let off_y = (src_h as f32 - crop_h) * 0.5;
    let sw_max = (src_w - 1) as i32;
    let sh_max = (src_h - 1) as i32;

    let mut x_taps = Vec::with_capacity(dst_w as usize);
    for dx in 0..dst_w {
        let sx = off_x + ((dx as f32 + 0.5) / dw_f) * crop_w - 0.5;
        let xi = sx.floor() as i32;
        let fx = (sx - xi as f32).clamp(0.0, 1.0);
        let idx = [
            (xi - 1).clamp(0, sw_max) as usize,
            xi.clamp(0, sw_max) as usize,
            (xi + 1).clamp(0, sw_max) as usize,
            (xi + 2).clamp(0, sw_max) as usize,
        ];
        x_taps.push((idx, catmull_rom_weights(fx)));
    }

    // Four consecutive source rows feed Catmull-Rom, three output rows feed the
    // unsharp mask. Cache only those rows, even when the wallpaper is 4K or larger.
    let row_stride = dst_w as usize * 3;
    let mut horiz = vec![0.0f32; 4 * row_stride];
    let mut cached = [usize::MAX; 4];
    let mut scaled = vec![0.0f32; 3 * row_stride];
    let horizontal = |sy: usize, row: &mut [f32]| {
        let src_row = sy * src_w as usize;
        for (dx, &(ix, wx)) in x_taps.iter().enumerate() {
            let p0 = (src_row + ix[0]) * 4;
            let p1 = (src_row + ix[1]) * 4;
            let p2 = (src_row + ix[2]) * 4;
            let p3 = (src_row + ix[3]) * 4;
            let out = dx * 3;
            for c in 0..3 {
                row[out + c] = rgba[p0 + c] as f32 * wx[0]
                    + rgba[p1 + c] as f32 * wx[1]
                    + rgba[p2 + c] as f32 * wx[2]
                    + rgba[p3 + c] as f32 * wx[3];
            }
        }
    };

    let mut scale_row = |dy: usize, scaled: &mut [f32]| {
        let sy = off_y + ((dy as f32 + 0.5) / dh_f) * crop_h - 0.5;
        let yi = sy.floor() as i32;
        let fy = (sy - yi as f32).clamp(0.0, 1.0);
        let wy = catmull_rom_weights(fy);
        let [r0, r1, r2, r3] = [yi - 1, yi, yi + 1, yi + 2].map(|y| {
            let y = y.clamp(0, sh_max) as usize;
            let slot = y % 4;
            let offset = slot * row_stride;
            if cached[slot] != y {
                horizontal(y, &mut horiz[offset..offset + row_stride]);
                cached[slot] = y;
            }
            offset
        });
        let out_row = (dy % 3) * row_stride;
        for x in 0..row_stride {
            scaled[out_row + x] = (horiz[r0 + x] * wy[0]
                + horiz[r1 + x] * wy[1]
                + horiz[r2 + x] * wy[2]
                + horiz[r3 + x] * wy[3])
                .clamp(0.0, 255.0);
        }
    };

    // Pass 3: soft-thresholded 3x3 unsharp mask + ordered dithering -> BGRA.
    const SHARPEN_AMOUNT: f32 = 0.28;
    const SHARPEN_THRESHOLD: f32 = 5.0;
    let dw_usize = dst_w as usize;
    let dh_usize = dst_h as usize;

    scale_row(0, &mut scaled);
    for dy in 0..dh_usize {
        if dy + 1 < dh_usize {
            scale_row(dy + 1, &mut scaled);
        }
        let ym = dy.saturating_sub(1) % 3;
        let yc = dy % 3;
        let yp = (dy + 1).min(dh_usize - 1) % 3;
        for dx in 0..dw_usize {
            let xm = dx.saturating_sub(1);
            let xp = (dx + 1).min(dw_usize - 1);

            let i_tl = (ym * dw_usize + xm) * 3;
            let i_t = (ym * dw_usize + dx) * 3;
            let i_tr = (ym * dw_usize + xp) * 3;
            let i_l = (yc * dw_usize + xm) * 3;
            let i_c = (yc * dw_usize + dx) * 3;
            let i_r = (yc * dw_usize + xp) * 3;
            let i_bl = (yp * dw_usize + xm) * 3;
            let i_b = (yp * dw_usize + dx) * 3;
            let i_br = (yp * dw_usize + xp) * 3;

            let h = (dx as u32)
                .wrapping_mul(374761393)
                .wrapping_add((dy as u32).wrapping_mul(668265263));
            let dither = (((h ^ (h >> 13)) & 3) as f32) * 0.25 - 0.375;

            let di = (dy * dw_usize + dx) * 4;
            for c in 0..3 {
                let center = scaled[i_c + c];
                let blur = (scaled[i_tl + c]
                    + 2.0 * scaled[i_t + c]
                    + scaled[i_tr + c]
                    + 2.0 * scaled[i_l + c]
                    + 4.0 * center
                    + 2.0 * scaled[i_r + c]
                    + scaled[i_bl + c]
                    + 2.0 * scaled[i_b + c]
                    + scaled[i_br + c])
                    * (1.0 / 16.0);
                let diff = center - blur;
                let sharp = if diff.abs() > SHARPEN_THRESHOLD {
                    center + (diff - diff.signum() * SHARPEN_THRESHOLD) * SHARPEN_AMOUNT
                } else {
                    center
                };
                out_bgra[di + (2 - c)] = (sharp + dither).round().clamp(0.0, 255.0) as u8;
            }
            out_bgra[di + 3] = 255;
        }
    }
}

/// Decodes a local PNG, JPEG, WEBP, BMP or GIF image and aspect-fills it into `canvas`
/// using separable Catmull-Rom scaling, soft-thresholded unsharp masking, and ordered dithering.
pub fn draw_custom(canvas: &mut Canvas, path: &Path) -> Result<(), String> {
    const MAX_FILE: u64 = 64 * 1024 * 1024;
    let bytes = rustx_common::shell_files::read_regular(path, MAX_FILE).map_err(|e| e.to_string())?;
    draw_image(canvas, &bytes)
}

fn draw_image(canvas: &mut Canvas, bytes: &[u8]) -> Result<(), String> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format().map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().map_err(|e| format!("Image decode error: {e}"))?;
    // Conversion to RGBA can be larger than the decoder's allocation (e.g. grayscale).
    if u64::from(img.width()) * u64::from(img.height()) > 64 * 1024 * 1024 {
        return Err("Wallpaper exceeds 64 megapixels".into());
    }
    let img = img.into_rgba8();
    let (src_w, src_h) = img.dimensions();
    let rgba = img.into_raw();

    if src_w == 0 || src_h == 0 || canvas.width == 0 || canvas.height == 0 {
        return Err("Invalid image dimensions".to_string());
    }

    resample_and_sharpen_bgra(
        &rgba,
        src_w,
        src_h,
        canvas.width,
        canvas.height,
        &mut canvas.data,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_resampler_preserves_vertical_rows_and_single_pixels() {
        for (w, h) in [(1, 1), (1, 19), (11, 1), (3, 17)] {
            let rgba: Vec<u8> = (0..w * h).flat_map(|i| [i as u8, 30, 20, 255]).collect();
            let mut out = vec![0; rgba.len()];
            resample_and_sharpen_bgra(&rgba, w, h, w, h, &mut out);
            for (i, pixel) in out.chunks_exact(4).enumerate() {
                assert_eq!(pixel, &[20, 30, i as u8, 255]);
            }
        }
    }

    #[test]
    fn catmull_rom_weights_sum_to_one() {
        for i in 0..=10 {
            let t = i as f32 / 10.0;
            let w = catmull_rom_weights(t);
            let sum: f32 = w.iter().sum();
            assert!((sum - 1.0).abs() < 1e-5, "t={t} sum={sum}");
        }
    }

    #[test]
    fn resample_and_sharpen_preserves_smooth_gradients_and_boosts_edges() {
        let (sw, sh) = (32u32, 16u32);
        let (dw, dh) = (64u32, 32u32);
        let mut rgba = vec![0u8; (sw * sh * 4) as usize];
        for y in 0..sh {
            for x in 0..sw {
                let i = ((y * sw + x) * 4) as usize;
                // Top half: smooth gradient; bottom half: sharp step edge at x == sw / 2.
                let v = if y < sh / 2 {
                    (60 + x * 3) as u8
                } else if x < sw / 2 {
                    50
                } else {
                    200
                };
                rgba[i] = v;
                rgba[i + 1] = v;
                rgba[i + 2] = v;
                rgba[i + 3] = 255;
            }
        }

        let mut bgra = vec![0u8; (dw * dh * 4) as usize];
        resample_and_sharpen_bgra(&rgba, sw, sh, dw, dh, &mut bgra);

        // Alpha is always 255.
        assert!(bgra.chunks_exact(4).all(|px| px[3] == 255));

        // Smooth top-half gradient stays monotonic within ±1 dither tolerance, no overshoot.
        let smooth_row = 4 * dw as usize;
        for x in 1..(dw as usize - 1) {
            let prev = bgra[(smooth_row + x - 1) * 4 + 2] as i32;
            let curr = bgra[(smooth_row + x) * 4 + 2] as i32;
            assert!(curr + 2 >= prev, "unexpected drop at x={x}: {prev} -> {curr}");
        }

        // Sharp bottom-half edge retains full contrast across the transition.
        let edge_row = (dh as usize * 3 / 4) * dw as usize;
        let left = bgra[(edge_row + dw as usize / 2 - 4) * 4 + 2];
        let right = bgra[(edge_row + dw as usize / 2 + 4) * 4 + 2];
        assert!(left <= 55 && right >= 195, "edge contrast lost: {left}..{right}");
    }
}
