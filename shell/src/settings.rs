use crate::apps::IconCache;
use crate::canvas::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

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

pub const SCALE_PRESETS: [f32; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];

pub const RESOLUTION_PRESETS: [(u32, u32, &str); 6] = [
    (1280, 720, "HD 720p"),
    (1366, 768, "Laptop HD"),
    (1600, 900, "HD+ 900p"),
    (1920, 1080, "Full HD"),
    (2560, 1440, "QHD 1440p"),
    (3840, 2160, "4K UHD"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Appearance,
    Display,
    About,
}

#[derive(Clone, Copy)]
pub struct ShellSettings {
    pub wallpaper: usize,
    pub scale: f32,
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
        if let Ok(cfg) = fs::read_to_string("/etc/rustx-web/config.conf") {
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
        scale: 1.0,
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
            } else if let Some(v) = line.strip_prefix("SCALE=") {
                if let Ok(sc) = v.trim().parse::<f32>() {
                    if sc.is_finite() {
                        cfg.scale = sc.clamp(1.0, 2.0);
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
    let _ = fs::write(path, format!("WALLPAPER={}\nSCALE={:.2}\n", cfg.wallpaper, scale));
}

pub fn apply_display_resolution(w: u32, h: u32) -> Result<(), String> {
    let cfg_path = "/etc/rustx-web/config.conf";
    let res_line = format!("RESOLUTION=\"{}x{}\"", w, h);

    let existing = fs::read_to_string(cfg_path).unwrap_or_else(|_| {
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

    if fs::write(cfg_path, &new_content).is_err() {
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

    Command::new("sh")
        .arg("-c")
        .arg("sleep 0.25 && (systemctl --no-block restart rustx-web 2>/dev/null || sudo -n systemctl --no-block restart rustx-web 2>/dev/null || rc-service rustx-web restart 2>/dev/null || sudo -n rc-service rustx-web restart 2>/dev/null)")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to schedule service restart: {}", e))?;

    Ok(())
}

/// Pre-rendered wallpaper thumbnails for instant Settings repaints
pub struct WallpaperThumbs {
    pub thumbs: Vec<Canvas>,
}

impl WallpaperThumbs {
    pub fn new(scale: f32) -> Self {
        let tw = scale_u32(142, scale);
        let th = scale_u32(86, scale);
        let mut thumbs = Vec::with_capacity(WALLPAPER_NAMES.len());
        for i in 0..WALLPAPER_NAMES.len() {
            let mut c = Canvas::new(tw, th);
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
    TabDisplay,
    TabAbout,
    Wallpaper(usize),
    Scale(usize),
    Resolution(usize),
    ApplyResolution,
}

pub fn hit_test(tab: SettingsTab, phys_x: i32, phys_y: i32, scale: f32) -> SettingsHit {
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
            return SettingsHit::TabAbout;
        }
        return SettingsHit::None;
    }

    match tab {
        SettingsTab::Appearance => {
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
        SettingsTab::Display => {
            let content_x = SIDEBAR_W + 24;
            let content_w = SETTINGS_W as i32 - SIDEBAR_W - 48;

            // Scale segmented buttons
            let sx0 = content_x + 14;
            let sy0 = 118;
            let btn_w = 83;
            let btn_h = 58;
            let btn_gap = 8;
            for i in 0..SCALE_PRESETS.len() {
                let bx = sx0 + (i as i32) * (btn_w + btn_gap);
                if x >= bx && x <= bx + btn_w && y >= sy0 && y <= sy0 + btn_h {
                    return SettingsHit::Scale(i);
                }
            }

            // 3x2 Resolution cards
            let rx0 = content_x + 15;
            let ry0 = 248;
            let card_w = 142;
            let card_h = 56;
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

            // Apply & Restart button
            let bx = content_x + content_w - 14 - 144;
            let by = 396;
            if x >= bx && x <= bx + 144 && y >= by && y <= by + 32 {
                return SettingsHit::ApplyResolution;
            }
        }
        SettingsTab::About => {}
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
    scale: f32,
    active_scale: f32,
    cur_res: (u32, u32),
    selected_res: (u32, u32),
    applying_res: bool,
    status_err: Option<&str>,
    hover: SettingsHit,
    sys: &SystemInfo,
) {
    let w = SETTINGS_W as i32;
    let h = SETTINGS_H as i32;
    let phys_h = canvas.height as i32;
    let sb_w = scale_i32(SIDEBAR_W, scale);

    // Obsidian content (#161B25) + Deep Sidebar (#11151E) + crisp divider (#252D40)
    canvas.clear(0x161B25);
    canvas.fill_rect(0, 0, sb_w, phys_h, 0x11151E, 255);
    canvas.fill_rect(sb_w, 0, 1, phys_h, 0x252D40, 255);

    let h_ico_px = scale_u32(28, scale);
    let t_ico_px = scale_u32(16, scale);
    let a_ico_px = scale_u32(46, scale);
    let mut sc = ScaledCanvas::new(canvas, scale);

    // Sidebar brand header with real Settings SVG icon
    if let Some(ico) = icons.get("preferences-system", h_ico_px) {
        sc.blit_rgba_scaled(16, 18, ico.width, ico.height, &ico.data);
    } else {
        sc.fill_vgradient_rounded_rect(16, 18, 28, 28, 8, 0x3B82F6, 0x6366F1, 255);
        sc.draw_top_specular(16, 19, 28, 8, 0xFFFFFF, 45);
        sc.draw_text(fonts, "RX", 21, 37, 12.0, 0xF8FAFC);
    }
    sc.draw_text(fonts, "Settings", 52, 38, 16.0, 0xF1F5F9);
    sc.fill_rect(14, 55, SIDEBAR_W - 28, 1, 0x202738, 255);

    // Tab 1: Appearance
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
        0x60A5FA,
    );

    // Tab 2: Display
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
        0x38BDF8,
    );

    // Tab 3: About System
    draw_sidebar_tab(
        &mut sc,
        fonts,
        icons,
        t_ico_px,
        154,
        "About System",
        "sys-about",
        tab == SettingsTab::About,
        hover == SettingsHit::TabAbout,
        0x10B981,
    );

    // Sidebar footer pill
    sc.fill_rounded_rect(16, h - 38, 104, 22, 11, 0x1A202E, 255);
    sc.stroke_rounded_rect(16, h - 38, 104, 22, 11, 0x293247, 180);
    sc.fill_circle(27, h - 27, 2.8, 0x10B981, 255);
    sc.draw_text(fonts, "rustx-wm 0.2", 35, h - 23, 11.0, 0x94A3B8);

    let content_x = SIDEBAR_W + 24;
    let content_w = w - SIDEBAR_W - 48;

    match tab {
        SettingsTab::Appearance => {
            sc.draw_text(fonts, "Backdrop & Theme", content_x, 40, 18.0, 0xF1F5F9);
            sc.draw_text(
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
                sc.fill_vgradient_rounded_rect(cx, cy, card_w, card_h, 12, c_top, c_bot, 255);
                sc.blit_canvas_rounded_scaled(cx + 4, cy + 4, 8, &thumbs.thumbs[i]);

                if is_active {
                    sc.stroke_rounded_rect(cx, cy, card_w, card_h, 12, 0x3B82F6, 255);
                    sc.stroke_rounded_rect(cx + 1, cy + 1, card_w - 2, card_h - 2, 11, 0x60A5FA, 210);
                    let bx = cx + card_w - 17;
                    let by = cy + 17;
                    sc.fill_circle(bx, by, 8.5, 0x3B82F6, 255);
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
                        12,
                        if is_hover { 0x3B4763 } else { 0x2A3246 },
                        255,
                    );
                }

                let label = WALLPAPER_NAMES[i];
                let lw = sc.measure_text(fonts, label, 11.5);
                sc.draw_text(
                    fonts,
                    label,
                    cx + (card_w - lw) / 2,
                    cy + card_h - 10,
                    11.5,
                    if is_active { 0xF8FAFC } else { 0xCBD5E1 },
                );
            }
        }
        SettingsTab::Display => {
            sc.draw_text(fonts, "Display & Scaling", content_x, 40, 18.0, 0xF1F5F9);
            sc.draw_text(
                fonts,
                "Configure UI scale (live) and virtual display resolution",
                content_x,
                61,
                11.5,
                0x94A3B8,
            );

            // Status pill top-right
            let pct_now = (active_scale * 100.0).round() as u32;
            let status_txt = format!("{}x{} · {}%", cur_res.0, cur_res.1, pct_now);
            let sw_txt = sc.measure_text(fonts, &status_txt, 11.0) + 24;
            let pill_x = content_x + content_w - sw_txt;
            sc.fill_rounded_rect(pill_x, 22, sw_txt, 24, 12, 0x162238, 255);
            sc.stroke_rounded_rect(pill_x, 22, sw_txt, 24, 12, 0x3B82F6, 175);
            sc.fill_circle(pill_x + 11, 34, 2.8, 0x38BDF8, 255);
            sc.draw_text(fonts, &status_txt, pill_x + 18, 38, 11.0, 0x93C5FD);

            // Card 1: Interface Scale
            sc.fill_vgradient_rounded_rect(content_x, 78, content_w, 116, 13, 0x1E2536, 0x181D2B, 255);
            sc.stroke_rounded_rect(content_x, 78, content_w, 116, 13, 0x2E3850, 255);
            sc.draw_top_specular(content_x, 79, content_w, 13, 0xFFFFFF, 26);

            sc.draw_text(fonts, "Interface Scale", content_x + 14, 102, 13.5, 0xF1F5F9);
            let dpi_now = (96.0 * active_scale).round() as u32;
            let live_lbl = format!("Applies live · {} DPI", dpi_now);
            let lw = sc.measure_text(fonts, &live_lbl, 11.5);
            sc.draw_text(
                fonts,
                &live_lbl,
                content_x + content_w - 14 - lw,
                102,
                11.5,
                0x10B981,
            );

            let sx0 = content_x + 14;
            let sy0 = 118;
            let btn_w = 83;
            let btn_h = 58;
            let btn_gap = 8;
            for (i, &preset) in SCALE_PRESETS.iter().enumerate() {
                let bx = sx0 + (i as i32) * (btn_w + btn_gap);
                let is_active = (preset - active_scale).abs() < 0.01;
                let is_hover = hover == SettingsHit::Scale(i);

                let (b_top, b_bot, b_border) = if is_active {
                    (0x3B82F6, 0x2563EB, 0x60A5FA)
                } else if is_hover {
                    (0x232C42, 0x1C2334, 0x475569)
                } else {
                    (0x161B26, 0x131722, 0x262F44)
                };
                sc.fill_vgradient_rounded_rect(bx, sy0, btn_w, btn_h, 11, b_top, b_bot, 255);
                if is_active {
                    sc.draw_top_specular(bx, sy0 + 1, btn_w, 11, 0xFFFFFF, 40);
                }
                sc.stroke_rounded_rect(bx, sy0, btn_w, btn_h, 11, b_border, 220);

                let pct = format!("{}%", (preset * 100.0).round() as u32);
                let pw = sc.measure_text(fonts, &pct, 14.5);
                sc.draw_text(
                    fonts,
                    &pct,
                    bx + (btn_w - pw) / 2,
                    sy0 + 26,
                    14.5,
                    if is_active { 0xFFFFFF } else { 0xF1F5F9 },
                );

                let dpi = format!("{} DPI", (96.0 * preset).round() as u32);
                let dw = sc.measure_text(fonts, &dpi, 10.5);
                sc.draw_text(
                    fonts,
                    &dpi,
                    bx + (btn_w - dw) / 2,
                    sy0 + 44,
                    10.5,
                    if is_active { 0xDBEAFE } else { 0x64748B },
                );
            }

            // Card 2: Display Resolution
            sc.fill_vgradient_rounded_rect(content_x, 208, content_w, 238, 13, 0x1E2536, 0x181D2B, 255);
            sc.stroke_rounded_rect(content_x, 208, content_w, 238, 13, 0x2E3850, 255);
            sc.draw_top_specular(content_x, 209, content_w, 13, 0xFFFFFF, 26);

            sc.draw_text(fonts, "Display Resolution", content_x + 14, 232, 13.5, 0xF1F5F9);
            let cur_lbl = format!("Current: {}x{}", cur_res.0, cur_res.1);
            let cw_lbl = sc.measure_text(fonts, &cur_lbl, 11.5);
            sc.draw_text(
                fonts,
                &cur_lbl,
                content_x + content_w - 14 - cw_lbl,
                232,
                11.5,
                0x94A3B8,
            );

            let rx0 = content_x + 15;
            let ry0 = 248;
            let card_w = 142;
            let card_h = 56;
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
                    (0x202D48, 0x182238, 0x3B82F6)
                } else if is_hover {
                    (0x22293A, 0x1B202E, 0x475569)
                } else {
                    (0x161B26, 0x131722, 0x262F44)
                };
                sc.fill_vgradient_rounded_rect(cx, cy, card_w, card_h, 11, c_top, c_bot, 255);
                sc.stroke_rounded_rect(cx, cy, card_w, card_h, 11, c_border, 225);
                if is_sel {
                    sc.stroke_rounded_rect(cx + 1, cy + 1, card_w - 2, card_h - 2, 10, 0x60A5FA, 180);
                }

                if is_live {
                    sc.fill_circle(cx + 12, cy + 14, 3.2, 0x10B981, 255);
                }

                let res_title = format!("{} x {}", rw, rh);
                let rtw = sc.measure_text(fonts, &res_title, 13.0);
                sc.draw_text(
                    fonts,
                    &res_title,
                    cx + (card_w - rtw) / 2,
                    cy + 26,
                    13.0,
                    if is_sel || is_live { 0xF8FAFC } else { 0xCBD5E1 },
                );

                let dw = sc.measure_text(fonts, desc, 10.5);
                sc.draw_text(
                    fonts,
                    desc,
                    cx + (card_w - dw) / 2,
                    cy + 44,
                    10.5,
                    if is_sel { 0x93C5FD } else { 0x64748B },
                );
            }

            sc.fill_rect(content_x + 14, 384, content_w - 28, 1, 0x263046, 255);

            let has_pending = selected_res != cur_res;
            let (foot_msg, foot_col) = if let Some(err) = status_err {
                (err.chars().take(48).collect::<String>(), 0xFB7185)
            } else if applying_res {
                ("Restarting Xvfb & reconnecting stream...".to_string(), 0x60A5FA)
            } else if has_pending {
                (
                    format!("Pending: {}x{} (restarts session)", selected_res.0, selected_res.1),
                    0x93C5FD,
                )
            } else {
                ("Scaling applies live; resolution restarts session".to_string(), 0x64748B)
            };
            sc.draw_text(fonts, &foot_msg, content_x + 14, 416, 11.0, foot_col);

            let apply_x = content_x + content_w - 14 - 144;
            let apply_y = 396;
            let apply_hover = hover == SettingsHit::ApplyResolution;
            if applying_res {
                sc.fill_vgradient_rounded_rect(apply_x, apply_y, 144, 32, 10, 0x1D4ED8, 0x1E40AF, 255);
                sc.stroke_rounded_rect(apply_x, apply_y, 144, 32, 10, 0x60A5FA, 210);
                let lw = sc.measure_text(fonts, "Applying...", 12.0);
                sc.draw_text(fonts, "Applying...", apply_x + (144 - lw) / 2, apply_y + 20, 12.0, 0xFFFFFF);
            } else if has_pending {
                let (top, bot) = if apply_hover {
                    (0x4F90F8, 0x3B82F6)
                } else {
                    (0x3B82F6, 0x2563EB)
                };
                sc.fill_vgradient_rounded_rect(apply_x, apply_y, 144, 32, 10, top, bot, 255);
                sc.draw_top_specular(apply_x, apply_y + 1, 144, 10, 0xFFFFFF, 40);
                sc.stroke_rounded_rect(apply_x, apply_y, 144, 32, 10, 0x60A5FA, 230);
                let lw = sc.measure_text(fonts, "Apply & Restart", 12.0);
                sc.draw_text(
                    fonts,
                    "Apply & Restart",
                    apply_x + (144 - lw) / 2,
                    apply_y + 20,
                    12.0,
                    0xFFFFFF,
                );
            } else {
                sc.fill_rounded_rect(apply_x, apply_y, 144, 32, 10, 0x182030, 255);
                sc.stroke_rounded_rect(apply_x, apply_y, 144, 32, 10, 0x293247, 210);
                let lw = sc.measure_text(fonts, "Applied", 12.0);
                sc.draw_text(fonts, "Applied", apply_x + (144 - lw) / 2, apply_y + 20, 12.0, 0x64748B);
            }
        }
        SettingsTab::About => {
            // Emblem header card
            sc.fill_vgradient_rounded_rect(content_x, 24, content_w, 78, 13, 0x1E2536, 0x181D2B, 255);
            sc.stroke_rounded_rect(content_x, 24, content_w, 78, 13, 0x2E3850, 255);
            sc.draw_top_specular(content_x, 25, content_w, 13, 0xFFFFFF, 28);
            if let Some(ico) = icons.get("preferences-system", a_ico_px) {
                sc.blit_rgba_scaled(content_x + 17, 40, ico.width, ico.height, &ico.data);
            } else {
                sc.fill_vgradient_rounded_rect(content_x + 16, 39, 48, 48, 13, 0x3B82F6, 0x6366F1, 255);
                sc.draw_top_specular(content_x + 16, 40, 48, 13, 0xFFFFFF, 45);
                sc.draw_text(fonts, "RX", content_x + 27, 69, 18.5, 0xFFFFFF);
            }
            sc.draw_text(fonts, &sys.hostname, content_x + 78, 57, 17.0, 0xF1F5F9);
            sc.draw_text(
                fonts,
                "rustx-web · Zero-Passthrough Pure-Rust Desktop",
                content_x + 78,
                77,
                12.0,
                0x94A3B8,
            );
            sc.fill_rounded_rect(content_x + content_w - 92, 51, 78, 22, 11, 0x14263E, 255);
            sc.stroke_rounded_rect(content_x + content_w - 92, 51, 78, 22, 11, 0x3B82F6, 170);
            sc.draw_text(fonts, "Static musl", content_x + content_w - 82, 66, 11.0, 0x60A5FA);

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
            sc.fill_rounded_rect(content_x, list_y, content_w, list_h, 13, 0x1B2130, 255);
            sc.stroke_rounded_rect(content_x, list_y, content_w, list_h, 13, 0x2A3348, 255);

            for (idx, (k, v)) in rows.iter().enumerate() {
                let ry = list_y + (idx as i32) * row_h;
                if idx > 0 {
                    sc.fill_rect(content_x + 16, ry, content_w - 32, 1, 0x252D40, 255);
                }
                sc.draw_text(fonts, k, content_x + 18, ry + 27, 13.0, 0x94A3B8);
                let vw = sc.measure_text(fonts, v, 12.5);
                sc.draw_text(fonts, v, content_x + content_w - vw - 18, ry + 27, 12.5, 0xF1F5F9);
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
    dot_col: u32,
) {
    if active {
        sc.fill_vgradient_rounded_rect(12, y, SIDEBAR_W - 24, 38, 10, 0x3B82F6, 0x2563EB, 255);
        sc.draw_top_specular(12, y + 1, SIDEBAR_W - 24, 10, 0xFFFFFF, 40);
    } else if hovered {
        sc.fill_rounded_rect(12, y, SIDEBAR_W - 24, 38, 10, 0x1E2536, 255);
        sc.stroke_rounded_rect(12, y, SIDEBAR_W - 24, 38, 10, 0x2D374E, 180);
    }
    if let Some(ico) = icons.get(icon_name, ico_px) {
        sc.blit_rgba_scaled(22, y + 11, ico.width, ico.height, &ico.data);
    } else {
        sc.fill_circle(31, y + 19, 4.5, if active { 0xFFFFFF } else { dot_col }, 255);
    }
    sc.draw_text(fonts, label, 46, y + 24, 13.5, 0xF1F5F9);
}
