use rustx_common::gfx::Canvas;
use std::fs;
use std::path::Path;

#[inline]
fn orb_falloff(tx: f32, ty: f32, cx: f32, cy: f32, k: f32) -> f32 {
    let dx = (tx - cx) * 1.45;
    let dy = ty - cy;
    1.0 / (1.0 + (dx * dx + dy * dy) * k)
}

pub fn wallpaper_rgb(preset: usize, tx: f32, ty: f32, px: u32, py: u32) -> (u8, u8, u8) {
    // Sweeping curved silk-ribbon crest & dual-octave caustic sheen
    let bend = tx * 3.1 - ty * 2.25 + 0.42 * ((tx * 2.1 + ty * 1.4) * 3.14159).sin();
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

/// Renders one of the 6 procedural Obsidian Aurora presets into `canvas`.
pub fn draw_preset(canvas: &mut Canvas, preset: usize) {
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

/// Decodes a local PNG, JPEG, WEBP, BMP or GIF image and bilinearly aspect-fills it into `canvas`.
pub fn draw_custom(canvas: &mut Canvas, path: &Path) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|e| format!("Failed reading image: {}", e))?;
    let img = image::load_from_memory(&bytes)
        .map_err(|e| format!("Image decode error: {}", e))?
        .to_rgba8();
    let (src_w, src_h) = img.dimensions();
    let rgba = img.into_raw();

    if src_w == 0 || src_h == 0 || canvas.width == 0 || canvas.height == 0 {
        return Err("Invalid image dimensions".to_string());
    }

    let dst_w = canvas.width as f32;
    let dst_h = canvas.height as f32;
    let scale = (dst_w / src_w as f32).max(dst_h / src_h as f32);
    let crop_w = dst_w / scale;
    let crop_h = dst_h / scale;
    let off_x = (src_w as f32 - crop_w) * 0.5;
    let off_y = (src_h as f32 - crop_h) * 0.5;
    let sw_max = (src_w - 1) as i32;
    let sh_max = (src_h - 1) as i32;

    for dy in 0..canvas.height {
        let sy = off_y + ((dy as f32 + 0.5) / dst_h) * crop_h - 0.5;
        let y0 = (sy.floor() as i32).clamp(0, sh_max);
        let y1 = (y0 + 1).min(sh_max);
        let fy = (sy - y0 as f32).clamp(0.0, 1.0);

        for dx in 0..canvas.width {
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

            let di = ((dy * canvas.width + dx) * 4) as usize;
            canvas.data[di] = b;
            canvas.data[di + 1] = g;
            canvas.data[di + 2] = r;
            canvas.data[di + 3] = 255;
        }
    }
    Ok(())
}
