use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::{env, fs, path::PathBuf};

const DARK_FALLBACK_BG: u32 = 0x222226;
const LIGHT_FALLBACK_BG: u32 = 0xfafafb;

fn strip_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else {
            out.push(input[i..].chars().next().unwrap());
            i += input[i..].chars().next().unwrap().len_utf8();
        }
    }
    out
}

fn extract_top_level_blocks(css: &str) -> Vec<(String, String)> {
    let mut blocks = Vec::new();
    let mut selector = String::new();
    let mut body = String::new();
    let mut depth = 0usize;

    for ch in css.chars() {
        match ch {
            '{' => {
                if depth == 0 {
                    body.clear();
                } else {
                    body.push(ch);
                }
                depth += 1;
            }
            '}' => {
                if depth == 0 {
                    continue;
                }
                depth -= 1;
                if depth == 0 {
                    blocks.push((selector.trim().to_owned(), body.clone()));
                    selector.clear();
                    body.clear();
                } else {
                    body.push(ch);
                }
            }
            _ => {
                if depth == 0 {
                    selector.push(ch);
                } else {
                    body.push(ch);
                }
            }
        }
    }
    blocks
}

fn parse_channel(raw: &str) -> Option<f32> {
    let s = raw.trim();
    if let Some(pct) = s.strip_suffix('%') {
        let v = pct.trim().parse::<f32>().ok()?;
        if !v.is_finite() {
            return None;
        }
        Some((v * 2.55).clamp(0.0, 255.0))
    } else {
        let v = s.parse::<f32>().ok()?;
        if !v.is_finite() {
            return None;
        }
        Some(v.clamp(0.0, 255.0))
    }
}

fn parse_alpha(raw: &str) -> Option<f32> {
    let s = raw.trim();
    if let Some(pct) = s.strip_suffix('%') {
        let v = pct.trim().parse::<f32>().ok()?;
        if !v.is_finite() {
            return None;
        }
        Some((v / 100.0).clamp(0.0, 1.0))
    } else {
        let v = s.parse::<f32>().ok()?;
        if !v.is_finite() {
            return None;
        }
        Some(v.clamp(0.0, 1.0))
    }
}

fn composite_rgb(r: f32, g: f32, b: f32, a: f32, base_bg: u32) -> u32 {
    let br = ((base_bg >> 16) & 0xFF) as f32;
    let bg = ((base_bg >> 8) & 0xFF) as f32;
    let bb = (base_bg & 0xFF) as f32;
    let cr = (r * a + br * (1.0 - a)).round().clamp(0.0, 255.0) as u32;
    let cg = (g * a + bg * (1.0 - a)).round().clamp(0.0, 255.0) as u32;
    let cb = (b * a + bb * (1.0 - a)).round().clamp(0.0, 255.0) as u32;
    (cr << 16) | (cg << 8) | cb
}

fn parse_css_color(raw: &str, base_bg: u32) -> Option<u32> {
    let val = raw.trim();
    let val = val
        .strip_suffix("!important")
        .map(str::trim)
        .unwrap_or(val);

    if let Some(hex) = val.strip_prefix('#') {
        if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return u32::from_str_radix(hex, 16).ok();
        }
        if hex.len() == 3 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            let mut bytes = hex.bytes();
            let r = u32::from_str_radix(std::str::from_utf8(&[bytes.next()?]).ok()?, 16).ok()?;
            let g = u32::from_str_radix(std::str::from_utf8(&[bytes.next()?]).ok()?, 16).ok()?;
            let b = u32::from_str_radix(std::str::from_utf8(&[bytes.next()?]).ok()?, 16).ok()?;
            return Some(((r * 17) << 16) | ((g * 17) << 8) | (b * 17));
        }
        return None;
    }

    let inner = val
        .strip_prefix("rgba(")
        .or_else(|| val.strip_prefix("rgb("))
        .and_then(|s| s.strip_suffix(')'))?;

    let parts: Vec<&str> = inner
        .split(|c: char| c == ',' || c == '/' || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }
    let r = parse_channel(parts[0])?;
    let g = parse_channel(parts[1])?;
    let b = parse_channel(parts[2])?;
    let a = if parts.len() == 4 {
        parse_alpha(parts[3])?
    } else {
        1.0
    };
    Some(composite_rgb(r, g, b, a, base_bg))
}

fn parse_px(raw: &str) -> Option<i32> {
    let val = raw.trim();
    let val = val
        .strip_suffix("!important")
        .map(str::trim)
        .unwrap_or(val);
    val.strip_suffix("px")?.trim().parse::<i32>().ok()
}

fn normalize_ident(name: &str) -> Option<String> {
    let stripped = name.trim().strip_prefix("--")?;
    let ident = stripped.replace('-', "_").to_ascii_uppercase();
    if ident.is_empty()
        || !ident
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        return None;
    }
    Some(ident)
}

fn is_skipped_color_var(ident: &str) -> bool {
    ident.starts_with("SHADOW_")
        || ident.starts_with("SPRING_")
        || ident.starts_with("EASE_")
        || ident.starts_with("FONT_")
        || ident.starts_with("RADIUS_")
        || ident.starts_with("SPACE_")
        || ident.ends_with("_OPACITY")
}

fn parse_block_declarations(body: &str) -> Vec<(String, String)> {
    let mut decls = Vec::new();
    for part in body.split(';') {
        let Some((k, v)) = part.split_once(':') else {
            continue;
        };
        let Some(ident) = normalize_ident(k) else {
            continue;
        };
        decls.push((ident, v.trim().to_owned()));
    }
    decls
}

fn merge_block(
    body: &str,
    default_bg: u32,
    colors: &mut BTreeMap<String, u32>,
    dims: &mut BTreeMap<String, i32>,
) {
    let decls = parse_block_declarations(body);
    let mut base_bg = default_bg;
    for (ident, val) in &decls {
        if ident == "WINDOW_BG_COLOR" {
            if let Some(hex_bg) = parse_css_color(val, default_bg) {
                base_bg = hex_bg;
                break;
            }
        }
    }
    for (ident, val) in &decls {
        if ident.starts_with("RADIUS_") || ident.starts_with("SPACE_") {
            if let Some(px) = parse_px(val) {
                dims.insert(ident.clone(), px);
            }
            continue;
        }
        if is_skipped_color_var(ident) {
            continue;
        }
        if let Some(rgb) = parse_css_color(val, base_bg) {
            colors.insert(ident.clone(), rgb);
        }
    }
}

fn main() {
    let path = "../web-client/adwaita-tokens.css";
    println!("cargo:rerun-if-changed={path}");
    let raw_css = fs::read_to_string(path).expect("read Adwaita design tokens");
    let stripped = strip_comments(&raw_css);
    let blocks = extract_top_level_blocks(&stripped);

    let mut dark_colors = BTreeMap::new();
    let mut light_colors = BTreeMap::new();
    let mut dims = BTreeMap::new();

    for (selector, body) in blocks {
        if selector == ":root" {
            merge_block(&body, DARK_FALLBACK_BG, &mut dark_colors, &mut dims);
        } else if selector == r#"[data-theme="light"]"# {
            let mut ignored_dims = BTreeMap::new();
            merge_block(&body, LIGHT_FALLBACK_BG, &mut light_colors, &mut ignored_dims);
        }
    }

    assert!(
        dark_colors.contains_key("WINDOW_BG_COLOR") && dark_colors.contains_key("ACCENT_BG_COLOR"),
        "adwaita-tokens.css missing required :root tokens"
    );
    assert!(
        light_colors.contains_key("WINDOW_BG_COLOR") && light_colors.contains_key("ACCENT_BG_COLOR"),
        "adwaita-tokens.css missing required [data-theme=\"light\"] tokens"
    );

    // Ensure light module has full parity for any token defined only in :root.
    for (k, &v) in &dark_colors {
        light_colors.entry(k.clone()).or_insert(v);
    }

    let mut out = String::new();
    writeln!(out, "// Generated by common/build.rs from web-client/adwaita-tokens.css.").unwrap();
    for (k, v) in &dark_colors {
        writeln!(out, "pub const {k}: u32 = 0x{v:06x};").unwrap();
    }
    for (k, v) in &dims {
        writeln!(out, "pub const {k}: i32 = {v};").unwrap();
    }

    writeln!(out, "\npub mod dark {{").unwrap();
    for (k, v) in &dark_colors {
        writeln!(out, "    pub const {k}: u32 = 0x{v:06x};").unwrap();
    }
    for (k, v) in &dims {
        writeln!(out, "    pub const {k}: i32 = {v};").unwrap();
    }
    writeln!(out, "}}").unwrap();

    writeln!(out, "\npub mod light {{").unwrap();
    for (k, v) in &light_colors {
        writeln!(out, "    pub const {k}: u32 = 0x{v:06x};").unwrap();
    }
    for (k, v) in &dims {
        writeln!(out, "    pub const {k}: i32 = {v};").unwrap();
    }
    writeln!(out, "}}").unwrap();

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    fs::write(out_dir.join("adwaita_tokens.rs"), out).expect("write Adwaita theme tokens");
}
