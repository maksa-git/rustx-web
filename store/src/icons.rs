use std::collections::HashMap;
use std::fs;
use std::io::Cursor;
use std::path::PathBuf;

include!(concat!(env!("OUT_DIR"), "/embedded_icons.rs"));

#[derive(Clone)]
pub struct RgbaIcon {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

pub struct IconCache {
    entries: HashMap<(String, u32), Option<RgbaIcon>>,
}

impl IconCache {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    pub fn get(&mut self, name: &str, size: u32) -> Option<&RgbaIcon> {
        if name.is_empty() || size == 0 {
            return None;
        }
        let key = (name.to_string(), size);
        if !self.entries.contains_key(&key) {
            let loaded = load_icon_scaled(name, size);
            self.entries.insert(key.clone(), loaded);
        }
        self.entries.get(&key).and_then(|v| v.as_ref())
    }
}

fn load_icon_scaled(name: &str, target: u32) -> Option<RgbaIcon> {
    if let Some((is_svg, bytes)) = get_embedded_icon(name) {
        return if is_svg {
            rasterize_svg(bytes, target)
        } else {
            load_and_scale_png(bytes, target)
        };
    }

    let stem = name
        .strip_suffix(".svg")
        .or_else(|| name.strip_suffix(".png"))
        .unwrap_or(name);

    for ext in ["svg", "png"] {
        let local = PathBuf::from(format!("/usr/local/share/rustx-icons/{}.{}", stem, ext));
        if local.is_file() {
            if let Ok(bytes) = fs::read(&local) {
                return if ext == "svg" {
                    rasterize_svg(&bytes, target)
                } else {
                    load_and_scale_png(&bytes, target)
                };
            }
        }
    }

    let themes = ["Papirus-Dark", "Papirus", "hicolor", "Adwaita"];
    let sizes = ["scalable", "64x64", "48x48", "128x128", "32x32", "256x256"];
    let cats = ["apps", "categories", "places"];

    for theme in themes {
        for sz in sizes {
            for cat in cats {
                for ext in ["svg", "png"] {
                    let p1 = PathBuf::from(format!(
                        "/usr/share/icons/{}/{}/{}/{}.{}",
                        theme, sz, cat, stem, ext
                    ));
                    if p1.is_file() {
                        if let Ok(bytes) = fs::read(&p1) {
                            return if ext == "svg" {
                                rasterize_svg(&bytes, target)
                            } else {
                                load_and_scale_png(&bytes, target)
                            };
                        }
                    }
                }
            }
        }
    }

    for ext in ["svg", "png"] {
        let pix = PathBuf::from(format!("/usr/share/pixmaps/{}.{}", stem, ext));
        if pix.is_file() {
            if let Ok(bytes) = fs::read(&pix) {
                return if ext == "svg" {
                    rasterize_svg(&bytes, target)
                } else {
                    load_and_scale_png(&bytes, target)
                };
            }
        }
    }

    None
}

fn rasterize_svg(bytes: &[u8], target: u32) -> Option<RgbaIcon> {
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(bytes, &opt).ok()?;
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
    // Un-premultiply RGBA for Canvas straight-alpha blending
    for px in data.chunks_exact_mut(4) {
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

fn load_and_scale_png(bytes: &[u8], target: u32) -> Option<RgbaIcon> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let raw = &buf[..info.buffer_size()];
    let sw = info.width;
    let sh = info.height;
    if sw == 0 || sh == 0 {
        return None;
    }

    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => raw.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((sw * sh * 4) as usize);
            for c in raw.chunks_exact(3) {
                out.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((sw * sh * 4) as usize);
            for c in raw.chunks_exact(2) {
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
    for dy in 0..target {
        let sy_f = ((dy as f32 + 0.5) * sh as f32 / target as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = sy_f.floor() as u32;
        let y1 = (y0 + 1).min(sh - 1);
        let fy = sy_f - y0 as f32;
        for dx in 0..target {
            let sx_f = ((dx as f32 + 0.5) * sw as f32 / target as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = sx_f.floor() as u32;
            let x1 = (x0 + 1).min(sw - 1);
            let fx = sx_f - x0 as f32;

            let i00 = ((y0 * sw + x0) * 4) as usize;
            let i10 = ((y0 * sw + x1) * 4) as usize;
            let i01 = ((y1 * sw + x0) * 4) as usize;
            let i11 = ((y1 * sw + x1) * 4) as usize;
            let di = ((dy * target + dx) * 4) as usize;

            for c in 0..4 {
                let top = rgba[i00 + c] as f32 * (1.0 - fx) + rgba[i10 + c] as f32 * fx;
                let bot = rgba[i01 + c] as f32 * (1.0 - fx) + rgba[i11 + c] as f32 * fx;
                dst[di + c] = (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }

    Some(RgbaIcon {
        width: target,
        height: target,
        data: dst,
    })
}
