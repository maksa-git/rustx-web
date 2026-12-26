use crate::apps::IconCache;
use rustx_common::gfx::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
use rustx_common::icons::{draw_icon_badge, draw_symbol, Symbol};
use rustx_common::theme::{self as th, AccentPalette, ACCENT_COUNT, ACCENT_PRESETS};
use rustx_common::ui::{
    draw_btn, draw_outlined_btn, draw_primary_btn, draw_vscrollbar, draw_wavy_progress,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const SETTINGS_W: u32 = 732;
pub const SETTINGS_H: u32 = 538;
pub const SIDEBAR_W: i32 = 220;

pub const WALLPAPER_NAMES: [&str; 6] = [
    "Dawn Lake",
    "Nebula Violet",
    "Emerald Aurora",
    "Ember Dusk",
    "Carbon Obsidian",
    "Arctic Frost",
];

/// Continuous Display Scale slider range (low -> high).
pub const SCALE_MIN: f32 = 1.0;
pub const SCALE_MAX: f32 = 2.0;

pub fn scale_from_frac(f: f32) -> f32 {
    let v = SCALE_MIN + f.clamp(0.0, 1.0) * (SCALE_MAX - SCALE_MIN);
    (v * 100.0).round() / 100.0
}

// Slider geometry (logical px, shared by hit-testing and drawing).
const SLIDER_X: i32 = SIDEBAR_W + 24 + 16;
const SLIDER_W: i32 = SETTINGS_W as i32 - SIDEBAR_W - 48 - 32;
const MAX_LAYOUTS: usize = 12;
const KEYBOARD_ROW_Y: i32 = 84;
const SEGMENT_GAP: i32 = 3;
const GROUP_GAP: i32 = 14;
pub const SCALE_SLIDER_Y: i32 = 150;

fn keyboard_row_height(count: usize) -> i32 {
    let available = SETTINGS_H as i32 - KEYBOARD_ROW_Y - 12;
    (available / count.clamp(1, MAX_LAYOUTS) as i32 - SEGMENT_GAP).min(44)
}

/// Converts a physical pointer x into a 0..1 slider fraction.
pub fn slider_frac(phys_x: i32, scale: f32) -> f32 {
    let x = (phys_x as f32) / scale;
    ((x - SLIDER_X as f32) / SLIDER_W as f32).clamp(0.0, 1.0)
}

pub const AVAILABLE_KEYBOARD_LAYOUTS: [(&str, &str); 26] = [
    ("us", "English (US)"),
    ("gb", "English (UK)"),
    ("de", "German"),
    ("fr", "French"),
    ("es", "Spanish"),
    ("it", "Italian"),
    ("pt", "Portuguese"),
    ("br", "Portuguese (BR)"),
    ("pl", "Polish"),
    ("nl", "Dutch"),
    ("se", "Swedish"),
    ("no", "Norwegian"),
    ("dk", "Danish"),
    ("fi", "Finnish"),
    ("cz", "Czech"),
    ("sk", "Slovak"),
    ("hu", "Hungarian"),
    ("ro", "Romanian"),
    ("tr", "Turkish"),
    ("gr", "Greek"),
    ("ua", "Ukrainian"),
    ("ru", "Russian"),
    ("il", "Hebrew"),
    ("ara", "Arabic"),
    ("jp", "Japanese"),
    ("kr", "Korean"),
];

pub fn keyboard_layout_label(code: &str) -> &'static str {
    let lc = code.trim().to_ascii_lowercase();
    AVAILABLE_KEYBOARD_LAYOUTS
        .iter()
        .find(|&&(c, _)| c == lc)
        .map(|&(_, lbl)| lbl)
        .unwrap_or("Custom Layout")
}

pub fn keyboard_short_code(code: &str) -> String {
    let upper = code.trim().to_ascii_uppercase();
    if upper == "ARA" {
        return "AR".to_string();
    }
    if upper.is_empty() {
        "US".to_string()
    } else {
        upper.chars().take(3).collect()
    }
}

pub fn available_keyboard_additions(configured: &[String]) -> Vec<(&'static str, &'static str)> {
    AVAILABLE_KEYBOARD_LAYOUTS
        .iter()
        .copied()
        .filter(|&(code, _)| !configured.iter().any(|c| c.eq_ignore_ascii_case(code)))
        .collect()
}

pub fn normalize_keyboard_state(layouts: &mut Vec<String>, active: &mut String) {
    let mut clean: Vec<String> = Vec::new();
    for code in layouts.iter() {
        let c = code.trim().to_ascii_lowercase();
        if !c.is_empty() && c.chars().all(|ch| ch.is_ascii_alphanumeric()) && !clean.contains(&c) {
            clean.push(c);
            if clean.len() >= MAX_LAYOUTS {
                break;
            }
        }
    }
    let act = active.trim().to_ascii_lowercase();
    if clean.is_empty() {
        if !act.is_empty() && act.chars().all(|ch| ch.is_ascii_alphanumeric()) {
            clean.push(act.clone());
        } else {
            clean.push("us".to_string());
        }
    }
    *layouts = clean;
    if !act.is_empty() && layouts.iter().any(|c| c == &act) {
        *active = act;
    } else {
        *active = layouts[0].clone();
    }
}

pub fn add_keyboard_layout(layouts: &mut Vec<String>, active: &mut String, code: &str) -> bool {
    let clean = code.trim().to_ascii_lowercase();
    if clean.is_empty()
        || !clean.chars().all(|ch| ch.is_ascii_alphanumeric())
        || layouts.iter().any(|c| c == &clean)
        || layouts.len() >= MAX_LAYOUTS
    {
        return false;
    }
    layouts.push(clean.clone());
    *active = clean;
    true
}

pub fn remove_keyboard_layout(
    layouts: &mut Vec<String>,
    active: &mut String,
    idx: usize,
) -> Option<String> {
    if layouts.len() <= 1 || idx >= layouts.len() {
        return None;
    }
    let removed = layouts.remove(idx);
    if *active == removed {
        *active = layouts[0].clone();
        return Some(active.clone());
    }
    Some(String::new())
}

pub fn set_primary_keyboard_layout(
    layouts: &mut Vec<String>,
    active: &mut String,
    idx: usize,
) -> Option<String> {
    if idx >= layouts.len() {
        return None;
    }
    if idx > 0 {
        let item = layouts.remove(idx);
        layouts.insert(0, item);
    }
    *active = layouts[0].clone();
    Some(active.clone())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Appearance,
    Display,
    Keyboard,
    About,
}

#[derive(Clone)]
pub struct ShellSettings {
    pub wallpaper: usize,
    pub custom_wallpaper: Option<String>,
    pub custom_wallpapers: Vec<String>,
    pub scale: f32,
    pub keyboard_layout: String,
    pub keyboard_layouts: Vec<String>,
    pub accent: usize,
    pub theme_seed: Option<u32>,
    pub transparency: bool,
}

pub struct SystemInfo {
    pub hostname: String,
    pub os_name: String,
    pub kernel: String,
    pub cpu: String,
    pub memory: String,
    pub display: String,
    pub uptime: String,
}

impl SystemInfo {
    pub fn collect(sw: u32, sh: u32, scale: f32) -> Self {
        let hostname = fs::read_to_string("/etc/hostname")
            .unwrap_or_else(|_| "container".to_string())
            .trim()
            .to_string();

        let mut os_name = "Linux Container".to_string();
        if let Ok(osr) = fs::read_to_string("/etc/os-release") {
            for line in osr.lines() {
                if let Some(val) = line.strip_prefix("PRETTY_NAME=") {
                    os_name = val.trim_matches('"').to_string();
                    break;
                }
            }
        }

        let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")
            .unwrap_or_else(|_| "unknown".to_string())
            .trim()
            .to_string();

        let mut cpu_model = "x86_64 Processor".to_string();
        let mut cores = 0usize;
        if let Ok(ci) = fs::read_to_string("/proc/cpuinfo") {
            for line in ci.lines() {
                if line.starts_with("model name") && cpu_model == "x86_64 Processor" {
                    if let Some((_, v)) = line.split_once(':') {
                        cpu_model = v.trim().to_string();
                    }
                } else if line.starts_with("processor") {
                    cores += 1;
                }
            }
        }
        let short_cpu: String = cpu_model.chars().take(34).collect();
        let cpu = if cores > 0 {
            format!("{} ({} vCPU)", short_cpu, cores)
        } else {
            short_cpu
        };

        let mut total_kb = 0u64;
        let mut avail_kb = 0u64;
        if let Ok(mi) = fs::read_to_string("/proc/meminfo") {
            for line in mi.lines() {
                if line.starts_with("MemTotal:") {
                    total_kb = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
                } else if line.starts_with("MemAvailable:") {
                    avail_kb = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
                }
            }
        }
        let used_mb = total_kb.saturating_sub(avail_kb) / 1024;
        let total_mb = total_kb / 1024;
        let memory = format!("{} MB / {} MB", used_mb, total_mb);

        let mut fps = "60".to_string();
        let cfg_path = std::env::var("RUSTX_CONFIG")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/etc/rustx-web/config.conf".to_string());
        if let Ok(cfg) = rustx_common::shell_files::read_config(Path::new(&cfg_path)) {
            for line in cfg.lines() {
                if let Some(v) = line.trim().strip_prefix("FPS_TARGET=") {
                    fps = v.trim().trim_matches('"').to_string();
                }
            }
        }
        let display = if (scale - 1.0).abs() < 0.01 {
            format!("{}x{} @ {} FPS (X11 XShm)", sw, sh, fps)
        } else {
            let pct = (scale * 100.0).round() as u32;
            format!("{}x{} @ {} FPS ({}% · X11 XShm)", sw, sh, fps, pct)
        };

        let uptime = fs::read_to_string("/proc/uptime")
            .ok()
            .and_then(|s| s.split_whitespace().next().and_then(|n| n.parse::<f64>().ok()))
            .map(|secs| {
                let total_m = (secs as u64) / 60;
                let h = total_m / 60;
                let m = total_m % 60;
                if h > 0 {
                    format!("{}h {}m", h, m)
                } else {
                    format!("{}m", m)
                }
            })
            .unwrap_or_else(|| "0m".to_string());

        Self {
            hostname,
            os_name,
            kernel,
            cpu,
            memory,
            display,
            uptime,
        }
    }
}

fn config_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home).join(".config/rustx-shell/settings.conf")
}

pub fn load_shell_settings() -> ShellSettings {
    load_shell_settings_from(&config_path())
}

pub fn load_shell_settings_from(path: &Path) -> ShellSettings {
    let mut cfg = ShellSettings {
        wallpaper: 0,
        custom_wallpaper: None,
        custom_wallpapers: Vec::new(),
        scale: 1.0,
        keyboard_layout: "us".to_string(),
        keyboard_layouts: Vec::new(),
        accent: 0,
        theme_seed: None,
        transparency: true,
    };
    if let Ok(content) = rustx_common::shell_files::read_config(path) {
        for line in content.lines() {
            let line = line.trim();
            if let Some(v) = line.strip_prefix("WALLPAPER=") {
                if let Ok(idx) = v.trim().parse::<usize>() {
                    if idx < WALLPAPER_NAMES.len() {
                        cfg.wallpaper = idx;
                    }
                }
            } else if let Some(v) = line.strip_prefix("CUSTOM_WALLPAPER=") {
                let trimmed = v.trim();
                if !trimmed.is_empty() && !trimmed.contains(['\r', '\n', '|']) {
                    cfg.custom_wallpaper = Some(trimmed.to_string());
                }
            } else if let Some(v) = line.strip_prefix("CUSTOM_WALLPAPERS=") {
                for part in v.split('|') {
                    let s = part.trim();
                    if !s.is_empty()
                        && !s.contains(['\r', '\n', '|'])
                        && !cfg.custom_wallpapers.iter().any(|x| x == s)
                        && cfg.custom_wallpapers.len() < 6
                    {
                        cfg.custom_wallpapers.push(s.to_string());
                    }
                }
            } else if let Some(v) = line.strip_prefix("SCALE=") {
                if let Ok(sc) = v.trim().parse::<f32>() {
                    if sc.is_finite() {
                        cfg.scale = sc.clamp(1.0, 2.0);
                    }
                }
            } else if let Some(v) = line.strip_prefix("KEYBOARD_LAYOUT=") {
                let trimmed = v.trim().to_ascii_lowercase();
                if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_alphanumeric()) {
                    cfg.keyboard_layout = trimmed;
                }
            } else if let Some(v) = line.strip_prefix("KEYBOARD_LAYOUTS=") {
                for part in v.split(',') {
                    let code = part.trim().to_ascii_lowercase();
                    if !code.is_empty() && code.chars().all(|c| c.is_ascii_alphanumeric()) {
                        cfg.keyboard_layouts.push(code);
                    }
                }
            } else if let Some(v) = line.strip_prefix("ACCENT=") {
                if let Ok(idx) = v.trim().parse::<usize>() {
                    if idx < ACCENT_COUNT {
                        cfg.accent = idx;
                    }
                }
            } else if let Some(v) = line.strip_prefix("THEME_SEED=") {
                cfg.theme_seed = th::parse_seed_hex(v);
            } else if let Some(v) = line.strip_prefix("TRANSPARENCY=") {
                cfg.transparency = v.trim() != "0";
            }
        }
    }
    normalize_keyboard_state(&mut cfg.keyboard_layouts, &mut cfg.keyboard_layout);
    cfg
}

pub fn save_shell_settings(cfg: &ShellSettings) {
    save_shell_settings_to(&config_path(), cfg);
}

pub fn save_shell_settings_to(path: &Path, cfg: &ShellSettings) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut layouts = cfg.keyboard_layouts.clone();
    let mut active_kbd = cfg.keyboard_layout.clone();
    normalize_keyboard_state(&mut layouts, &mut active_kbd);
    let scale = cfg.scale.clamp(1.0, 2.0);
    let accent = if cfg.accent < ACCENT_COUNT { cfg.accent } else { 0 };
    let mut text = format!(
        "WALLPAPER={}\nSCALE={:.2}\nKEYBOARD_LAYOUT={}\nKEYBOARD_LAYOUTS={}\nACCENT={}\n",
        cfg.wallpaper,
        scale,
        active_kbd,
        layouts.join(","),
        accent
    );
    if let Some(seed) = cfg.theme_seed {
        text.push_str(&format!("THEME_SEED={:06X}\n", seed & 0xFFFFFF));
    }
    text.push_str(&format!("TRANSPARENCY={}\n", u8::from(cfg.transparency)));
    if let Some(custom) = cfg.custom_wallpaper.as_ref().filter(|p| !p.contains(['\r', '\n', '|'])) {
        text.push_str(&format!("CUSTOM_WALLPAPER={}\n", custom));
    }
    let clean_wps: Vec<&str> = cfg
        .custom_wallpapers
        .iter()
        .map(String::as_str)
        .filter(|p| !p.is_empty() && !p.contains(['\r', '\n', '|']))
        .take(6)
        .collect();
    if !clean_wps.is_empty() {
        text.push_str(&format!("CUSTOM_WALLPAPERS={}\n", clean_wps.join("|")));
    }
    if let Err(e) = rustx_common::shell_files::write_config(path, &text) {
        eprintln!("Failed to save desktop settings: {e}");
    }
}

pub fn apply_keyboard_layout(code: &str) {
    let ok = Command::new("setxkbmap")
        .args(["-rules", "evdev", "-model", "pc105", "-layout", code])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        let _ = Command::new("setxkbmap")
            .arg(code)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

pub fn discover_custom_wallpapers() -> Vec<(String, String)> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home/desk".to_string());
    let dirs = [
        PathBuf::from(&home).join("Pictures"),
        PathBuf::from(&home).join("Downloads"),
        PathBuf::from("/usr/share/backgrounds"),
    ];
    let mut out = Vec::new();
    for dir in dirs {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif") {
                continue;
            }
            let name = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("image")
                .to_string();
            if let Some(full) = p.to_str() {
                out.push((name, full.to_string()));
            }
            if out.len() >= 6 {
                return out;
            }
        }
    }
    out
}

pub fn build_custom_wallpaper_list(
    active: Option<&str>,
    saved: &[String],
) -> Vec<(String, String, bool)> {
    let mut out: Vec<(String, String, bool)> = Vec::new();
    let mut push_path = |raw: &str, user_saved: bool, check_exists: bool| {
        if out.len() >= 6 || raw.is_empty() {
            return;
        }
        let p = Path::new(raw);
        if (check_exists && !p.is_file()) || out.iter().any(|(_, existing, _)| existing == raw) {
            return;
        }
        let name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("wallpaper")
            .to_string();
        out.push((name, raw.to_string(), user_saved));
    };

    if let Some(act) = active {
        let is_saved = saved.iter().any(|s| s == act);
        push_path(act, is_saved, true);
    }
    for s in saved {
        push_path(s, true, true);
    }
    for (_, path) in discover_custom_wallpapers() {
        push_path(&path, false, false);
    }
    out
}

/// Pre-rendered wallpaper thumbnails for instant Settings repaints
pub struct WallpaperThumbs {
    pub thumbs: Vec<Canvas>,
}

impl WallpaperThumbs {
    pub fn new(scale: f32) -> Self {
        let tw = scale_u32(146, scale);
        let th = scale_u32(72, scale);
        let mut thumbs = Vec::with_capacity(WALLPAPER_NAMES.len());
        for i in 0..WALLPAPER_NAMES.len() {
            let mut c = Canvas::new(tw, th);
            crate::wallpaper::draw_preset(&mut c, i);
            thumbs.push(c);
        }
        Self { thumbs }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsHit {
    None,
    TabAppearance,
    TabDisplay,
    TabKeyboard,
    TabAbout,
    Transparency,
    Accent(usize),
    Wallpaper(usize),
    UseAurora,
    ChooseCustomWallpaper,
    CustomWallpaper(usize),
    RemoveCustomWallpaper(usize),
    ScaleSlider,
    AddKeyboardBtn,
    AddKeyboardOption(usize),
    SelectKeyboard(usize),
    SetPrimaryKeyboard(usize),
    RemoveKeyboard(usize),
    AboutUpdateBtn,
}

pub const KBD_ADD_POP_W: i32 = 236;
pub const KBD_ADD_POP_H: i32 = 264;
pub const KBD_ADD_ROW_H: i32 = 30;
pub const KBD_ADD_VISIBLE_ROWS: usize = 8;

pub fn kbd_add_popover_rect(content_x: i32, content_w: i32) -> (i32, i32, i32, i32) {
    (content_x + content_w - KBD_ADD_POP_W, 60, KBD_ADD_POP_W, KBD_ADD_POP_H)
}

fn accent_swatch_rect(idx: usize, content_x: i32, content_w: i32) -> (i32, i32, i32, i32) {
    let sw_w = 60;
    let sw_h = 28;
    let gap = 5;
    let total_w = (ACCENT_COUNT as i32) * sw_w + (ACCENT_COUNT as i32 - 1) * gap;
    let x0 = content_x + content_w - 12 - total_w;
    (x0 + (idx as i32) * (sw_w + gap), 78, sw_w, sw_h)
}

#[allow(clippy::too_many_arguments)]
pub fn hit_test(
    tab: SettingsTab,
    phys_x: i32,
    phys_y: i32,
    scale: f32,
    custom_wps: &[(String, String, bool)],
    kbd_layouts: &[String],
    kbd_add_open: bool,
    kbd_add_scroll: usize,
) -> SettingsHit {
    let x = ((phys_x as f32) / scale).floor() as i32;
    let y = ((phys_y as f32) / scale).floor() as i32;

    if x < SIDEBAR_W {
        if (66..=104).contains(&y) {
            return SettingsHit::TabAppearance;
        }
        if (110..=148).contains(&y) {
            return SettingsHit::TabDisplay;
        }
        if (154..=192).contains(&y) {
            return SettingsHit::TabKeyboard;
        }
        if (198..=236).contains(&y) {
            return SettingsHit::TabAbout;
        }
        return SettingsHit::None;
    }

    let content_x = SIDEBAR_W + 24;
    let content_w = SETTINGS_W as i32 - SIDEBAR_W - 48;

    match tab {
        SettingsTab::Appearance => {
            if (content_x..content_x + content_w).contains(&x) && (497..529).contains(&y) {
                return SettingsHit::Transparency;
            }
            for i in 0..ACCENT_COUNT {
                let (ax, ay, aw, ah) = accent_swatch_rect(i, content_x, content_w);
                if x >= ax && x <= ax + aw && y >= ay && y <= ay + ah {
                    return SettingsHit::Accent(i);
                }
            }

            let start_y = 128;
            let card_w = 154;
            let card_h = 104;
            let gap_x = 12;
            let gap_y = 12;
            for i in 0..WALLPAPER_NAMES.len() {
                let col = (i % 3) as i32;
                let row = (i / 3) as i32;
                let cx = content_x + col * (card_w + gap_x);
                let cy = start_y + row * (card_h + gap_y);
                if x >= cx && x <= cx + card_w && y >= cy && y <= cy + card_h {
                    return SettingsHit::Wallpaper(i);
                }
            }

            // Custom wallpaper section buttons ("Choose Image..." & "Use Aurora")
            let reset_x = content_x + content_w - 14 - 88;
            if x >= reset_x && x <= reset_x + 88 && y >= 370 && y <= 392 {
                return SettingsHit::UseAurora;
            }
            let choose_x = reset_x - 8 - 108;
            if x >= choose_x && x <= choose_x + 108 && y >= 370 && y <= 392 {
                return SettingsHit::ChooseCustomWallpaper;
            }
            let chip_w = (content_w - 40) / 3;
            let chip_h = 34;
            for (i, (_, _, is_saved)) in custom_wps.iter().take(6).enumerate() {
                let col = (i % 3) as i32;
                let row = (i / 3) as i32;
                let cx = content_x + 12 + col * (chip_w + 8);
                let cy = 404 + row * (chip_h + 8);
                if *is_saved
                    && x >= cx + chip_w - 22
                    && x <= cx + chip_w - 2
                    && y >= cy + 6
                    && y <= cy + chip_h - 6
                {
                    return SettingsHit::RemoveCustomWallpaper(i);
                }
                if x >= cx && x <= cx + chip_w && y >= cy && y <= cy + chip_h {
                    return SettingsHit::CustomWallpaper(i);
                }
            }
        }
        SettingsTab::Display => {
            if x >= SLIDER_X - 12 && x <= SLIDER_X + SLIDER_W + 12 && (y - SCALE_SLIDER_Y).abs() <= 22 {
                return SettingsHit::ScaleSlider;
            }
        }
        SettingsTab::Keyboard => {
            let add_btn_x = content_x + content_w - 130;
            if kbd_layouts.len() < MAX_LAYOUTS && x >= add_btn_x && x <= add_btn_x + 130 && (26..=54).contains(&y) {
                return SettingsHit::AddKeyboardBtn;
            }
            if kbd_add_open {
                let (px, py, pw, ph) = kbd_add_popover_rect(content_x, content_w);
                if x >= px && x <= px + pw && y >= py && y <= py + ph {
                    let avail = available_keyboard_additions(kbd_layouts);
                    let list_y = py + 8;
                    let rel = y - list_y;
                    if rel >= 0 && x < px + pw - 14 {
                        let row = (rel / KBD_ADD_ROW_H) as usize;
                        if row < KBD_ADD_VISIBLE_ROWS && kbd_add_scroll + row < avail.len() {
                            return SettingsHit::AddKeyboardOption(kbd_add_scroll + row);
                        }
                    }
                    return SettingsHit::None;
                }
                return SettingsHit::None;
            }

            let row_h = keyboard_row_height(kbd_layouts.len());
            for i in 0..kbd_layouts.len() {
                let ry = KEYBOARD_ROW_Y + (i as i32) * (row_h + SEGMENT_GAP);
                let cy = ry + row_h / 2;
                if y >= ry && y <= ry + row_h && x >= content_x && x <= content_x + content_w {
                    if kbd_layouts.len() > 1 {
                        let rx = content_x + content_w - 34;
                        if x >= rx && x <= rx + 24 && (y - cy).abs() <= 12 {
                            return SettingsHit::RemoveKeyboard(i);
                        }
                    }
                    if i > 0 {
                        let sp_x = content_x + content_w - if kbd_layouts.len() > 1 { 126 } else { 98 };
                        if x >= sp_x && x <= sp_x + 84 && (y - cy).abs() <= 11 {
                            return SettingsHit::SetPrimaryKeyboard(i);
                        }
                    }
                    return SettingsHit::SelectKeyboard(i);
                }
            }
        }
        SettingsTab::About => {
            let bx = content_x + content_w - 128;
            if x >= bx && x <= bx + 114 && y >= 50 && y <= 76 {
                return SettingsHit::AboutUpdateBtn;
            }
        }
    }

    SettingsHit::None
}

#[allow(clippy::too_many_arguments)]
pub fn draw_settings(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    thumbs: &WallpaperThumbs,
    tab: SettingsTab,
    active_wp: usize,
    active_accent: usize,
    accent: AccentPalette,
    transparency: bool,
    custom_wp: Option<&str>,
    custom_wps: &[(String, String, bool)],
    scale: f32,
    active_scale: f32,
    scale_preview: f32,
    cur_res: (u32, u32),
    active_kbd: &str,
    kbd_layouts: &[String],
    kbd_add_open: bool,
    kbd_add_scroll: usize,
    update_status: &str,
    update_ready: bool,
    update_elapsed: Option<f32>,
    hover: SettingsHit,
    sys: &SystemInfo,
) {
    let w = SETTINGS_W as i32;
    let h = SETTINGS_H as i32;
    let phys_h = canvas.height as i32;
    let sb_w = scale_i32(SIDEBAR_W, scale);

    canvas.clear(accent.bg_base);
    canvas.fill_rect(0, 0, sb_w, phys_h, accent.bg_sidebar, 255);

    let h_ico_px = scale_u32(28, scale);
    let a_ico_px = scale_u32(46, scale);
    let mut sc = ScaledCanvas::new(canvas, scale);

    if let Some(ico) = icons.get("preferences-system", h_ico_px) {
        sc.blit_rgba_scaled(16, 18, ico.width, ico.height, &ico.data);
    } else {
        sc.fill_rounded_rect(16, 18, 28, 28, 12, accent.primary, 255);
        sc.draw_text_bold(fonts, "RX", 21, 37, 12.0, accent.on_primary);
    }
    sc.draw_text_bold(fonts, "RustX Settings", 52, 39, 21.0, accent.text_primary);

    draw_sidebar_tab(
        &mut sc,
        fonts,
        66,
        "Appearance",
        Symbol::Palette,
        th::BADGE_PASTELS[3],
        tab == SettingsTab::Appearance,
        hover == SettingsHit::TabAppearance,
        accent,
    );
    draw_sidebar_tab(
        &mut sc,
        fonts,
        110,
        "Display",
        Symbol::Display,
        th::BADGE_PASTELS[0],
        tab == SettingsTab::Display,
        hover == SettingsHit::TabDisplay,
        accent,
    );
    draw_sidebar_tab(
        &mut sc,
        fonts,
        154,
        "Keyboard",
        Symbol::Keyboard,
        th::BADGE_PASTELS[2],
        tab == SettingsTab::Keyboard,
        hover == SettingsHit::TabKeyboard,
        accent,
    );
    draw_sidebar_tab(
        &mut sc,
        fonts,
        198,
        "About System",
        Symbol::Info,
        th::BADGE_PASTELS[1],
        tab == SettingsTab::About,
        hover == SettingsHit::TabAbout,
        accent,
    );

    let b_ico_px = scale_u32(16, scale);
    sc.fill_rounded_rect(16, h - 38, 124, 24, 12, accent.surface, 255);
    sc.stroke_rounded_rect(16, h - 38, 124, 24, 12, accent.border_hairline, 180);
    if let Some(ico) = icons.get("rustx-logo", b_ico_px) {
        sc.blit_rgba_scaled(21, h - 34, ico.width, ico.height, &ico.data);
    } else {
        sc.fill_circle(28, h - 26, 3.0, accent.primary, 255);
    }
    sc.draw_text(fonts, "rustx-web", 42, h - 22, 11.0, accent.text_secondary);

    let content_x = SIDEBAR_W + 24;
    let content_w = w - SIDEBAR_W - 48;

    match tab {
        SettingsTab::Appearance => {
            sc.draw_text_bold(fonts, "Backdrop & Theme", content_x, 39, 24.0, accent.text_primary);
            sc.draw_text(
                fonts,
                "Dynamic wallpaper palette or custom Material 3 theme & backdrop",
                content_x,
                56,
                11.5,
                accent.text_secondary,
            );

            // Dynamic Material 3 Expressive Theme Picker Bar
            sc.fill_rounded_rect(content_x, 66, content_w, 48, 20, accent.surface_elevated, 255);
            sc.draw_text_bold(fonts, "Theme", content_x + 16, 97, 12.0, accent.text_primary);

            for (i, &(pname, _)) in ACCENT_PRESETS.iter().enumerate() {
                let (ax, ay, aw, ah) = accent_swatch_rect(i, content_x, content_w);
                let pal = if i == 0 && active_accent == 0 {
                    accent
                } else {
                    th::accent_by_idx(i)
                };
                let is_sel = i == active_accent;
                let is_hov = hover == SettingsHit::Accent(i);
                let (bg, fg) = if is_sel {
                    (pal.secondary_bg, pal.secondary_fg)
                } else if is_hov {
                    (accent.surface_active, accent.text_primary)
                } else {
                    (accent.bg_sidebar, accent.text_secondary)
                };
                sc.fill_rounded_rect(ax, ay, aw, ah, 14, bg, 255);
                sc.fill_circle(ax + 11, ay + 14, 4.2, pal.primary, 255);
                sc.draw_text_w(fonts, pname, ax + 19, ay + 18, 10.5, fg, is_sel);
            }

            let card_w = 154;
            let card_h = 104;
            let gap_x = 12;
            let gap_y = 12;
            let start_y = 128;

            for i in 0..WALLPAPER_NAMES.len() {
                let col = (i % 3) as i32;
                let row = (i / 3) as i32;
                let cx = content_x + col * (card_w + gap_x);
                let cy = start_y + row * (card_h + gap_y);

                let is_active = custom_wp.is_none() && i == active_wp;
                let is_hover = hover == SettingsHit::Wallpaper(i);

                let card_bg = if is_active {
                    accent.soft_bg
                } else if is_hover {
                    accent.surface_active
                } else {
                    accent.surface_elevated
                };
                sc.fill_rounded_rect(cx, cy, card_w, card_h, 20, card_bg, 255);
                sc.blit_canvas_rounded_scaled(cx + 4, cy + 4, 16, &thumbs.thumbs[i]);

                if is_active {
                    let bx = cx + card_w - 16;
                    let by = cy + 16;
                    sc.fill_circle(bx, by, 7.5, accent.primary, 255);
                    draw_symbol(&mut sc, Symbol::Check, bx, by, 12, accent.on_primary);
                }

                let label = WALLPAPER_NAMES[i];
                let lw = sc.measure_text_w(fonts, label, 11.0, is_active);
                sc.draw_text_w(
                    fonts,
                    label,
                    cx + (card_w - lw) / 2,
                    cy + card_h - 9,
                    11.0,
                    if is_active { accent.soft_fg } else { accent.text_secondary },
                    is_active,
                );
            }

            // Custom Image Wallpapers section
            sc.fill_rounded_rect_corners(content_x, 362, content_w, 132, 20, 20, 4, 4, accent.surface_elevated, 255);
            sc.draw_text_bold(fonts, "Custom Wallpapers", content_x + 16, 386, 12.5, accent.text_primary);

            let reset_x = content_x + content_w - 14 - 88;
            let choose_x = reset_x - 8 - 108;
            draw_primary_btn(
                &mut sc,
                fonts,
                choose_x,
                370,
                108,
                24,
                "Choose Image...",
                hover == SettingsHit::ChooseCustomWallpaper,
                accent,
            );
            if custom_wp.is_none() {
                draw_btn(
                    &mut sc,
                    fonts,
                    reset_x,
                    370,
                    88,
                    24,
                    "Use Aurora",
                    hover == SettingsHit::UseAurora,
                    true,
                    accent,
                );
            } else {
                draw_outlined_btn(
                    &mut sc,
                    fonts,
                    reset_x,
                    370,
                    88,
                    24,
                    "Use Aurora",
                    hover == SettingsHit::UseAurora,
                    accent,
                );
            }

            if custom_wps.is_empty() {
                sc.draw_text(
                    fonts,
                    "Click Choose Image... or add PNG/JPG/WEBP to ~/Pictures or ~/Downloads",
                    content_x + 16,
                    432,
                    11.5,
                    accent.text_muted,
                );
            } else {
                let chip_w = (content_w - 40) / 3;
                let chip_h = 34;
                for (i, (cname, cpath, is_saved)) in custom_wps.iter().take(6).enumerate() {
                    let col = (i % 3) as i32;
                    let row = (i / 3) as i32;
                    let cx = content_x + 12 + col * (chip_w + 8);
                    let cy = 404 + row * (chip_h + 8);
                    let is_act = custom_wp == Some(cpath.as_str());
                    let is_rm_hov = hover == SettingsHit::RemoveCustomWallpaper(i);
                    let is_hov = hover == SettingsHit::CustomWallpaper(i) || is_rm_hov;
                    let bg = if is_act {
                        accent.soft_bg
                    } else if is_hov {
                        accent.surface_active
                    } else {
                        accent.bg_sidebar
                    };
                    sc.fill_rounded_rect(cx, cy, chip_w, chip_h, 17, bg, 255);
                    if is_act {
                        sc.fill_circle(cx + 12, cy + 17, 3.2, accent.primary, 255);
                    }
                    let text_max = chip_w - if is_act { 26 } else { 16 } - if *is_saved { 22 } else { 4 };
                    let disp = sc.truncate_text(fonts, cname, 11.0, text_max.max(40));
                    sc.draw_text_w(
                        fonts,
                        &disp,
                        cx + if is_act { 21 } else { 12 },
                        cy + 21,
                        11.0,
                        if is_act { accent.soft_fg } else { accent.text_primary },
                        is_act,
                    );
                    if *is_saved {
                        let rx = cx + chip_w - 24;
                        let ry = cy + 7;
                        if is_rm_hov {
                            sc.fill_rounded_rect(rx, ry, 18, 20, 9, accent.danger_solid, 230);
                        }
                        draw_symbol(&mut sc, Symbol::Close, rx + 9, ry + 10, 12, if is_rm_hov { 0xFFFFFF } else { accent.text_muted });
                    }
                }
            }
            let fill = if hover == SettingsHit::Transparency { accent.surface_active } else { accent.surface_elevated };
            sc.fill_rounded_rect_corners(content_x, 497, content_w, 32, 4, 4, 20, 20, fill, 255);
            sc.draw_text_bold(fonts, "Desktop transparency", content_x + 16, 518, 12.5, accent.text_primary);
            let sx = content_x + content_w - 58;
            let track = if transparency { accent.primary } else { accent.surface_active };
            sc.fill_rounded_rect(sx, 502, 42, 22, 11, track, 255);
            let (cx, thumb) = if transparency { (sx + 31, accent.on_primary) } else { (sx + 11, accent.text_secondary) };
            sc.fill_circle(cx, 513, 7.0, thumb, 255);
        }
        SettingsTab::Display => {
            sc.draw_text_bold(fonts, "Display & Scaling", content_x, 42, 26.0, accent.text_primary);
            sc.draw_text(
                fonts,
                "Adjust UI scale — resolution & stream quality are handled automatically",
                content_x,
                61,
                11.5,
                accent.text_secondary,
            );

            let pct_now = (active_scale * 100.0).round() as u32;
            let status_txt = format!("{}x{} · {}%", cur_res.0, cur_res.1, pct_now);
            let sw_txt = sc.measure_text(fonts, &status_txt, 11.0) + 24;
            let pill_x = content_x + content_w - sw_txt;
            sc.fill_rounded_rect(pill_x, 22, sw_txt, 26, 13, accent.soft_bg, 255);
            sc.fill_circle(pill_x + 12, 35, 3.0, accent.primary, 255);
            sc.draw_text_bold(fonts, &status_txt, pill_x + 19, 39, 11.0, accent.soft_fg);

            let sl_x = SLIDER_X;
            let sl_w = SLIDER_W;

            // --- Display Scale M3 thick slider ---
            sc.fill_rounded_rect(content_x, 78, content_w, 120, 20, accent.surface_elevated, 255);
            sc.draw_text_bold(fonts, "Display Scale", content_x + 16, 105, 17.0, accent.text_primary);
            let prev_pct = (scale_preview * 100.0).round() as u32;
            let prev_dpi = (96.0 * scale_preview).round() as u32;
            let live_lbl = format!("{}% · {} DPI", prev_pct, prev_dpi);
            let lw = sc.measure_text_bold(fonts, &live_lbl, 12.5);
            sc.draw_text_bold(fonts, &live_lbl, content_x + content_w - 16 - lw, 104, 12.5, accent.primary);
            let fraction = ((scale_preview - SCALE_MIN) / (SCALE_MAX - SCALE_MIN)).clamp(0.0, 1.0);
            let cy = SCALE_SLIDER_Y;
            let thumb_x = sl_x + (sl_w as f32 * fraction).round() as i32;
            let left = (thumb_x - sl_x - 7).max(0);
            let right = (sl_x + sl_w - thumb_x - 7).max(0);
            sc.fill_rounded_rect_corners(sl_x, cy - 12, left, 24, 10, 3, 3, 10, accent.primary, 255);
            sc.fill_rounded_rect_corners(thumb_x + 7, cy - 12, right, 24, 3, 10, 10, 3, accent.input_bg, 255);
            let (icon_x, ink) = if right >= 30 {
                (sl_x + sl_w - 15, accent.primary)
            } else {
                (sl_x + left - 15, accent.on_primary)
            };
            draw_symbol(&mut sc, Symbol::Display, icon_x, cy, 16, ink);
            let handle = if hover == SettingsHit::ScaleSlider { accent.hover } else { accent.primary };
            sc.fill_rounded_rect(thumb_x - 2, cy - 17, 4, 34, 2, handle, 255);
            sc.draw_text(fonts, "Low", sl_x, 182, 10.5, accent.text_muted);
            let hw = sc.measure_text(fonts, "High", 10.5);
            sc.draw_text(fonts, "High", sl_x + sl_w - hw, 182, 10.5, accent.text_muted);
            let mw = sc.measure_text(fonts, "Applies live on release", 10.5);
            sc.draw_text(fonts, "Applies live on release", sl_x + (sl_w - mw) / 2, 182, 10.5, accent.success);

            // --- Read-only Auto-Fit Resolution status card ---
            sc.fill_rounded_rect(content_x, 198 + GROUP_GAP, content_w, 78, 20, accent.surface_elevated, 255);
            sc.draw_text_bold(fonts, "Display Resolution", content_x + 16, 242, 17.0, accent.text_primary);
            let af_lbl = "Auto-Fit Active";
            let afw = sc.measure_text_bold(fonts, af_lbl, 11.5);
            sc.draw_text_bold(fonts, af_lbl, content_x + content_w - 16 - afw, 242, 11.5, accent.success);
            sc.draw_text(
                fonts,
                &format!(
                    "Matched automatically to your browser viewport ({}x{})",
                    cur_res.0, cur_res.1
                ),
                content_x + 16,
                270,
                11.5,
                accent.text_secondary,
            );
        }
        SettingsTab::Keyboard => {
            sc.draw_text_bold(fonts, "Keyboard & Languages", content_x, 42, 24.0, accent.text_primary);
            sc.draw_text(
                fonts,
                "Row 1 is Primary · Click a language to switch, or use the top-bar menu",
                content_x,
                61,
                11.5,
                accent.text_secondary,
            );

            let avail = available_keyboard_additions(kbd_layouts);
            let add_btn_x = content_x + content_w - 130;
            if kbd_layouts.len() < MAX_LAYOUTS {
                draw_primary_btn(
                    &mut sc, fonts, add_btn_x, 26, 130, 28,
                    if kbd_add_open { "Close Menu" } else { "+ Add Language" },
                    hover == SettingsHit::AddKeyboardBtn, accent,
                );
            } else {
                sc.draw_text(fonts, "Layout limit reached", add_btn_x, 43, 12.0, accent.text_muted);
            }

            let row_h = keyboard_row_height(kbd_layouts.len());
            for (i, code) in kbd_layouts.iter().enumerate() {
                let ry = KEYBOARD_ROW_Y + (i as i32) * (row_h + SEGMENT_GAP);
                let cy = ry + row_h / 2;
                let is_active = active_kbd.eq_ignore_ascii_case(code);
                let is_row_hov = hover == SettingsHit::SelectKeyboard(i);
                let is_sp_hov = hover == SettingsHit::SetPrimaryKeyboard(i);
                let is_rm_hov = hover == SettingsHit::RemoveKeyboard(i);

                let bg = if is_active {
                    accent.secondary_bg
                } else if is_row_hov || is_sp_hov || is_rm_hov {
                    accent.surface_active
                } else {
                    accent.surface_elevated
                };
                let top = if i == 0 { 20 } else { 4 };
                let bottom = if i + 1 == kbd_layouts.len() { 20 } else { 4 };
                sc.fill_rounded_rect_corners(content_x, ry, content_w, row_h, top, top, bottom, bottom, bg, 255);

                // Code badge
                let bx = content_x + 12;
                let by = cy - 13;
                sc.fill_rounded_rect(bx, by, 42, 26, 13, accent.bg_sidebar, 255);
                let short = keyboard_short_code(code);
                let sw_t = sc.measure_text_bold(fonts, &short, 12.0);
                sc.draw_text_bold(fonts, &short, bx + (42 - sw_t) / 2, by + 17, 12.0, if is_active { accent.primary } else { accent.text_primary });

                let label = keyboard_layout_label(code);
                let lx = content_x + 66;
                if is_active {
                    sc.fill_circle(lx + 4, cy, 3.2, accent.success, 255);
                }
                sc.draw_text_w(
                    fonts,
                    label,
                    lx + if is_active { 14 } else { 0 },
                    cy + 5,
                    13.0,
                    if is_active { accent.soft_fg } else { accent.text_primary },
                    is_active,
                );

                let can_remove = kbd_layouts.len() > 1;
                if i == 0 {
                    let px = content_x + content_w - if can_remove { 112 } else { 84 };
                    sc.fill_rounded_rect(px, cy - 11, 70, 22, 11, accent.primary, 255);
                    let pw_t = sc.measure_text_bold(fonts, "Primary", 10.5);
                    sc.draw_text_bold(fonts, "Primary", px + (70 - pw_t) / 2, cy + 4, 10.5, accent.on_primary);
                } else {
                    let sp_x = content_x + content_w - if can_remove { 126 } else { 98 };
                    draw_btn(&mut sc, fonts, sp_x, cy - 11, 84, 22, "Set Primary", is_sp_hov, false, accent);
                }

                if can_remove {
                    let rx = content_x + content_w - 34;
                    let ry_b = cy - 12;
                    sc.fill_rounded_rect(
                        rx,
                        ry_b,
                        24,
                        24,
                        12,
                        if is_rm_hov { accent.danger_solid } else { accent.surface_elevated },
                        235,
                    );
                    draw_symbol(&mut sc, Symbol::Close, rx + 12, ry_b + 12, 13, if is_rm_hov { 0xFFFFFF } else { accent.text_secondary });
                }
            }

            if kbd_add_open {
                let (px, py, pw, ph) = kbd_add_popover_rect(content_x, content_w);
                sc.fill_rounded_rect(px, py, pw, ph, 20, accent.surface_elevated, 252);
                sc.stroke_rounded_rect(px, py, pw, ph, 20, accent.border_subtle, 255);
                if avail.is_empty() {
                    let empty = "All layouts added";
                    let ew = sc.measure_text(fonts, empty, 12.0);
                    sc.draw_text(fonts, empty, px + (pw - ew) / 2, py + ph / 2, 12.0, accent.text_muted);
                } else {
                    let max_scroll = avail.len().saturating_sub(KBD_ADD_VISIBLE_ROWS);
                    let scroll = kbd_add_scroll.min(max_scroll);
                    for row in 0..KBD_ADD_VISIBLE_ROWS {
                        let idx = scroll + row;
                        let Some(&(code, lbl)) = avail.get(idx) else { break };
                        let ry = py + 8 + (row as i32) * KBD_ADD_ROW_H;
                        let hov = hover == SettingsHit::AddKeyboardOption(idx);
                        if hov {
                            sc.fill_rounded_rect(px + 6, ry, pw - 20, KBD_ADD_ROW_H - 2, 14, accent.soft_bg, 255);
                        }
                        let scode = keyboard_short_code(code);
                        sc.draw_text_bold(fonts, &scode, px + 14, ry + 19, 11.0, accent.primary);
                        let disp = sc.truncate_text(fonts, lbl, 12.0, pw - 74);
                        sc.draw_text(fonts, &disp, px + 50, ry + 19, 12.0, if hov { accent.soft_fg } else { accent.text_primary });
                    }
                    draw_vscrollbar(
                        &mut sc,
                        px + pw - 9,
                        py + 8,
                        KBD_ADD_VISIBLE_ROWS as i32 * KBD_ADD_ROW_H,
                        avail.len() as i32,
                        KBD_ADD_VISIBLE_ROWS as i32,
                        scroll as i32,
                        accent,
                    );
                }
            }
        }
        SettingsTab::About => {
            let card = if update_ready { th::m3e::TERTIARY_CONTAINER } else { accent.surface_elevated };
            let heading = if update_ready { th::m3e::ON_TERTIARY_CONTAINER } else { accent.text_primary };
            sc.fill_rounded_rect(content_x, 24, content_w, 78, th::m3e::SHAPE_LARGE_INCREASED, card, 255);
            if let Some(ico) = icons.get("rustx-logo", a_ico_px) {
                sc.blit_rgba_scaled(content_x + 17, 40, ico.width, ico.height, &ico.data);
            } else {
                sc.fill_rounded_rect(content_x + 16, 39, 48, 48, 16, accent.primary, 255);
                sc.draw_text_bold(fonts, "RX", content_x + 27, 69, 18.5, accent.on_primary);
            }
            let bx = content_x + content_w - 128;
            let available = bx - (content_x + 78) - 12;
            let hostname = sc.truncate_text_bold(fonts, &sys.hostname, 25.0, available);
            sc.draw_text_bold(fonts, &hostname, content_x + 78, 57, 25.0, heading);
            let sub = if update_status.is_empty() {
                "rustx-web · Material 3 Expressive Desktop"
            } else {
                update_status
            };
            let sub = sc.truncate_text(fonts, sub, 11.0, available);
            sc.draw_text(
                fonts,
                &sub,
                content_x + 78,
                77,
                11.0,
                if update_ready { heading } else { accent.text_secondary },
            );

            let btn_hov = hover == SettingsHit::AboutUpdateBtn;
            let ulabel = if update_ready { "Update RustX" } else { "Check Updates" };
            if let Some(elapsed) = update_elapsed {
                if update_ready {
                    // The legacy updater provides no byte count; show ongoing work without a percentage.
                    let start = bx + ((elapsed * 3.0).sin() * 28.0 + 28.0).round() as i32;
                    sc.fill_rounded_rect(bx, 61, 114, 4, 2, accent.secondary_bg, 255);
                    draw_wavy_progress(&mut sc, start, 63, 54, 1.0, -elapsed * 7.0, accent);
                } else {
                    let center = bx + 57;
                    let radius = 9.0 + elapsed.sin() * 2.0;
                    for lobe in 0..5 {
                        let angle = elapsed * 3.0 + lobe as f32 * std::f32::consts::TAU / 5.0;
                        let offset = 8.0 + (elapsed * 3.0).sin() * 4.0;
                        let x = center + (angle.cos() * offset).round() as i32;
                        let y = 63 + (angle.sin() * offset).round() as i32;
                        sc.fill_circle(x, y, radius, accent.primary, 255);
                    }
                }
            } else if update_ready {
                let fill = th::m3e::TERTIARY;
                let on_fill = th::m3e::ON_TERTIARY;
                let bg = if btn_hov { th::state_layer(fill, on_fill, 8) } else { fill };
                sc.fill_rounded_rect(bx, 49, 114, 28, 14, bg, 255);
                let ulw = sc.measure_text_bold(fonts, ulabel, 11.0);
                sc.draw_text_bold(fonts, ulabel, bx + (114 - ulw) / 2, 67, 11.0, on_fill);
            } else {
                draw_primary_btn(&mut sc, fonts, bx, 49, 114, 28, ulabel, btn_hov, accent);
            }

            let rows: [(&str, &str); 7] = [
                ("OS", &sys.os_name),
                ("Desktop", "rustx-shell + rustx-wm (Pure Rust X11)"),
                ("Display", &sys.display),
                ("Processor", &sys.cpu),
                ("Memory", &sys.memory),
                ("Kernel", &sys.kernel),
                ("Uptime", &sys.uptime),
            ];

            let list_y = 24 + 78 + GROUP_GAP;
            let row_h = 54;
            let outer = th::m3e::SHAPE_LARGE_INCREASED;
            let inner = th::m3e::SHAPE_EXTRA_SMALL;

            for (idx, (k, v)) in rows.iter().enumerate() {
                let ry = list_y + (idx as i32) * (row_h + SEGMENT_GAP);
                let top = if idx == 0 { outer } else { inner };
                let bottom = if idx + 1 == rows.len() { outer } else { inner };
                sc.fill_rounded_rect_corners(content_x, ry, content_w, row_h, top, top, bottom, bottom, accent.surface_elevated, 255);
                sc.draw_text(fonts, k, content_x + 16, ry + 33, 13.0, accent.text_secondary);
                let value = sc.truncate_text_bold(fonts, v, 12.5, content_w - 132);
                let vw = sc.measure_text_bold(fonts, &value, 12.5);
                sc.draw_text_bold(fonts, &value, content_x + content_w - vw - 16, ry + 33, 12.5, accent.text_primary);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_sidebar_tab(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    y: i32,
    label: &str,
    symbol: Symbol,
    badge: u32,
    active: bool,
    hovered: bool,
    accent: AccentPalette,
) {
    if active {
        sc.fill_rounded_rect(12, y, SIDEBAR_W - 24, 38, 19, accent.secondary_bg, 255);
    } else if hovered {
        sc.fill_rounded_rect(12, y, SIDEBAR_W - 24, 38, 19, accent.surface_elevated, 255);
    }
    draw_icon_badge(sc, rustx_common::ui::Rect::new(19, y + 7, 24, 24), symbol, active, badge, th::BADGE_INK, 16);
    sc.draw_text_w(
        fonts,
        label,
        51,
        y + 24,
        13.5,
        if active { accent.secondary_fg } else { accent.text_primary },
        active,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn all_configured_keyboard_rows_are_reachable() {
        let layouts: Vec<_> = AVAILABLE_KEYBOARD_LAYOUTS.iter().take(MAX_LAYOUTS)
            .map(|(code, _)| code.to_string()).collect();
        let height = keyboard_row_height(layouts.len());
        for i in 0..layouts.len() {
            let y = KEYBOARD_ROW_Y + i as i32 * (height + SEGMENT_GAP) + height / 2;
            assert!(y + height / 2 <= SETTINGS_H as i32);
            let hit = |x| hit_test(SettingsTab::Keyboard, x, y, 1.0, &[], &layouts, false, 0);
            assert!(hit(320) == SettingsHit::SelectKeyboard(i));
            assert!(hit(685) == SettingsHit::RemoveKeyboard(i));
        }
    }

    #[test]
    fn keyboard_add_remove_primary_and_persistence_work() {
        let mut layouts = vec!["us".to_string()];
        let mut active = "us".to_string();

        assert!(!add_keyboard_layout(&mut layouts, &mut active, "us"));
        assert!(add_keyboard_layout(&mut layouts, &mut active, "de"));
        assert!(add_keyboard_layout(&mut layouts, &mut active, "ru"));
        assert_eq!(layouts, vec!["us", "de", "ru"]);
        assert_eq!(active, "ru");

        // Promote 'de' to Primary
        let swapped = set_primary_keyboard_layout(&mut layouts, &mut active, 1);
        assert_eq!(swapped.as_deref(), Some("de"));
        assert_eq!(layouts, vec!["de", "us", "ru"]);
        assert_eq!(active, "de");

        // Remove Primary ('de'): promotes next ('us') and updates active because active was 'de'
        let res = remove_keyboard_layout(&mut layouts, &mut active, 0);
        assert_eq!(res.as_deref(), Some("us"));
        assert_eq!(layouts, vec!["us", "ru"]);
        assert_eq!(active, "us");

        // Remove non-active ('ru'): keeps active 'us'
        let res2 = remove_keyboard_layout(&mut layouts, &mut active, 1);
        assert_eq!(res2.as_deref(), Some(""));
        assert_eq!(layouts, vec!["us"]);

        // Cannot remove final remaining layout
        assert!(remove_keyboard_layout(&mut layouts, &mut active, 0).is_none());

        // Settings load/save backward compatibility & roundtrip
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("rustx_settings_test_{}", nanos));
        fs::create_dir_all(&dir).unwrap();
        let conf = dir.join("settings.conf");
        fs::write(&conf, "WALLPAPER=1\nSCALE=1.25\nKEYBOARD_LAYOUT=fr\nACCENT=2\n").unwrap();
        let loaded = load_shell_settings_from(&conf);
        assert_eq!(loaded.keyboard_layout, "fr");
        assert_eq!(loaded.keyboard_layouts, vec!["fr"]);

        let mut updated = loaded.clone();
        updated.keyboard_layouts = vec!["de".to_string(), "fr".to_string()];
        updated.keyboard_layout = "fr".to_string();
        save_shell_settings_to(&conf, &updated);
        let reloaded = load_shell_settings_from(&conf);
        assert_eq!(reloaded.keyboard_layouts, vec!["de", "fr"]);
        assert_eq!(reloaded.keyboard_layout, "fr");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_wallpaper_settings_roundtrip_without_fs_checks() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("rustx_settings_wp_test_{}", nanos));
        fs::create_dir_all(&dir).unwrap();
        let conf = dir.join("settings.conf");
        let missing_a = "/nonexistent/mount/wall_a.png";
        let missing_b = "/nonexistent/mount/wall_b.jpg";
        fs::write(
            &conf,
            format!("CUSTOM_WALLPAPER={missing_a}\nCUSTOM_WALLPAPERS={missing_a}|{missing_b}\nTRANSPARENCY=0\n"),
        )
        .unwrap();
        let loaded = load_shell_settings_from(&conf);
        assert_eq!(loaded.custom_wallpaper.as_deref(), Some(missing_a));
        assert_eq!(loaded.custom_wallpapers, vec![missing_a, missing_b]);
        assert!(!loaded.transparency);

        save_shell_settings_to(&conf, &loaded);
        let reloaded = load_shell_settings_from(&conf);
        assert_eq!(reloaded.custom_wallpaper.as_deref(), Some(missing_a));
        assert_eq!(reloaded.custom_wallpapers, vec![missing_a, missing_b]);
        assert!(!reloaded.transparency);
        let _ = fs::remove_dir_all(&dir);
    }
}
