use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const EMBEDDED_CATALOG: &str = include_str!("../../catalog.json");
const REMOTE_CATALOG_URL: &str =
    "https://raw.githubusercontent.com/maksa-git/rustx-web/master/catalog.json";

#[derive(Clone, Deserialize)]
pub struct Catalog {
    pub version: u32,
    pub bundles: Vec<Bundle>,
    pub apps: Vec<StoreApp>,
}

#[derive(Clone, Deserialize)]
pub struct Bundle {
    pub name: String,
    pub desc: String,
    pub color: String,
    pub apps: Vec<String>,
}

#[derive(Clone, Deserialize)]
pub struct StoreApp {
    pub id: String,
    pub name: String,
    pub category: String,
    pub desc: String,
    pub badge: String,
    pub color: String,
    pub source: String,
    pub apt: Vec<String>,
    pub pacman: Vec<String>,
    pub dnf: Vec<String>,
    pub apk: Vec<String>,
    pub check_bin: Vec<String>,
    pub check_pkg: String,
    pub launch: String,
    pub terminal: bool,
    pub desktop_fix: Vec<String>,
    pub upstream_cmd: String,
    pub remove_cmd: String,
    #[serde(default)]
    pub icon: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Category {
    All,
    Browsers,
    Dev,
    Files,
    System,
    Media,
    Graphics,
    Office,
    Comms,
    Security,
    Installed,
    AptSearch,
    Updates,
}

impl Category {
    pub const SIDEBAR_LIST: [Category; 13] = [
        Category::All,
        Category::Browsers,
        Category::Dev,
        Category::Files,
        Category::System,
        Category::Media,
        Category::Graphics,
        Category::Office,
        Category::Comms,
        Category::Security,
        Category::Installed,
        Category::AptSearch,
        Category::Updates,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::All => "All Apps",
            Category::Browsers => "Browsers",
            Category::Dev => "Dev & IDEs",
            Category::Files => "Files & Utils",
            Category::System => "System & TUI",
            Category::Media => "Media",
            Category::Graphics => "Graphics & 3D",
            Category::Office => "Office & Docs",
            Category::Comms => "Comms & Net",
            Category::Security => "Security & VPN",
            Category::Installed => "Installed",
            Category::AptSearch => "APT Search",
            Category::Updates => "Updates",
        }
    }

    pub fn key(self) -> Option<&'static str> {
        match self {
            Category::Browsers => Some("browsers"),
            Category::Dev => Some("dev"),
            Category::Files => Some("files"),
            Category::System => Some("system"),
            Category::Media => Some("media"),
            Category::Graphics => Some("graphics"),
            Category::Office => Some("office"),
            Category::Comms => Some("comms"),
            Category::Security => Some("security"),
            Category::All | Category::Installed | Category::AptSearch | Category::Updates => None,
        }
    }
}

#[derive(Clone, Serialize)]
pub struct InstalledPkgMeta {
    pub version: String,
    pub size_kb: u64,
}

pub fn cache_catalog_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home).join(".cache/rustx-store/catalog.json")
}

pub fn load_initial_catalog() -> Catalog {
    let embedded: Catalog =
        serde_json::from_str(EMBEDDED_CATALOG).expect("Embedded catalog.json invalid");
    let path = cache_catalog_path();
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(cached) = serde_json::from_str::<Catalog>(&raw) {
            if cached.version >= embedded.version && !cached.apps.is_empty() {
                return cached;
            }
        }
    }
    embedded
}

pub fn fetch_remote_catalog() -> Result<Catalog, String> {
    let out = Command::new("curl")
        .args(["-fsSL", "--max-time", "8", REMOTE_CATALOG_URL])
        .output()
        .map_err(|e| format!("curl failed: {}", e))?;
    if !out.status.success() {
        return Err("Could not reach catalog on GitHub".to_string());
    }
    let raw = String::from_utf8(out.stdout).map_err(|_| "Invalid UTF-8 catalog".to_string())?;
    let parsed: Catalog =
        serde_json::from_str(&raw).map_err(|e| format!("Invalid catalog JSON: {}", e))?;
    let embedded: Catalog =
        serde_json::from_str(EMBEDDED_CATALOG).expect("Embedded catalog.json invalid");
    if parsed.apps.is_empty() || parsed.version < embedded.version {
        return Ok(load_initial_catalog());
    }
    static REFRESH_ID: AtomicUsize = AtomicUsize::new(0);
    let path = cache_catalog_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Could not create catalog cache: {e}"))?;
    }
    let suffix = REFRESH_ID.fetch_add(1, Ordering::Relaxed);
    let temp = path.with_extension(format!("{}.{}.tmp", std::process::id(), suffix));
    let mut file = fs::OpenOptions::new().create_new(true).write(true).open(&temp)
        .map_err(|e| format!("Could not open catalog cache: {e}"))?;
    if let Err(error) = file.write_all(raw.as_bytes()).and_then(|()| fs::rename(&temp, &path)) {
        let _ = fs::remove_file(&temp);
        return Err(format!("Could not cache catalog: {error}"));
    }
    Ok(parsed)
}

pub fn installed_dpkg_meta() -> HashMap<String, InstalledPkgMeta> {
    let mut pkgs = HashMap::new();
    let Ok(out) = Command::new("dpkg-query")
        .args(["-W", "-f=${Package}\t${db:Status-Abbrev}\t${Version}\t${Installed-Size}\n"])
        .output()
    else {
        return pkgs;
    };
    if !out.status.success() {
        return pkgs;
    }
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let mut cols = line.split('\t');
        let (Some(name), Some(status), Some(ver), size_s) =
            (cols.next(), cols.next(), cols.next(), cols.next().unwrap_or("0"))
        else {
            continue;
        };
        if status.starts_with("ii") {
            let short_ver = ver
                .split(':')
                .last()
                .unwrap_or(ver)
                .split('-')
                .next()
                .unwrap_or(ver)
                .to_string();
            let size_kb = size_s.trim().parse::<u64>().unwrap_or(0);
            pkgs.insert(
                name.trim().to_string(),
                InstalledPkgMeta {
                    version: short_ver,
                    size_kb,
                },
            );
        }
    }
    pkgs
}

pub fn installed_dpkg_set() -> HashSet<String> {
    installed_dpkg_meta().into_keys().collect()
}

pub fn command_exists(cmd: &str) -> bool {
    if cmd.contains('/') {
        return Path::new(cmd).is_file();
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in path_var.split(':') {
            if Path::new(dir).join(cmd).is_file() {
                return true;
            }
        }
    }
    for extra in ["/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin"] {
        if Path::new(extra).join(cmd).is_file() {
            return true;
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if Path::new(&home).join(".local/bin").join(cmd).is_file() {
            return true;
        }
    }
    false
}

pub fn detect_installed(apps: &[StoreApp]) -> HashSet<String> {
    let pkgs = installed_dpkg_set();
    installed_apps(apps, |app| pkgs.contains(&app.check_pkg))
}

pub fn installed_apps(
    apps: &[StoreApp],
    has_package: impl Fn(&StoreApp) -> bool,
) -> HashSet<String> {
    let mut installed = HashSet::new();
    for app in apps {
        let by_pkg = has_package(app);
        let by_bin = !app.check_bin.is_empty()
            && app.check_bin.iter().any(|b| command_exists(b));
        if by_pkg || by_bin {
            installed.insert(app.id.clone());
        }
    }
    installed
}

#[inline]
pub fn parse_hex_color(s: &str) -> u32 {
    u32::from_str_radix(s.trim().trim_start_matches('#'), 16).unwrap_or(0x3B82F6)
}
