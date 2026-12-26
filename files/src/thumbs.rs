use crate::fsops::FileItem;
use rustx_common::{app::SelfPipe, gfx::ScaledCanvas};
use rustx_media::classify::{command_exists, FileKind};
use rustx_media::image_decode::decode_image_file;
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant, SystemTime},
};

const THUMB_MAX: u32 = 256;
const CACHE_CAP: usize = 128;
const MAX_PAM_BYTES: usize = 1024 * 1024;
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(10);

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn parse_pam_rgba(bytes: &[u8]) -> Option<Thumbnail> {
    if !bytes.starts_with(b"P7\n") {
        return None;
    }
    let marker = b"ENDHDR\n";
    let hdr_end = bytes
        .windows(marker.len())
        .position(|w| w == marker)?
        + marker.len();
    let header = std::str::from_utf8(&bytes[..hdr_end]).ok()?;
    let mut width: Option<u32> = None;
    let mut height: Option<u32> = None;
    let mut depth: Option<u32> = None;
    let mut maxval: Option<u32> = None;
    for line in header.lines() {
        let mut parts = line.split_whitespace();
        match (parts.next(), parts.next()) {
            (Some("WIDTH"), Some(v)) => width = v.parse().ok(),
            (Some("HEIGHT"), Some(v)) => height = v.parse().ok(),
            (Some("DEPTH"), Some(v)) => depth = v.parse().ok(),
            (Some("MAXVAL"), Some(v)) => maxval = v.parse().ok(),
            _ => {}
        }
    }
    let (w, h, d, m) = (width?, height?, depth?, maxval?);
    if w == 0 || h == 0 || w > THUMB_MAX || h > THUMB_MAX || d != 4 || m != 255 {
        return None;
    }
    let expected = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    let pixels = bytes.get(hdr_end..hdr_end.checked_add(expected)?)?;
    Some(Thumbnail {
        width: w,
        height: h,
        rgba: pixels.to_vec(),
    })
}

fn decode_raster_thumb_ffmpeg(path: &Path, max_dim: u32) -> Option<Thumbnail> {
    if !command_exists("ffmpeg") {
        return None;
    }
    let abs = std::path::absolute(path).ok()?;
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-noautorotate", "-protocol_whitelist", "file", "-i"])
        .arg(abs)
        .args([
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-vf",
            &format!(
                "scale='min({max_dim},iw)':'min({max_dim},ih)':force_original_aspect_ratio=decrease"
            ),
            "-pix_fmt",
            "rgba",
            "-f",
            "image2pipe",
            "-c:v",
            "pam",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = ChildGuard(cmd.spawn().ok()?);
    let stdout = child.0.stdout.as_mut()?;
    let mut pollfd = libc::pollfd {
        fd: stdout.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let deadline = Instant::now() + FFMPEG_TIMEOUT;
    let mut out = Vec::new();
    let mut chunk = [0u8; 16384];
    loop {
        if Instant::now() >= deadline {
            return None;
        }
        let ready = unsafe { libc::poll(&mut pollfd, 1, 25) };
        if ready < 0 {
            if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                return None;
            }
            continue;
        }
        if ready == 0 {
            continue;
        }
        match stdout.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if out.len().saturating_add(n) > MAX_PAM_BYTES {
                    return None;
                }
                out.extend_from_slice(&chunk[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    let status = child.0.try_wait().ok().flatten().or_else(|| child.0.wait().ok())?;
    if !status.success() {
        return None;
    }
    parse_pam_rgba(&out)
}

fn decode_thumbnail(path: &Path) -> Option<Thumbnail> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let is_svg = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    if !is_svg {
        if let Some(thumb) = decode_raster_thumb_ffmpeg(path, THUMB_MAX) {
            return Some(thumb);
        }
    }
    let image = decode_image_file(path, THUMB_MAX).ok()?;
    if image.width == 0 || image.height == 0 {
        return None;
    }
    let longest = image.width.max(image.height);
    if longest <= THUMB_MAX {
        let expected = (image.width as usize)
            .checked_mul(image.height as usize)?
            .checked_mul(4)?;
        if image.rgba.len() == expected {
            return Some(Thumbnail {
                width: image.width,
                height: image.height,
                rgba: image.rgba,
            });
        }
    }
    let width = (u64::from(THUMB_MAX) * u64::from(image.width) / u64::from(longest)).max(1) as u32;
    let height = (u64::from(THUMB_MAX) * u64::from(image.height) / u64::from(longest)).max(1) as u32;
    let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in 0..height {
        for x in 0..width {
            let sx = u64::from(x) * u64::from(image.width) / u64::from(width);
            let sy = u64::from(y) * u64::from(image.height) / u64::from(height);
            let offset = ((sy * u64::from(image.width) + sx) * 4) as usize;
            rgba.extend_from_slice(&image.rgba[offset..offset + 4]);
        }
    }
    Some(Thumbnail {
        width,
        height,
        rgba,
    })
}

#[derive(Clone, Eq, PartialEq, Hash)]
struct Key(PathBuf, Option<SystemTime>, u64);

struct Thumbnail {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

pub struct Thumbnails {
    requests: mpsc::SyncSender<Key>,
    results: mpsc::Receiver<(Key, Option<Thumbnail>)>,
    pending: HashSet<Key>,
    cache: HashMap<Key, Option<Thumbnail>>,
    last_used: HashMap<Key, u64>,
    access_seq: u64,
}

impl Thumbnails {
    pub fn new(pipe: SelfPipe) -> Self {
        let (requests, work) = mpsc::sync_channel::<Key>(48);
        let (done, results) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(key) = work.recv() {
                let image = decode_thumbnail(&key.0);
                if done.send((key, image)).is_err() {
                    break;
                }
                pipe.wake();
            }
        });
        Self {
            requests,
            results,
            pending: HashSet::new(),
            cache: HashMap::new(),
            last_used: HashMap::new(),
            access_seq: 0,
        }
    }

    pub fn collect(&mut self) -> bool {
        let mut changed = false;
        while let Ok((key, image)) = self.results.try_recv() {
            self.pending.remove(&key);
            self.remember(key, image);
            changed = true;
        }
        changed
    }

    fn touch(&mut self, key: &Key) {
        self.access_seq = self.access_seq.wrapping_add(1);
        if let Some(slot) = self.last_used.get_mut(key) {
            *slot = self.access_seq;
        } else {
            self.last_used.insert(key.clone(), self.access_seq);
        }
    }

    fn remember(&mut self, key: Key, image: Option<Thumbnail>) {
        self.access_seq = self.access_seq.wrapping_add(1);
        let seq = self.access_seq;
        if let Some(slot) = self.last_used.get_mut(&key) {
            *slot = seq;
        } else {
            self.last_used.insert(key.clone(), seq);
        }
        self.cache.insert(key, image);
        if self.cache.len() > CACHE_CAP {
            if let Some(oldest) = self
                .last_used
                .iter()
                .min_by_key(|(_, &stamp)| stamp)
                .map(|(k, _)| k.clone())
            {
                self.last_used.remove(&oldest);
                self.cache.remove(&oldest);
            }
        }
    }

    pub fn draw(
        &mut self,
        sc: &mut ScaledCanvas,
        item: &FileItem,
        x: i32,
        y: i32,
        size: i32,
        card_color: u32,
    ) -> bool {
        if item.kind != FileKind::Image || item.is_dir {
            return false;
        }
        let key = Key(item.path.clone(), item.modified_at, item.size);
        if !self.cache.contains_key(&key) {
            if !self.pending.contains(&key) && self.requests.try_send(key.clone()).is_ok() {
                self.pending.insert(key);
            }
            return false;
        }
        self.touch(&key);
        let Some(image) = &self.cache[&key] else {
            return false;
        };
        sc.fill_rounded_rect(x, y, size, size, 14, card_color, 255);
        let pixels = sc.s(size).max(1);
        let longest = image.width.max(image.height) as i32;
        let w = (pixels * image.width as i32 / longest).max(1);
        let h = (pixels * image.height as i32 / longest).max(1);
        let left = sc.s(x) + (pixels - w) / 2;
        let top = sc.s(y) + (pixels - h) / 2;
        let radius = sc.s(12).min(w / 2).min(h / 2);
        for dy in 0..h {
            for dx in 0..w {
                let cx = (radius - dx.min(w - 1 - dx)).max(0);
                let cy = (radius - dy.min(h - 1 - dy)).max(0);
                if cx * cx + cy * cy > radius * radius {
                    continue;
                }
                let offset = ((dy as u32 * image.height / h as u32 * image.width
                    + dx as u32 * image.width / w as u32)
                    * 4) as usize;
                let px = &image.rgba[offset..offset + 4];
                sc.inner
                    .blend_pixel(left + dx, top + dy, px[0], px[1], px[2], px[3]);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_decodes_svg_and_reports_failure() {
        let dir = std::env::temp_dir().join(format!("rustx-thumbs-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let svg = dir.join("sample.svg");
        std::fs::write(&svg, br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="red"/></svg>"#).unwrap();
        let thumbs = Thumbnails::new(SelfPipe::new().unwrap());
        thumbs.requests.send(Key(svg, None, 0)).unwrap();
        thumbs
            .requests
            .send(Key(dir.join("missing.svg"), None, 0))
            .unwrap();
        let (_, image) = thumbs
            .results
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        let image = image.unwrap();
        assert_eq!((image.width, image.height), (256, 128));
        assert_eq!(&image.rgba[..4], &[255, 0, 0, 255]);
        let (_, failure) = thumbs
            .results
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert!(failure.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cache_keeps_recently_accessed_entries_and_negative_results() {
        let mut thumbs = Thumbnails::new(SelfPipe::new().unwrap());
        let key = |i: usize| Key(PathBuf::from(i.to_string()), None, 0);
        for i in 0..128 {
            thumbs.remember(key(i), None);
        }
        thumbs.touch(&key(0));
        thumbs.remember(key(128), None);
        assert!(matches!(thumbs.cache.get(&key(0)), Some(None)));
        assert!(!thumbs.cache.contains_key(&key(1)));
        assert_eq!(thumbs.cache.len(), 128);
    }

    #[test]
    fn parse_pam_rgba_validates_header_and_bounds() {
        let mut valid = b"P7\nWIDTH 2\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n".to_vec();
        valid.extend_from_slice(&[1, 2, 3, 255, 4, 5, 6, 128]);
        let thumb = parse_pam_rgba(&valid).unwrap();
        assert_eq!((thumb.width, thumb.height), (2, 1));
        assert_eq!(thumb.rgba.len(), 8);

        assert!(parse_pam_rgba(b"P6\n2 1\n255\n").is_none());
        let oversized = b"P7\nWIDTH 300\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nENDHDR\n";
        assert!(parse_pam_rgba(oversized).is_none());
        let truncated = b"P7\nWIDTH 2\nHEIGHT 2\nDEPTH 4\nMAXVAL 255\nENDHDR\n1234";
        assert!(parse_pam_rgba(truncated).is_none());
    }
}
