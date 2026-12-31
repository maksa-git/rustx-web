use std::f32::consts::TAU;
use std::path::PathBuf;

pub mod adwaita {
    include!(concat!(env!("OUT_DIR"), "/adwaita_tokens.rs"));
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorScheme {
    #[default]
    Dark,
    Light,
}

pub const DAWN_SEED: u32 = adwaita::ACCENT_BG_COLOR;
pub const BG_DEEP: u32 = adwaita::VIEW_BG_COLOR;
pub const BG_BASE: u32 = adwaita::WINDOW_BG_COLOR;
pub const BG_SIDEBAR: u32 = adwaita::SIDEBAR_BG_COLOR;
pub const BG_HEADER: u32 = adwaita::HEADERBAR_BG_COLOR;
pub const SURFACE: u32 = adwaita::WINDOW_BG_COLOR;
pub const SURFACE_ELEVATED: u32 = adwaita::CARD_BG_COLOR;
pub const SURFACE_ACTIVE: u32 = state_layer_const(adwaita::CARD_BG_COLOR, 0xFFFFFF, 10);
pub const INPUT_BG: u32 = adwaita::VIEW_BG_COLOR;
pub const BORDER_HAIRLINE: u32 = adwaita::BORDER_COLOR;
pub const BORDER_SUBTLE: u32 = adwaita::BORDER_COLOR;
pub const BORDER_STRONG: u32 = state_layer_const(adwaita::WINDOW_BG_COLOR, 0xFFFFFF, 28);
pub const TEXT_PRIMARY: u32 = adwaita::WINDOW_FG_COLOR;
pub const TEXT_SECONDARY: u32 = adwaita::DIM_LABEL_COLOR;
pub const TEXT_MUTED: u32 = 0x71717A;
pub const SUCCESS: u32 = adwaita::SUCCESS_COLOR;
pub const SUCCESS_SOFT: u32 = adwaita::SUCCESS_COLOR;
pub const SUCCESS_BG: u32 = adwaita::SUCCESS_SUBTLE_BG;
pub const DANGER: u32 = adwaita::ERROR_COLOR;
pub const DANGER_SOFT: u32 = adwaita::ERROR_COLOR;
pub const DANGER_TEXT: u32 = adwaita::DESTRUCTIVE_FG_COLOR;
pub const DANGER_BG: u32 = adwaita::DESTRUCTIVE_BG_COLOR;
pub const DANGER_BORDER: u32 = adwaita::DESTRUCTIVE_BG_COLOR;
pub const UPSTREAM_FG: u32 = adwaita::WARNING_COLOR;
pub const UPSTREAM_BG: u32 = adwaita::WARNING_SUBTLE_BG;
pub const BADGE_PASTELS: [u32; 4] = [0x78AEED, 0x7BDFF2, 0x8FF0A4, 0xDCBAEF];
pub const BADGE_INK: u32 = 0x141416;

// Unified flat minimal dark palette constants (neutral charcoal, zero blue cast).
pub const CARD_DARK: u32 = 0x232327;
pub const POPOVER_DARK: u32 = 0x232327;
pub const PATHBAR_DARK: u32 = 0x2A2A2F;
pub const PANE_DIVIDER_DARK: u32 = 0x2A2A2F;
pub const SWITCH_OFF_DARK: u32 = 0x34343A;
pub const WIN_BTN_DARK: u32 = 0x2A2A2F;
pub const SEG_TRACK_DARK: u32 = 0x2A2A2F;
pub const SEG_ACTIVE_DARK: u32 = 0x34343A;
pub const FOLDER_SLATE_BACK: u32 = 0x5B6472;
pub const FOLDER_SLATE_FRONT: u32 = 0x6E7888;
pub const FOLDER_BLUE_BACK: u32 = FOLDER_SLATE_BACK;
pub const FOLDER_BLUE_FRONT: u32 = FOLDER_SLATE_FRONT;
pub const FOLDER_BLUE_GLYPH: u32 = 0x454B56;

const fn state_layer_const(fill: u32, foreground: u32, percent: u32) -> u32 {
    let p = if percent > 100 { 100 } else { percent };
    let r = (((fill >> 16) & 255) * (100 - p) + ((foreground >> 16) & 255) * p + 50) / 100;
    let g = (((fill >> 8) & 255) * (100 - p) + ((foreground >> 8) & 255) * p + 50) / 100;
    let b = ((fill & 255) * (100 - p) + (foreground & 255) * p + 50) / 100;
    (r << 16) | (g << 8) | b
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccentPalette {
    pub name: &'static str,
    pub seed: u32,
    // Libadwaita neutral surfaces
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
    // Primary accent tokens
    pub primary: u32,
    pub on_primary: u32,
    pub hover: u32,
    pub dark: u32,
    pub border: u32,
    pub soft_bg: u32,
    pub soft_fg: u32,
    // Secondary & tertiary roles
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

pub const ACCENT_PRESETS: [(&str, u32); 10] = [
    ("Auto", DAWN_SEED),
    ("Blue", adwaita::ACCENT_BLUE),
    ("Teal", adwaita::ACCENT_TEAL),
    ("Green", adwaita::ACCENT_GREEN),
    ("Yellow", adwaita::ACCENT_YELLOW),
    ("Orange", adwaita::ACCENT_ORANGE),
    ("Red", adwaita::ACCENT_RED),
    ("Pink", adwaita::ACCENT_PINK),
    ("Purple", adwaita::ACCENT_PURPLE),
    ("Slate", adwaita::ACCENT_SLATE),
];

pub const ACCENT_COUNT: usize = ACCENT_PRESETS.len();

struct GnomeAccentSpec {
    bg: u32,
    dark_text: u32,
    light_text: u32,
}

const GNOME_ACCENTS: [GnomeAccentSpec; 9] = [
    GnomeAccentSpec {
        bg: adwaita::ACCENT_BLUE,
        dark_text: 0x78aeed,
        light_text: 0x1c71d8,
    },
    GnomeAccentSpec {
        bg: adwaita::ACCENT_TEAL,
        dark_text: 0x7bdff2,
        light_text: 0x1b7384,
    },
    GnomeAccentSpec {
        bg: adwaita::ACCENT_GREEN,
        dark_text: 0x8ff0a4,
        light_text: 0x267934,
    },
    GnomeAccentSpec {
        bg: adwaita::ACCENT_YELLOW,
        dark_text: 0xf8e45c,
        light_text: 0x8a5d00,
    },
    GnomeAccentSpec {
        bg: adwaita::ACCENT_ORANGE,
        dark_text: 0xffbe6f,
        light_text: 0xb84600,
    },
    GnomeAccentSpec {
        bg: adwaita::ACCENT_RED,
        dark_text: 0xff7b63,
        light_text: 0xc01c28,
    },
    GnomeAccentSpec {
        bg: adwaita::ACCENT_PINK,
        dark_text: 0xf9a8d4,
        light_text: 0xa83870,
    },
    GnomeAccentSpec {
        bg: adwaita::ACCENT_PURPLE,
        dark_text: 0xdcbaef,
        light_text: 0x7a2f95,
    },
    GnomeAccentSpec {
        bg: adwaita::ACCENT_SLATE,
        dark_text: 0xb5c5d6,
        light_text: 0x4f6272,
    },
];

/// Maps any RGB seed color to the nearest GNOME 47+ accent index (`1..=9`).
pub fn nearest_gnome_accent_idx(seed: u32) -> usize {
    let (h, s, _) = rgb_to_hsl(seed);
    if s < 0.14 {
        return 9; // Slate for neutral/desaturated wallpapers
    }
    let mut best_idx = 1usize;
    let mut best_dist = f32::INFINITY;
    for (i, spec) in GNOME_ACCENTS.iter().enumerate() {
        let idx = i + 1;
        if idx == 9 {
            continue; // skip Slate for saturated seeds
        }
        let (ah, _, _) = rgb_to_hsl(spec.bg);
        let diff = (h - ah).abs();
        let dist = diff.min(360.0 - diff);
        if dist < best_dist {
            best_dist = dist;
            best_idx = idx;
        }
    }
    best_idx
}

impl AccentPalette {
    /// Returns true when the palette represents a light surface scheme.
    #[inline]
    pub fn is_light(&self) -> bool {
        relative_luminance(self.bg_base) > 0.5
    }

    /// Builds an authentic Libadwaita palette for the given scheme and preset index (`0..=9`).
    pub fn adwaita(scheme: ColorScheme, accent_idx: usize) -> Self {
        let clamped_idx = if accent_idx < ACCENT_COUNT {
            accent_idx
        } else {
            0
        };
        let resolved_idx = if clamped_idx == 0 { 1 } else { clamped_idx };
        let spec = &GNOME_ACCENTS[resolved_idx - 1];
        let name = ACCENT_PRESETS[clamped_idx].0;
        let seed = spec.bg;

        match scheme {
            ColorScheme::Dark => {
                let soft_bg = state_layer(adwaita::dark::VIEW_BG_COLOR, spec.bg, 20);
                let soft_fg = spec.dark_text;
                let bg_base = adwaita::dark::WINDOW_BG_COLOR;
                let surface_elevated = adwaita::dark::CARD_BG_COLOR;
                Self {
                    name,
                    seed,
                    bg_deep: adwaita::dark::VIEW_BG_COLOR,
                    bg_base,
                    bg_sidebar: adwaita::dark::SIDEBAR_BG_COLOR,
                    bg_header: adwaita::dark::HEADERBAR_BG_COLOR,
                    surface: adwaita::dark::POPOVER_BG_COLOR,
                    surface_elevated,
                    surface_active: state_layer(surface_elevated, 0xFFFFFF, 10),
                    input_bg: adwaita::dark::VIEW_BG_COLOR,
                    border_hairline: adwaita::dark::BORDER_COLOR,
                    border_subtle: state_layer(bg_base, 0xFFFFFF, 10),
                    border_strong: state_layer(bg_base, 0xFFFFFF, 18),
                    text_primary: adwaita::dark::WINDOW_FG_COLOR,
                    text_secondary: adwaita::dark::DIM_LABEL_COLOR,
                    text_muted: 0x71717A,
                    primary: spec.bg,
                    on_primary: adwaita::dark::ACCENT_FG_COLOR,
                    hover: state_layer(spec.bg, 0x000000, 10),
                    dark: state_layer(spec.bg, 0x000000, 18),
                    border: spec.bg,
                    soft_bg,
                    soft_fg,
                    secondary_bg: surface_elevated,
                    secondary_fg: adwaita::dark::WINDOW_FG_COLOR,
                    tertiary: adwaita::dark::WARNING_BG_COLOR,
                    on_tertiary: adwaita::dark::WARNING_FG_COLOR,
                    tertiary_bg: adwaita::dark::WARNING_SUBTLE_BG,
                    tertiary_fg: adwaita::dark::WARNING_COLOR,
                    success: adwaita::dark::SUCCESS_COLOR,
                    danger: adwaita::dark::ERROR_COLOR,
                    danger_bg: adwaita::dark::DESTRUCTIVE_SUBTLE_BG,
                    danger_fg: adwaita::dark::DESTRUCTIVE_COLOR,
                    danger_solid: adwaita::dark::DESTRUCTIVE_BG_COLOR,
                }
            }
            ColorScheme::Light => {
                let soft_bg = state_layer(adwaita::light::VIEW_BG_COLOR, spec.bg, 10);
                let soft_fg = spec.light_text;
                let bg_base = adwaita::light::WINDOW_BG_COLOR;
                let surface_elevated = adwaita::light::CARD_BG_COLOR;
                Self {
                    name,
                    seed,
                    bg_deep: adwaita::light::SIDEBAR_BG_COLOR,
                    bg_base,
                    bg_sidebar: adwaita::light::SIDEBAR_BG_COLOR,
                    bg_header: adwaita::light::HEADERBAR_BG_COLOR,
                    surface: adwaita::light::POPOVER_BG_COLOR,
                    surface_elevated,
                    surface_active: state_layer(bg_base, 0x000006, 9),
                    input_bg: adwaita::light::VIEW_BG_COLOR,
                    border_hairline: adwaita::light::BORDER_COLOR,
                    border_subtle: state_layer(bg_base, 0x000006, 15),
                    border_strong: state_layer(bg_base, 0x000006, 26),
                    text_primary: adwaita::light::WINDOW_FG_COLOR,
                    text_secondary: adwaita::light::DIM_LABEL_COLOR,
                    text_muted: state_layer(bg_base, 0x000006, 52),
                    primary: spec.bg,
                    on_primary: adwaita::light::ACCENT_FG_COLOR,
                    hover: state_layer(spec.bg, 0x000000, 10),
                    dark: state_layer(spec.bg, 0x000000, 20),
                    border: spec.bg,
                    soft_bg,
                    soft_fg,
                    secondary_bg: adwaita::light::SIDEBAR_BG_COLOR,
                    secondary_fg: adwaita::light::WINDOW_FG_COLOR,
                    tertiary: adwaita::light::WARNING_BG_COLOR,
                    on_tertiary: adwaita::light::WARNING_FG_COLOR,
                    tertiary_bg: adwaita::light::WARNING_SUBTLE_BG,
                    tertiary_fg: adwaita::light::WARNING_COLOR,
                    success: adwaita::light::SUCCESS_COLOR,
                    danger: adwaita::light::ERROR_COLOR,
                    danger_bg: adwaita::light::DESTRUCTIVE_SUBTLE_BG,
                    danger_fg: adwaita::light::DESTRUCTIVE_COLOR,
                    danger_solid: adwaita::light::DESTRUCTIVE_BG_COLOR,
                }
            }
        }
    }

    /// Maps an arbitrary seed color to the nearest authentic GNOME 47+ accent palette.
    pub fn from_seed_with_scheme(seed: u32, name: &'static str, scheme: ColorScheme) -> Self {
        let idx = if let Some(pos) = ACCENT_PRESETS
            .iter()
            .skip(1)
            .position(|&(preset_name, preset_seed)| preset_name == name || preset_seed == seed)
        {
            pos + 1
        } else {
            nearest_gnome_accent_idx(seed)
        };
        let mut pal = Self::adwaita(scheme, idx);
        pal.name = name;
        pal.seed = seed;
        pal
    }

    pub fn from_seed(seed: u32, name: &'static str) -> Self {
        Self::from_seed_with_scheme(seed, name, ColorScheme::Dark)
    }
}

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
    AccentPalette::adwaita(ColorScheme::Dark, idx)
}

/// Extracts the dominant color seed (`0xRRGGBB`) from a BGRA image buffer.
pub fn extract_wallpaper_seed(bgra: &[u8], w: u32, h: u32) -> u32 {
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > (bgra.len() / 4) as u64 {
        return DAWN_SEED;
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
        return adwaita::ACCENT_SLATE;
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

fn read_settings_conf() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let path = PathBuf::from(home).join(".config/rustx-shell/settings.conf");
    crate::shell_files::read_config(&path).ok()
}

/// Reads the user's saved `ACCENT=<n>` preset index from `~/.config/rustx-shell/settings.conf`.
pub fn load_saved_accent() -> usize {
    let Some(content) = read_settings_conf() else {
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
    let content = read_settings_conf()?;
    for line in content.lines() {
        if let Some(v) = line.trim().strip_prefix("THEME_SEED=") {
            if let Some(seed) = parse_seed_hex(v) {
                return Some(seed);
            }
        }
    }
    None
}

/// Reads the active color scheme from `RUSTX_THEME_SCHEME` or `THEME_SCHEME=` in `settings.conf`.
pub fn load_saved_scheme() -> ColorScheme {
    if let Ok(val) = std::env::var("RUSTX_THEME_SCHEME") {
        match val.trim().to_ascii_lowercase().as_str() {
            "light" => return ColorScheme::Light,
            "dark" => return ColorScheme::Dark,
            _ => {}
        }
    }
    if let Some(content) = read_settings_conf() {
        for line in content.lines() {
            if let Some(v) = line.trim().strip_prefix("THEME_SCHEME=") {
                match v.trim().to_ascii_lowercase().as_str() {
                    "light" => return ColorScheme::Light,
                    "dark" => return ColorScheme::Dark,
                    _ => {}
                }
            }
        }
    }
    ColorScheme::Dark
}

/// Reads reduced-motion preference from `RUSTX_REDUCE_MOTION` or `REDUCE_MOTION=` in `settings.conf`.
pub fn load_saved_reduced_motion() -> bool {
    if let Ok(val) = std::env::var("RUSTX_REDUCE_MOTION") {
        match val.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => return true,
            "0" | "false" | "no" | "off" => return false,
            _ => {}
        }
    }
    if let Some(content) = read_settings_conf() {
        for line in content.lines() {
            if let Some(v) = line.trim().strip_prefix("REDUCE_MOTION=") {
                return matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on"
                );
            }
        }
    }
    false
}

#[cfg(feature = "gfx")]
fn read_resource_manager(
    conn: &x11rb::rust_connection::RustConnection,
    root: x11rb::protocol::xproto::Window,
) -> Option<String> {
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
    Some(String::from_utf8_lossy(&reply.value).into_owned())
}

#[cfg(feature = "gfx")]
pub fn read_x11_theme_seed(
    conn: &x11rb::rust_connection::RustConnection,
    root: x11rb::protocol::xproto::Window,
) -> Option<u32> {
    let txt = read_resource_manager(conn, root)?;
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
pub fn read_x11_color_scheme(
    conn: &x11rb::rust_connection::RustConnection,
    root: x11rb::protocol::xproto::Window,
) -> Option<ColorScheme> {
    let txt = read_resource_manager(conn, root)?;
    for line in txt.lines() {
        if let Some(val) = line.trim().strip_prefix("RustX.scheme:") {
            match val.trim().to_ascii_lowercase().as_str() {
                "light" => return Some(ColorScheme::Light),
                "dark" => return Some(ColorScheme::Dark),
                _ => {}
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
    let scheme = conn_opt
        .and_then(|(conn, root)| read_x11_color_scheme(conn, root))
        .unwrap_or_else(load_saved_scheme);
    if let Some((conn, root)) = conn_opt {
        if let Some(seed) = read_x11_theme_seed(conn, root) {
            let name = ACCENT_PRESETS.get(idx).map(|&(n, _)| n).unwrap_or("Auto");
            return AccentPalette::from_seed_with_scheme(seed, name, scheme);
        }
    }
    if idx == 0 {
        if let Some(seed) = load_saved_theme_seed() {
            return AccentPalette::from_seed_with_scheme(seed, "Auto", scheme);
        }
    }
    AccentPalette::adwaita(scheme, idx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accent_palette_bounds_and_wcag_contrast() {
        assert_eq!(ACCENT_COUNT, 10);
        for scheme in [ColorScheme::Dark, ColorScheme::Light] {
            for i in 0..ACCENT_COUNT {
                let pal = AccentPalette::adwaita(scheme, i);
                assert_eq!(pal.is_light(), scheme == ColorScheme::Light);
                let btn_c = contrast_ratio(pal.primary, pal.on_primary);
                assert!(btn_c >= 3.0, "{scheme:?} {i} ({}) btn contrast {btn_c:.2}", pal.name);
                let text_c = contrast_ratio(pal.soft_fg, pal.input_bg);
                assert!(text_c >= 4.5, "{scheme:?} {i} ({}) soft_fg/input_bg {text_c:.2}", pal.name);
                let soft_c = contrast_ratio(pal.soft_fg, pal.soft_bg);
                assert!(soft_c >= 3.8, "{scheme:?} {i} ({}) soft_fg/soft_bg {soft_c:.2}", pal.name);
                let body_c = contrast_ratio(pal.text_primary, pal.bg_base);
                assert!(body_c >= 9.0, "{scheme:?} {i} ({}) body contrast {body_c:.2}", pal.name);
                let danger_c = contrast_ratio(pal.danger_solid, 0xFFFFFF);
                assert!(danger_c >= 4.5, "{scheme:?} {i} danger contrast {danger_c:.2}");
                let hover_c = contrast_ratio(pal.hover, pal.on_primary);
                assert!(hover_c >= 3.0, "{scheme:?} {i} ({}) hover contrast {hover_c:.2}", pal.name);
                let tert_c = contrast_ratio(pal.tertiary, pal.on_tertiary);
                assert!(tert_c >= 4.5, "{scheme:?} {i} ({}) tertiary contrast {tert_c:.2}", pal.name);
                let tert_badge_c = contrast_ratio(pal.tertiary_fg, pal.tertiary_bg);
                assert!(
                    tert_badge_c >= 4.5,
                    "{scheme:?} {i} ({}) tertiary badge contrast {tert_badge_c:.2}",
                    pal.name
                );
            }
        }
        assert!(
            contrast_ratio(adwaita::dark::WARNING_FG_COLOR, adwaita::dark::WARNING_BG_COLOR) >= 4.5,
            "dark warning button contrast"
        );
        assert!(
            contrast_ratio(adwaita::light::WARNING_FG_COLOR, adwaita::light::WARNING_BG_COLOR) >= 4.5,
            "light warning button contrast"
        );
        assert!(
            contrast_ratio(adwaita::light::WARNING_COLOR, adwaita::light::WARNING_SUBTLE_BG) >= 4.5,
            "light warning subtle badge contrast"
        );
        assert_eq!(accent_by_idx(0).name, "Auto");
        assert_eq!(accent_by_idx(1).name, "Blue");
        assert_eq!(accent_by_idx(9).name, "Slate");
        assert_eq!(accent_by_idx(99).name, ACCENT_PRESETS[0].0);
    }

    #[test]
    fn wallpaper_seed_extraction_and_hex_parse() {
        assert_eq!(parse_seed_hex("#3584e4"), Some(0x3584E4));
        assert_eq!(parse_seed_hex("9141AC"), Some(0x9141AC));
        assert_eq!(parse_seed_hex("bad"), None);

        let mut buf = vec![0u8; 64 * 36 * 4];
        assert_eq!(extract_wallpaper_seed(&[], u32::MAX, u32::MAX), DAWN_SEED);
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
        assert_eq!(nearest_gnome_accent_idx(seed), 3); // Green
        assert_eq!(nearest_gnome_accent_idx(0x888888), 9); // Slate for neutral
        assert!(contrast_ratio(dyn_theme.primary, dyn_theme.on_primary) >= 3.0);
        assert!(contrast_ratio(dyn_theme.soft_fg, dyn_theme.input_bg) >= 4.5);
    }

    #[test]
    fn danger_tokens_map_to_adwaita_destructive() {
        assert_eq!(DANGER_BG, adwaita::DESTRUCTIVE_BG_COLOR);
        assert_eq!(DANGER_TEXT, adwaita::DESTRUCTIVE_FG_COLOR);
        assert_eq!(DANGER_BORDER, adwaita::DESTRUCTIVE_BG_COLOR);
    }
}
