use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

pub(super) const DESKTOP: &str = "desktop";
pub(super) const PRIMARY: &str = "primary-desktop";

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Mode {
    Setup,
    Portal,
    #[default]
    Desktop,
}

impl Mode {
    pub fn read(contents: &str) -> Result<Self> {
        match value(contents, "MODE").unwrap_or("desktop") {
            "setup" => Ok(Self::Setup),
            "portal" => Ok(Self::Portal),
            "desktop" => Ok(Self::Desktop),
            mode => bail!("Invalid MODE: {mode}"),
        }
    }

    pub fn transition(self, next: Self, completing_setup: bool) -> Result<()> {
        if next == Self::Setup || (self == Self::Setup) != completing_setup {
            bail!("Invalid setup or mode transition");
        }
        Ok(())
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Setup => "setup",
            Self::Portal => "portal",
            Self::Desktop => "desktop",
        }
    }
}

pub(super) fn value<'a>(contents: &'a str, key: &str) -> Option<&'a str> {
    contents
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(name, _)| name.trim() == key)
        .map(|(_, value)| value.trim().trim_matches('"'))
        .last()
}

#[derive(Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RunMode {
    #[default]
    OnDemand,
    AlwaysOn,
}

#[derive(Clone, Deserialize, PartialEq, Serialize)]
pub(super) struct App {
    pub id: String,
    pub name: String,
    pub command: String,
    pub port: u16,
    #[serde(default)]
    pub run_mode: RunMode,
    #[serde(default = "idle_timeout")]
    pub idle_timeout_secs: u64,
    #[serde(default = "default_true")]
    pub auto_restart: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

fn idle_timeout() -> u64 {
    300
}

fn default_true() -> bool {
    true
}

impl App {
    pub fn desktop(id: &str, port: u16) -> Self {
        Self {
            id: id.into(),
            name: "Desktop Session".into(),
            command: String::new(),
            port,
            run_mode: RunMode::OnDemand,
            idle_timeout_secs: idle_timeout(),
            auto_restart: false,
            enabled: true,
            icon: None,
            env: BTreeMap::new(),
        }
    }

    pub fn is_desktop(&self) -> bool {
        matches!(self.id.as_str(), DESKTOP | PRIMARY)
    }

    // Presentation and idle-timeout changes are live; preserve the user's work.
    pub fn same_runner(&self, other: &Self) -> bool {
        self.id == other.id
            && self.enabled == other.enabled
            && self.port == other.port
            && self.command == other.command
            && self.env == other.env
            && self.auto_restart == other.auto_restart
            && self.run_mode == other.run_mode
    }
}

#[cfg(test)]
#[test]
fn kiosk_reopen_is_default_and_explicit_opt_out_round_trips() {
    let mut json = serde_json::json!({"id":"demo","name":"Demo","port":8081,"command":"demo"});
    let app: App = serde_json::from_value(json.clone()).unwrap();
    assert!(app.auto_restart);
    json["auto_restart"] = false.into();
    let app: App = serde_json::from_value(json).unwrap();
    assert!(!app.auto_restart);
    assert_eq!(serde_json::to_value(app).unwrap()["auto_restart"], false);
    assert!(!App::desktop(DESKTOP, 8089).auto_restart);
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Settings {
    #[serde(default)]
    pub apps: Vec<App>,
    pub desktop: App,
}

impl Settings {
    pub fn defaults(main_port: u16) -> Self {
        Self {
            apps: Vec::new(),
            desktop: App::desktop(DESKTOP, if main_port == 8089 { 8090 } else { 8089 }),
        }
    }

    pub fn all(&self) -> impl Iterator<Item = &App> {
        self.apps.iter().chain(std::iter::once(&self.desktop))
    }

    pub fn validate(&self, main_port: u16) -> Result<()> {
        if self.desktop.id != DESKTOP
            || !self.desktop.command.is_empty()
            || !self.desktop.env.is_empty()
        {
            bail!("The built-in desktop session has a fixed command");
        }
        if self.apps.len() > 128 {
            bail!("At most 128 apps can be pinned");
        }
        let mut ports = HashSet::from([main_port]);
        let mut ids = HashSet::from([PRIMARY]);
        for app in self.all() {
            if app.id.is_empty()
                || app.id.len() > 80
                || !app
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                || !ids.insert(app.id.as_str())
            {
                bail!("Invalid or duplicate app ID: {}", app.id);
            }
            if app.port == 0 || !ports.insert(app.port) {
                bail!("Invalid or duplicate port: {}", app.port);
            }
            if app.name.trim().is_empty()
                || app.name.len() > 120
                || (!app.is_desktop() && app.command.trim().is_empty())
                || app.command.contains('\0')
                || app.command.len() > 8192
                || !(1..=86400).contains(&app.idle_timeout_secs)
            {
                bail!("Invalid name, command or idle timeout for {}", app.id);
            }
            if app
                .env
                .iter()
                .any(|(key, val)| key.is_empty() || key.contains(['=', '\0']) || val.contains('\0'))
            {
                bail!("Invalid environment for {}", app.id);
            }
            // The runner receives the serialized app in a single environment
            // entry. Leave headroom under Linux's per-string exec limit.
            if serde_json::to_vec(app)?.len() > 120 * 1024 {
                bail!("App configuration is too large for {}", app.id);
            }
        }
        Ok(())
    }
}

pub(super) fn settings_path(contents: &str) -> PathBuf {
    std::env::var_os("RUSTX_PORTAL_CONFIG")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            value(contents, "PORTAL_CONFIG")
                .filter(|path| !path.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/home/desk".into()))
                .join(".config/rustx-web/portal.json")
        })
}

pub(super) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    let file_name = path
        .file_name()
        .context("Target path has no filename")?;
    let file_name_c =
        CString::new(file_name.as_bytes()).context("Target filename contains NUL byte")?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(parent)
        .context("Open parent directory for atomic write")?;
    let dir_fd = dir.as_raw_fd();

    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    let mode = if unsafe {
        libc::fstatat(
            dir_fd,
            file_name_c.as_ptr(),
            &mut stat,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } == 0
    {
        let kind = stat.st_mode & libc::S_IFMT;
        if kind == libc::S_IFLNK {
            bail!("Refusing to overwrite symlink: {}", path.display());
        }
        if kind != libc::S_IFREG {
            bail!("Target path is not a regular file: {}", path.display());
        }
        stat.st_mode & 0o777
    } else {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::ENOENT) {
            return Err(err).context("Inspect destination file");
        }
        0o600
    };

    let temp_name = format!(".rustx-{}.tmp", super::auth::random_token()?);
    let temp_name_c =
        CString::new(temp_name.as_bytes()).context("Temp filename contains NUL byte")?;
    let fd = unsafe {
        libc::openat(
            dir_fd,
            temp_name_c.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            mode,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error()).context("Create temporary file");
    }
    let mut file = unsafe { fs::File::from_raw_fd(fd) };
    let result = (|| {
        // Ensure exact preserved mode regardless of process umask.
        if unsafe { libc::fchmod(file.as_raw_fd(), mode) } == -1 {
            return Err(std::io::Error::last_os_error()).context("Set file mode");
        }
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if unsafe { libc::renameat(dir_fd, temp_name_c.as_ptr(), dir_fd, file_name_c.as_ptr()) }
            == -1
        {
            return Err(std::io::Error::last_os_error()).context("Replace destination file");
        }
        dir.sync_all().context("Sync parent directory")?;
        Ok(())
    })();
    if result.is_err() {
        unsafe { libc::unlinkat(dir_fd, temp_name_c.as_ptr(), 0) };
    }
    result
}

pub(super) fn persist_mode(path: &Path, mode: Mode, password_spec: Option<&str>) -> Result<()> {
    let current = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error).context("Read service configuration"),
    };
    let mut contents = String::new();
    for line in current.lines() {
        if let Some((key, _)) = line.split_once('=') {
            let key = key.trim();
            if key == "MODE" || (key == "AUTH_PASSWORD" && password_spec.is_some()) {
                continue;
            }
        }
        contents.push_str(line);
        contents.push('\n');
    }
    contents.push_str(&format!("MODE={}\n", mode.name()));
    if let Some(password_spec) = password_spec {
        contents.push_str(&format!("AUTH_PASSWORD=\"{password_spec}\"\n"));
    }
    atomic_write(path, contents.as_bytes()).context("Save service configuration")
}

#[derive(Serialize)]
pub(super) struct InstalledApp {
    name: String,
    command: String,
    icon: Option<String>,
}

fn shell_quote(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', "'\\''"))
}

fn desktop_exec(exec: &str, name: &str, icon: Option<&str>, path: &Path) -> Option<String> {
    let mut quoted = false;
    let mut argument = String::new();
    let mut args = Vec::new();
    let mut chars = exec.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => quoted = !quoted,
            '\\' => argument.push(chars.next()?),
            ch if ch.is_ascii_whitespace() && !quoted => {
                if !argument.is_empty() {
                    args.push(std::mem::take(&mut argument));
                }
            }
            ch => argument.push(ch),
        }
    }
    if quoted {
        return None;
    }
    if !argument.is_empty() {
        args.push(argument);
    }
    let mut expanded = Vec::new();
    for arg in args {
        match arg.as_str() {
            "%f" | "%F" | "%u" | "%U" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => {}
            "%i" => {
                if let Some(icon) = icon {
                    expanded.extend(["--icon".into(), shell_quote(icon)]);
                }
            }
            "%c" => expanded.push(shell_quote(name)),
            "%k" => expanded.push(shell_quote(path.to_str()?)),
            _ => {
                if arg.replace("%%", "").contains('%') {
                    return None;
                }
                expanded.push(shell_quote(&arg.replace("%%", "%")));
            }
        }
    }
    (!expanded.is_empty()).then(|| format!("exec {}", expanded.join(" ")))
}

fn parse_desktop_entry(text: &str, path: &Path) -> Option<InstalledApp> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let (_, entry) = normalized.split_once("[Desktop Entry]")?;
    let entry = entry.split("\n[").next().unwrap_or_default();
    if value(entry, "Type") != Some("Application")
        || ["Hidden", "NoDisplay", "Terminal"]
            .iter()
            .any(|key| value(entry, key) == Some("true"))
    {
        return None;
    }
    let (Some(name), Some(exec)) = (value(entry, "Name"), raw_value(entry, "Exec")) else {
        return None;
    };
    let icon = value(entry, "Icon");
    let command = desktop_exec(exec, name, icon, path)?;
    Some(InstalledApp {
        name: name.into(),
        command,
        icon: icon.map(str::to_owned),
    })
}

pub(super) fn discover() -> Vec<InstalledApp> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));
    let system = std::env::var_os("XDG_DATA_DIRS")
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for base in home.into_iter().chain(std::env::split_paths(&system)) {
        let applications = base.join("applications");
        let mut dirs = vec![applications.clone()];
        while let Some(dir) = dirs.pop() {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    dirs.push(path);
                    continue;
                }
                if path.extension().is_none_or(|ext| ext != "desktop") {
                    continue;
                }
                let Ok(file) = OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&path)
                else {
                    continue;
                };
                if !file
                    .metadata()
                    .is_ok_and(|meta| meta.is_file() && meta.len() <= 1024 * 1024)
                {
                    continue;
                }
                let mut text = String::new();
                use std::io::Read;
                if file
                    .take(1024 * 1024 + 1)
                    .read_to_string(&mut text)
                    .is_err()
                    || text.len() > 1024 * 1024
                {
                    continue;
                }
                let id = path
                    .strip_prefix(&applications)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('/', "-");
                if !seen.insert(id) {
                    continue;
                }
                if let Some(app) = parse_desktop_entry(&text, &path) {
                    apps.push(app);
                }
            }
        }
    }
    apps.sort_by_cached_key(|app| app.name.to_lowercase());
    apps
}

fn raw_value<'a>(contents: &'a str, key: &str) -> Option<&'a str> {
    contents.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name == key).then(|| value.trim())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn validates_reserved_ports_and_ids() {
        let mut settings = Settings::defaults(8089);
        assert!(settings.validate(8089).is_ok());
        let mut app = App::desktop("wireshark", 8081);
        app.command = "wireshark".into();
        settings.apps.push(app);
        assert!(settings.validate(8089).is_ok());
        for port in [0, 8089, settings.desktop.port] {
            settings.apps[0].port = port;
            assert!(settings.validate(8089).is_err());
        }
        settings.apps[0].port = 8081;
        settings.apps[0].id = DESKTOP.into();
        assert!(settings.validate(8089).is_err());
    }

    #[test]
    fn setup_transitions_and_legacy_default() {
        assert_eq!(Mode::read("HTTP_PORT=8080\n").unwrap(), Mode::Desktop);
        assert_eq!(Mode::read("MODE=\"setup\"\n").unwrap(), Mode::Setup);
        assert!(Mode::read("MODE=invalid").is_err());
        assert!(Mode::Setup.transition(Mode::Portal, true).is_ok());
        assert!(Mode::Setup.transition(Mode::Desktop, true).is_ok());
        assert!(Mode::Setup.transition(Mode::Portal, false).is_err());
        assert!(Mode::Portal.transition(Mode::Desktop, false).is_ok());
        assert!(Mode::Desktop.transition(Mode::Setup, false).is_err());
        assert!(Mode::Desktop.transition(Mode::Portal, true).is_err());
    }

    #[test]
    fn desktop_exec_does_not_interpret_shell_syntax() {
        assert_eq!(
            desktop_exec(
                "\"/path with spaces/app\" %F \"$(anything)\" %% %c",
                "A's App",
                None,
                Path::new("test.desktop")
            )
            .unwrap(),
            "exec '/path with spaces/app' '$(anything)' '%' 'A'\\''s App'"
        );
    }

    #[test]
    fn parse_desktop_entry_handles_crlf_sections() {
        let crlf = "[Desktop Entry]\r\nType=Application\r\nName=CRLF App\r\nExec=/usr/bin/demo\r\nIcon=demo\r\n[Desktop Action Alt]\r\nName=Ignored\r\nHidden=true\r\nExec=/bin/false\r\n";
        let app = parse_desktop_entry(crlf, Path::new("/tmp/demo.desktop")).unwrap();
        assert_eq!(app.name, "CRLF App");
        assert_eq!(app.command, "exec '/usr/bin/demo'");
        assert_eq!(app.icon.as_deref(), Some("demo"));
    }

    #[test]
    fn atomic_write_preserves_mode_and_rejects_symlinks() {
        let dir = std::env::temp_dir().join(format!(
            "rustx-cfg-test-{}",
            super::super::auth::random_token().unwrap()
        ));
        fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join("config.conf");
        atomic_write(&file_path, b"first").unwrap();
        assert_eq!(
            fs::metadata(&file_path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::set_permissions(&file_path, fs::Permissions::from_mode(0o640)).unwrap();
        atomic_write(&file_path, b"second").unwrap();
        assert_eq!(fs::read(&file_path).unwrap(), b"second");
        assert_eq!(
            fs::metadata(&file_path).unwrap().permissions().mode() & 0o777,
            0o640
        );
        let link_path = dir.join("link.conf");
        std::os::unix::fs::symlink(&file_path, &link_path).unwrap();
        assert!(atomic_write(&link_path, b"clobber").is_err());
        assert_eq!(fs::read(&file_path).unwrap(), b"second");
        let _ = fs::remove_dir_all(&dir);
    }
}
