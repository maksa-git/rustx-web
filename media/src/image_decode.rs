use crate::classify::command_exists;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Clone)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub format: String,
    pub file_bytes: u64,
}

pub fn decode_image_file(path: &Path, svg_max_dim: u32) -> Result<DecodedImage, String> {
    let meta = fs::metadata(path).map_err(|e| format!("Cannot read {}: {}", path.display(), e))?;
    let file_bytes = meta.len();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if ext == "svg" {
        return decode_svg_aspect(path, svg_max_dim.max(512), file_bytes);
    }

    match image::ImageReader::open(path) {
        Ok(reader) => {
            let reader = reader
                .with_guessed_format()
                .map_err(|e| format!("Format probe failed: {}", e))?;
            let fmt_name = reader
                .format()
                .map(|f| format!("{:?}", f).to_uppercase())
                .unwrap_or_else(|| ext.to_uppercase());
            if let Ok(dyn_img) = reader.decode() {
                let rgba = dyn_img.to_rgba8();
                let (width, height) = rgba.dimensions();
                return Ok(DecodedImage {
                    width,
                    height,
                    rgba: rgba.into_raw(),
                    format: fmt_name,
                    file_bytes,
                });
            }
        }
        Err(e) => {
            if !command_exists("ffmpeg") {
                return Err(format!("Failed to open image: {}", e));
            }
        }
    }

    decode_via_ffmpeg(path, &ext.to_uppercase(), file_bytes)
}

fn decode_svg_aspect(path: &Path, max_dim: u32, file_bytes: u64) -> Result<DecodedImage, String> {
    let bytes = fs::read(path).map_err(|e| format!("Read SVG failed: {}", e))?;
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(&bytes, &opt)
        .map_err(|e| format!("Invalid SVG: {}", e))?;
    let sz = tree.size();
    let sw = sz.width().max(1.0);
    let sh = sz.height().max(1.0);
    let scale = (max_dim as f32 / sw).min(max_dim as f32 / sh);
    let out_w = (sw * scale).round().clamp(1.0, max_dim as f32) as u32;
    let out_h = (sh * scale).round().clamp(1.0, max_dim as f32) as u32;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(out_w, out_h)
        .ok_or_else(|| "Failed to allocate SVG pixmap".to_string())?;
    let xf = resvg::tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, xf, &mut pixmap.as_mut());
    let mut data = pixmap.take();
    for px in data.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            px[0] = ((px[0] as u32 * 255 + a / 2) / a).min(255) as u8;
            px[1] = ((px[1] as u32 * 255 + a / 2) / a).min(255) as u8;
            px[2] = ((px[2] as u32 * 255 + a / 2) / a).min(255) as u8;
        }
    }
    Ok(DecodedImage {
        width: out_w,
        height: out_h,
        rgba: data,
        format: "SVG".to_string(),
        file_bytes,
    })
}

fn decode_via_ffmpeg(path: &Path, format: &str, file_bytes: u64) -> Result<DecodedImage, String> {
    if !command_exists("ffmpeg") || !command_exists("ffprobe") {
        return Err("Unsupported image format (install FFmpeg to decode)".to_string());
    }
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=s=x:p=0",
        ])
        .arg(path)
        .output()
        .map_err(|e| format!("ffprobe failed: {}", e))?;
    let dims = String::from_utf8_lossy(&probe.stdout);
    let Some((ws, hs)) = dims.trim().split_once('x') else {
        return Err("Unsupported or corrupt image file".to_string());
    };
    let width: u32 = ws.parse().map_err(|_| "Invalid width".to_string())?;
    let height: u32 = hs.parse().map_err(|_| "Invalid height".to_string())?;
    if width == 0 || height == 0 || width > 16384 || height > 16384 {
        return Err("Unsupported image dimensions".to_string());
    }

    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("ffmpeg decode failed: {}", e))?;
    let expected = (width as usize) * (height as usize) * 4;
    if !out.status.success() || out.stdout.len() < expected {
        return Err("FFmpeg image decode failed".to_string());
    }
    Ok(DecodedImage {
        width,
        height,
        rgba: out.stdout[..expected].to_vec(),
        format: if format.is_empty() {
            "FFMPEG".to_string()
        } else {
            format.to_string()
        },
        file_bytes,
    })
}

pub fn rotate_90_cw(img: &DecodedImage) -> DecodedImage {
    let nw = img.height;
    let nh = img.width;
    let mut out = vec![0u8; (nw as usize) * (nh as usize) * 4];
    for y in 0..img.height {
        for x in 0..img.width {
            let si = ((y * img.width + x) * 4) as usize;
            let dx = img.height - 1 - y;
            let dy = x;
            let di = ((dy * nw + dx) * 4) as usize;
            out[di..di + 4].copy_from_slice(&img.rgba[si..si + 4]);
        }
    }
    DecodedImage {
        width: nw,
        height: nh,
        rgba: out,
        format: img.format.clone(),
        file_bytes: img.file_bytes,
    }
}

pub fn rotate_90_ccw(img: &DecodedImage) -> DecodedImage {
    let nw = img.height;
    let nh = img.width;
    let mut out = vec![0u8; (nw as usize) * (nh as usize) * 4];
    for y in 0..img.height {
        for x in 0..img.width {
            let si = ((y * img.width + x) * 4) as usize;
            let dx = y;
            let dy = img.width - 1 - x;
            let di = ((dy * nw + dx) * 4) as usize;
            out[di..di + 4].copy_from_slice(&img.rgba[si..si + 4]);
        }
    }
    DecodedImage {
        width: nw,
        height: nh,
        rgba: out,
        format: img.format.clone(),
        file_bytes: img.file_bytes,
    }
}

pub fn flip_horizontal(img: &DecodedImage) -> DecodedImage {
    let mut out = vec![0u8; img.rgba.len()];
    for y in 0..img.height {
        for x in 0..img.width {
            let si = ((y * img.width + x) * 4) as usize;
            let dx = img.width - 1 - x;
            let di = ((y * img.width + dx) * 4) as usize;
            out[di..di + 4].copy_from_slice(&img.rgba[si..si + 4]);
        }
    }
    DecodedImage {
        width: img.width,
        height: img.height,
        rgba: out,
        format: img.format.clone(),
        file_bytes: img.file_bytes,
    }
}

pub fn flip_vertical(img: &DecodedImage) -> DecodedImage {
    let mut out = vec![0u8; img.rgba.len()];
    let row_bytes = (img.width as usize) * 4;
    for y in 0..img.height {
        let si = (y as usize) * row_bytes;
        let dy = (img.height - 1 - y) as usize;
        let di = dy * row_bytes;
        out[di..di + row_bytes].copy_from_slice(&img.rgba[si..si + row_bytes]);
    }
    DecodedImage {
        width: img.width,
        height: img.height,
        rgba: out,
        format: img.format.clone(),
        file_bytes: img.file_bytes,
    }
}

pub fn save_rgba_png(path: &Path, img: &DecodedImage) -> Result<(), String> {
    let buf = image::RgbaImage::from_raw(img.width, img.height, img.rgba.clone())
        .ok_or_else(|| "Invalid RGBA buffer size".to_string())?;
    buf.save_with_format(path, image::ImageFormat::Png)
        .map_err(|e| format!("Failed saving PNG: {}", e))
}

pub fn encode_rgba_to_png_bytes(img: &DecodedImage) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut out);
    encoder
        .write_image(&img.rgba, img.width, img.height, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("PNG encode failed: {}", e))?;
    Ok(out)
}

fn rgba_to_rgb_white_bg(w: u32, h: u32, rgba: &[u8]) -> Result<image::RgbImage, String> {
    let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
    for px in rgba.chunks_exact(4) {
        let a = px[3] as u32;
        if a == 255 {
            rgb.push(px[0]);
            rgb.push(px[1]);
            rgb.push(px[2]);
        } else {
            let inv = 255 - a;
            rgb.push(((px[0] as u32 * a + 255 * inv) / 255) as u8);
            rgb.push(((px[1] as u32 * a + 255 * inv) / 255) as u8);
            rgb.push(((px[2] as u32 * a + 255 * inv) / 255) as u8);
        }
    }
    image::RgbImage::from_raw(w, h, rgb).ok_or_else(|| "Invalid RGB buffer size".to_string())
}

pub fn save_rgba_encoded(path: &Path, img: &DecodedImage) -> Result<String, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "png".to_string());
    let buf = image::RgbaImage::from_raw(img.width, img.height, img.rgba.clone())
        .ok_or_else(|| "Invalid RGBA buffer size".to_string())?;
    match ext.as_str() {
        "jpg" | "jpeg" => {
            let rgb = rgba_to_rgb_white_bg(img.width, img.height, &img.rgba)?;
            let mut file = fs::File::create(path).map_err(|e| format!("Create JPEG failed: {}", e))?;
            let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 92);
            image::ImageEncoder::write_image(
                enc,
                rgb.as_raw(),
                img.width,
                img.height,
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|e| format!("Failed saving JPEG: {}", e))?;
            Ok("JPEG".to_string())
        }
        "webp" => {
            buf.save_with_format(path, image::ImageFormat::WebP)
                .map_err(|e| format!("Failed saving WEBP: {}", e))?;
            Ok("WEBP".to_string())
        }
        "bmp" => {
            buf.save_with_format(path, image::ImageFormat::Bmp)
                .map_err(|e| format!("Failed saving BMP: {}", e))?;
            Ok("BMP".to_string())
        }
        "qoi" => {
            buf.save_with_format(path, image::ImageFormat::Qoi)
                .map_err(|e| format!("Failed saving QOI: {}", e))?;
            Ok("QOI".to_string())
        }
        "ppm" => {
            let rgb = rgba_to_rgb_white_bg(img.width, img.height, &img.rgba)?;
            rgb.save_with_format(path, image::ImageFormat::Pnm)
                .map_err(|e| format!("Failed saving PPM: {}", e))?;
            Ok("PPM".to_string())
        }
        _ => {
            buf.save_with_format(path, image::ImageFormat::Png)
                .map_err(|e| format!("Failed saving PNG: {}", e))?;
            Ok("PNG".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn png_roundtrip_and_transforms() {
        let dir = PathBuf::from(format!("/tmp/rustx-img-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let p = dir.join("sample.png");
        let img = DecodedImage {
            width: 2,
            height: 3,
            rgba: vec![
                255, 0, 0, 255, 0, 255, 0, 255, // row 0
                0, 0, 255, 255, 255, 255, 0, 255, // row 1
                10, 20, 30, 255, 40, 50, 60, 255, // row 2
            ],
            format: "PNG".to_string(),
            file_bytes: 0,
        };
        save_rgba_png(&p, &img).unwrap();
        let loaded = decode_image_file(&p, 512).unwrap();
        assert_eq!(loaded.width, 2);
        assert_eq!(loaded.height, 3);
        assert_eq!(loaded.rgba, img.rgba);

        let cw = rotate_90_cw(&loaded);
        assert_eq!((cw.width, cw.height), (3, 2));
        let back = rotate_90_ccw(&cw);
        assert_eq!(back.rgba, img.rgba);

        let fh = flip_horizontal(&flip_horizontal(&loaded));
        assert_eq!(fh.rgba, img.rgba);
        let fv = flip_vertical(&flip_vertical(&loaded));
        assert_eq!(fv.rgba, img.rgba);

        let svg_p = dir.join("rect.svg");
        fs::write(&svg_p, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50"><rect width="100" height="50" fill="#3b82f6"/></svg>"##).unwrap();
        let svg_img = decode_image_file(&svg_p, 1024).unwrap();
        assert_eq!((svg_img.width, svg_img.height), (1024, 512));

        let png_bytes = encode_rgba_to_png_bytes(&img).unwrap();
        assert!(png_bytes.starts_with(&[137, 80, 78, 71]));
        let jpg_p = dir.join("out.jpg");
        assert_eq!(save_rgba_encoded(&jpg_p, &img).unwrap(), "JPEG");
        assert!(decode_image_file(&jpg_p, 512).is_ok());
        let bmp_p = dir.join("out.bmp");
        assert_eq!(save_rgba_encoded(&bmp_p, &img).unwrap(), "BMP");
        assert!(decode_image_file(&bmp_p, 512).is_ok());

        let _ = fs::remove_dir_all(&dir);
    }
}
