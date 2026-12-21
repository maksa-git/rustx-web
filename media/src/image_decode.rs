use crate::classify::{command_exists, open_regular};
use crate::decoder::{input, probe, Decoder};
use image::ImageDecoder;
use std::fs;
use std::io::{BufReader, BufWriter, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::Command;

const MAX_DIM: u32 = 16384;
const MAX_BYTES: u64 = 256 * 1024 * 1024;
const MAX_SVG: u64 = 16 * 1024 * 1024;

fn rgba_len(width: u32, height: u32) -> Result<usize, String> {
    if width == 0
        || height == 0
        || width > MAX_DIM
        || height > MAX_DIM
        || u64::from(width) * u64::from(height) > MAX_BYTES / 4
    {
        return Err("Unsupported image dimensions".into());
    }
    Ok(width as usize * height as usize * 4)
}

#[derive(Clone)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub format: String,
    pub file_bytes: u64,
}

pub fn decode_image_file(path: &Path, svg_max_dim: u32) -> Result<DecodedImage, String> {
    let file = open_regular(path).map_err(|e| format!("Cannot read {}: {}", path.display(), e))?;
    let file_bytes = file.metadata().map_err(|e| e.to_string())?.len();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if ext == "svg" {
        return decode_svg_aspect(file, svg_max_dim.clamp(1, 8192), file_bytes);
    }

    let mut reader = image::ImageReader::new(BufReader::new(file));
    if let Some(fmt) = image::ImageFormat::from_extension(&ext) {
        reader.set_format(fmt);
    }
    let mut reader = reader
        .with_guessed_format()
        .map_err(|e| format!("Format probe failed: {e}"))?;
    let fmt_name = reader
        .format()
        .map(|f| format!("{f:?}").to_uppercase())
        .unwrap_or_else(|| ext.to_uppercase());
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIM);
    limits.max_image_height = Some(MAX_DIM);
    limits.max_alloc = Some(MAX_BYTES);
    reader.limits(limits);
    match reader.into_decoder() {
        Ok(decoder) => {
            let (w, h) = decoder.dimensions();
            rgba_len(w, h)?;
            if decoder.total_bytes() > MAX_BYTES {
                return Err("Decoded image exceeds memory limit".into());
            }
            if let Ok(dyn_img) = image::DynamicImage::from_decoder(decoder) {
                let rgba = dyn_img.into_rgba8();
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
        Err(image::ImageError::Limits(e)) => return Err(e.to_string()),
        Err(_) => {}
    }

    decode_via_ffmpeg(path, &ext.to_uppercase(), file_bytes)
}

fn decode_svg_aspect(
    file: fs::File,
    max_dim: u32,
    file_bytes: u64,
) -> Result<DecodedImage, String> {
    let mut bytes = Vec::new();
    file.take(MAX_SVG + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Read SVG failed: {e}"))?;
    if bytes.len() as u64 > MAX_SVG || bytes.starts_with(&[0x1f, 0x8b]) {
        return Err("Expected an uncompressed SVG up to 16 MiB".into());
    }
    let mut opt = resvg::usvg::Options::default();
    // Thumbnails can be decoded merely by visiting a directory.
    opt.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let tree =
        resvg::usvg::Tree::from_data(&bytes, &opt).map_err(|e| format!("Invalid SVG: {}", e))?;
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
    for px in data.as_chunks_mut::<4>().0 {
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
    let probe = probe(
        path,
        &[
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=s=x:p=0",
        ],
    )?;
    let dims = String::from_utf8_lossy(&probe);
    let Some((ws, hs)) = dims.trim().split_once('x') else {
        return Err("Unsupported or corrupt image file".to_string());
    };
    let width: u32 = ws.parse().map_err(|_| "Invalid width".to_string())?;
    let height: u32 = hs.parse().map_err(|_| "Invalid height".to_string())?;
    let expected = rgba_len(width, height)?;
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-noautorotate"]);
    input(&mut cmd, path)?;
    cmd.args([
        "-map",
        "0:v:0",
        "-frames:v",
        "1",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-",
    ]);
    let rgba = Decoder::spawn(&mut cmd)?.output(expected)?;
    if rgba.len() != expected {
        return Err("FFmpeg image decode failed".to_string());
    }
    Ok(DecodedImage {
        width,
        height,
        rgba,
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

fn checked_buffer(
    img: &DecodedImage,
) -> Result<image::ImageBuffer<image::Rgba<u8>, &[u8]>, String> {
    if rgba_len(img.width, img.height)? != img.rgba.len() {
        return Err("Invalid RGBA buffer size".into());
    }
    image::ImageBuffer::from_raw(img.width, img.height, img.rgba.as_slice())
        .ok_or_else(|| "Invalid RGBA buffer size".into())
}

pub fn save_rgba_png(path: &Path, img: &DecodedImage) -> Result<(), String> {
    save_image(path, img, "png").map(|_| ())
}

pub fn encode_rgba_to_png_bytes(img: &DecodedImage) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;
    checked_buffer(img)?;
    let mut out = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut out);
    encoder
        .write_image(
            &img.rgba,
            img.width,
            img.height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| format!("PNG encode failed: {}", e))?;
    Ok(out)
}

fn rgba_to_rgb_white_bg(w: u32, h: u32, rgba: &[u8]) -> Result<image::RgbImage, String> {
    let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
    for px in rgba.as_chunks::<4>().0 {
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
    save_image(path, img, &ext)
}

fn save_image(path: &Path, img: &DecodedImage, ext: &str) -> Result<String, String> {
    use image::{ImageEncoder, ImageFormat};
    let buf = checked_buffer(img)?;
    let (format, label) = match ext {
        "jpg" | "jpeg" => (ImageFormat::Jpeg, "JPEG"),
        "webp" => (ImageFormat::WebP, "WEBP"),
        "bmp" => (ImageFormat::Bmp, "BMP"),
        "qoi" => (ImageFormat::Qoi, "QOI"),
        "ppm" => (ImageFormat::Pnm, "PPM"),
        _ => (ImageFormat::Png, "PNG"),
    };
    publish_image(path, |writer| {
        if matches!(format, ImageFormat::Pnm | ImageFormat::Jpeg) {
            let rgb = rgba_to_rgb_white_bg(img.width, img.height, &img.rgba)?;
            if format == ImageFormat::Jpeg {
                image::codecs::jpeg::JpegEncoder::new_with_quality(writer, 92).write_image(
                    rgb.as_raw(),
                    img.width,
                    img.height,
                    image::ExtendedColorType::Rgb8,
                )
            } else {
                rgb.write_to(writer, format)
            }
        } else {
            buf.write_to(writer, format)
        }
        .map_err(|e| e.to_string())
    })
    .map_err(|e| format!("Failed saving {label}: {e}"))?;
    Ok(label.into())
}

// Never truncate an existing photo before the encoder and final flush succeed.
fn publish_image(
    path: &Path,
    encode: impl FnOnce(&mut BufWriter<fs::File>) -> Result<(), String>,
) -> Result<(), String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let permissions = match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && !m.permissions().readonly() => {
            // Rename permission on the parent alone does not imply that the
            // user has write access to the original file.
            fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)
                .map_err(|e| e.to_string())?;
            Some(m.permissions().mode() & 0o777)
        }
        Ok(_) => return Err("Expected a writable regular destination".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    for _ in 0..64 {
        let tmp = path.with_file_name(format!(
            ".rustx-export-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        if tmp == path {
            continue;
        }
        let file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
        {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        };
        let mut writer = BufWriter::new(file);
        let result = encode(&mut writer).and_then(|()| {
            writer.flush().map_err(|e| e.to_string())?;
            if let Some(mode) = permissions {
                writer
                    .get_ref()
                    .set_permissions(fs::Permissions::from_mode(mode))
                    .map_err(|e| e.to_string())?;
            }
            fs::rename(&tmp, path).map_err(|e| e.to_string())
        });
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        return result;
    }
    Err("No free image staging file".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn failed_export_preserves_destination_and_removes_temporary_file() {
        let dir = std::env::temp_dir().join(format!("rustx-export-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let dest = dir.join("existing.png");
        fs::write(&dest, b"original").unwrap();
        assert!(publish_image(&dest, |writer| {
            writer.write_all(b"incomplete").unwrap();
            Err("encoder failure".into())
        })
        .is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"original");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_invalid_dimensions_and_buffer_lengths_before_encoding() {
        assert!(rgba_len(0, 20).is_err());
        assert!(rgba_len(16384, 16384).is_err());
        assert!(rgba_len(u32::MAX, u32::MAX).is_err());
        for size in [3, 5] {
            let img = DecodedImage {
                width: 1,
                height: 1,
                rgba: vec![0; size],
                format: String::new(),
                file_bytes: 0,
            };
            assert!(encode_rgba_to_png_bytes(&img).is_err());
        }
        assert!(decode_image_file(Path::new("/dev/null"), 128).is_err());
    }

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
        if command_exists("ffmpeg") && command_exists("ffprobe") {
            let external = decode_via_ffmpeg(&p, "PNG", loaded.file_bytes).unwrap();
            assert_eq!(external.rgba, img.rgba);
        }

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
        let thumb = decode_image_file(&svg_p, 128).unwrap();
        assert_eq!((thumb.width, thumb.height), (128, 64));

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
