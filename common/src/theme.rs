use std::f32::consts::TAU;
use std::path::PathBuf;

pub mod m3e {
    include!(concat!(env!("OUT_DIR"), "/m3e_tokens.rs"));
}

pub const DAWN_SEED: u32 = m3e::PRIMARY;
pub const BG_DEEP: u32 = m3e::SURFACE_DIM;
pub const BG_BASE: u32 = m3e::SURFACE;
pub const BG_SIDEBAR: u32 = m3e::SURFACE_CONTAINER_LOW;
pub const BG_HEADER: u32 = m3e::SURFACE_CONTAINER;
pub const SURFACE: u32 = m3e::SURFACE_CONTAINER;
pub const SURFACE_ELEVATED: u32 = m3e::SURFACE_CONTAINER_HIGH;
pub const SURFACE_ACTIVE: u32 = m3e::SURFACE_CONTAINER_HIGHEST;
pub const INPUT_BG: u32 = m3e::SURFACE_CONTAINER_LOWEST;
pub const BORDER_HAIRLINE: u32 = m3e::OUTLINE_VARIANT;
pub const BORDER_SUBTLE: u32 = m3e::OUTLINE_VARIANT;
pub const BORDER_STRONG: u32 = m3e::OUTLINE;
pub const TEXT_PRIMARY: u32 = m3e::ON_SURFACE;
pub const TEXT_SECONDARY: u32 = m3e::ON_SURFACE_VARIANT;
pub const TEXT_MUTED: u32 = m3e::OUTLINE;
pub const SUCCESS: u32 = m3e::SUCCESS;
pub const SUCCESS_SOFT: u32 = 0xA7F3D0;
pub const SUCCESS_BG: u32 = 0x14352A;
pub const DANGER: u32 = m3e::ERROR;
pub const DANGER_SOFT: u32 = m3e::ON_ERROR_CONTAINER;
pub const DANGER_TEXT: u32 = m3e::ON_ERROR_CONTAINER;
pub const DANGER_BG: u32 = m3e::ERROR_CONTAINER;
pub const DANGER_BORDER: u32 = m3e::ERROR;
pub const UPSTREAM_FG: u32 = m3e::ON_TERTIARY_CONTAINER;
pub const UPSTREAM_BG: u32 = m3e::TERTIARY_CONTAINER;
pub const BADGE_PASTELS: [u32; 4] = [0x7FD8F5, 0xAFC4FF, 0xF5A9D0, 0xF7C48B];
pub const BADGE_INK: u32 = 0x15182B;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccentPalette {
    pub name: &'static str,
    pub seed: u32,
    // Expressive tonal dark surfaces tinted by wallpaper hue
    pub bg_deep: u32,
    pub bg_base: u32,
    pub bg_sidebar: u32,
    pub bg_header: u32,
    pub surface: u32,
    pub surface_elevated: u32,
    pub surface_active: u32,
    pub input_bg: u32,
    // Outlines & typography
    pub border_hairline: u32,
    pub border_subtle: u32,
    pub border_strong: u32,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    // Primary expressive accents
    pub primary: u32,
    pub on_primary: u32,
    pub hover: u32,
    pub dark: u32,
    pub border: u32,
    pub soft_bg: u32,
    pub soft_fg: u32,
    // Secondary & complementary Tertiary
    pub secondary_bg: u32,
    pub secondary_fg: u32,
    pub tertiary: u32,
    pub on_tertiary: u32,
    pub tertiary_bg: u32,
    pub tertiary_fg: u32,
    // Semantic
    pub success: u32,
    pub danger: u32,
    pub danger_bg: u32,
    pub danger_fg: u32,
    pub danger_solid: u32,
}

#[inline]
fn srgb_to_lin(c: u8) -> f32 {
    let v = c as f32 / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

pub fn relative_luminance(rgb: u32) -> f32 {
    let r = srgb_to_lin(((rgb >> 16) & 0xFF) as u8);
    let g = srgb_to_lin(((rgb >> 8) & 0xFF) as u8);
    let b = srgb_to_lin((rgb & 0xFF) as u8);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub fn contrast_ratio(a: u32, b: u32) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

pub fn rgb_to_hsl(rgb: u32) -> (f32, f32, f32) {
    let r = ((rgb >> 16) & 0xFF) as f32 / 255.0;
    let g = ((rgb >> 8) & 0xFF) as f32 / 255.0;
    let b = (rgb & 0xFF) as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    if (max - min).abs() < 1e-5 {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - r).abs() < 1e-5 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-5 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h *= 60.0;
    (h.rem_euclid(360.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

#[inline]
fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        return p + (q - p) * 6.0 * t;
    }
    if t < 0.5 {
        return q;
    }
    if t < 2.0 / 3.0 {
        return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    p
}

pub fn hsl_to_rgb(h_deg: f32, s: f32, l: f32) -> u32 {
    let h = h_deg.rem_euclid(360.0) / 360.0;
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    let (r, g, b) = if s < 1e-5 {
        (l, l, l)
    } else {
        let q = if l < 0.5 {
            l * (1.0 + s)
        } else {
            l + s - l * s
        };
        let p = 2.0 * l - q;
        (
            hue_to_rgb(p, q, h + 1.0 / 3.0),
            hue_to_rgb(p, q, h),
            hue_to_rgb(p, q, h - 1.0 / 3.0),
        )
    };
    (((r * 255.0).round() as u32) << 16)
        | (((g * 255.0).round() as u32) << 8)
        | ((b * 255.0).round() as u32)
}

fn calibrate_bright_accent(h: f32, s: f32, target_lum: f32) -> u32 {
    let mut lo = 0.45f32;
    let mut hi = 0.94f32;
    for _ in 0..16 {
        let mid = (lo + hi) * 0.5;
        let col = hsl_to_rgb(h, s, mid);
        if relative_luminance(col) < target_lum {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hsl_to_rgb(h, s, (lo + hi) * 0.5)
}

fn calibrate_dark_on(h: f32, s: f32, fg_pastel: u32, min_contrast: f32) -> u32 {
    let mut lo = 0.04f32;
    let mut hi = 0.30f32;
    for _ in 0..16 {
        let mid = (lo + hi) * 0.5;
        let col = hsl_to_rgb(h, s, mid);
        if contrast_ratio(fg_pastel, col) >= min_contrast {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hsl_to_rgb(h, s, lo)
}

impl AccentPalette {
    fn dawn() -> Self {
        Self {
            name: "Auto",
            seed: DAWN_SEED,
            bg_deep: BG_DEEP,
            bg_base: BG_BASE,
            bg_sidebar: BG_SIDEBAR,
            bg_header: BG_HEADER,
            surface: SURFACE,
            surface_elevated: SURFACE_ELEVATED,
            surface_active: SURFACE_ACTIVE,
            input_bg: INPUT_BG,
            border_hairline: BORDER_HAIRLINE,
            border_subtle: BORDER_SUBTLE,
            border_strong: BORDER_STRONG,
            text_primary: TEXT_PRIMARY,
            text_secondary: TEXT_SECONDARY,
            text_muted: TEXT_MUTED,
            primary: m3e::PRIMARY,
            on_primary: m3e::ON_PRIMARY,
            hover: state_layer(m3e::PRIMARY, m3e::ON_PRIMARY, 8),
            dark: m3e::PRIMARY_CONTAINER,
            border: m3e::PRIMARY,
            soft_bg: m3e::PRIMARY_CONTAINER,
            soft_fg: m3e::ON_PRIMARY_CONTAINER,
            secondary_bg: m3e::SECONDARY_CONTAINER,
            secondary_fg: m3e::ON_SECONDARY_CONTAINER,
            tertiary: m3e::TERTIARY,
            on_tertiary: m3e::ON_TERTIARY,
            tertiary_bg: m3e::TERTIARY_CONTAINER,
            tertiary_fg: m3e::ON_TERTIARY_CONTAINER,
            success: SUCCESS,
            danger: DANGER,
            danger_bg: DANGER_BG,
            danger_fg: DANGER_TEXT,
            danger_solid: DANGER_BG,
        }
    }

    pub fn from_seed(seed: u32, name: &'static str) -> Self {
        if name == "Auto" && seed == DAWN_SEED {
            return Self::dawn();
        }
        let (h, raw_s, _) = rgb_to_hsl(seed);
        let neutral = raw_s < 0.12;
        let surf_s = if neutral {
            0.36
        } else {
            (raw_s * 0.48).clamp(0.31, 0.44)
        };
        let accent_s = if neutral {
            0.22
        } else {
            raw_s.clamp(0.58, 0.90)
        };
        let eff_h = if neutral { 225.0 } else { h };

        let h_sec = (eff_h + 14.0).rem_euclid(360.0);
        // Shift tertiary ~55 deg (avoid red-orange collapsing into same hue)
        let h_tert = if (340.0..=360.0).contains(&eff_h) || (0.0..=25.0).contains(&eff_h) {
            (eff_h + 44.0).rem_euclid(360.0)
        } else {
            (eff_h + 56.0).rem_euclid(360.0)
        };

        let bg_deep = hsl_to_rgb(eff_h, surf_s * 0.95, 0.075);
        let bg_base = hsl_to_rgb(eff_h, surf_s, 0.105);
        let bg_sidebar = hsl_to_rgb(eff_h, surf_s, 0.128);
        let bg_header = hsl_to_rgb(eff_h, surf_s * 0.95, 0.155);
        let surface = hsl_to_rgb(eff_h, surf_s * 0.95, 0.165);
        let surface_elevated = hsl_to_rgb(eff_h, surf_s * 0.90, 0.210);
        let surface_active = hsl_to_rgb(eff_h, surf_s * 0.85, 0.265);
        let input_bg = INPUT_BG;

        let border_hairline = hsl_to_rgb(eff_h, surf_s * 0.72, 0.285);
        let border_subtle = hsl_to_rgb(eff_h, surf_s * 0.72, 0.360);
        let border_strong = hsl_to_rgb(eff_h, surf_s * 0.75, 0.500);

        let text_primary = hsl_to_rgb(eff_h, surf_s * 0.55, 0.930);
        let text_secondary = hsl_to_rgb(eff_h, surf_s * 0.65, 0.760);
        let text_muted = hsl_to_rgb(eff_h, surf_s * 0.60, 0.580);

        let primary = calibrate_bright_accent(eff_h, accent_s, 0.52);
        let on_primary = calibrate_dark_on(eff_h, (accent_s * 0.68).min(0.65), primary, 7.5);
        let hover = calibrate_bright_accent(eff_h, (accent_s * 0.94).max(0.20), 0.62);
        let dark = calibrate_bright_accent(eff_h, accent_s, 0.38);
        let border = hover;

        let soft_bg = hsl_to_rgb(eff_h, (accent_s * 0.58).max(0.16), 0.265);
        let soft_fg = calibrate_bright_accent(eff_h, (accent_s * 0.95).max(0.22), 0.72);

        let secondary_bg = hsl_to_rgb(h_sec, (surf_s * 1.15).min(0.38), 0.235);
        let secondary_fg = hsl_to_rgb(h_sec, (accent_s * 0.62).max(0.18), 0.895);

        let tert_s = (accent_s * 0.92).clamp(0.42, 0.88);
        let tertiary = calibrate_bright_accent(h_tert, tert_s, 0.50);
        let on_tertiary = calibrate_dark_on(h_tert, tert_s * 0.65, tertiary, 7.5);
        let tertiary_bg = hsl_to_rgb(h_tert, (tert_s * 0.56).max(0.18), 0.265);
        let tertiary_fg = calibrate_bright_accent(h_tert, tert_s, 0.72);

        Self {
            name,
            seed,
            bg_deep,
            bg_base,
            bg_sidebar,
            bg_header,
            surface,
            surface_elevated,
            surface_active,
            input_bg,
            border_hairline,
            border_subtle,
            border_strong,
            text_primary,
            text_secondary,
            text_muted,
            primary,
            on_primary,
            hover,
            dark,
            border,
            soft_bg,
            soft_fg,
            secondary_bg,
            secondary_fg,
            tertiary,
            on_tertiary,
            tertiary_bg,
            tertiary_fg,
            success: SUCCESS,
            danger: DANGER,
            danger_bg: DANGER_BG,
            danger_fg: DANGER_TEXT,
            danger_solid: DANGER_BG,
        }
    }
}

pub const ACCENT_PRESETS: [(&str, u32); 6] = [
    ("Auto", DAWN_SEED),
    ("Cobalt", 0x7BA3FF),
    ("Orchid", 0xC084FC),
    ("Sage", 0x6EC286),
    ("Coral", 0xE86A58),
    ("Sky", 0x38BDF8),
];

pub const ACCENT_COUNT: usize = ACCENT_PRESETS.len();

pub fn state_layer(fill: u32, foreground: u32, percent: u32) -> u32 {
    let percent = percent.min(100);
    let blend = |shift: u32| {
        let background = (fill >> shift) & 255;
        let layer = (foreground >> shift) & 255;
        (background * (100 - percent) + layer * percent + 50) / 100
    };
    (blend(16) << 16) | (blend(8) << 8) | blend(0)
}

#[inline]
pub fn accent_by_idx(idx: usize) -> AccentPalette {
    let (name, seed) = ACCENT_PRESETS
        .get(idx)
        .copied()
        .unwrap_or(ACCENT_PRESETS[0]);
    AccentPalette::from_seed(seed, name)
}

/// Extracts the most expressive dominant color seed (`0xRRGGBB`) from a BGRA image buffer.
pub fn extract_wallpaper_seed(bgra: &[u8], w: u32, h: u32) -> u32 {
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > (bgra.len() / 4) as u64 {
        return 0x7BA3FF;
    }
    const BINS: usize = 36;
    let mut bin_weight = [0.0f32; BINS];
    let mut bin_cos = [0.0f32; BINS];
    let mut bin_sin = [0.0f32; BINS];
    let mut bin_sat = [0.0f32; BINS];

    let cols = 64u32.min(w);
    let rows = 36u32.min(h);
    let mut total_w = 0.0f32;

    for gy in 0..rows {
        let py = ((gy as u64 * h as u64) / rows as u64) as u32;
        for gx in 0..cols {
            let px = ((gx as u64 * w as u64) / cols as u64) as u32;
            let idx = (py as usize * w as usize + px as usize) * 4;
            let rgb =
                ((bgra[idx + 2] as u32) << 16) | ((bgra[idx + 1] as u32) << 8) | (bgra[idx] as u32);
            let (hue, sat, lum) = rgb_to_hsl(rgb);
            if sat < 0.14 || lum < 0.07 || lum > 0.94 {
                continue;
            }
            let lum_w = (1.0 - (lum - 0.50).abs() * 1.45).max(0.15);
            let wt = sat.powf(1.6) * lum_w;
            let bin = (((hue / 10.0).floor() as usize) % BINS).min(BINS - 1);
            let rad = hue * TAU / 360.0;
            bin_weight[bin] += wt;
            bin_cos[bin] += wt * rad.cos();
            bin_sin[bin] += wt * rad.sin();
            bin_sat[bin] += wt * sat;
            total_w += wt;
        }
    }

    if total_w < 0.4 {
        return 0x8B98B4;
    }

    let mut best_bin = 0usize;
    let mut best_val = -1.0f32;
    for (i, &wt) in bin_weight.iter().enumerate() {
        if wt > best_val {
            best_val = wt;
            best_bin = i;
        }
    }

    let avg_rad = bin_sin[best_bin].atan2(bin_cos[best_bin]);
    let avg_hue = (avg_rad * 360.0 / TAU).rem_euclid(360.0);
    let avg_sat = (bin_sat[best_bin] / bin_weight[best_bin].max(1e-4)).clamp(0.45, 0.90);
    hsl_to_rgb(avg_hue, avg_sat, 0.62)
}

pub fn parse_seed_hex(raw: &str) -> Option<u32> {
    let clean = raw.trim().trim_start_matches('#');
    if clean.len() != 6 {
        return None;
    }
    u32::from_str_radix(clean, 16).ok()
}

/// Reads the user's saved `ACCENT=<n>` preset index from `~/.config/rustx-shell/settings.conf`.
pub fn load_saved_accent() -> usize {
    let Ok(home) = std::env::var("HOME") else {
        return 0;
    };
    let path = PathBuf::from(home).join(".config/rustx-shell/settings.conf");
    let Ok(content) = crate::shell_files::read_config(&path) else {
        return 0;
    };
    for line in content.lines() {
        if let Some(v) = line.trim().strip_prefix("ACCENT=") {
            if let Ok(idx) = v.trim().parse::<usize>() {
                if idx < ACCENT_COUNT {
                    return idx;
                }
            }
        }
    }
    0
}

/// Reads the saved `THEME_SEED=<RRGGBB>` hex color from `~/.config/rustx-shell/settings.conf`.
pub fn load_saved_theme_seed() -> Option<u32> {
    let home = std::env::var("HOME").ok()?;
    let path = PathBuf::from(home).join(".config/rustx-shell/settings.conf");
    let content = crate::shell_files::read_config(&path).ok()?;
    for line in content.lines() {
        if let Some(v) = line.trim().strip_prefix("THEME_SEED=") {
            if let Some(seed) = parse_seed_hex(v) {
                return Some(seed);
            }
        }
    }
    None
}

#[cfg(feature = "gfx")]
pub fn read_x11_theme_seed(
    conn: &x11rb::rust_connection::RustConnection,
    root: x11rb::protocol::xproto::Window,
) -> Option<u32> {
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};
    let reply = conn
        .get_property(
            false,
            root,
            AtomEnum::RESOURCE_MANAGER,
            AtomEnum::STRING,
            0,
            65536,
        )
        .ok()?
        .reply()
        .ok()?;
    let txt = String::from_utf8_lossy(&reply.value);
    for line in txt.lines() {
        if let Some(val) = line.trim().strip_prefix("RustX.seed:") {
            if let Some(seed) = parse_seed_hex(val) {
                return Some(seed);
            }
        }
    }
    None
}

#[cfg(feature = "gfx")]
pub fn load_active_theme(
    conn_opt: Option<(
        &x11rb::rust_connection::RustConnection,
        x11rb::protocol::xproto::Window,
    )>,
) -> AccentPalette {
    let idx = load_saved_accent();
    if let Some((conn, root)) = conn_opt {
        if let Some(seed) = read_x11_theme_seed(conn, root) {
            let name = ACCENT_PRESETS.get(idx).map(|&(n, _)| n).unwrap_or("Auto");
            return AccentPalette::from_seed(seed, name);
        }
    }
    if idx == 0 {
        if let Some(seed) = load_saved_theme_seed() {
            return AccentPalette::from_seed(seed, "Auto");
        }
    }
    accent_by_idx(idx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accent_palette_bounds_and_wcag_contrast() {
        assert_eq!(ACCENT_COUNT, 6);
        for i in 0..ACCENT_COUNT {
            let pal = accent_by_idx(i);
            assert!(contrast_ratio(pal.primary, pal.on_primary) >= 7.0);
            assert!(contrast_ratio(pal.tertiary, pal.on_tertiary) >= 7.0);
            assert!(contrast_ratio(pal.soft_fg, pal.soft_bg) >= 5.5);
            assert!(contrast_ratio(pal.text_primary, pal.bg_base) >= 9.0);
        }
        assert_eq!(accent_by_idx(0).name, "Auto");
        assert_eq!(accent_by_idx(5).name, "Sky");
        assert_eq!(accent_by_idx(99).name, ACCENT_PRESETS[0].0);
    }

    #[test]
    fn wallpaper_seed_extraction_and_hex_parse() {
        assert_eq!(parse_seed_hex("#7ba3ff"), Some(0x7BA3FF));
        assert_eq!(parse_seed_hex("C084FC"), Some(0xC084FC));
        assert_eq!(parse_seed_hex("bad"), None);

        // Construct a lush green-emerald BGRA image -> seed should stay in green hue range (90..170)
        let mut buf = vec![0u8; 64 * 36 * 4];
        assert_eq!(extract_wallpaper_seed(&[], u32::MAX, u32::MAX), 0x7BA3FF);
        assert_eq!(state_layer(0, 0xffaa55, u32::MAX), 0xffaa55);
        for px in buf.as_chunks_mut::<4>().0 {
            px[0] = 0x55; // B
            px[1] = 0xC8; // G
            px[2] = 0x38; // R
            px[3] = 0xFF;
        }
        let seed = extract_wallpaper_seed(&buf, 64, 36);
        let (h, _, _) = rgb_to_hsl(seed);
        assert!(
            (100.0..=165.0).contains(&h),
            "unexpected extracted hue {}",
            h
        );

        let dyn_theme = AccentPalette::from_seed(seed, "Auto");
        assert!(contrast_ratio(dyn_theme.primary, dyn_theme.on_primary) >= 7.0);
    }
}
