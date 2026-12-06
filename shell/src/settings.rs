use crate::canvas::{Canvas, FontCache};
use std::fs;
use std::path::PathBuf;

pub const SETTINGS_W: u32 = 680;
pub const SETTINGS_H: u32 = 440;
pub const SIDEBAR_W: i32 = 185;

pub const WALLPAPER_NAMES: [&str; 6] = [
    "Adwaita Blue",
    "Midnight Purple",
    "Emerald Forest",
    "Sunset Ember",
    "Obsidian Minimal",
    "Nordic Frost",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Appearance,
    About,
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
    pub fn collect(sw: u32, sh: u32) -> Self {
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
        if let Ok(cfg) = fs::read_to_string("/etc/rustx-web/config.conf") {
            for line in cfg.lines() {
                if let Some(v) = line.trim().strip_prefix("FPS_TARGET=") {
                    fps = v.trim().trim_matches('"').to_string();
                }
            }
        }
        let display = format!("{}x{} @ {} FPS (X11 XShm)", sw, sh, fps);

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

pub fn load_wallpaper_preset() -> usize {
    if let Ok(content) = fs::read_to_string(config_path()) {
        for line in content.lines() {
            if let Some(v) = line.trim().strip_prefix("WALLPAPER=") {
                if let Ok(idx) = v.trim().parse::<usize>() {
                    if idx < WALLPAPER_NAMES.len() {
                        return idx;
                    }
                }
            }
        }
    }
    0
}

pub fn save_wallpaper_preset(preset: usize) {
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, format!("WALLPAPER={}\n", preset));
}

/// Pre-rendered wallpaper thumbnails for instant Settings repaints
pub struct WallpaperThumbs {
    pub thumbs: Vec<Canvas>,
}

impl WallpaperThumbs {
    pub fn new() -> Self {
        let mut thumbs = Vec::with_capacity(WALLPAPER_NAMES.len());
        for i in 0..WALLPAPER_NAMES.len() {
            let mut c = Canvas::new(136, 84);
            c.draw_wallpaper_preset(i);
            thumbs.push(c);
        }
        Self { thumbs }
    }
}

/// Hit-test helper for Settings window clicks/hovers
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsHit {
    None,
    TabAppearance,
    TabAbout,
    Wallpaper(usize),
}

pub fn hit_test(tab: SettingsTab, x: i32, y: i32) -> SettingsHit {
    if x < SIDEBAR_W {
        if (56..=92).contains(&y) {
            return SettingsHit::TabAppearance;
        }
        if (98..=134).contains(&y) {
            return SettingsHit::TabAbout;
        }
        return SettingsHit::None;
    }

    if tab == SettingsTab::Appearance {
        let start_x = SIDEBAR_W + 24;
        let start_y = 78;
        let card_w = 144;
        let card_h = 114;
        let gap_x = 12;
        let gap_y = 16;
        for i in 0..WALLPAPER_NAMES.len() {
            let col = (i % 3) as i32;
            let row = (i / 3) as i32;
            let cx = start_x + col * (card_w + gap_x);
            let cy = start_y + row * (card_h + gap_y);
            if x >= cx && x <= cx + card_w && y >= cy && y <= cy + card_h {
                return SettingsHit::Wallpaper(i);
            }
        }
    }
    SettingsHit::None
}

pub fn draw_settings(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    thumbs: &WallpaperThumbs,
    tab: SettingsTab,
    active_wp: usize,
    hover: SettingsHit,
    sys: &SystemInfo,
) {
    let w = canvas.width as i32;
    let h = canvas.height as i32;

    // Right content background (#242424) + Left sidebar (#1B1B1B)
    canvas.clear(0x242424);
    canvas.fill_rect(0, 0, SIDEBAR_W, h, 0x1B1B1B, 255);
    canvas.fill_rect(SIDEBAR_W, 0, 1, h, 0x333333, 255);

    // Sidebar title
    canvas.draw_text(fonts, "Settings", 22, 34, 16.0, 0xFFFFFF);

    // Tab 1: Appearance
    let app_bg = if tab == SettingsTab::Appearance {
        0x3584E4
    } else if hover == SettingsHit::TabAppearance {
        0x2C2C2C
    } else {
        0x1B1B1B
    };
    if app_bg != 0x1B1B1B {
        canvas.fill_rounded_rect(12, 56, SIDEBAR_W - 24, 36, 9, app_bg, 255);
    }
    canvas.fill_circle(30, 74, 4.5, if tab == SettingsTab::Appearance { 0xFFFFFF } else { 0x62A0EA }, 255);
    canvas.draw_text(fonts, "Appearance", 44, 79, 13.5, 0xFFFFFF);

    // Tab 2: About
    let about_bg = if tab == SettingsTab::About {
        0x3584E4
    } else if hover == SettingsHit::TabAbout {
        0x2C2C2C
    } else {
        0x1B1B1B
    };
    if about_bg != 0x1B1B1B {
        canvas.fill_rounded_rect(12, 98, SIDEBAR_W - 24, 36, 9, about_bg, 255);
    }
    canvas.fill_circle(30, 116, 4.5, if tab == SettingsTab::About { 0xFFFFFF } else { 0x2EC27E }, 255);
    canvas.draw_text(fonts, "About", 44, 121, 13.5, 0xFFFFFF);

    // Sidebar footer
    canvas.draw_text(fonts, "rustx-shell 0.1", 22, h - 18, 11.5, 0x7A7A7A);

    let content_x = SIDEBAR_W + 24;
    let content_w = w - SIDEBAR_W - 48;

    match tab {
        SettingsTab::Appearance => {
            canvas.draw_text(fonts, "Background", content_x, 38, 17.0, 0xFFFFFF);
            canvas.draw_text(
                fonts,
                "Choose a wallpaper for your headless desktop",
                content_x,
                58,
                12.0,
                0xA8A8A8,
            );

            let card_w = 144;
            let card_h = 114;
            let gap_x = 12;
            let gap_y = 16;
            let start_y = 78;

            for i in 0..WALLPAPER_NAMES.len() {
                let col = (i % 3) as i32;
                let row = (i / 3) as i32;
                let cx = content_x + col * (card_w + gap_x);
                let cy = start_y + row * (card_h + gap_y);

                let is_active = i == active_wp;
                let is_hover = hover == SettingsHit::Wallpaper(i);

                let bg = if is_hover { 0x333333 } else { 0x2B2B2B };
                canvas.fill_rounded_rect(cx, cy, card_w, card_h, 10, bg, 255);

                // Blit thumbnail (BGRA -> blend directly)
                let thumb = &thumbs.thumbs[i];
                for ty in 0..thumb.height {
                    for tx in 0..thumb.width {
                        let sidx = ((ty * thumb.width + tx) * 4) as usize;
                        canvas.blend_pixel(
                            cx + 4 + tx as i32,
                            cy + 4 + ty as i32,
                            thumb.data[sidx + 2],
                            thumb.data[sidx + 1],
                            thumb.data[sidx],
                            255,
                        );
                    }
                }

                if is_active {
                    canvas.stroke_rounded_rect(cx, cy, card_w, card_h, 10, 0x3584E4, 255);
                    canvas.stroke_rounded_rect(cx + 1, cy + 1, card_w - 2, card_h - 2, 9, 0x3584E4, 255);
                } else {
                    canvas.stroke_rounded_rect(cx, cy, card_w, card_h, 10, 0x3D3D3D, 255);
                }

                let label = WALLPAPER_NAMES[i];
                let lw = fonts.measure_text(label, 11.5);
                canvas.draw_text(
                    fonts,
                    label,
                    cx + (card_w - lw) / 2,
                    cy + card_h - 8,
                    11.5,
                    if is_active { 0xFFFFFF } else { 0xCCCCCC },
                );
            }
        }
        SettingsTab::About => {
            // Emblem header card
            canvas.fill_rounded_rect(content_x, 22, content_w, 72, 12, 0x2D2D2D, 255);
            canvas.stroke_rounded_rect(content_x, 22, content_w, 72, 12, 0x3D3D3D, 255);
            canvas.fill_rounded_rect(content_x + 16, 36, 44, 44, 12, 0x3584E4, 255);
            canvas.draw_text(fonts, "RX", content_x + 25, 65, 18.0, 0xFFFFFF);
            canvas.draw_text(fonts, &sys.hostname, content_x + 74, 52, 16.5, 0xFFFFFF);
            canvas.draw_text(
                fonts,
                "rustx-web · Zero-Passthrough Browser Desktop",
                content_x + 74,
                72,
                12.0,
                0xA8A8A8,
            );

            // System details list card
            let rows: [(&str, &str); 7] = [
                ("OS", &sys.os_name),
                ("Desktop", "rustx-shell + rustx-wm (Pure Rust X11)"),
                ("Display", &sys.display),
                ("Processor", &sys.cpu),
                ("Memory", &sys.memory),
                ("Kernel", &sys.kernel),
                ("Uptime", &sys.uptime),
            ];

            let list_y = 110;
            let row_h = 42;
            let list_h = (rows.len() as i32) * row_h;
            canvas.fill_rounded_rect(content_x, list_y, content_w, list_h, 12, 0x2D2D2D, 255);
            canvas.stroke_rounded_rect(content_x, list_y, content_w, list_h, 12, 0x3D3D3D, 255);

            for (idx, (k, v)) in rows.iter().enumerate() {
                let ry = list_y + (idx as i32) * row_h;
                if idx > 0 {
                    canvas.fill_rect(content_x + 14, ry, content_w - 28, 1, 0x3A3A3A, 255);
                }
                canvas.draw_text(fonts, k, content_x + 16, ry + 26, 13.0, 0xA8A8A8);
                let vw = fonts.measure_text(v, 12.5);
                canvas.draw_text(fonts, v, content_x + content_w - vw - 16, ry + 26, 12.5, 0xFFFFFF);
            }
        }
    }
}
