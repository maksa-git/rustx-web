use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::Read;
use std::path::PathBuf;

use rustx_common::cram::CramBlob;
pub use rustx_common::icons::RgbaIcon;
use rustx_common::icons::{decode_scale_png, rasterize_svg};

include!(concat!(env!("OUT_DIR"), "/embedded_icons.rs"));

const HOT_ICON_CAP: usize = 48;
const COLD_ICON_CAP: usize = 256;
const MAX_ICON_BYTES: u64 = 4 * 1024 * 1024;

struct CramIcon {
    width: u32,
    height: u32,
    blob: CramBlob,
}

pub struct IconCache {
    hot: HashMap<(String, u32), RgbaIcon>,
    hot_order: Vec<(String, u32)>,
    cold: HashMap<(String, u32), Option<CramIcon>>,
    cold_order: VecDeque<(String, u32)>,
}

impl IconCache {
    pub fn new() -> Self {
        Self {
            hot: HashMap::new(),
            hot_order: Vec::new(),
            cold: HashMap::new(),
            cold_order: VecDeque::new(),
        }
    }

    // Package searches introduce an arbitrary number of names, mostly misses.
    fn remember_cold(&mut self, key: (String, u32), value: Option<CramIcon>) {
        if self.cold.len() >= COLD_ICON_CAP {
            if let Some(oldest) = self.cold_order.pop_front() {
                self.cold.remove(&oldest);
            }
        }
        self.cold_order.push_back(key.clone());
        self.cold.insert(key, value);
    }

    pub fn get(&mut self, name: &str, size: u32) -> Option<&RgbaIcon> {
        if name.is_empty() || name.contains('/') || size == 0 {
            return None;
        }
        let key = (name.to_string(), size);
        if !self.hot.contains_key(&key) {
            let loaded = match self.cold.get(&key) {
                Some(Some(cram)) => {
                    let image = RgbaIcon {
                        width: cram.width,
                        height: cram.height,
                        data: cram.blob.decompress(),
                    };
                    self.cold.remove(&key);
                    self.cold_order.retain(|old| old != &key);
                    Some(image)
                }
                Some(None) => return None,
                None => load_icon_scaled(name, size),
            };
            let Some(ico) = loaded else {
                self.remember_cold(key, None);
                return None;
            };
            if self.hot_order.len() >= HOT_ICON_CAP {
                let evict_key = self.hot_order.remove(0);
                if let Some(evicted) = self.hot.remove(&evict_key) {
                    let cram = CramIcon {
                        width: evicted.width,
                        height: evicted.height,
                        blob: CramBlob::compress(&evicted.data),
                    };
                    self.remember_cold(evict_key, Some(cram));
                }
            }
            self.hot_order.push(key.clone());
            self.hot.insert(key.clone(), ico);
        }
        self.hot.get(&key)
    }
}

fn decode_bytes(is_svg: bool, bytes: &[u8], target: u32) -> Option<RgbaIcon> {
    if is_svg {
        rasterize_svg(bytes, target)
    } else {
        decode_scale_png(bytes, target)
    }
}

fn load_from_dir(dir: &str, stem: &str, target: u32) -> Option<RgbaIcon> {
    for ext in ["svg", "png"] {
        let p = PathBuf::from(format!("{}/{}.{}", dir, stem, ext));
        if !p.is_file() {
            continue;
        }
        let Ok(file) = fs::File::open(p) else {
            continue;
        };
        let mut bytes = Vec::new();
        if file
            .take(MAX_ICON_BYTES + 1)
            .read_to_end(&mut bytes)
            .is_ok()
            && bytes.len() as u64 <= MAX_ICON_BYTES
        {
            return decode_bytes(ext == "svg", &bytes, target);
        }
    }
    None
}

fn load_icon_scaled(name: &str, target: u32) -> Option<RgbaIcon> {
    if let Some((is_svg, bytes)) = get_embedded_icon(name) {
        return decode_bytes(is_svg, bytes, target);
    }

    let stem = name
        .strip_suffix(".svg")
        .or_else(|| name.strip_suffix(".png"))
        .unwrap_or(name);

    if let Some(ico) = load_from_dir("/usr/local/share/rustx-icons", stem, target) {
        return Some(ico);
    }

    let themes = ["Papirus-Dark", "Papirus", "hicolor", "Adwaita"];
    let sizes = ["scalable", "64x64", "48x48", "128x128", "32x32", "256x256"];
    let cats = ["apps", "categories", "places"];

    for theme in themes {
        for sz in sizes {
            for cat in cats {
                let dir = format!("/usr/share/icons/{}/{}/{}", theme, sz, cat);
                if let Some(ico) = load_from_dir(&dir, stem, target) {
                    return Some(ico);
                }
            }
        }
    }

    load_from_dir("/usr/share/pixmaps", stem, target)
}

#[test]
fn missing_package_icons_are_bounded() {
    let mut cache = IconCache::new();
    for i in 0..=COLD_ICON_CAP {
        cache.remember_cold((format!("missing-{i}"), 32), None);
    }
    assert!(!cache.cold.contains_key(&("missing-0".into(), 32)));
    assert!(cache.get("missing-1", 32).is_none());
    assert_eq!(cache.cold.len(), COLD_ICON_CAP);
    assert_eq!(cache.cold_order.len(), COLD_ICON_CAP);
}
