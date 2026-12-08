use crate::apps::IconCache;
use rustx_common::gfx::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
use rustx_common::theme::{self as th, ACCENTS};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const SETTINGS_W: u32 = 732;
pub const SETTINGS_H: u32 = 516;
pub const SIDEBAR_W: i32 = 198;

pub const WALLPAPER_NAMES: [&str; 6] = [
    "Aurora Cobalt",
    "Nebula Violet",
    "Emerald Aurora",
    "Ember Dusk",
    "Carbon Obsidian",
    "Arctic Frost",
];

pub const SCALE_PRESETS: [f32; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];

pub const RESOLUTION_PRESETS: [(u32, u32, &str); 6] = [
    (1280, 720, "HD 720p"),
    (1366, 768, "Laptop HD"),
    (1600, 900, "HD+ 900p"),
    (1920, 1080, "Full HD"),
    (2560, 1440, "QHD 1440p"),
    (3840, 2160, "4K UHD"),
];

pub const KEYBOARD_LAYOUTS: [(&str, &str); 12] = [
    ("us", "English (US)"),
    ("gb", "English (UK)"),
    ("de", "German"),
    ("fr", "French"),
    ("es", "Spanish"),
    ("it", "Italian"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("br", "Portuguese (BR)"),
    ("se", "Swedish"),
    ("ua", "Ukrainian"),
    ("ru", "Russian"),
];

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
    pub scale: f32,
    pub keyboard_layout: String,
    pub accent: usize,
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
        if let Ok(cfg) = fs::read_to_string(&cfg_path) {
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
    let mut cfg = ShellSettings {
        wallpaper: 0,
        custom_wallpaper: None,
        scale: 1.0,
        keyboard_layout: "us".to_string(),
        accent: 0,
    };
    if let Ok(content) = fs::read_to_string(config_path()) {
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
                if !trimmed.is_empty() && Path::new(trimmed).is_file() {
                    cfg.custom_wallpaper = Some(trimmed.to_string());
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
            } else if let Some(v) = line.strip_prefix("ACCENT=") {
                if let Ok(idx) = v.trim().parse::<usize>() {
                    if idx < ACCENTS.len() {
                        cfg.accent = idx;
                    }
                }
            }
        }
    }
    cfg
}

pub fn save_shell_settings(cfg: &ShellSettings) {
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let scale = cfg.scale.clamp(1.0, 2.0);
    let accent = if cfg.accent < ACCENTS.len() { cfg.accent } else { 0 };
    let mut text = format!(
        "WALLPAPER={}\nSCALE={:.2}\nKEYBOARD_LAYOUT={}\nACCENT={}\n",
        cfg.wallpaper, scale, cfg.keyboard_layout, accent
    );
    if let Some(custom) = &cfg.custom_wallpaper {
        text.push_str(&format!("CUSTOM_WALLPAPER={}\n", custom));
    }
    let _ = fs::write(path, text);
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
            if !matches!(ext.as_str(), "png" | "jpg" | "jpeg") {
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

pub fn has_live_xrandr() -> bool {
    rustx_common::xrandr::has_live_xrandr(None)
}

/// Saves RESOLUTION and applies live via XRandR (`Ok(true)`) or schedules session restart (`Ok(false)`).
pub fn apply_display_resolution(w: u32, h: u32) -> Result<bool, String> {
    let cfg_path = std::env::var("RUSTX_CONFIG")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/etc/rustx-web/config.conf".to_string());
    let res_line = format!("RESOLUTION=\"{}x{}\"", w, h);

    let existing = fs::read_to_string(&cfg_path).unwrap_or_else(|_| {
        "# rustx-web configuration\nDESKTOP=\"rustx-shell\"\nDISPLAY_NUM=\":0\"\nHTTP_PORT=8080\nFPS_TARGET=60\nJPEG_QUALITY=78\n".to_string()
    });

    let mut lines: Vec<String> = Vec::new();
    let mut replaced = false;
    for line in existing.lines() {
        if line.trim_start().starts_with("RESOLUTION=") {
            lines.push(res_line.clone());
            replaced = true;
        } else {
            lines.push(line.to_string());
        }
    }
    if !replaced {
        lines.push(res_line);
    }
    let mut new_content = lines.join("\n");
    new_content.push('\n');

    if fs::write(&cfg_path, &new_content).is_err() {
        let mut child = Command::new("sudo")
            .args(["-n", "sh", "-c", "mkdir -p /etc/rustx-web && cat > /etc/rustx-web/config.conf"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Failed to launch sudo: {}", e))?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(new_content.as_bytes())
                .map_err(|e| format!("Failed writing config: {}", e))?;
        }
        let status = child.wait().map_err(|e| format!("sudo failed: {}", e))?;
        if !status.success() {
            return Err("Need sudo permission to update /etc/rustx-web/config.conf".to_string());
        }
    }

    if has_live_xrandr() && rustx_common::xrandr::apply_mode(None, w, h).is_ok() {
        return Ok(true);
    }

    Command::new("sh")
        .arg("-c")
        .arg("sleep 0.25 && (systemctl --no-block restart rustx-web 2>/dev/null || sudo -n systemctl --no-block restart rustx-web 2>/dev/null || rc-service rustx-web restart 2>/dev/null || sudo -n rc-service rustx-web restart 2>/dev/null)")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to schedule service restart: {}", e))?;

    Ok(false)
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
    Accent(usize),
    Wallpaper(usize),
    UseAurora,
    CustomWallpaper(usize),
    Scale(usize),
    Resolution(usize),
    ApplyResolution,
    KeyboardLayout(usize),
    AboutUpdateBtn,
}

fn accent_swatch_rect(idx: usize, content_x: i32, content_w: i32) -> (i32, i32, i32, i32) {
    let sw_w = 68;
    let sw_h = 28;
    let gap = 6;
    let total_w = (ACCENTS.len() as i32) * sw_w + (ACCENTS.len() as i32 - 1) * gap;
    let x0 = content_x + content_w - 12 - total_w;
    (x0 + (idx as i32) * (sw_w + gap), 78, sw_w, sw_h)
}

pub fn hit_test(
    tab: SettingsTab,
    phys_x: i32,
    phys_y: i32,
    scale: f32,
    custom_wp_count: usize,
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
            for i in 0..ACCENTS.len() {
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

            // Custom wallpaper section
            let reset_x = content_x + content_w - 14 - 88;
            if x >= reset_x && x <= reset_x + 88 && y >= 370 && y <= 392 {
                return SettingsHit::UseAurora;
            }
            let chip_w = (content_w - 40) / 3;
            let chip_h = 34;
            for i in 0..custom_wp_count.min(6) {
                let col = (i % 3) as i32;
                let row = (i / 3) as i32;
                let cx = content_x + 12 + col * (chip_w + 8);
                let cy = 404 + row * (chip_h + 8);
                if x >= cx && x <= cx + chip_w && y >= cy && y <= cy + chip_h {
                    return SettingsHit::CustomWallpaper(i);
                }
            }
        }
        SettingsTab::Display => {
            let sx0 = content_x + 14;
            let sy0 = 118;
            let btn_w = 85;
            let btn_h = 58;
            let btn_gap = 8;
            for i in 0..SCALE_PRESETS.len() {
                let bx = sx0 + (i as i32) * (btn_w + btn_gap);
                if x >= bx && x <= bx + btn_w && y >= sy0 && y <= sy0 + btn_h {
                    return SettingsHit::Scale(i);
                }
            }

            let rx0 = content_x + 14;
            let ry0 = 248;
            let card_w = 146;
            let card_h = 58;
            let gap_x = 10;
            let gap_y = 10;
            for i in 0..RESOLUTION_PRESETS.len() {
                let col = (i % 3) as i32;
                let row = (i / 3) as i32;
                let cx = rx0 + col * (card_w + gap_x);
                let cy = ry0 + row * (card_h + gap_y);
                if x >= cx && x <= cx + card_w && y >= cy && y <= cy + card_h {
                    return SettingsHit::Resolution(i);
                }
            }

            let bx = content_x + content_w - 14 - 144;
            let by = 412;
            if x >= bx && x <= bx + 144 && y >= by && y <= by + 32 {
                return SettingsHit::ApplyResolution;
            }
        }
        SettingsTab::Keyboard => {
            let card_w = 112;
            let card_h = 96;
            let gap = 12;
            let start_y = 88;
            for i in 0..KEYBOARD_LAYOUTS.len() {
                let col = (i % 4) as i32;
                let row = (i / 4) as i32;
                let cx = content_x + col * (card_w + gap);
                let cy = start_y + row * (card_h + gap);
                if x >= cx && x <= cx + card_w && y >= cy && y <= cy + card_h {
                    return SettingsHit::KeyboardLayout(i);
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
    custom_wp: Option<&str>,
    custom_wps: &[(String, String)],
    scale: f32,
    active_scale: f32,
    cur_res: (u32, u32),
    selected_res: (u32, u32),
    applying_res: bool,
    live_randr: bool,
    active_kbd: &str,
    update_status: &str,
    update_ready: bool,
    status_err: Option<&str>,
    hover: SettingsHit,
    sys: &SystemInfo,
) {
    let w = SETTINGS_W as i32;
    let h = SETTINGS_H as i32;
    let phys_h = canvas.height as i32;
    let sb_w = scale_i32(SIDEBAR_W, scale);
    let accent = th::accent_by_idx(active_accent);

    canvas.clear(th::BG_BASE);
    canvas.fill_rect(0, 0, sb_w, phys_h, th::BG_SIDEBAR, 255);
    canvas.fill_rect(sb_w, 0, 1, phys_h, th::BORDER_HAIRLINE, 255);

    let h_ico_px = scale_u32(28, scale);
    let t_ico_px = scale_u32(16, scale);
    let a_ico_px = scale_u32(46, scale);
    let mut sc = ScaledCanvas::new(canvas, scale);

    if let Some(ico) = icons.get("preferences-system", h_ico_px) {
        sc.blit_rgba_scaled(16, 18, ico.width, ico.height, &ico.data);
    } else {
        sc.fill_vgradient_rounded_rect(16, 18, 28, 28, 8, accent.primary, accent.dark, 255);
        sc.draw_text_bold(fonts, "RX", 21, 37, 12.0, 0xFFFFFF);
    }
    sc.draw_text_bold(fonts, "Settings", 52, 38, 16.0, th::TEXT_PRIMARY);
    sc.fill_rect(14, 55, SIDEBAR_W - 28, 1, th::BORDER_HAIRLINE, 255);

    draw_sidebar_tab(
        &mut sc,
        fonts,
        icons,
        t_ico_px,
        66,
        "Appearance",
        "sys-appearance",
        tab == SettingsTab::Appearance,
        hover == SettingsHit::TabAppearance,
        accent,
    );
    draw_sidebar_tab(
        &mut sc,
        fonts,
        icons,
        t_ico_px,
        110,
        "Display",
        "sys-display",
        tab == SettingsTab::Display,
        hover == SettingsHit::TabDisplay,
        accent,
    );
    draw_sidebar_tab(
        &mut sc,
        fonts,
        icons,
        t_ico_px,
        154,
        "Keyboard",
        "cat-system",
        tab == SettingsTab::Keyboard,
        hover == SettingsHit::TabKeyboard,
        accent,
    );
    draw_sidebar_tab(
        &mut sc,
        fonts,
        icons,
        t_ico_px,
        198,
        "About System",
        "sys-about",
        tab == SettingsTab::About,
        hover == SettingsHit::TabAbout,
        accent,
    );

    sc.fill_rounded_rect(16, h - 38, 106, 22, 11, th::SURFACE, 255);
    sc.stroke_rounded_rect(16, h - 38, 106, 22, 11, th::BORDER_HAIRLINE, 200);
    sc.fill_circle(27, h - 27, 2.8, th::SUCCESS, 255);
    sc.draw_text(fonts, "rustx-web 1.0", 35, h - 23, 11.0, th::TEXT_SECONDARY);

    let content_x = SIDEBAR_W + 24;
    let content_w = w - SIDEBAR_W - 48;

    match tab {
        SettingsTab::Appearance => {
            sc.draw_text_bold(fonts, "Backdrop & Theme", content_x, 38, 18.0, th::TEXT_PRIMARY);
            sc.draw_text(
                fonts,
                "Choose a live UI accent color, procedural aurora backdrop, or local image",
                content_x,
                56,
                11.5,
                th::TEXT_SECONDARY,
            );

            // Live Accent Color Picker Bar
            sc.fill_vgradient_rounded_rect(content_x, 68, content_w, 48, 11, th::SURFACE_ELEVATED, th::SURFACE, 255);
            sc.stroke_rounded_rect(content_x, 68, content_w, 48, 11, th::BORDER_SUBTLE, 255);
            sc.draw_top_specular(content_x, 69, content_w, 11, 0xFFFFFF, 18);
            sc.draw_text_bold(fonts, "Accent Color", content_x + 14, 97, 12.0, th::TEXT_PRIMARY);

            for (i, pal) in ACCENTS.iter().enumerate() {
                let (ax, ay, aw, ah) = accent_swatch_rect(i, content_x, content_w);
                let is_sel = i == active_accent;
                let is_hov = hover == SettingsHit::Accent(i);
                let (bg, brd, fg) = if is_sel {
                    (pal.soft_bg, pal.border, 0xFFFFFF)
                } else if is_hov {
                    (th::SURFACE_ACTIVE, th::BORDER_STRONG, th::TEXT_PRIMARY)
                } else {
                    (th::BG_SIDEBAR, th::BORDER_HAIRLINE, th::TEXT_SECONDARY)
                };
                sc.fill_rounded_rect(ax, ay, aw, ah, 8, bg, 255);
                sc.stroke_rounded_rect(ax, ay, aw, ah, 8, brd, if is_sel { 240 } else { 200 });
                sc.fill_circle(ax + 12, ay + 14, 4.2, pal.primary, 255);
                sc.draw_text_w(fonts, pal.name, ax + 21, ay + 18, 10.5, fg, is_sel);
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

                let (c_top, c_bot) = if is_active {
                    (accent.soft_bg, th::SURFACE)
                } else if is_hover {
                    (th::SURFACE_ACTIVE, th::SURFACE)
                } else {
                    (th::SURFACE_ELEVATED, th::BG_HEADER)
                };
                sc.fill_vgradient_rounded_rect(cx, cy, card_w, card_h, 11, c_top, c_bot, 255);
                sc.blit_canvas_rounded_scaled(cx + 4, cy + 4, 8, &thumbs.thumbs[i]);

                if is_active {
                    sc.stroke_rounded_rect(cx, cy, card_w, card_h, 11, accent.primary, 255);
                    sc.stroke_rounded_rect(cx + 1, cy + 1, card_w - 2, card_h - 2, 10, accent.border, 210);
                    let bx = cx + card_w - 16;
                    let by = cy + 16;
                    sc.fill_circle(bx, by, 7.5, accent.primary, 255);
                    for d in 0i32..=2 {
                        sc.draw_stroke_dot(bx - 3 + d, by + d, 0xFFFFFF, 255);
                    }
                    for d in 0i32..=4 {
                        sc.draw_stroke_dot(bx - 1 + d, by + 2 - d, 0xFFFFFF, 255);
                    }
                } else {
                    sc.stroke_rounded_rect(
                        cx,
                        cy,
                        card_w,
                        card_h,
                        11,
                        if is_hover { th::BORDER_STRONG } else { th::BORDER_HAIRLINE },
                        255,
                    );
                }

                let label = WALLPAPER_NAMES[i];
                let lw = sc.measure_text_w(fonts, label, 11.0, is_active);
                sc.draw_text_w(
                    fonts,
                    label,
                    cx + (card_w - lw) / 2,
                    cy + card_h - 9,
                    11.0,
                    if is_active { 0xFFFFFF } else { th::TEXT_SECONDARY },
                    is_active,
                );
            }

            // Custom Image Wallpapers section
            sc.fill_vgradient_rounded_rect(content_x, 362, content_w, 132, 12, th::SURFACE_ELEVATED, th::BG_HEADER, 255);
            sc.stroke_rounded_rect(content_x, 362, content_w, 132, 12, th::BORDER_SUBTLE, 255);
            sc.draw_text_bold(fonts, "Custom Image Wallpapers", content_x + 14, 385, 12.5, th::TEXT_PRIMARY);

            let reset_x = content_x + content_w - 14 - 88;
            let reset_col = if custom_wp.is_none() { accent.soft_bg } else { accent.dark };
            let reset_hov = hover == SettingsHit::UseAurora;
            sc.fill_rounded_rect(
                reset_x,
                370,
                88,
                22,
                11,
                if reset_hov && custom_wp.is_some() { accent.primary } else { reset_col },
                255,
            );
            sc.stroke_rounded_rect(reset_x, 370, 88, 22, 11, accent.primary, 175);
            let rw = sc.measure_text(fonts, "Use Aurora", 10.5);
            sc.draw_text(fonts, "Use Aurora", reset_x + (88 - rw) / 2, 385, 10.5, th::TEXT_PRIMARY);

            if custom_wps.is_empty() {
                sc.draw_text(
                    fonts,
                    "Add PNG/JPG files to ~/Pictures or ~/Downloads (or drag onto browser)",
                    content_x + 14,
                    432,
                    11.5,
                    th::TEXT_MUTED,
                );
            } else {
                let chip_w = (content_w - 40) / 3;
                let chip_h = 34;
                for (i, (cname, cpath)) in custom_wps.iter().take(6).enumerate() {
                    let col = (i % 3) as i32;
                    let row = (i / 3) as i32;
                    let cx = content_x + 12 + col * (chip_w + 8);
                    let cy = 404 + row * (chip_h + 8);
                    let is_act = custom_wp == Some(cpath.as_str());
                    let is_hov = hover == SettingsHit::CustomWallpaper(i);
                    let bg = if is_act {
                        accent.soft_bg
                    } else if is_hov {
                        th::SURFACE_ACTIVE
                    } else {
                        th::BG_SIDEBAR
                    };
                    let bd = if is_act { accent.primary } else { th::BORDER_SUBTLE };
                    sc.fill_rounded_rect(cx, cy, chip_w, chip_h, 9, bg, 255);
                    sc.stroke_rounded_rect(cx, cy, chip_w, chip_h, 9, bd, 220);
                    if is_act {
                        sc.fill_circle(cx + 11, cy + 17, 3.0, th::SUCCESS, 255);
                    }
                    let short: String = if cname.chars().count() > 14 {
                        let mut s: String = cname.chars().take(13).collect();
                        s.push('…');
                        s
                    } else {
                        cname.clone()
                    };
                    sc.draw_text(
                        fonts,
                        &short,
                        cx + if is_act { 20 } else { 10 },
                        cy + 21,
                        11.0,
                        th::TEXT_PRIMARY,
                    );
                }
            }
        }
        SettingsTab::Display => {
            sc.draw_text_bold(fonts, "Display & Scaling", content_x, 40, 18.0, th::TEXT_PRIMARY);
            sc.draw_text(
                fonts,
                "Configure UI scale (live) and virtual display resolution",
                content_x,
                61,
                11.5,
                th::TEXT_SECONDARY,
            );

            let pct_now = (active_scale * 100.0).round() as u32;
            let status_txt = format!("{}x{} · {}%", cur_res.0, cur_res.1, pct_now);
            let sw_txt = sc.measure_text(fonts, &status_txt, 11.0) + 24;
            let pill_x = content_x + content_w - sw_txt;
            sc.fill_rounded_rect(pill_x, 22, sw_txt, 24, 12, accent.soft_bg, 255);
            sc.stroke_rounded_rect(pill_x, 22, sw_txt, 24, 12, accent.primary, 175);
            sc.fill_circle(pill_x + 11, 34, 2.8, accent.border, 255);
            sc.draw_text(fonts, &status_txt, pill_x + 18, 38, 11.0, accent.soft_fg);

            sc.fill_vgradient_rounded_rect(content_x, 78, content_w, 116, 12, th::SURFACE_ELEVATED, th::BG_HEADER, 255);
            sc.stroke_rounded_rect(content_x, 78, content_w, 116, 12, th::BORDER_SUBTLE, 255);
            sc.draw_top_specular(content_x, 79, content_w, 12, 0xFFFFFF, 20);

            sc.draw_text_bold(fonts, "Interface Scale", content_x + 14, 102, 13.5, th::TEXT_PRIMARY);
            let dpi_now = (96.0 * active_scale).round() as u32;
            let live_lbl = format!("Applies live · {} DPI", dpi_now);
            let lw = sc.measure_text(fonts, &live_lbl, 11.5);
            sc.draw_text(
                fonts,
                &live_lbl,
                content_x + content_w - 14 - lw,
                102,
                11.5,
                th::SUCCESS,
            );

            let sx0 = content_x + 14;
            let sy0 = 118;
            let btn_w = 85;
            let btn_h = 58;
            let btn_gap = 8;
            for (i, &preset) in SCALE_PRESETS.iter().enumerate() {
                let bx = sx0 + (i as i32) * (btn_w + btn_gap);
                let is_active = (preset - active_scale).abs() < 0.01;
                let is_hover = hover == SettingsHit::Scale(i);

                let (b_top, b_bot, b_border) = if is_active {
                    (accent.primary, accent.dark, accent.border)
                } else if is_hover {
                    (th::SURFACE_ACTIVE, th::SURFACE, th::BORDER_STRONG)
                } else {
                    (th::BG_SIDEBAR, th::BG_BASE, th::BORDER_HAIRLINE)
                };
                sc.fill_vgradient_rounded_rect(bx, sy0, btn_w, btn_h, 11, b_top, b_bot, 255);
                if is_active {
                    sc.draw_top_specular(bx, sy0 + 1, btn_w, 11, 0xFFFFFF, 34);
                }
                sc.stroke_rounded_rect(bx, sy0, btn_w, btn_h, 11, b_border, 220);

                let pct = format!("{}%", (preset * 100.0).round() as u32);
                let pw = sc.measure_text_bold(fonts, &pct, 14.5);
                sc.draw_text_bold(
                    fonts,
                    &pct,
                    bx + (btn_w - pw) / 2,
                    sy0 + 26,
                    14.5,
                    if is_active { 0xFFFFFF } else { th::TEXT_PRIMARY },
                );

                let dpi = format!("{} DPI", (96.0 * preset).round() as u32);
                let dw = sc.measure_text(fonts, &dpi, 10.5);
                sc.draw_text(
                    fonts,
                    &dpi,
                    bx + (btn_w - dw) / 2,
                    sy0 + 44,
                    10.5,
                    if is_active { 0xE5E7EB } else { th::TEXT_MUTED },
                );
            }

            sc.fill_vgradient_rounded_rect(content_x, 208, content_w, 258, 12, th::SURFACE_ELEVATED, th::BG_HEADER, 255);
            sc.stroke_rounded_rect(content_x, 208, content_w, 258, 12, th::BORDER_SUBTLE, 255);
            sc.draw_top_specular(content_x, 209, content_w, 12, 0xFFFFFF, 20);

            sc.draw_text_bold(fonts, "Display Resolution", content_x + 14, 232, 13.5, th::TEXT_PRIMARY);
            let cur_lbl = if live_randr {
                format!("Current: {}x{} (XRandR Live)", cur_res.0, cur_res.1)
            } else {
                format!("Current: {}x{}", cur_res.0, cur_res.1)
            };
            let cw_lbl = sc.measure_text(fonts, &cur_lbl, 11.5);
            sc.draw_text(
                fonts,
                &cur_lbl,
                content_x + content_w - 14 - cw_lbl,
                232,
                11.5,
                if live_randr { th::SUCCESS } else { th::TEXT_SECONDARY },
            );

            let rx0 = content_x + 14;
            let ry0 = 248;
            let card_w = 146;
            let card_h = 58;
            let gap_x = 10;
            let gap_y = 10;

            for (i, &(rw, rh, desc)) in RESOLUTION_PRESETS.iter().enumerate() {
                let col = (i % 3) as i32;
                let row = (i / 3) as i32;
                let cx = rx0 + col * (card_w + gap_x);
                let cy = ry0 + row * (card_h + gap_y);

                let is_live = rw == cur_res.0 && rh == cur_res.1;
                let is_sel = rw == selected_res.0 && rh == selected_res.1;
                let is_hover = hover == SettingsHit::Resolution(i);

                let (c_top, c_bot, c_border) = if is_sel {
                    (accent.soft_bg, th::SURFACE, accent.primary)
                } else if is_hover {
                    (th::SURFACE_ACTIVE, th::SURFACE, th::BORDER_STRONG)
                } else {
                    (th::BG_SIDEBAR, th::BG_BASE, th::BORDER_HAIRLINE)
                };
                sc.fill_vgradient_rounded_rect(cx, cy, card_w, card_h, 11, c_top, c_bot, 255);
                sc.stroke_rounded_rect(cx, cy, card_w, card_h, 11, c_border, 225);
                if is_sel {
                    sc.stroke_rounded_rect(cx + 1, cy + 1, card_w - 2, card_h - 2, 10, accent.border, 180);
                }

                if is_live {
                    sc.fill_circle(cx + 12, cy + 14, 3.2, th::SUCCESS, 255);
                }

                let res_title = format!("{} x {}", rw, rh);
                let rtw = sc.measure_text_w(fonts, &res_title, 13.0, is_sel || is_live);
                sc.draw_text_w(
                    fonts,
                    &res_title,
                    cx + (card_w - rtw) / 2,
                    cy + 27,
                    13.0,
                    if is_sel || is_live { 0xFFFFFF } else { th::TEXT_PRIMARY },
                    is_sel || is_live,
                );

                let dw = sc.measure_text(fonts, desc, 10.5);
                sc.draw_text(
                    fonts,
                    desc,
                    cx + (card_w - dw) / 2,
                    cy + 45,
                    10.5,
                    if is_sel { accent.soft_fg } else { th::TEXT_MUTED },
                );
            }

            sc.fill_rect(content_x + 14, 394, content_w - 28, 1, th::BORDER_HAIRLINE, 255);

            let has_pending = selected_res != cur_res;
            let (foot_msg, foot_col) = if let Some(err) = status_err {
                (err.chars().take(48).collect::<String>(), th::DANGER_SOFT)
            } else if applying_res {
                ("Applying resolution...".to_string(), accent.soft_fg)
            } else if has_pending {
                (
                    if live_randr {
                        format!("Pending: {}x{} (applies live, zero restart)", selected_res.0, selected_res.1)
                    } else {
                        format!("Pending: {}x{} (restarts session)", selected_res.0, selected_res.1)
                    },
                    accent.soft_fg,
                )
            } else if live_randr {
                ("Both scaling & resolution apply live via XRandR".to_string(), th::SUCCESS)
            } else {
                ("Scaling applies live; resolution restarts session".to_string(), th::TEXT_MUTED)
            };
            sc.draw_text(fonts, &foot_msg, content_x + 14, 432, 11.0, foot_col);

            let apply_x = content_x + content_w - 14 - 144;
            let apply_y = 412;
            let apply_hover = hover == SettingsHit::ApplyResolution;
            if applying_res {
                sc.fill_vgradient_rounded_rect(apply_x, apply_y, 144, 32, 10, accent.dark, accent.dark, 255);
                sc.stroke_rounded_rect(apply_x, apply_y, 144, 32, 10, accent.border, 210);
                let lw = sc.measure_text_bold(fonts, "Applying...", 12.0);
                sc.draw_text_bold(fonts, "Applying...", apply_x + (144 - lw) / 2, apply_y + 20, 12.0, 0xFFFFFF);
            } else if has_pending {
                let (top, bot) = if apply_hover {
                    (accent.hover, accent.primary)
                } else {
                    (accent.primary, accent.dark)
                };
                let btn_lbl = if live_randr { "Apply Live" } else { "Apply & Restart" };
                sc.fill_vgradient_rounded_rect(apply_x, apply_y, 144, 32, 10, top, bot, 255);
                sc.draw_top_specular(apply_x, apply_y + 1, 144, 10, 0xFFFFFF, 34);
                sc.stroke_rounded_rect(apply_x, apply_y, 144, 32, 10, accent.border, 230);
                let lw = sc.measure_text_bold(fonts, btn_lbl, 12.0);
                sc.draw_text_bold(fonts, btn_lbl, apply_x + (144 - lw) / 2, apply_y + 20, 12.0, 0xFFFFFF);
            } else {
                sc.fill_rounded_rect(apply_x, apply_y, 144, 32, 10, th::SURFACE, 255);
                sc.stroke_rounded_rect(apply_x, apply_y, 144, 32, 10, th::BORDER_SUBTLE, 210);
                let lw = sc.measure_text(fonts, "Applied", 12.0);
                sc.draw_text(fonts, "Applied", apply_x + (144 - lw) / 2, apply_y + 20, 12.0, th::TEXT_MUTED);
            }
        }
        SettingsTab::Keyboard => {
            sc.draw_text_bold(fonts, "Keyboard Layout", content_x, 40, 18.0, th::TEXT_PRIMARY);
            sc.draw_text(
                fonts,
                "Click any layout card to switch the active X11 keymap immediately",
                content_x,
                61,
                11.5,
                th::TEXT_SECONDARY,
            );

            let card_w = 112;
            let card_h = 96;
            let gap = 12;
            let start_y = 88;

            for (i, &(code, label)) in KEYBOARD_LAYOUTS.iter().enumerate() {
                let col = (i % 4) as i32;
                let row = (i / 4) as i32;
                let cx = content_x + col * (card_w + gap);
                let cy = start_y + row * (card_h + gap);
                let is_active = active_kbd.eq_ignore_ascii_case(code);
                let is_hover = hover == SettingsHit::KeyboardLayout(i);

                let (top, bot, border) = if is_active {
                    (accent.soft_bg, th::SURFACE, accent.primary)
                } else if is_hover {
                    (th::SURFACE_ACTIVE, th::SURFACE, th::BORDER_STRONG)
                } else {
                    (th::SURFACE_ELEVATED, th::BG_HEADER, th::BORDER_HAIRLINE)
                };
                sc.fill_vgradient_rounded_rect(cx, cy, card_w, card_h, 11, top, bot, 255);
                sc.stroke_rounded_rect(cx, cy, card_w, card_h, 11, border, 230);

                if is_active {
                    sc.fill_circle(cx + 12, cy + 14, 3.2, th::SUCCESS, 255);
                }
                let up = code.to_ascii_uppercase();
                let uw = sc.measure_text_bold(fonts, &up, 18.0);
                sc.draw_text_bold(
                    fonts,
                    &up,
                    cx + (card_w - uw) / 2,
                    cy + 48,
                    18.0,
                    if is_active { 0xFFFFFF } else { th::TEXT_PRIMARY },
                );
                let lw = sc.measure_text(fonts, label, 10.5);
                sc.draw_text(
                    fonts,
                    label,
                    cx + (card_w - lw) / 2,
                    cy + 72,
                    10.5,
                    if is_active { accent.soft_fg } else { th::TEXT_SECONDARY },
                );
            }
        }
        SettingsTab::About => {
            sc.fill_vgradient_rounded_rect(content_x, 24, content_w, 78, 12, th::SURFACE_ELEVATED, th::BG_HEADER, 255);
            sc.stroke_rounded_rect(content_x, 24, content_w, 78, 12, th::BORDER_SUBTLE, 255);
            sc.draw_top_specular(content_x, 25, content_w, 12, 0xFFFFFF, 22);
            if let Some(ico) = icons.get("preferences-system", a_ico_px) {
                sc.blit_rgba_scaled(content_x + 17, 40, ico.width, ico.height, &ico.data);
            } else {
                sc.fill_vgradient_rounded_rect(content_x + 16, 39, 48, 48, 13, accent.primary, accent.dark, 255);
                sc.draw_text_bold(fonts, "RX", content_x + 27, 69, 18.5, 0xFFFFFF);
            }
            sc.draw_text_bold(fonts, &sys.hostname, content_x + 78, 55, 17.0, th::TEXT_PRIMARY);
            let sub = if update_status.is_empty() {
                "rustx-web · Pure-Rust X11 Desktop"
            } else {
                update_status
            };
            sc.draw_text(
                fonts,
                sub,
                content_x + 78,
                77,
                11.0,
                if update_ready { accent.soft_fg } else { th::TEXT_SECONDARY },
            );

            let bx = content_x + content_w - 128;
            let btn_hov = hover == SettingsHit::AboutUpdateBtn;
            let (bt, bb) = if update_ready {
                if btn_hov { (th::SUCCESS, 0x059669) } else { (0x059669, 0x047857) }
            } else if btn_hov {
                (accent.primary, accent.dark)
            } else {
                (accent.soft_bg, th::SURFACE)
            };
            sc.fill_vgradient_rounded_rect(bx, 50, 114, 26, 11, bt, bb, 255);
            sc.stroke_rounded_rect(
                bx,
                50,
                114,
                26,
                11,
                if update_ready { th::SUCCESS_SOFT } else { accent.primary },
                190,
            );
            let ulabel = if update_ready { "Update RustX" } else { "Check Updates" };
            let ulw = sc.measure_text_bold(fonts, ulabel, 11.0);
            sc.draw_text_bold(fonts, ulabel, bx + (114 - ulw) / 2, 67, 11.0, 0xFFFFFF);

            let rows: [(&str, &str); 7] = [
                ("OS", &sys.os_name),
                ("Desktop", "rustx-shell + rustx-wm (Pure Rust X11)"),
                ("Display", &sys.display),
                ("Processor", &sys.cpu),
                ("Memory", &sys.memory),
                ("Kernel", &sys.kernel),
                ("Uptime", &sys.uptime),
            ];

            let list_y = 120;
            let row_h = 46;
            let list_h = (rows.len() as i32) * row_h;
            sc.fill_rounded_rect(content_x, list_y, content_w, list_h, 12, th::SURFACE, 255);
            sc.stroke_rounded_rect(content_x, list_y, content_w, list_h, 12, th::BORDER_SUBTLE, 255);

            for (idx, (k, v)) in rows.iter().enumerate() {
                let ry = list_y + (idx as i32) * row_h;
                if idx > 0 {
                    sc.fill_rect(content_x + 16, ry, content_w - 32, 1, th::BORDER_HAIRLINE, 255);
                }
                sc.draw_text(fonts, k, content_x + 18, ry + 28, 13.0, th::TEXT_SECONDARY);
                let vw = sc.measure_text_bold(fonts, v, 12.5);
                sc.draw_text_bold(fonts, v, content_x + content_w - vw - 18, ry + 28, 12.5, th::TEXT_PRIMARY);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_sidebar_tab(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    ico_px: u32,
    y: i32,
    label: &str,
    icon_name: &str,
    active: bool,
    hovered: bool,
    accent: th::AccentPalette,
) {
    if active {
        sc.fill_vgradient_rounded_rect(12, y, SIDEBAR_W - 24, 38, 10, accent.primary, accent.dark, 255);
        sc.draw_top_specular(12, y + 1, SIDEBAR_W - 24, 10, 0xFFFFFF, 34);
    } else if hovered {
        sc.fill_rounded_rect(12, y, SIDEBAR_W - 24, 38, 10, th::SURFACE_ELEVATED, 255);
        sc.stroke_rounded_rect(12, y, SIDEBAR_W - 24, 38, 10, th::BORDER_SUBTLE, 180);
    }
    if let Some(ico) = icons.get(icon_name, ico_px) {
        sc.blit_rgba_scaled(22, y + 11, ico.width, ico.height, &ico.data);
    } else {
        sc.fill_circle(31, y + 19, 4.5, if active { 0xFFFFFF } else { accent.primary }, 255);
    }
    sc.draw_text_w(
        fonts,
        label,
        46,
        y + 24,
        13.5,
        if active { 0xFFFFFF } else { th::TEXT_PRIMARY },
        active,
    );
}
