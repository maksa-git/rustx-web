use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Clone, Debug)]
pub struct AppEntry {
    pub name: String,
    pub comment: String,
    pub exec: String,
    pub terminal: bool,
    pub color: u32,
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

    // Ensure at least Terminal is always present even in ultra-minimal containers
    if !entries.iter().any(|e| e.name.to_lowercase().contains("terminal")) {
        entries.insert(
            0,
            AppEntry {
                name: "Terminal".to_string(),
                comment: "Open command line shell".to_string(),
                exec: detect_terminal_cmd(),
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
        terminal,
        color,
    })
}

fn clean_exec(raw: &str) -> String {
    raw.split_whitespace()
        .filter(|tok| !matches!(*tok, "%f" | "%F" | "%u" | "%U" | "%d" | "%D" | "%n" | "%N" | "%i" | "%c" | "%k" | "%v" | "%m"))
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

pub fn detect_files_cmd() -> Option<String> {
    for cmd in ["nautilus", "thunar", "dolphin", "pcmanfm", "pcmanfm-qt"] {
        if command_exists(cmd) {
            return Some(cmd.to_string());
        }
    }
    None
}

pub fn detect_browser_cmd() -> Option<String> {
    for cmd in ["firefox-esr", "firefox", "chromium", "chromium-browser", "google-chrome"] {
        if command_exists(cmd) {
            return Some(cmd.to_string());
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
