use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone)]
pub struct RgbaIcon {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

#[derive(Clone)]
pub struct AppEntry {
    pub name: String,
    pub comment: String,
    pub exec: String,
    pub icon_name: String,
    pub terminal: bool,
    pub color: u32,
}

pub struct IconCache {
    entries: HashMap<(String, u32), Option<RgbaIcon>>,
}

impl IconCache {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    pub fn get(&mut self, icon_name: &str, size: u32) -> Option<&RgbaIcon> {
        if icon_name.is_empty() {
            return None;
        }
        let key = (icon_name.to_string(), size);
        if !self.entries.contains_key(&key) {
            let loaded = resolve_icon_png(icon_name).and_then(|p| load_and_scale_png(&p, size));
            self.entries.insert(key.clone(), loaded);
        }
        self.entries.get(&key).and_then(|v| v.as_ref())
    }
}

fn resolve_icon_png(icon_name: &str) -> Option<PathBuf> {
    let direct = Path::new(icon_name);
    if direct.is_absolute() && direct.is_file() {
        if direct.extension().and_then(|e| e.to_str()) == Some("png") {
            return Some(direct.to_path_buf());
        }
        return None;
    }

    let themes = ["Papirus-Dark", "Papirus", "breeze-dark", "breeze", "Adwaita", "hicolor", "gnome", "Tango"];
    let sizes = ["48x48", "64x64", "32x32", "128x128", "256x256", "24x24", "48", "64", "32"];
    let cats = ["apps", "categories", "places", "utilities", "devices", "actions", "status"];

    for theme in themes {
        for size in sizes {
            for cat in cats {
                let p1 = PathBuf::from(format!("/usr/share/icons/{}/{}/{}/{}.png", theme, size, cat, icon_name));
                if p1.is_file() {
                    return Some(p1);
                }
                let p2 = PathBuf::from(format!("/usr/share/icons/{}/{}/{}/{}.png", theme, cat, size, icon_name));
                if p2.is_file() {
                    return Some(p2);
                }
            }
        }
    }

    let pixmap = PathBuf::from(format!("/usr/share/pixmaps/{}.png", icon_name));
    if pixmap.is_file() {
        return Some(pixmap);
    }
    let pixmap_raw = PathBuf::from(format!("/usr/share/pixmaps/{}", icon_name));
    if pixmap_raw.is_file() && pixmap_raw.extension().and_then(|e| e.to_str()) == Some("png") {
        return Some(pixmap_raw);
    }

    None
}

fn load_and_scale_png(path: &Path, target: u32) -> Option<RgbaIcon> {
    let file = File::open(path).ok()?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let raw = &buf[..info.buffer_size()];

    let sw = info.width;
    let sh = info.height;
    if sw == 0 || sh == 0 {
        return None;
    }

    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => raw.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((sw * sh * 4) as usize);
            for c in raw.chunks_exact(3) {
                out.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((sw * sh * 4) as usize);
            for c in raw.chunks_exact(2) {
                out.extend_from_slice(&[c[0], c[0], c[0], c[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((sw * sh * 4) as usize);
            for &g in raw {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        _ => return None,
    };

    if sw == target && sh == target {
        return Some(RgbaIcon {
            width: sw,
            height: sh,
            data: rgba,
        });
    }

    // Smooth bilinear resize to target x target
    let mut scaled = vec![0u8; (target * target * 4) as usize];
    let x_ratio = sw as f32 / target as f32;
    let y_ratio = sh as f32 / target as f32;
    for ty in 0..target {
        let fy = (ty as f32 + 0.5) * y_ratio - 0.5;
        let y0 = (fy.floor() as i32).clamp(0, sh as i32 - 1) as u32;
        let y1 = (y0 + 1).min(sh - 1);
        let wy = (fy - y0 as f32).clamp(0.0, 1.0);
        for tx in 0..target {
            let fx = (tx as f32 + 0.5) * x_ratio - 0.5;
            let x0 = (fx.floor() as i32).clamp(0, sw as i32 - 1) as u32;
            let x1 = (x0 + 1).min(sw - 1);
            let wx = (fx - x0 as f32).clamp(0.0, 1.0);

            let i00 = ((y0 * sw + x0) * 4) as usize;
            let i10 = ((y0 * sw + x1) * 4) as usize;
            let i01 = ((y1 * sw + x0) * 4) as usize;
            let i11 = ((y1 * sw + x1) * 4) as usize;
            let dst = ((ty * target + tx) * 4) as usize;

            for c in 0..4 {
                let top = rgba[i00 + c] as f32 * (1.0 - wx) + rgba[i10 + c] as f32 * wx;
                let bot = rgba[i01 + c] as f32 * (1.0 - wx) + rgba[i11 + c] as f32 * wx;
                scaled[dst + c] = (top * (1.0 - wy) + bot * wy).clamp(0.0, 255.0) as u8;
            }
        }
    }

    Some(RgbaIcon {
        width: target,
        height: target,
        data: scaled,
    })
}

pub fn scan_applications() -> Vec<AppEntry> {
    let mut entries = Vec::new();
    let mut seen = HashSet::new();

    let mut dirs = vec!["/usr/share/applications".to_string()];
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(format!("{}/.local/share/applications", home));
    }

    let palette: [u32; 6] = [0x3584E4, 0x2EC27E, 0xE5A50A, 0x9141AC, 0xE66100, 0x62A0EA];

    for dir in dirs {
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        for item in read_dir.flatten() {
            let path = item.path();
            if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                continue;
            }
            if let Some(app) = parse_desktop_file(&path, &palette) {
                let key = app.name.to_lowercase();
                if seen.insert(key) {
                    entries.push(app);
                }
            }
        }
    }

    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    if !entries.iter().any(|e| e.name.to_lowercase().contains("terminal")) {
        entries.insert(
            0,
            AppEntry {
                name: "Terminal".to_string(),
                comment: "Open command line shell".to_string(),
                exec: detect_terminal_cmd(),
                icon_name: "utilities-terminal".to_string(),
                terminal: false,
                color: 0x3584E4,
            },
        );
    }

    entries
}

fn parse_desktop_file(path: &Path, palette: &[u32; 6]) -> Option<AppEntry> {
    let content = fs::read_to_string(path).ok()?;
    let mut in_entry = false;
    let mut name = None;
    let mut comment = String::new();
    let mut exec = None;
    let mut icon_name = String::new();
    let mut terminal = false;
    let mut no_display = false;
    let mut hidden = false;
    let mut entry_type = String::new();

    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match k {
            "Type" => entry_type = v.to_string(),
            "Name" if name.is_none() => name = Some(v.to_string()),
            "Comment" if comment.is_empty() => comment = v.to_string(),
            "Exec" if exec.is_none() => exec = Some(clean_exec(v)),
            "Icon" if icon_name.is_empty() => icon_name = v.to_string(),
            "Terminal" => terminal = v.eq_ignore_ascii_case("true"),
            "NoDisplay" => no_display = v.eq_ignore_ascii_case("true"),
            "Hidden" => hidden = v.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }

    if entry_type != "Application" || no_display || hidden {
        return None;
    }

    let name = name?;
    let exec = exec?;
    if exec.is_empty() {
        return None;
    }

    let hash: usize = name.bytes().map(|b| b as usize).sum();
    let color = palette[hash % palette.len()];

    Some(AppEntry {
        name,
        comment,
        exec,
        icon_name,
        terminal,
        color,
    })
}

fn clean_exec(raw: &str) -> String {
    raw.split_whitespace()
        .filter(|tok| {
            !matches!(
                *tok,
                "%f" | "%F" | "%u" | "%U" | "%d" | "%D" | "%n" | "%N" | "%i" | "%c" | "%k" | "%v" | "%m"
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn command_exists(bin: &str) -> bool {
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in path_var.split(':') {
            let full = Path::new(dir).join(bin);
            if full.is_file() {
                return true;
            }
        }
    }
    false
}

pub fn detect_terminal_cmd() -> String {
    for cmd in ["xfce4-terminal", "gnome-terminal", "konsole", "alacritty", "lxterminal", "xterm"] {
        if command_exists(cmd) {
            if cmd == "xterm" {
                return "xterm -u8 -fa 'DejaVu Sans Mono' -fs 11 -bg '#1e1e1e' -fg '#ffffff'".to_string();
            }
            return cmd.to_string();
        }
    }
    "xterm".to_string()
}

pub fn detect_files_cmd() -> Option<(String, String)> {
    for (cmd, icon) in [
        ("nautilus", "org.gnome.Nautilus"),
        ("thunar", "org.xfce.thunar"),
        ("dolphin", "system-file-manager"),
        ("pcmanfm", "system-file-manager"),
    ] {
        if command_exists(cmd) {
            return Some((cmd.to_string(), icon.to_string()));
        }
    }
    None
}

pub fn detect_browser_cmd() -> Option<(String, String)> {
    for (cmd, icon) in [
        ("firefox-esr", "firefox-esr"),
        ("firefox", "firefox"),
        ("chromium", "chromium"),
        ("chromium-browser", "chromium"),
        ("google-chrome", "google-chrome"),
    ] {
        if command_exists(cmd) {
            return Some((cmd.to_string(), icon.to_string()));
        }
    }
    None
}

pub fn launch_command(cmd: &str, in_terminal: bool) {
    let full_cmd = if in_terminal {
        let term = detect_terminal_cmd();
        format!("{} -e sh -c '{}'", term, cmd.replace('\'', "'\\''"))
    } else {
        cmd.to_string()
    };

    let _ = Command::new("sh")
        .arg("-c")
        .arg(format!("nohup {} >/dev/null 2>&1 &", full_cmd))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn read_ram_usage_mb() -> String {
    let Ok(meminfo) = fs::read_to_string("/proc/meminfo") else {
        return String::new();
    };
    let mut total_kb: u64 = 0;
    let mut avail_kb: u64 = 0;
    for line in meminfo.lines() {
        if line.starts_with("MemTotal:") {
            total_kb = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        } else if line.starts_with("MemAvailable:") {
            avail_kb = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        }
    }
    if total_kb == 0 {
        return String::new();
    }
    let used_mb = total_kb.saturating_sub(avail_kb) / 1024;
    format!("{} MB", used_mb)
}
