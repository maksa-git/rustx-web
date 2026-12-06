use crate::canvas::{Canvas, FontCache};
use std::fs;
use std::path::PathBuf;

pub const SETTINGS_W: u32 = 720;
pub const SETTINGS_H: u32 = 470;
pub const SIDEBAR_W: i32 = 196;

pub const WALLPAPER_NAMES: [&str; 6] = [
    "Aurora Cobalt",
    "Nebula Violet",
    "Emerald Aurora",
    "Ember Dusk",
    "Carbon Obsidian",
    "Arctic Frost",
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
            let mut c = Canvas::new(142, 86);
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
        if (66..=104).contains(&y) {
            return SettingsHit::TabAppearance;
        }
        if (110..=148).contains(&y) {
            return SettingsHit::TabAbout;
        }
        return SettingsHit::None;
    }

    if tab == SettingsTab::Appearance {
        let start_x = SIDEBAR_W + 24;
        let start_y = 84;
        let card_w = 150;
        let card_h = 122;
        let gap_x = 13;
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

    // Obsidian content (#161B25) + Deep Sidebar (#11151E) + crisp divider (#252D40)
    canvas.clear(0x161B25);
    canvas.fill_rect(0, 0, SIDEBAR_W, h, 0x11151E, 255);
    canvas.fill_rect(SIDEBAR_W, 0, 1, h, 0x252D40, 255);

    // Sidebar brand header with mini gradient emblem
    canvas.fill_vgradient_rounded_rect(16, 18, 28, 28, 8, 0x3B82F6, 0x6366F1, 255);
    canvas.draw_top_specular(16, 19, 28, 8, 0xFFFFFF, 45);
    canvas.draw_text(fonts, "RX", 21, 37, 12.0, 0xF8FAFC);
    canvas.draw_text(fonts, "Settings", 52, 38, 16.0, 0xF1F5F9);
    canvas.fill_rect(14, 55, SIDEBAR_W - 28, 1, 0x202738, 255);

    // Tab 1: Appearance
    if tab == SettingsTab::Appearance {
        canvas.fill_vgradient_rounded_rect(12, 66, SIDEBAR_W - 24, 38, 10, 0x3B82F6, 0x2563EB, 255);
        canvas.draw_top_specular(12, 67, SIDEBAR_W - 24, 10, 0xFFFFFF, 40);
    } else if hover == SettingsHit::TabAppearance {
        canvas.fill_rounded_rect(12, 66, SIDEBAR_W - 24, 38, 10, 0x1E2536, 255);
        canvas.stroke_rounded_rect(12, 66, SIDEBAR_W - 24, 38, 10, 0x2D374E, 180);
    }
    canvas.fill_circle(31, 85, 4.5, if tab == SettingsTab::Appearance { 0xFFFFFF } else { 0x60A5FA }, 255);
    canvas.draw_text(fonts, "Appearance", 46, 90, 13.5, 0xF1F5F9);

    // Tab 2: About
    if tab == SettingsTab::About {
        canvas.fill_vgradient_rounded_rect(12, 110, SIDEBAR_W - 24, 38, 10, 0x3B82F6, 0x2563EB, 255);
        canvas.draw_top_specular(12, 111, SIDEBAR_W - 24, 10, 0xFFFFFF, 40);
    } else if hover == SettingsHit::TabAbout {
        canvas.fill_rounded_rect(12, 110, SIDEBAR_W - 24, 38, 10, 0x1E2536, 255);
        canvas.stroke_rounded_rect(12, 110, SIDEBAR_W - 24, 38, 10, 0x2D374E, 180);
    }
    canvas.fill_circle(31, 129, 4.5, if tab == SettingsTab::About { 0xFFFFFF } else { 0x10B981 }, 255);
    canvas.draw_text(fonts, "About System", 46, 134, 13.5, 0xF1F5F9);

    // Sidebar footer pill
    canvas.fill_rounded_rect(16, h - 38, 104, 22, 11, 0x1A202E, 255);
    canvas.stroke_rounded_rect(16, h - 38, 104, 22, 11, 0x293247, 180);
    canvas.fill_circle(27, h - 27, 2.8, 0x10B981, 255);
    canvas.draw_text(fonts, "rustx-wm 0.2", 35, h - 23, 11.0, 0x94A3B8);

    let content_x = SIDEBAR_W + 24;
    let content_w = w - SIDEBAR_W - 48;

    match tab {
        SettingsTab::Appearance => {
            canvas.draw_text(fonts, "Backdrop & Theme", content_x, 40, 18.0, 0xF1F5F9);
            canvas.draw_text(
                fonts,
                "Choose a procedural aurora wallpaper for your Rust desktop & dock",
                content_x,
                61,
                12.0,
                0x94A3B8,
            );

            let card_w = 150;
            let card_h = 122;
            let gap_x = 13;
            let gap_y = 16;
            let start_y = 84;

            for i in 0..WALLPAPER_NAMES.len() {
                let col = (i % 3) as i32;
                let row = (i / 3) as i32;
                let cx = content_x + col * (card_w + gap_x);
                let cy = start_y + row * (card_h + gap_y);

                let is_active = i == active_wp;
                let is_hover = hover == SettingsHit::Wallpaper(i);

                let (c_top, c_bot) = if is_active {
                    (0x212B42, 0x192133)
                } else if is_hover {
                    (0x22293A, 0x1B202E)
                } else {
                    (0x1C2230, 0x161B26)
                };
                canvas.fill_vgradient_rounded_rect(cx, cy, card_w, card_h, 12, c_top, c_bot, 255);
                canvas.blit_canvas_rounded(cx + 4, cy + 4, 8, &thumbs.thumbs[i]);

                if is_active {
                    canvas.stroke_rounded_rect(cx, cy, card_w, card_h, 12, 0x3B82F6, 255);
                    canvas.stroke_rounded_rect(cx + 1, cy + 1, card_w - 2, card_h - 2, 11, 0x60A5FA, 210);
                    // Active cobalt checkmark badge in top-right of thumbnail
                    let bx = cx + card_w - 17;
                    let by = cy + 17;
                    canvas.fill_circle(bx, by, 8.5, 0x3B82F6, 255);
                    for d in 0i32..=2 {
                        canvas.blend_pixel(bx - 3 + d, by + d, 255, 255, 255, 255);
                    }
                    for d in 0i32..=4 {
                        canvas.blend_pixel(bx - 1 + d, by + 2 - d, 255, 255, 255, 255);
                    }
                } else {
                    canvas.stroke_rounded_rect(cx, cy, card_w, card_h, 12, if is_hover { 0x3B4763 } else { 0x2A3246 }, 255);
                }

                let label = WALLPAPER_NAMES[i];
                let lw = fonts.measure_text(label, 11.5);
                canvas.draw_text(
                    fonts,
                    label,
                    cx + (card_w - lw) / 2,
                    cy + card_h - 10,
                    11.5,
                    if is_active { 0xF8FAFC } else { 0xCBD5E1 },
                );
            }
        }
        SettingsTab::About => {
            // Emblem header card
            canvas.fill_vgradient_rounded_rect(content_x, 24, content_w, 78, 13, 0x1E2536, 0x181D2B, 255);
            canvas.stroke_rounded_rect(content_x, 24, content_w, 78, 13, 0x2E3850, 255);
            canvas.draw_top_specular(content_x, 25, content_w, 13, 0xFFFFFF, 28);
            canvas.fill_vgradient_rounded_rect(content_x + 16, 39, 48, 48, 13, 0x3B82F6, 0x6366F1, 255);
            canvas.draw_top_specular(content_x + 16, 40, 48, 13, 0xFFFFFF, 45);
            canvas.draw_text(fonts, "RX", content_x + 27, 69, 18.5, 0xFFFFFF);
            canvas.draw_text(fonts, &sys.hostname, content_x + 78, 57, 17.0, 0xF1F5F9);
            canvas.draw_text(
                fonts,
                "rustx-web · Zero-Passthrough Pure-Rust Desktop",
                content_x + 78,
                77,
                12.0,
                0x94A3B8,
            );
            canvas.fill_rounded_rect(content_x + content_w - 92, 51, 78, 22, 11, 0x14263E, 255);
            canvas.stroke_rounded_rect(content_x + content_w - 92, 51, 78, 22, 11, 0x3B82F6, 170);
            canvas.draw_text(fonts, "Static musl", content_x + content_w - 82, 66, 11.0, 0x60A5FA);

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

            let list_y = 118;
            let row_h = 44;
            let list_h = (rows.len() as i32) * row_h;
            canvas.fill_rounded_rect(content_x, list_y, content_w, list_h, 13, 0x1B2130, 255);
            canvas.stroke_rounded_rect(content_x, list_y, content_w, list_h, 13, 0x2A3348, 255);

            for (idx, (k, v)) in rows.iter().enumerate() {
                let ry = list_y + (idx as i32) * row_h;
                if idx > 0 {
                    canvas.fill_rect(content_x + 16, ry, content_w - 32, 1, 0x252D40, 255);
                }
                canvas.draw_text(fonts, k, content_x + 18, ry + 27, 13.0, 0x94A3B8);
                let vw = fonts.measure_text(v, 12.5);
                canvas.draw_text(fonts, v, content_x + content_w - vw - 18, ry + 27, 12.5, 0xF1F5F9);
            }
        }
    }
}
