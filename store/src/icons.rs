use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

pub use rustx_common::icons::RgbaIcon;
use rustx_common::icons::{decode_scale_png, rasterize_svg};

include!(concat!(env!("OUT_DIR"), "/embedded_icons.rs"));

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
