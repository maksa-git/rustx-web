use crate::fsops::FileItem;
use rustx_common::{app::SelfPipe, gfx::ScaledCanvas};
use rustx_media::{classify::FileKind, image_decode::decode_image_file};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::mpsc,
    time::SystemTime,
};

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
    lru: VecDeque<Key>,
}

impl Thumbnails {
    pub fn new(pipe: SelfPipe) -> Self {
        let (requests, work) = mpsc::sync_channel::<Key>(48);
        let (done, results) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(key) = work.recv() {
                let image = std::fs::metadata(&key.0)
                    .ok()
                    .filter(|meta| meta.is_file())
                    .and_then(|_| decode_image_file(&key.0, 256).ok())
                    .filter(|image| image.width > 0 && image.height > 0)
                    .map(|image| {
                        let longest = image.width.max(image.height);
                        let width =
                            (256 * u64::from(image.width) / u64::from(longest)).max(1) as u32;
                        let height =
                            (256 * u64::from(image.height) / u64::from(longest)).max(1) as u32;
                        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
                        for y in 0..height {
                            for x in 0..width {
                                let sx = u64::from(x) * u64::from(image.width) / u64::from(width);
                                let sy = u64::from(y) * u64::from(image.height) / u64::from(height);
                                let offset = ((sy * u64::from(image.width) + sx) * 4) as usize;
                                rgba.extend_from_slice(&image.rgba[offset..offset + 4]);
                            }
                        }
                        Thumbnail {
                            width,
                            height,
                            rgba,
                        }
                    });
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
            lru: VecDeque::new(),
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
        self.lru.retain(|entry| entry != key);
        self.lru.push_back(key.clone());
    }

    fn remember(&mut self, key: Key, image: Option<Thumbnail>) {
        self.touch(&key);
        self.cache.insert(key, image);
        if self.cache.len() > 128 {
            if let Some(oldest) = self.lru.pop_front() {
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
}
