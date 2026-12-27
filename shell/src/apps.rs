pub use rustx_common::icons::RgbaIcon;
use rustx_common::icons::{decode_scale_png, rasterize_svg};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use rustx_common::shell_files::{read_config, read_regular, write_config};

include!(concat!(env!("OUT_DIR"), "/embedded_shell_icons.rs"));

#[derive(Clone)]
pub struct AppEntry {
    pub desktop_id: String,
    pub wm_class: String,
    pub name: String,
    pub comment: String,
    pub exec: String,
    pub icon_name: String,
    pub terminal: bool,
    pub color: u32,
}

#[derive(Clone, PartialEq, Eq)]
pub struct PinnedApp {
    pub id: String,
    pub name: String,
    pub exec: String,
    pub icon_name: String,
    pub terminal: bool,
    pub color: u32,
}

pub fn sanitize_id(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '.')
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

pub fn exec_binary_name(exec: &str) -> String {
    let mut skip_next = false;
    for tok in shlex::split(exec).unwrap_or_default() {
        if skip_next {
            skip_next = false;
            continue;
        }
        let cleaned = tok.as_str();
        if cleaned.is_empty() || cleaned == "env" {
            continue;
        }
        if cleaned == "-u" {
            skip_next = true;
            continue;
        }
        if cleaned.starts_with('-') {
            continue;
        }
        if cleaned.contains('=') && !cleaned.starts_with('/') {
            continue;
        }
        let fname = Path::new(cleaned)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(cleaned);
        return sanitize_id(fname);
    }
    String::new()
}

pub fn color_for_name(name: &str) -> u32 {
    let palette: [u32; 9] = [
        0x3584E4, 0x2190A4, 0x3A944A, 0xC88800, 0xED5B00,
        0xE62D42, 0xD56199, 0x9141AC, 0x6F8396,
    ];
    let hash: usize = name.bytes().map(|b| b as usize).sum();
    palette[hash % palette.len()]
}

pub fn glyph_for_name(name: &str, icon_name: &str) -> String {
    match icon_name {
        "__rustx_terminal__" | "rustx-terminal" => return ">_".to_string(),
        "__rustx_store__" | "rustx-store" => return "ST".to_string(),
        "__rustx_notepad__" | "rustx-notepad" => return "NP".to_string(),
        "__rustx_files__" | "rustx-files" => return "FL".to_string(),
        "__rustx_archive__" | "rustx-archive" => return "AR".to_string(),
        "__rustx_monitor__" | "rustx-monitor" => return "MN".to_string(),
        "__rustx_video__" | "rustx-video" => return "VD".to_string(),
        "__rustx_photo__" | "rustx-photo" => return "PH".to_string(),
        "__rustx_audio__" | "rustx-audio" => return "AU".to_string(),
        "__rustx_documents__" | "rustx-documents" => return "DC".to_string(),
        "__rustx_shot__" | "rustx-shot" => return "SC".to_string(),
        "__rustx_calc__" | "rustx-calc" => return "CL".to_string(),
        "__rustx_trash__" | "__rustx_trash_full__" | "rustx-trash" | "rustx-trash-full" => return "TR".to_string(),
        _ => {}
    }
    name.chars()
        .find(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase().to_string())
        .unwrap_or_else(|| "A".to_string())
}

pub fn ids_match(a: &str, b: &str) -> bool {
    a == b || (a == "firefox" && b == "firefox-esr") || (a == "firefox-esr" && b == "firefox")
}

impl AppEntry {
    pub fn app_id(&self) -> String {
        if self.exec == "__rustx_settings__" {
            return "__rustx_settings__".to_string();
        }
        if !self.wm_class.is_empty() {
            return self.wm_class.clone();
        }
        if !self.desktop_id.is_empty() {
            return self.desktop_id.clone();
        }
        let bin = exec_binary_name(&self.exec);
        if !bin.is_empty() {
            bin
        } else {
            sanitize_id(&self.name)
        }
    }

    pub fn to_pinned(&self) -> PinnedApp {
        PinnedApp {
            id: self.app_id(),
            name: self.name.clone(),
            exec: self.exec.clone(),
            icon_name: self.icon_name.clone(),
            terminal: self.terminal,
            color: self.color,
        }
    }

    pub fn matches_window(&self, wm_class: Option<&str>, wm_instance: Option<&str>, title: &str) -> bool {
        if self.exec == "__rustx_settings__" {
            return false;
        }
        if wm_class.is_none() && wm_instance.is_none() {
            return !title.is_empty() && title.eq_ignore_ascii_case(&self.name);
        }

        let mut candidates = Vec::new();
        if !self.wm_class.is_empty() {
            candidates.push(self.wm_class.as_str());
        }
        if !self.desktop_id.is_empty() {
            candidates.push(self.desktop_id.as_str());
            if let Some((_, last)) = self.desktop_id.rsplit_once('.') {
                if !last.is_empty() {
                    candidates.push(last);
                }
            }
        }
        let bin = exec_binary_name(&self.exec);
        let is_term_wrapper = bin == "rustx-terminal" && self.desktop_id != "rustx-terminal";
        if !bin.is_empty()
            && !is_term_wrapper
            && !matches!(
                bin.as_str(),
                "sh" | "bash" | "dash" | "env" | "flatpak" | "python" | "python3"
            )
        {
            candidates.push(bin.as_str());
        }

        for wkey in [wm_class, wm_instance].into_iter().flatten() {
            for &cand in &candidates {
                if ids_match(cand, wkey) {
                    return true;
                }
            }
        }
        false
    }
}

pub struct IconCache {
    entries: HashMap<(String, u32), (u64, Option<RgbaIcon>)>,
    cap: usize,
    clock: u64,
}

impl IconCache {
    pub fn new() -> Self {
        Self::with_capacity(512)
    }

    fn with_capacity(cap: usize) -> Self {
        Self {
            entries: HashMap::new(),
            cap,
            clock: 0,
        }
    }

    fn insert_entry(&mut self, key: (String, u32), val: Option<RgbaIcon>) {
        if self.cap == 0 {
            return;
        }
        if self.entries.len() >= self.cap && !self.entries.contains_key(&key) {
            if let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(k, _)| k.clone())
            {
                self.entries.remove(&oldest);
            }
        }
        self.clock = self.clock.wrapping_add(1);
        self.entries.insert(key, (self.clock, val));
    }

    pub fn get(&mut self, icon_name: &str, size: u32) -> Option<&RgbaIcon> {
        if icon_name.is_empty() || icon_name.len() > 4096 || size == 0 {
            return None;
        }
        let key = (icon_name.to_string(), size);
        if !self.entries.contains_key(&key) {
            let loaded = match resolve_icon_source(icon_name) {
                Some(IconSource::EmbeddedSvg(bytes)) => rasterize_svg(bytes, size),
                Some(IconSource::FileSvg(path)) => {
                    read_regular(&path, 8 * 1024 * 1024).ok().and_then(|b| rasterize_svg(&b, size))
                }
                Some(IconSource::FilePng(path)) => {
                    read_regular(&path, 8 * 1024 * 1024).ok().and_then(|b| decode_scale_png(&b, size))
                }
                None => None,
            };
            // App classes, notification icons and scale changes can all create new keys.
            self.insert_entry(key.clone(), loaded);
        }
        self.clock = self.clock.wrapping_add(1);
        let used = self.clock;
        let entry = self.entries.get_mut(&key)?;
        entry.0 = used;
        entry.1.as_ref()
    }

    pub fn get_first(&mut self, names: &[&str], size: u32) -> Option<&RgbaIcon> {
        let mut chosen: Option<String> = None;
        for &name in names {
            if self.get(name, size).is_some() {
                chosen = Some(name.to_string());
                break;
            }
        }
        chosen.and_then(|name| self.entries.get(&(name, size)).and_then(|(_, v)| v.as_ref()))
    }
}

enum IconSource {
    EmbeddedSvg(&'static [u8]),
    FileSvg(PathBuf),
    FilePng(PathBuf),
}

fn canonical_icon_aliases(icon_name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let trimmed = icon_name.trim();
    let mapped = match trimmed {
        "__rustx_terminal__" | "utilities-terminal" => Some("rustx-terminal"),
        "__rustx_store__" | "system-software-install" => Some("rustx-store"),
        "__rustx_notepad__" => Some("rustx-notepad"),
        "__rustx_files__" => Some("rustx-files"),
        "__rustx_archive__" => Some("rustx-archive"),
        "__rustx_monitor__" => Some("rustx-monitor"),
        "__rustx_video__" => Some("rustx-video"),
        "__rustx_photo__" => Some("rustx-photo"),
        "__rustx_audio__" => Some("rustx-audio"),
        "__rustx_documents__" => Some("rustx-documents"),
        "__rustx_shot__" => Some("rustx-shot"),
        "__rustx_calc__" => Some("rustx-calc"),
        "__rustx_trash__" | "user-trash" => Some("rustx-trash"),
        "__rustx_trash_full__" | "user-trash-full" => Some("rustx-trash-full"),
        "__rustx_settings__" => Some("preferences-system"),
        "__rustx_logo__" | "rustx-logo" | "rustx-web" | "rustx-shell" => Some("rustx-logo"),
        "__rustx_launcher__" | "view-app-grid" | "applications-all" => Some("rustx-launcher"),
        "gvim" => Some("vim"),
        "firefox" => Some("firefox-esr"),
        "code" | "visual-studio-code" => Some("vscode"),
        "codium" => Some("vscodium"),
        "obs" | "com.obsproject.Studio" => Some("obs-studio"),
        "nvim" => Some("neovim"),
        "ghb" | "fr.handbrake.ghb" => Some("handbrake"),
        "google-chrome-stable" => Some("google-chrome"),
        "brave-browser" => Some("brave"),
        "vivaldi-stable" => Some("vivaldi"),
        "zen" => Some("zen-browser"),
        "dbeaver-ce" => Some("dbeaver"),
        "transmission-gtk" | "transmission-qt" => Some("transmission"),
        "telegram-desktop" => Some("telegram"),
        "localsend_app" => Some("localsend"),
        "calibre-gui" => Some("calibre"),
        "godot3" => Some("godot"),
        "wireshark" | "nmap" => Some("wireshark-nmap"),
        "pcmanfm-qt" => Some("pcmanfm"),
        "org.xfce.thunar" => Some("thunar"),
        "org.xfce.mousepad" => Some("mousepad"),
        "org.gnome.meld" => Some("meld"),
        "org.gnome.Evince" => Some("evince"),
        "org.gnome.baobab" => Some("baobab"),
        "org.gnome.gThumb" => Some("gthumb"),
        "org.remmina.Remmina" => Some("remmina"),
        "org.flameshot.Flameshot" => Some("flameshot"),
        "chromium-browser" => Some("chromium"),
        "chatgpt" | "ChatGPT" => Some("codex-gui"),
        "claude-desktop" | "claude" => Some("claude-gui"),
        "antigravity" | "Antigravity" => Some("antigravity-gui"),
        _ => None,
    };
    if let Some(m) = mapped {
        out.push(m.to_string());
    }
    if !trimmed.is_empty() {
        out.push(trimmed.to_string());
        let low = sanitize_id(trimmed);
        if !low.is_empty() && !out.contains(&low) {
            out.push(low.clone());
        }
        if low.starts_with("python3") && !out.iter().any(|s| s == "python3") {
            out.push("python3".to_string());
        }
        if let Some(short) = low.strip_suffix(".desktop") {
            if !short.is_empty() && !out.iter().any(|s| s == short) {
                out.push(short.to_string());
            }
        }
        if let Some((_, tail)) = trimmed.rsplit_once('.') {
            let tail_low = sanitize_id(tail);
            if !tail_low.is_empty() && !out.contains(&tail_low) {
                out.push(tail_low);
            }
        }
    }
    out
}

fn check_icon_pair(dir: &str, stem: &str) -> Option<IconSource> {
    let svg = PathBuf::from(format!("{}/{}.svg", dir, stem));
    if svg.is_file() {
        return Some(IconSource::FileSvg(svg));
    }
    let png = PathBuf::from(format!("{}/{}.png", dir, stem));
    if png.is_file() {
        return Some(IconSource::FilePng(png));
    }
    None
}

fn resolve_icon_source(icon_name: &str) -> Option<IconSource> {
    let direct = Path::new(icon_name);
    if direct.is_absolute() && direct.is_file() {
        return match direct.extension().and_then(|e| e.to_str()) {
            Some("svg") => Some(IconSource::FileSvg(direct.to_path_buf())),
            Some("png") => Some(IconSource::FilePng(direct.to_path_buf())),
            _ => None,
        };
    }

    if icon_name.contains('/') {
        return None;
    }
    let aliases = canonical_icon_aliases(icon_name);

    // 1. Embedded core desktop icons + /usr/local/share/rustx-icons (102 apps + system SVGs)
    for alias in &aliases {
        if let Some(bytes) = get_embedded_shell_icon(alias) {
            return Some(IconSource::EmbeddedSvg(bytes));
        }
        if let Some(found) = check_icon_pair("/usr/local/share/rustx-icons", alias) {
            return Some(found);
        }
    }

    // 2. Standard Linux icon themes (~/.local/share/icons + /usr/share/icons)
    let mut bases = vec!["/usr/share/icons".to_string()];
    if let Ok(home) = std::env::var("HOME") {
        bases.insert(0, format!("{}/.local/share/icons", home));
    }
    let themes = ["Papirus-Dark", "Papirus", "hicolor", "Adwaita", "breeze-dark", "breeze", "gnome"];
    let sizes = ["scalable", "64x64", "48x48", "128x128", "256x256", "32x32", "24x24", "48", "64", "32"];
    let cats = ["apps", "categories", "places", "utilities", "devices", "actions", "status"];

    for alias in &aliases {
        for base in &bases {
            for theme in themes {
                for size in sizes {
                    for cat in cats {
                        if let Some(found) = check_icon_pair(&format!("{}/{}/{}/{}", base, theme, size, cat), alias) {
                            return Some(found);
                        }
                        if let Some(found) = check_icon_pair(&format!("{}/{}/{}/{}", base, theme, cat, size), alias) {
                            return Some(found);
                        }
                    }
                }
            }
        }
        if let Some(found) = check_icon_pair("/usr/share/pixmaps", alias) {
            return Some(found);
        }
        let raw_pix = PathBuf::from(format!("/usr/share/pixmaps/{}", alias));
        if raw_pix.is_file() {
            match raw_pix.extension().and_then(|e| e.to_str()) {
                Some("svg") => return Some(IconSource::FileSvg(raw_pix)),
                Some("png") => return Some(IconSource::FilePng(raw_pix)),
                _ => {}
            }
        }
    }

    None
}

pub fn scan_applications() -> Vec<AppEntry> {
    let mut entries = Vec::new();
    let mut seen = HashSet::new();

    let mut dirs = vec!["/usr/share/applications".to_string()];
    if let Ok(home) = std::env::var("HOME") {
        dirs.insert(0, format!("{}/.local/share/applications", home));
    }

    for dir in dirs {
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        for item in read_dir.flatten() {
            let path = item.path();
            if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                continue;
            }
            // A user entry with Hidden=true also masks the system entry.
            if !path.is_file() || !seen.insert(item.file_name()) {
                continue;
            }
            if let Some(app) = parse_desktop_file(&path) {
                entries.push(app);
            }
        }
    }

    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    if !seen.contains(std::ffi::OsStr::new("rustx-terminal.desktop"))
        && !entries.iter().any(|e| e.name.to_lowercase().contains("terminal")) {
        entries.insert(
            0,
            AppEntry {
                desktop_id: "rustx-terminal".to_string(),
                wm_class: "rustx-terminal".to_string(),
                name: "RustX Terminal".to_string(),
                comment: "Pure-Rust lightweight X11 terminal".to_string(),
                exec: detect_terminal_cmd(),
                icon_name: "__rustx_terminal__".to_string(),
                terminal: false,
                color: 0x3584E4,
            },
        );
    }

    const FALLBACK_BUILTIN_APPS: &[(&str, &str, &str, &str, u32)] = &[
        ("rustx-store", "RustX Store", "Curated bulk App Store (102 apps, 1-click bundles & updates)", "__rustx_store__", 0x3A944A),
        ("rustx-files", "RustX Files", "Pure-Rust file manager with archive actions", "__rustx_files__", 0x3584E4),
        ("rustx-notepad", "RustX Notepad", "Lightweight multi-tab text & code editor", "__rustx_notepad__", 0x9141AC),
        ("rustx-archive", "RustX Archive", "Archive manager (ZIP, TAR, 7Z, RAR)", "__rustx_archive__", 0xC88800),
        ("rustx-monitor", "RustX Monitor", "Live system telemetry, process & storage monitor", "__rustx_monitor__", 0x2190A4),
        ("rustx-photo", "RustX Photo", "Fast image viewer with zoom, rotate & slideshow", "__rustx_photo__", 0x3584E4),
        ("rustx-audio", "RustX Audio", "Audio player with 24-band spectrum & queue", "__rustx_audio__", 0x9141AC),
        ("rustx-video", "RustX Video", "Video player powered by FFmpeg & PulseAudio", "__rustx_video__", 0xE62D42),
        ("rustx-documents", "RustX Documents", "Universal PDF, Office, Spreadsheet, Slides & E-Book reader", "__rustx_documents__", 0xE62D42),
        ("rustx-shot", "RustX Shot", "Screenshot capture & annotation studio", "__rustx_shot__", 0x2190A4),
        ("rustx-calc", "RustX Calc", "6-mode Scientific, Programmer, Graphing & Unit calculator", "__rustx_calc__", 0x3A944A),
    ];
    let mut added_fallback = false;
    for &(id, name, comment, icon, color) in FALLBACK_BUILTIN_APPS {
        let bin_path = format!("/usr/local/bin/{}", id);
        if !seen.contains(std::ffi::OsStr::new(&format!("{id}.desktop")))
            && !entries.iter().any(|e| e.app_id() == id || e.desktop_id == id)
            && Path::new(&bin_path).is_file()
        {
            entries.push(AppEntry {
                desktop_id: id.to_string(),
                wm_class: id.to_string(),
                name: name.to_string(),
                comment: comment.to_string(),
                exec: bin_path,
                icon_name: icon.to_string(),
                terminal: false,
                color,
            });
            added_fallback = true;
        }
    }
    if added_fallback {
        entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    }

    entries
}

fn parse_desktop_file(path: &Path) -> Option<AppEntry> {
    let content = read_config(path).ok()?;
    let desktop_id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(sanitize_id)
        .unwrap_or_default();
    let mut in_entry = false;
    let mut name = None;
    let mut comment = String::new();
    let mut exec = None;
    let mut icon_name = String::new();
    let mut wm_class = String::new();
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
            "Exec" if exec.is_none() => exec = Some(v.trim().to_owned()),
            "Icon" if icon_name.is_empty() => icon_name = v.to_string(),
            "StartupWMClass" if wm_class.is_empty() => wm_class = sanitize_id(v),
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

    if icon_name.is_empty() || icon_name.ends_with(".xpm") {
        icon_name = if !wm_class.is_empty() {
            wm_class.clone()
        } else if !desktop_id.is_empty() {
            desktop_id.clone()
        } else {
            exec_binary_name(&exec)
        };
    }

    let color = color_for_name(&name);

    Some(AppEntry {
        desktop_id,
        wm_class,
        name,
        comment,
        exec,
        icon_name,
        terminal,
        color,
    })
}

fn expand_field_codes(arg: &str) -> Option<String> {
    let mut out = String::with_capacity(arg.len());
    let mut chars = arg.chars();
    let mut stripped = false;
    while let Some(c) = chars.next() {
        if c == '%' {
            match chars.next() {
                Some('%') => out.push('%'),
                Some(code)
                    if matches!(
                        code,
                        'f' | 'F' | 'u' | 'U' | 'd' | 'D' | 'n' | 'N' | 'i' | 'c' | 'k' | 'v' | 'm'
                    ) =>
                {
                    stripped = true;
                }
                Some(other) => {
                    out.push('%');
                    out.push(other);
                }
                None => out.push('%'),
            }
        } else {
            out.push(c);
        }
    }
    if stripped && out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn desktop_args(raw: &str) -> Option<Vec<String>> {
    let args: Vec<String> = shlex::split(raw)?
        .into_iter()
        .filter_map(|arg| expand_field_codes(&arg))
        .collect();
    args.first().is_some_and(|s| !s.is_empty()).then_some(args)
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
    if Path::new("/usr/local/bin/rustx-terminal").is_file() {
        return "/usr/local/bin/rustx-terminal".to_string();
    }
    if command_exists("rustx-terminal") {
        return "rustx-terminal".to_string();
    }
    "/usr/local/bin/rustx-terminal".to_string()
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

#[derive(Default)]
pub struct Launches(Vec<Child>);

impl Launches {
    pub fn launch(&mut self, cmd: &str, in_terminal: bool) {
        let Some(args) = desktop_args(cmd) else {
            rustx_common::notify::send_toast("RustX", "rustx-logo", "Cannot launch app", "Invalid application command", 3500);
            return;
        };
        if in_terminal {
            self.spawn(Command::new(detect_terminal_cmd()).arg("-e").args(args));
        } else {
            self.spawn(Command::new(&args[0]).args(&args[1..]));
        }
    }

    pub fn spawn_shell(&mut self, script: &str) {
        self.spawn(Command::new("sh").args(["-c", script]));
    }

    fn spawn(&mut self, command: &mut Command) {
        match command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(child) => self.0.push(child),
            Err(e) => rustx_common::notify::send_toast("RustX", "rustx-logo", "Cannot launch app", &e.to_string(), 3500),
        }
    }

    // Reap only our launches. Screenshot and update workers wait on their own children.
    pub fn reap(&mut self) {
        self.0.retain_mut(|child| matches!(child.try_wait(), Ok(None)));
    }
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

fn pinned_conf_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home).join(".config/rustx-shell/pinned.conf")
}

pub fn default_pinned_apps(all_apps: &[AppEntry]) -> Vec<PinnedApp> {
    let mut pins = Vec::new();
    if let Some(term) = all_apps.iter().find(|a| {
        let id = a.app_id();
        id == "rustx-terminal" || a.icon_name == "__rustx_terminal__"
    }) {
        pins.push(term.to_pinned());
    } else {
        pins.push(PinnedApp {
            id: "rustx-terminal".to_string(),
            name: "RustX Terminal".to_string(),
            exec: detect_terminal_cmd(),
            icon_name: "__rustx_terminal__".to_string(),
            terminal: false,
            color: 0x3584E4,
        });
    }

    for &(id, name, icon, color) in &[
        ("rustx-store", "RustX Store", "__rustx_store__", 0x3A944Au32),
        ("rustx-files", "RustX Files", "__rustx_files__", 0x3584E4u32),
        ("rustx-notepad", "RustX Notepad", "__rustx_notepad__", 0x9141ACu32),
    ] {
        let bin_path = format!("/usr/local/bin/{}", id);
        if let Some(app) = all_apps
            .iter()
            .find(|a| a.app_id() == id || a.icon_name == icon)
        {
            pins.push(app.to_pinned());
        } else if Path::new(&bin_path).is_file() {
            pins.push(PinnedApp {
                id: id.to_string(),
                name: name.to_string(),
                exec: bin_path,
                icon_name: icon.to_string(),
                terminal: false,
                color,
            });
        }
    }

    if let Some((browser_cmd, browser_icon)) = detect_browser_cmd() {
        if let Some(app) = all_apps
            .iter()
            .find(|a| exec_binary_name(&a.exec) == browser_cmd || a.app_id() == browser_cmd)
        {
            pins.push(app.to_pinned());
        } else {
            pins.push(PinnedApp {
                id: browser_cmd.clone(),
                name: browser_cmd.clone(),
                exec: browser_cmd,
                icon_name: browser_icon,
                terminal: false,
                color: 0xED5B00,
            });
        }
    }

    if let Some(settings) = all_apps.iter().find(|a| a.exec == "__rustx_settings__") {
        pins.push(settings.to_pinned());
    } else {
        pins.push(PinnedApp {
            id: "__rustx_settings__".to_string(),
            name: "RustX Settings".to_string(),
            exec: "__rustx_settings__".to_string(),
            icon_name: "preferences-system".to_string(),
            terminal: false,
            color: 0x6F8396,
        });
    }

    pins
}

pub fn load_pinned_apps(all_apps: &[AppEntry]) -> Vec<PinnedApp> {
    let path = pinned_conf_path();
    if !path.exists() {
        return default_pinned_apps(all_apps);
    }
    let Ok(content) = read_config(&path) else {
        return default_pinned_apps(all_apps);
    };

    let mut pins = Vec::new();
    let mut seen = HashSet::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 3 {
            continue;
        }
        let id = sanitize_id(cols[0]);
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }
        let name = cols[1].trim().to_string();
        let exec = cols[2].trim().to_string();
        if name.is_empty() || exec.is_empty() {
            continue;
        }
        let mut icon_name = cols.get(3).map(|s| s.trim().to_string()).unwrap_or_default();
        let terminal = cols
            .get(4)
            .map(|s| s.trim().eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let color = cols
            .get(5)
            .and_then(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok())
            .unwrap_or_else(|| color_for_name(&name));

        if icon_name.is_empty() {
            if let Some(app) = all_apps.iter().find(|a| a.app_id() == id) {
                icon_name = app.icon_name.clone();
            }
        }

        pins.push(PinnedApp {
            id,
            name,
            exec,
            icon_name,
            terminal,
            color,
        });
    }
    pins
}

fn clean_tsv_field(s: &str) -> String {
    s.chars()
        .filter(|&c| c != '\t' && c != '\n' && c != '\r')
        .collect()
}

pub fn save_pinned_apps(pins: &[PinnedApp]) {
    let path = pinned_conf_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut out = String::from("# rustx-shell pinned dock apps\n");
    for p in pins {
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{:06X}\n",
            clean_tsv_field(&p.id),
            clean_tsv_field(&p.name),
            clean_tsv_field(&p.exec),
            clean_tsv_field(&p.icon_name),
            p.terminal,
            p.color & 0xFFFFFF
        ));
    }
    if let Err(e) = write_config(&path, &out) {
        eprintln!("Failed to save pinned apps: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_preserves_argument_boundaries_and_literal_metacharacters() {
        let args = desktop_args(r#""/path with spaces/bin" "two  words" %U "$HOME" %% ";" "#).unwrap();
        assert_eq!(args, ["/path with spaces/bin", "two  words", "$HOME", "%", ";"]);
        assert!(desktop_args("app \"unterminated").is_none());
        assert!(desktop_args("%F").is_none());
        assert_eq!(exec_binary_name(r#""/path with spaces/bin" %U"#), "bin");
    }

    #[test]
    fn desktop_args_strips_embedded_field_codes_and_preserves_escaped_percent() {
        let args = desktop_args(r#"app --url=%u file=%f %f%u prefix%Usuffix %%u %%%u %20"#).unwrap();
        assert_eq!(args, ["app", "--url=", "file=", "prefixsuffix", "%u", "%", "%20"]);
        assert!(desktop_args("%f%u").is_none());
    }

    #[test]
    fn icon_cache_evicts_least_recently_used_entry() {
        let mut cache = IconCache::with_capacity(2);
        cache.insert_entry(("a".to_string(), 16), None);
        cache.insert_entry(("b".to_string(), 16), None);
        // Touch "a" so "b" becomes least recently used.
        assert!(cache.get("a", 16).is_none());
        cache.insert_entry(("c".to_string(), 16), None);
        assert!(cache.entries.contains_key(&("a".to_string(), 16)));
        assert!(cache.entries.contains_key(&("c".to_string(), 16)));
        assert!(!cache.entries.contains_key(&("b".to_string(), 16)));
        assert_eq!(cache.entries.len(), 2);
    }

    #[test]
    fn launch_reaping_leaves_other_workers_alone() {
        let mut worker = Command::new("sh").args(["-c", "exit 7"]).spawn().unwrap();
        let mut launches = Launches::default();
        launches.launch("true", false);
        assert_eq!(launches.0.len(), 1);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !launches.0.is_empty() {
            launches.reap();
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(worker.wait().unwrap().code(), Some(7));
    }
}
