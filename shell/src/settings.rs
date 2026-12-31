use crate::apps::IconCache;
use rustx_common::gfx::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
use rustx_common::icons::{draw_symbol, Symbol};
use rustx_common::theme::{self as th, adwaita, AccentPalette, ACCENT_COUNT, ACCENT_PRESETS};
use rustx_common::ui::{
    draw_btn, draw_outlined_btn, draw_primary_btn, draw_progress_bar, draw_spinner,
    draw_vscrollbar, SWITCH_H, SWITCH_W,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

// Disjoint spring key namespace 0x07__ reserved for settings.rs
pub const KEY_SETTINGS_SIDEBAR_Y: u64 = 0x0700_0000_0000_0000;
pub const KEY_SETTINGS_TAB_FADE: u64 = 0x0701_0000_0000_0000;
pub const KEY_SETTINGS_SWITCH_TRANSP: u64 = 0x0702_0000_0000_0000;
pub const KEY_SETTINGS_SWITCH_REDUCE: u64 = 0x0703_0000_0000_0000;
pub const KEY_SETTINGS_SLIDER_KNOB: u64 = 0x0704_0000_0000_0000;
#[inline]
pub fn key_settings_accent_scale(idx: usize) -> u64 {
    0x0710_0000_0000_0000 | (idx as u64)
}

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
const SEGMENT_GAP: i32 = 0;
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

impl SettingsTab {
    pub fn sidebar_y(self) -> f32 {
        match self {
            SettingsTab::Appearance => 66.0,
            SettingsTab::Display => 110.0,
            SettingsTab::Keyboard => 154.0,
            SettingsTab::About => 198.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SchemePref {
    #[default]
    Dark,
    Light,
    System,
}

impl SchemePref {
    pub fn as_str(self) -> &'static str {
        match self {
            SchemePref::Dark => "dark",
            SchemePref::Light => "light",
            SchemePref::System => "system",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "dark" => Some(SchemePref::Dark),
            "light" => Some(SchemePref::Light),
            "system" => Some(SchemePref::System),
            _ => None,
        }
    }

    pub fn resolve(self) -> th::ColorScheme {
        self.resolve_with_system(startup_system_is_light())
    }

    pub fn resolve_with_system(self, system_is_light: bool) -> th::ColorScheme {
        match self {
            SchemePref::Dark => th::ColorScheme::Dark,
            SchemePref::Light => th::ColorScheme::Light,
            SchemePref::System => {
                if system_is_light {
                    th::ColorScheme::Light
                } else {
                    th::ColorScheme::Dark
                }
            }
        }
    }
}

static STARTUP_SYSTEM_LIGHT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

pub fn capture_startup_env_scheme() {
    let _ = STARTUP_SYSTEM_LIGHT.get_or_init(|| {
        std::env::var("RUSTX_THEME_SCHEME")
            .is_ok_and(|v| v.trim().eq_ignore_ascii_case("light"))
    });
}

fn startup_system_is_light() -> bool {
    *STARTUP_SYSTEM_LIGHT.get_or_init(|| {
        std::env::var("RUSTX_THEME_SCHEME")
            .is_ok_and(|v| v.trim().eq_ignore_ascii_case("light"))
    })
}

fn parse_env_reduce_motion(val: &str) -> bool {
    matches!(
        val.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

pub fn env_reduce_motion_is_on() -> bool {
    std::env::var("RUSTX_REDUCE_MOTION").is_ok_and(|v| parse_env_reduce_motion(&v))
}

#[derive(Clone, Copy, Debug)]
pub struct SettingsAnim {
    pub sidebar_y: f32,
    pub tab_fade: f32,
    pub switch_transparency: f32,
    pub switch_reduce_motion: f32,
    pub slider_knob_r: f32,
    pub accent_scales: [f32; ACCENT_COUNT],
}

impl SettingsAnim {
    pub fn settled(
        tab: SettingsTab,
        transparency: bool,
        reduce_motion: bool,
        active_accent: usize,
    ) -> Self {
        let mut accent_scales = [1.0f32; ACCENT_COUNT];
        if active_accent < ACCENT_COUNT {
            accent_scales[active_accent] = 1.12;
        }
        Self {
            sidebar_y: tab.sidebar_y(),
            tab_fade: 1.0,
            switch_transparency: if transparency { 1.0 } else { 0.0 },
            switch_reduce_motion: if reduce_motion { 1.0 } else { 0.0 },
            slider_knob_r: 9.0,
            accent_scales,
        }
    }
}

impl Default for SettingsAnim {
    fn default() -> Self {
        Self::settled(SettingsTab::Appearance, true, false, 0)
    }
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
    pub scheme: SchemePref,
    pub reduce_motion: bool,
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
        scheme: SchemePref::Dark,
        reduce_motion: false,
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
            } else if let Some(v) = line.strip_prefix("THEME_SCHEME=") {
                if let Some(pref) = SchemePref::parse(v) {
                    cfg.scheme = pref;
                }
            } else if let Some(v) = line.strip_prefix("REDUCE_MOTION=") {
                cfg.reduce_motion = matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on"
                );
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
    text.push_str(&format!("THEME_SCHEME={}\n", cfg.scheme.as_str()));
    text.push_str(&format!("REDUCE_MOTION={}\n", u8::from(cfg.reduce_motion)));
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
        let tw = scale_u32(140, scale);
        let th = scale_u32(52, scale);
        let mut thumbs = Vec::with_capacity(WALLPAPER_NAMES.len());
        for i in 0..WALLPAPER_NAMES.len() {
            let mut c = Canvas::new(tw, th);
            crate::wallpaper::draw_preset(&mut c, i);
            thumbs.push(c);
        }
        Self { thumbs }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsHit {
    None,
    TabAppearance,
    TabDisplay,
    TabKeyboard,
    TabAbout,
    Transparency,
    ReduceMotion,
    Scheme(SchemePref),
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

const ACCENT_ROW_Y: i32 = 102;
const ACCENT_ROW_H: i32 = 42;
const ACCENT_CY: i32 = ACCENT_ROW_Y + ACCENT_ROW_H / 2; // 123
const ACCENT_DOT_STEP: i32 = 28;
const ACCENT_DOT_R: f32 = 10.0;
const ACCENT_HIT_HALF: i32 = 14;

fn accent_dot_center(idx: usize, content_x: i32, content_w: i32) -> (i32, i32) {
    let cx9 = content_x + content_w - 16 - ACCENT_HIT_HALF;
    let cx0 = cx9 - (ACCENT_COUNT as i32 - 1) * ACCENT_DOT_STEP;
    (cx0 + (idx as i32) * ACCENT_DOT_STEP, ACCENT_CY)
}

fn accent_swatch_rect(idx: usize, content_x: i32, content_w: i32) -> (i32, i32, i32, i32) {
    let (cx, cy) = accent_dot_center(idx, content_x, content_w);
    (cx - ACCENT_HIT_HALF, cy - 16, ACCENT_HIT_HALF * 2, 32)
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
            // Group 1, Row 0: Style (.linked Dark / Light / System)
            if (68..=94).contains(&y) {
                if (500..564).contains(&x) {
                    return SettingsHit::Scheme(SchemePref::Dark);
                }
                if (564..628).contains(&x) {
                    return SettingsHit::Scheme(SchemePref::Light);
                }
                if (628..=692).contains(&x) {
                    return SettingsHit::Scheme(SchemePref::System);
                }
            }
            // Group 1, Row 1: 10 circular GNOME accent dots
            for i in 0..ACCENT_COUNT {
                let (ax, ay, aw, ah) = accent_swatch_rect(i, content_x, content_w);
                if x >= ax && x < ax + aw && y >= ay && y < ay + ah {
                    return SettingsHit::Accent(i);
                }
            }
            // Group 2: Wallpaper Presets (3x2)
            let start_y = 154;
            let card_w = 148;
            let card_h = 78;
            let gap_x = 10;
            let gap_y = 8;
            for i in 0..WALLPAPER_NAMES.len() {
                let col = (i % 3) as i32;
                let row = (i / 3) as i32;
                let cx = content_x + col * (card_w + gap_x);
                let cy = start_y + row * (card_h + gap_y);
                if x >= cx && x <= cx + card_w && y >= cy && y <= cy + card_h {
                    return SettingsHit::Wallpaper(i);
                }
            }
            // Group 3: Custom Wallpapers
            let reset_x = 604;
            if (reset_x..=reset_x + 88).contains(&x) && (334..=358).contains(&y) {
                return SettingsHit::UseAurora;
            }
            let choose_x = 488;
            if (choose_x..=choose_x + 108).contains(&x) && (334..=358).contains(&y) {
                return SettingsHit::ChooseCustomWallpaper;
            }
            let chip_w = (content_w - 40) / 3;
            let chip_h = 26;
            for (i, (_, _, is_saved)) in custom_wps.iter().take(6).enumerate() {
                let col = (i % 3) as i32;
                let row = (i / 3) as i32;
                let cx = content_x + 12 + col * (chip_w + 8);
                let cy = 368 + row * (chip_h + 4);
                if *is_saved
                    && x >= cx + chip_w - 22
                    && x <= cx + chip_w - 2
                    && y >= cy + 3
                    && y <= cy + 23
                {
                    return SettingsHit::RemoveCustomWallpaper(i);
                }
                if x >= cx && x <= cx + chip_w && y >= cy && y <= cy + chip_h {
                    return SettingsHit::CustomWallpaper(i);
                }
            }
            // Group 4: Transparency & Reduce motion rows
            if (content_x..content_x + content_w).contains(&x) {
                if (438..482).contains(&y) {
                    return SettingsHit::Transparency;
                }
                if (482..526).contains(&y) {
                    return SettingsHit::ReduceMotion;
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
    scheme_pref: SchemePref,
    _transparency: bool,
    reduce_motion: bool,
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
    anim: SettingsAnim,
) {
    let w = SETTINGS_W as i32;
    let h = SETTINGS_H as i32;
    let phys_h = canvas.height as i32;
    let sb_w = scale_i32(SIDEBAR_W, scale);
    let is_light = accent.is_light();
    let scheme = if is_light { th::ColorScheme::Light } else { th::ColorScheme::Dark };
    let content_bg = if is_light { accent.bg_base } else { 0x18181B };
    let sidebar_bg = if is_light { accent.bg_sidebar } else { 0x1E1E21 };
    let card_bg = if is_light { accent.surface_elevated } else { 0x232327 };
    let seam_col = if is_light { accent.border_hairline } else { th::state_layer(sidebar_bg, 0xFFFFFF, 7) };
    let div_col = if is_light { 0x000000 } else { 0xFFFFFF };
    let div_alpha: u8 = if is_light { 20 } else { 18 };
    let card_rim_alpha: u8 = if is_light { 22 } else { 18 };

    // Simple flat split view: #1e1e21 sidebar | 1px hairline | #18181b content
    canvas.clear(content_bg);
    canvas.fill_rect(0, 0, sb_w, phys_h, sidebar_bg, 255);
    canvas.fill_rect((sb_w - 1).max(0), 0, 1, phys_h, seam_col, 255);

    let a_ico_px = scale_u32(46, scale);
    let mut sc = ScaledCanvas::new(canvas, scale);

    // Subtle horizontal section dividers inside sidebar
    sc.fill_rect(14, 151, SIDEBAR_W - 28, 1, div_col, div_alpha);
    sc.fill_rect(14, 195, SIDEBAR_W - 28, 1, div_col, div_alpha);

    // Quiet #2a2a2f 8px active sidebar item
    let ind_y = anim.sidebar_y.round().clamp(60.0, 210.0) as i32;
    let active_row_bg = if is_light { accent.surface_active } else { 0x2A2A2F };
    sc.fill_rounded_rect(10, ind_y, SIDEBAR_W - 20, 38, 8, active_row_bg, 255);

    draw_sidebar_tab(
        &mut sc,
        fonts,
        66,
        "Appearance",
        Symbol::Palette,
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
        tab == SettingsTab::About,
        hover == SettingsHit::TabAbout,
        accent,
    );

    let b_ico_px = scale_u32(14, scale);
    if let Some(ico) = icons.get("rustx-logo", b_ico_px) {
        sc.blit_rgba_scaled(18, h - 30, ico.width, ico.height, &ico.data);
    }
    sc.draw_text(fonts, "rustx-web", 38, h - 19, 11.0, accent.text_muted);

    let content_x = SIDEBAR_W + 24;
    let content_w = w - SIDEBAR_W - 48;
    let tab_dy = ((1.0 - anim.tab_fade.clamp(0.0, 1.0)) * 4.0).round() as i32;

    match tab {
        SettingsTab::Appearance => {
            // Centered seamless page title (matches Refs 1 & 2)
            let ptitle = "Appearance";
            let ptw = sc.measure_text_bold(fonts, ptitle, 15.0);
            sc.draw_text_bold(fonts, ptitle, content_x + (content_w - ptw) / 2, 22 + tab_dy, 15.0, accent.text_primary);

            // Group 1 label ABOVE flat #232327 10px card
            sc.draw_text_bold(fonts, "Style & Accent", content_x + 4, 50 + tab_dy, 12.0, accent.text_primary);
            sc.fill_rounded_rect(content_x, 60 + tab_dy, content_w, 84, 10, card_bg, 255);
            sc.stroke_rounded_rect(content_x, 60 + tab_dy, content_w, 84, 10, div_col, card_rim_alpha);
            sc.fill_rect(content_x + 1, 102 + tab_dy, content_w - 2, 1, div_col, div_alpha);

            // Row 0: Style — flat neutral segmented control (#2a2a2f track, #34343a active)
            sc.draw_text(fonts, "Style", content_x + 16, 85 + tab_dy, 12.5, accent.text_primary);
            let seg_track = if is_light { th::state_layer(card_bg, 0x000000, 8) } else { 0x2A2A2F };
            let seg_active = if is_light { accent.bg_base } else { 0x34343A };
            sc.fill_rounded_rect(500, 68 + tab_dy, 192, 26, 8, seg_track, 255);
            let style_opts = [
                (SchemePref::Dark, "Dark", 500),
                (SchemePref::Light, "Light", 564),
                (SchemePref::System, "System", 628),
            ];
            for (pref, label, bx) in style_opts {
                let is_sel = scheme_pref == pref;
                let is_hov = hover == SettingsHit::Scheme(pref);
                if is_sel {
                    sc.fill_rounded_rect(bx + 2, 70 + tab_dy, 60, 22, 6, seg_active, 255);
                } else if is_hov {
                    sc.fill_rounded_rect(bx + 2, 70 + tab_dy, 60, 22, 6, div_col, 16);
                }
                let lw = sc.measure_text_w(fonts, label, 11.5, is_sel);
                sc.draw_text_w(
                    fonts,
                    label,
                    bx + (64 - lw) / 2,
                    85 + tab_dy,
                    11.5,
                    if is_sel { accent.text_primary } else { accent.text_secondary },
                    is_sel,
                );
            }

            // Row 1: Accent Color (10 compact circular GNOME dots)
            sc.draw_text(fonts, "Accent", content_x + 16, ACCENT_CY + 4 + tab_dy, 12.5, accent.text_primary);
            let active_name = ACCENT_PRESETS.get(active_accent).map(|&(n, _)| n).unwrap_or("Auto");
            sc.draw_text(fonts, active_name, content_x + 66, ACCENT_CY + 4 + tab_dy, 11.0, accent.text_muted);

            for i in 0..ACCENT_COUNT {
                let (cx, cy) = accent_dot_center(i, content_x, content_w);
                let cy = cy + tab_dy;
                let pal = if i == 0 && active_accent == 0 {
                    accent
                } else {
                    th::AccentPalette::adwaita(scheme, i)
                };
                let sc_f = anim.accent_scales.get(i).copied().unwrap_or(1.0).clamp(0.94, 1.10);
                let r = ACCENT_DOT_R * sc_f;
                let is_sel = i == active_accent;
                let is_hov = hover == SettingsHit::Accent(i);
                if is_sel {
                    sc.stroke_ring_arc(cx, cy, r + 1.3, r + 2.6, false, false, accent.text_primary, 235);
                } else if is_hov {
                    sc.stroke_ring_arc(cx, cy, r + 1.0, r + 2.0, false, false, div_col, 60);
                }
                sc.fill_circle(cx, cy, r, pal.primary, 255);
                if i == 0 {
                    let aw = sc.measure_text_bold(fonts, "A", 9.5);
                    sc.draw_text_bold(fonts, "A", cx - aw / 2, cy + 3, 9.5, pal.on_primary);
                }
            }

            // Group 2: Wallpaper Presets (3x2 borderless tonal cards with Ref 2 radio buttons)
            let card_w = 148;
            let card_h = 78;
            let gap_x = 10;
            let gap_y = 8;
            let start_y = 154 + tab_dy;

            for i in 0..WALLPAPER_NAMES.len() {
                let col = (i % 3) as i32;
                let row = (i / 3) as i32;
                let cx = content_x + col * (card_w + gap_x);
                let cy = start_y + row * (card_h + gap_y);

                let is_active = custom_wp.is_none() && i == active_wp;
                let is_hover = hover == SettingsHit::Wallpaper(i);

                let tile_bg = if is_active || is_hover {
                    if is_light { accent.surface_active } else { 0x2A2A2F }
                } else {
                    card_bg
                };
                sc.fill_rounded_rect(cx, cy, card_w, card_h, 10, tile_bg, 255);
                if is_active {
                    sc.stroke_rounded_rect(cx, cy, card_w, card_h, 10, accent.primary, 220);
                } else {
                    sc.stroke_rounded_rect(cx, cy, card_w, card_h, 10, div_col, card_rim_alpha);
                }
                sc.blit_canvas_rounded_scaled(cx + 4, cy + 4, 8, &thumbs.thumbs[i]);

                // Ref 2 radio indicator bottom-left beside label
                draw_radio(&mut sc, cx + 14, cy + 68, is_active, accent);

                let label = WALLPAPER_NAMES[i];
                sc.draw_text_w(
                    fonts,
                    label,
                    cx + 26,
                    cy + 72,
                    10.5,
                    if is_active { accent.text_primary } else { accent.text_secondary },
                    is_active,
                );
            }

            // Group 3: Custom Image Wallpapers (flat #232327 10px card)
            sc.fill_rounded_rect(content_x, 328 + tab_dy, content_w, 100, 10, card_bg, 255);
            sc.stroke_rounded_rect(content_x, 328 + tab_dy, content_w, 100, 10, div_col, card_rim_alpha);
            sc.draw_text_bold(fonts, "Custom Wallpapers", content_x + 16, 351 + tab_dy, 12.5, accent.text_primary);
            sc.fill_rect(content_x + 1, 364 + tab_dy, content_w - 2, 1, div_col, div_alpha);

            let reset_x = 604;
            let choose_x = 488;
            draw_primary_btn(
                &mut sc,
                fonts,
                choose_x,
                334 + tab_dy,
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
                    334 + tab_dy,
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
                    334 + tab_dy,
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
                    398 + tab_dy,
                    11.0,
                    accent.text_muted,
                );
            } else {
                let chip_w = (content_w - 40) / 3;
                let chip_h = 26;
                for (i, (cname, cpath, is_saved)) in custom_wps.iter().take(6).enumerate() {
                    let col = (i % 3) as i32;
                    let row = (i / 3) as i32;
                    let cx = content_x + 12 + col * (chip_w + 8);
                    let cy = 368 + row * (chip_h + 4) + tab_dy;
                    let is_act = custom_wp == Some(cpath.as_str());
                    let is_rm_hov = hover == SettingsHit::RemoveCustomWallpaper(i);
                    let is_hov = hover == SettingsHit::CustomWallpaper(i) || is_rm_hov;
                    let bg = if is_act || is_hov {
                        if is_light { accent.surface_active } else { 0x34343A }
                    } else if is_light {
                        accent.bg_sidebar
                    } else {
                        0x2A2A2F
                    };
                    sc.fill_rounded_rect(cx, cy, chip_w, chip_h, 6, bg, 255);
                    if is_act {
                        draw_radio(&mut sc, cx + 11, cy + 13, true, accent);
                    }
                    let text_max = chip_w - if is_act { 25 } else { 15 } - if *is_saved { 22 } else { 4 };
                    let disp = sc.truncate_text(fonts, cname, 11.0, text_max.max(40));
                    sc.draw_text_w(
                        fonts,
                        &disp,
                        cx + if is_act { 22 } else { 11 },
                        cy + 17,
                        11.0,
                        if is_act { accent.text_primary } else { accent.text_secondary },
                        is_act,
                    );
                    if *is_saved {
                        let rx = cx + chip_w - 22;
                        let ry = cy + 3;
                        if is_rm_hov {
                            sc.fill_circle(rx + 10, ry + 10, 9.0, 0x34343A, 255);
                        }
                        draw_symbol(&mut sc, Symbol::Close, rx + 10, ry + 10, 11, if is_rm_hov { accent.text_primary } else { accent.text_muted });
                    }
                }
            }

            // Group 4: Desktop transparency & Reduce motion (flat #232327 10px card)
            sc.fill_rounded_rect(content_x, 438 + tab_dy, content_w, 88, 10, card_bg, 255);
            sc.stroke_rounded_rect(content_x, 438 + tab_dy, content_w, 88, 10, div_col, card_rim_alpha);
            let transp_hov = hover == SettingsHit::Transparency;
            if transp_hov {
                sc.fill_rounded_rect(content_x + 1, 439 + tab_dy, content_w - 2, 43, 9, div_col, 12);
            }
            sc.fill_rect(content_x + 1, 482 + tab_dy, content_w - 2, 1, div_col, div_alpha);
            sc.draw_text(fonts, "Desktop transparency", content_x + 16, 464 + tab_dy, 12.5, accent.text_primary);
            draw_adw_switch(
                &mut sc,
                content_x + content_w - 16 - SWITCH_W,
                447 + tab_dy,
                anim.switch_transparency,
                accent,
            );

            let reduce_hov = hover == SettingsHit::ReduceMotion;
            if reduce_hov {
                sc.fill_rounded_rect(content_x + 1, 483 + tab_dy, content_w - 2, 42, 9, div_col, 12);
            }
            sc.draw_text(fonts, "Reduce motion", content_x + 16, 508 + tab_dy, 12.5, accent.text_primary);
            let _ = reduce_motion;
            draw_adw_switch(
                &mut sc,
                content_x + content_w - 16 - SWITCH_W,
                491 + tab_dy,
                anim.switch_reduce_motion,
                accent,
            );
        }
        SettingsTab::Display => {
            // Centered seamless page title (matches Refs 1 & 2)
            let ptitle = "Displays";
            let ptw = sc.measure_text_bold(fonts, ptitle, 15.0);
            sc.draw_text_bold(fonts, ptitle, content_x + (content_w - ptw) / 2, 22 + tab_dy, 15.0, accent.text_primary);

            let pct_now = (active_scale * 100.0).round() as u32;
            let status_txt = format!("{}×{} · {}%", cur_res.0, cur_res.1, pct_now);
            let sw_txt = sc.measure_text(fonts, &status_txt, 11.0) + 20;
            let pill_x = content_x + content_w - sw_txt;
            sc.fill_rounded_rect(pill_x, 46 + tab_dy, sw_txt, 22, 11, card_bg, 255);
            sc.draw_text(fonts, &status_txt, pill_x + 10, 61 + tab_dy, 11.0, accent.text_secondary);

            // Bold small group header ABOVE borderless #303034 card
            sc.draw_text_bold(fonts, "Scale", content_x + 4, 64 + tab_dy, 12.5, accent.text_primary);
            let sl_x = SLIDER_X;
            let sl_w = SLIDER_W;

            sc.fill_rounded_rect(content_x, 78 + tab_dy, content_w, 120, 10, card_bg, 255);
            sc.stroke_rounded_rect(content_x, 78 + tab_dy, content_w, 120, 10, div_col, card_rim_alpha);
            sc.draw_text(fonts, "Display Scale", content_x + 16, 108 + tab_dy, 13.5, accent.text_primary);
            let prev_pct = (scale_preview * 100.0).round() as u32;
            let prev_dpi = (96.0 * scale_preview).round() as u32;
            let live_lbl = format!("{}% · {} DPI", prev_pct, prev_dpi);
            let lw = sc.measure_text(fonts, &live_lbl, 12.0);
            sc.draw_text(fonts, &live_lbl, content_x + content_w - 16 - lw, 108 + tab_dy, 12.0, accent.text_secondary);
            let fraction = ((scale_preview - SCALE_MIN) / (SCALE_MAX - SCALE_MIN)).clamp(0.0, 1.0);
            let cy = SCALE_SLIDER_Y + tab_dy;
            draw_adw_slider(&mut sc, sl_x, cy, sl_w, fraction, anim.slider_knob_r, hover == SettingsHit::ScaleSlider, accent);
            // Tick marks + muted labels (Ref 2 Pointer Speed style)
            for frac in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
                let tx = sl_x + 9 + ((sl_w - 18) as f32 * frac).round() as i32;
                sc.fill_rect(tx, cy + 12, 1, 5, div_col, 60);
            }
            sc.draw_text(fonts, "Low", sl_x + 2, 184 + tab_dy, 10.5, accent.text_muted);
            let hw = sc.measure_text(fonts, "High", 10.5);
            sc.draw_text(fonts, "High", sl_x + sl_w - hw - 2, 184 + tab_dy, 10.5, accent.text_muted);
            let mw = sc.measure_text(fonts, "Applies live on release", 10.5);
            sc.draw_text(fonts, "Applies live on release", sl_x + (sl_w - mw) / 2, 184 + tab_dy, 10.5, accent.text_muted);

            // Ref 1 Info banner card (borderless #303034 + white circled `i` icon left)
            sc.draw_text_bold(fonts, "Resolution", content_x + 4, 212 + tab_dy, 12.5, accent.text_primary);
            sc.fill_rounded_rect(content_x, 224 + tab_dy, content_w, 64, 10, card_bg, 255);
            sc.stroke_rounded_rect(content_x, 224 + tab_dy, content_w, 64, 10, div_col, card_rim_alpha);
            draw_symbol(&mut sc, Symbol::Info, content_x + 28, 256 + tab_dy, 20, accent.text_primary);
            sc.draw_text(
                fonts,
                &format!(
                    "Auto-fit resolution is active. Matched automatically to your browser ({}×{}).",
                    cur_res.0, cur_res.1
                ),
                content_x + 48,
                260 + tab_dy,
                12.0,
                accent.text_secondary,
            );
        }
        SettingsTab::Keyboard => {
            // Centered seamless page title (matches Refs 1 & 2)
            let ptitle = "Keyboard";
            let ptw = sc.measure_text_bold(fonts, ptitle, 15.0);
            sc.draw_text_bold(fonts, ptitle, content_x + (content_w - ptw) / 2, 22 + tab_dy, 15.0, accent.text_primary);

            sc.draw_text_bold(fonts, "Input Sources", content_x + 4, 48 + tab_dy, 12.5, accent.text_primary);
            let avail = available_keyboard_additions(kbd_layouts);
            let add_btn_x = content_x + content_w - 130;
            if kbd_layouts.len() < MAX_LAYOUTS {
                draw_primary_btn(
                    &mut sc, fonts, add_btn_x, 26 + tab_dy, 130, 28,
                    if kbd_add_open { "Close Menu" } else { "+ Add Language" },
                    hover == SettingsHit::AddKeyboardBtn, accent,
                );
            } else {
                sc.draw_text(fonts, "Layout limit reached", add_btn_x, 43 + tab_dy, 12.0, accent.text_muted);
            }

            let row_h = keyboard_row_height(kbd_layouts.len());
            let total_list_h = kbd_layouts.len() as i32 * row_h;
            sc.fill_rounded_rect(content_x, KEYBOARD_ROW_Y + tab_dy, content_w, total_list_h, 10, card_bg, 255);
            sc.stroke_rounded_rect(content_x, KEYBOARD_ROW_Y + tab_dy, content_w, total_list_h, 10, div_col, card_rim_alpha);
            for (i, code) in kbd_layouts.iter().enumerate() {
                let ry = KEYBOARD_ROW_Y + (i as i32) * (row_h + SEGMENT_GAP) + tab_dy;
                let cy = ry + row_h / 2;
                let is_active = active_kbd.eq_ignore_ascii_case(code);
                let is_row_hov = hover == SettingsHit::SelectKeyboard(i);
                let is_sp_hov = hover == SettingsHit::SetPrimaryKeyboard(i);
                let is_rm_hov = hover == SettingsHit::RemoveKeyboard(i);

                if is_row_hov || is_sp_hov || is_rm_hov {
                    sc.fill_rounded_rect(content_x, ry, content_w, row_h, adwaita::RADIUS_MD, div_col, 14);
                }
                if i > 0 {
                    sc.fill_rect(content_x, ry, content_w, 1, div_col, div_alpha);
                }

                // Radio indicator (Ref 2 style)
                draw_radio(&mut sc, content_x + 20, cy, is_active, accent);

                // Code badge
                let bx = content_x + 36;
                let by = cy - 12;
                sc.fill_rounded_rect(bx, by, 38, 24, adwaita::RADIUS_XS, if is_light { accent.bg_sidebar } else { 0x2A2A2F }, 255);
                let short = keyboard_short_code(code);
                let sw_t = sc.measure_text_bold(fonts, &short, 11.0);
                sc.draw_text_bold(fonts, &short, bx + (38 - sw_t) / 2, by + 16, 11.0, accent.text_primary);

                let label = keyboard_layout_label(code);
                sc.draw_text_w(
                    fonts,
                    label,
                    content_x + 86,
                    cy + 4,
                    12.5,
                    accent.text_primary,
                    is_active,
                );

                let can_remove = kbd_layouts.len() > 1;
                if i == 0 {
                    let px = content_x + content_w - if can_remove { 112 } else { 84 };
                    sc.fill_rounded_rect(px, cy - 11, 70, 22, 6, if is_light { accent.surface_active } else { 0x34343A }, 255);
                    let pw_t = sc.measure_text_bold(fonts, "Primary", 10.5);
                    sc.draw_text_bold(fonts, "Primary", px + (70 - pw_t) / 2, cy + 4, 10.5, accent.text_primary);
                } else {
                    let sp_x = content_x + content_w - if can_remove { 126 } else { 98 };
                    draw_btn(&mut sc, fonts, sp_x, cy - 11, 84, 22, "Set Primary", is_sp_hov, false, accent);
                }

                if can_remove {
                    let rx = content_x + content_w - 34;
                    let ry_b = cy - 12;
                    if is_rm_hov {
                        sc.fill_circle(rx + 12, ry_b + 12, 11.0, 0x34343A, 255);
                    }
                    draw_symbol(&mut sc, Symbol::Close, rx + 12, ry_b + 12, 13, if is_rm_hov { accent.text_primary } else { accent.text_secondary });
                }
            }

            if kbd_add_open {
                let (px, py, pw, ph) = kbd_add_popover_rect(content_x, content_w);
                let py = py + tab_dy;
                sc.fill_rounded_rect(px, py, pw, ph, 10, if is_light { accent.bg_header } else { 0x232327 }, 255);
                sc.stroke_rounded_rect(px, py, pw, ph, 10, div_col, 20);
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
                            sc.fill_rounded_rect(px + 6, ry, pw - 20, KBD_ADD_ROW_H - 2, adwaita::RADIUS_SM, div_col, 26);
                        }
                        let scode = keyboard_short_code(code);
                        sc.draw_text_bold(fonts, &scode, px + 14, ry + 19, 11.0, accent.text_secondary);
                        let disp = sc.truncate_text(fonts, lbl, 12.0, pw - 74);
                        sc.draw_text(fonts, &disp, px + 50, ry + 19, 12.0, accent.text_primary);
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
            let card = if update_ready { accent.tertiary_bg } else { card_bg };
            let heading = if update_ready { accent.tertiary_fg } else { accent.text_primary };
            sc.fill_rounded_rect(content_x, 24 + tab_dy, content_w, 78, 10, card, 255);
            sc.stroke_rounded_rect(content_x, 24 + tab_dy, content_w, 78, 10, div_col, card_rim_alpha);
            if let Some(ico) = icons.get("rustx-logo", a_ico_px) {
                sc.blit_rgba_scaled(content_x + 17, 40 + tab_dy, ico.width, ico.height, &ico.data);
            } else {
                sc.fill_rounded_rect(content_x + 16, 39 + tab_dy, 48, 48, 10, accent.primary, 255);
                sc.draw_text_bold(fonts, "RX", content_x + 27, 69 + tab_dy, 18.5, accent.on_primary);
            }
            let bx = content_x + content_w - 128;
            let available = bx - (content_x + 78) - 12;
            let hostname = sc.truncate_text_bold(fonts, &sys.hostname, 20.0, available);
            sc.draw_text_bold(fonts, &hostname, content_x + 78, 57 + tab_dy, 20.0, heading);
            let sub = if update_status.is_empty() {
                "rustx-web"
            } else {
                update_status
            };
            let sub = sc.truncate_text(fonts, sub, 11.0, available);
            sc.draw_text(
                fonts,
                &sub,
                content_x + 78,
                77 + tab_dy,
                11.0,
                if update_ready { heading } else { accent.text_secondary },
            );

            let btn_hov = hover == SettingsHit::AboutUpdateBtn;
            let ulabel = if update_ready { "Update RustX" } else { "Check Updates" };
            if let Some(elapsed) = update_elapsed {
                if update_ready {
                    // The legacy updater provides no byte count; show an Adwaita indeterminate bar.
                    let track_w = 114;
                    let pill_w = 40;
                    let t = (elapsed * 1.4).sin() * 0.5 + 0.5;
                    let start = bx + (t * (track_w - pill_w) as f32).round() as i32;
                    draw_progress_bar(&mut sc, bx, 63 + tab_dy, track_w, 0.0, accent);
                    sc.fill_rounded_rect(start, 61 + tab_dy, pill_w, 4, 2, accent.primary, 255);
                } else {
                    draw_spinner(&mut sc, bx + 57, 63 + tab_dy, 11.0, elapsed * 5.0, accent);
                }
            } else if update_ready {
                let fill = accent.tertiary;
                let on_fill = accent.on_tertiary;
                let bg = if btn_hov { th::state_layer(fill, on_fill, 8) } else { fill };
                sc.fill_rounded_rect(bx, 49 + tab_dy, 114, 28, 14, bg, 255);
                let ulw = sc.measure_text_bold(fonts, ulabel, 11.0);
                sc.draw_text_bold(fonts, ulabel, bx + (114 - ulw) / 2, 67 + tab_dy, 11.0, on_fill);
            } else {
                draw_primary_btn(&mut sc, fonts, bx, 49 + tab_dy, 114, 28, ulabel, btn_hov, accent);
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

            let list_y = 24 + 78 + GROUP_GAP + tab_dy;
            let row_h = 54;
            let list_h = rows.len() as i32 * row_h;
            sc.fill_rounded_rect(content_x, list_y, content_w, list_h, 10, card_bg, 255);
            sc.stroke_rounded_rect(content_x, list_y, content_w, list_h, 10, div_col, card_rim_alpha);

            for (idx, (k, v)) in rows.iter().enumerate() {
                let ry = list_y + (idx as i32) * (row_h + SEGMENT_GAP);
                if idx > 0 {
                    sc.fill_rect(content_x, ry, content_w, 1, div_col, div_alpha);
                }
                sc.draw_text(fonts, k, content_x + 16, ry + 32, 12.5, accent.text_secondary);
                let value = sc.truncate_text_bold(fonts, v, 12.5, content_w - 132);
                let vw = sc.measure_text_bold(fonts, &value, 12.5);
                sc.draw_text_bold(fonts, &value, content_x + content_w - vw - 16, ry + 32, 12.5, accent.text_primary);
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
    active: bool,
    hovered: bool,
    accent: AccentPalette,
) {
    let is_light = accent.is_light();
    let tint = if is_light { 0x000000 } else { 0xFFFFFF };
    if !active && hovered {
        sc.fill_rounded_rect(10, y, SIDEBAR_W - 20, 38, adwaita::RADIUS_SM, tint, 14);
    }
    let fg = if active { accent.text_primary } else { accent.text_secondary };
    draw_symbol(sc, symbol, 28, y + 19, 16, fg);
    sc.draw_text_w(
        fonts,
        label,
        48,
        y + 24,
        13.0,
        fg,
        active,
    );
}

fn draw_adw_switch(sc: &mut ScaledCanvas, x: i32, y: i32, t: f32, accent: AccentPalette) {
    let t = t.clamp(0.0, 1.0);
    let sw_w = 42;
    let sw_h = 24;
    let off_col = if accent.is_light() { 0xD4D4D8 } else { 0x34343A };
    let on_col = accent.primary;
    let track = th::state_layer(off_col, on_col, (t * 100.0).round() as u32);
    let sx = x + (SWITCH_W - sw_w);
    let sy = y + (SWITCH_H - sw_h) / 2;
    sc.fill_rounded_rect(sx, sy, sw_w, sw_h, sw_h / 2, track, 255);
    let knob_x = sx + 12 + (t * (sw_w - 24) as f32).round() as i32;
    let knob_y = sy + sw_h / 2;
    sc.fill_circle(knob_x, knob_y, 9.0, 0xFFFFFF, 255);
}

#[allow(clippy::too_many_arguments)]
fn draw_adw_slider(
    sc: &mut ScaledCanvas,
    x: i32,
    cy: i32,
    w: i32,
    frac: f32,
    knob_r: f32,
    _hover: bool,
    accent: AccentPalette,
) {
    let frac = frac.clamp(0.0, 1.0);
    let pad = 6;
    let usable = (w - pad * 2).max(0);
    let fill_w = (usable as f32 * frac).round() as i32;
    let track_bg = if accent.is_light() { 0xD4D4D8 } else { 0x34343A };
    sc.fill_rounded_rect(x, cy - 1, w, 3, 2, track_bg, 255);
    if fill_w > 0 {
        sc.fill_rounded_rect(x, cy - 1, pad + fill_w, 3, 2, accent.primary, 255);
    }
    let kx = x + pad + fill_w;
    let r = knob_r.clamp(6.0, 7.5);
    let knob_col = if accent.is_light() { 0xFFFFFF } else { 0xF4F4F5 };
    sc.fill_circle(kx, cy, r, knob_col, 255);
}

fn draw_radio(sc: &mut ScaledCanvas, cx: i32, cy: i32, selected: bool, accent: AccentPalette) {
    if selected {
        sc.fill_circle(cx, cy, 7.0, accent.primary, 255);
        sc.fill_circle(cx, cy, 2.8, 0xFFFFFF, 255);
    } else {
        let ring = if accent.is_light() { 0x8A8A8E } else { 0x71717A };
        sc.stroke_ring_arc(cx, cy, 5.8, 7.0, false, false, ring, 255);
    }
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

    #[test]
    fn scheme_pref_and_reduce_motion_roundtrip() {
        assert_eq!(SchemePref::parse("dark"), Some(SchemePref::Dark));
        assert_eq!(SchemePref::parse("LIGHT"), Some(SchemePref::Light));
        assert_eq!(SchemePref::parse(" system "), Some(SchemePref::System));
        assert_eq!(SchemePref::parse("invalid"), None);
        assert_eq!(SchemePref::Light.resolve(), th::ColorScheme::Light);
        assert_eq!(SchemePref::Dark.resolve(), th::ColorScheme::Dark);
        assert_eq!(SchemePref::System.resolve_with_system(false), th::ColorScheme::Dark);
        assert_eq!(SchemePref::System.resolve_with_system(true), th::ColorScheme::Light);

        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("rustx_settings_scheme_test_{}", nanos));
        fs::create_dir_all(&dir).unwrap();
        let conf = dir.join("settings.conf");
        fs::write(&conf, "THEME_SCHEME=light\nREDUCE_MOTION=1\n").unwrap();
        let loaded = load_shell_settings_from(&conf);
        assert_eq!(loaded.scheme, SchemePref::Light);
        assert!(loaded.reduce_motion);

        save_shell_settings_to(&conf, &loaded);
        let reloaded = load_shell_settings_from(&conf);
        assert_eq!(reloaded.scheme, SchemePref::Light);
        assert!(reloaded.reduce_motion);

        // Persisted reduce_motion=0 stays false on load even if RUSTX_REDUCE_MOTION is set
        // (runtime env override is applied separately in main.rs so saves never clobber settings.conf).
        assert!(parse_env_reduce_motion("1"));
        assert!(parse_env_reduce_motion(" true "));
        assert!(parse_env_reduce_motion("ON"));
        assert!(!parse_env_reduce_motion("0"));
        assert!(!parse_env_reduce_motion("false"));
        fs::write(&conf, "THEME_SCHEME=dark\nREDUCE_MOTION=0\n").unwrap();
        let loaded_off = load_shell_settings_from(&conf);
        assert!(!loaded_off.reduce_motion);
        save_shell_settings_to(&conf, &loaded_off);
        let saved_text = fs::read_to_string(&conf).unwrap();
        assert!(saved_text.contains("REDUCE_MOTION=0\n"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn accent_dots_fit_inside_card_without_overlap() {
        let content_x = SIDEBAR_W + 24;
        let content_w = SETTINGS_W as i32 - SIDEBAR_W - 48;
        let mut prev_right = content_x + 150;
        for i in 0..ACCENT_COUNT {
            let (ax, ay, aw, ah) = accent_swatch_rect(i, content_x, content_w);
            assert!(ax >= prev_right, "accent dot {i} overlapped left bound");
            assert!(ax + aw <= content_x + content_w - 16, "accent dot {i} overflowed right");
            assert!(ay >= ACCENT_ROW_Y && ay + ah <= ACCENT_ROW_Y + ACCENT_ROW_H);
            assert_eq!(
                hit_test(SettingsTab::Appearance, ax + aw / 2, ay + ah / 2, 1.0, &[], &[], false, 0),
                SettingsHit::Accent(i)
            );
            prev_right = ax + aw;
        }
        assert_eq!(
            hit_test(SettingsTab::Appearance, 520, 80, 1.0, &[], &[], false, 0),
            SettingsHit::Scheme(SchemePref::Dark)
        );
        assert_eq!(
            hit_test(SettingsTab::Appearance, 590, 80, 1.0, &[], &[], false, 0),
            SettingsHit::Scheme(SchemePref::Light)
        );
        assert_eq!(
            hit_test(SettingsTab::Appearance, 660, 80, 1.0, &[], &[], false, 0),
            SettingsHit::Scheme(SchemePref::System)
        );
        assert_eq!(
            hit_test(SettingsTab::Appearance, 300, 460, 1.0, &[], &[], false, 0),
            SettingsHit::Transparency
        );
        assert_eq!(
            hit_test(SettingsTab::Appearance, 300, 504, 1.0, &[], &[], false, 0),
            SettingsHit::ReduceMotion
        );
    }
}
