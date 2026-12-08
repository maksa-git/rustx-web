use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use rustx_common::cram::CramBlob;
pub use rustx_common::icons::RgbaIcon;
use rustx_common::icons::{decode_scale_png, rasterize_svg};

include!(concat!(env!("OUT_DIR"), "/embedded_icons.rs"));

const HOT_ICON_CAP: usize = 48;

struct CramIcon {
    width: u32,
    height: u32,
    blob: CramBlob,
}

pub struct IconCache {
    hot: HashMap<(String, u32), RgbaIcon>,
    hot_order: Vec<(String, u32)>,
    cold: HashMap<(String, u32), Option<CramIcon>>,
}

impl IconCache {
    pub fn new() -> Self {
        Self {
            hot: HashMap::new(),
            hot_order: Vec::new(),
            cold: HashMap::new(),
        }
    }

    pub fn get(&mut self, name: &str, size: u32) -> Option<&RgbaIcon> {
        if name.is_empty() || size == 0 {
            return None;
        }
        let key = (name.to_string(), size);
        if !self.hot.contains_key(&key) {
            let loaded = match self.cold.remove(&key) {
                Some(Some(cram)) => Some(RgbaIcon {
                    width: cram.width,
                    height: cram.height,
                    data: cram.blob.decompress(),
                }),
                Some(None) => None,
                None => load_icon_scaled(name, size),
            };
            let Some(ico) = loaded else {
                self.cold.insert(key, None);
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
                    self.cold.insert(evict_key, Some(cram));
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
        if p.is_file() {
            if let Ok(bytes) = fs::read(&p) {
                return decode_bytes(ext == "svg", &bytes, target);
            }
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
