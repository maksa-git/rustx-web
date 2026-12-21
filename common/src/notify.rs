use crate::shell_files::{read_config, write_config};
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};

pub const MAX_NOTIFICATION: usize = 16 * 1024;

// Both the stream worker and desktop apps inherit DISPLAY. Never route a message
// without one to whichever desktop happened to start last.
pub fn notification_path() -> io::Result<PathBuf> {
    let display = std::env::var("DISPLAY").unwrap_or_default();
    notification_path_for_display(&display)
}

pub fn notification_path_for_display(display: &str) -> io::Result<PathBuf> {
    let uid = unsafe { libc::geteuid() };
    let dir = PathBuf::from(format!("/tmp/rustx-notify-{uid}"));
    let path = display_path(&dir, display)?;
    match fs::DirBuilder::new().mode(0o700).create(&dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let meta = fs::symlink_metadata(&dir)?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "unsafe notification directory",
        ));
    }
    Ok(path)
}

fn display_path(dir: &Path, display: &str) -> io::Result<PathBuf> {
    if display.is_empty() || display.len() > 36 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid DISPLAY",
        ));
    }
    let name: String = display.bytes().map(|b| format!("{b:02x}")).collect();
    Ok(dir.join(name))
}

fn send(message: &[u8]) -> io::Result<()> {
    let socket = UnixDatagram::unbound()?;
    socket.set_nonblocking(true)?;
    socket.send_to(message, notification_path()?)?;
    Ok(())
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Sends a best-effort notification toast to the active `rustx-shell` socket listener.
pub fn send_toast(app: &str, icon: &str, summary: &str, body: &str, timeout_ms: u64) {
    let message = format!(
        "{{\"app\":\"{}\",\"icon\":\"{}\",\"summary\":\"{}\",\"body\":\"{}\",\"timeout_ms\":{}}}",
        escape_json(&app.chars().take(128).collect::<String>()),
        escape_json(&icon.chars().take(512).collect::<String>()),
        escape_json(&summary.chars().take(512).collect::<String>()),
        escape_json(&body.chars().take(2048).collect::<String>()),
        timeout_ms
    );
    let _ = send(message.as_bytes());
}

/// Reload the trash badge and wallpaper on this display only.
pub fn notify_shell_reload() {
    let _ = send(b"reload");
}

pub fn write_custom_wallpaper_to_conf(conf_path: &Path, img_path: &Path) -> Result<(), String> {
    let abs = fs::canonicalize(img_path).unwrap_or_else(|_| img_path.to_path_buf());
    if !abs.is_file() {
        return Err(format!("Image file not found: {}", abs.display()));
    }
    let abs_str = abs.to_string_lossy().into_owned();
    if abs_str.contains(['\r', '\n', '|']) || abs.to_str().is_none() {
        return Err("Wallpaper path cannot be represented in settings.conf".into());
    }
    if let Some(parent) = conf_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let mut lines = Vec::new();
    let mut saved: Vec<String> = vec![abs_str.clone()];
    let raw = match read_config(conf_path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("Failed reading wallpaper config: {e}")),
    };
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("CUSTOM_WALLPAPER=") {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("CUSTOM_WALLPAPERS=") {
            for item in rest.split('|') {
                let s = item.trim();
                if !s.is_empty()
                    && s != abs_str
                    && Path::new(s).is_file()
                    && !saved.iter().any(|existing| existing == s)
                    && saved.len() < 6
                {
                    saved.push(s.to_string());
                }
            }
            continue;
        }
        if !trimmed.is_empty() {
            lines.push(line.to_string());
        }
    }
    lines.push(format!("CUSTOM_WALLPAPER={}", abs_str));
    lines.push(format!("CUSTOM_WALLPAPERS={}", saved.join("|")));

    let mut out = lines.join("\n");
    out.push('\n');
    write_config(conf_path, &out).map_err(|e| format!("Failed saving wallpaper config: {}", e))
}

/// Persists `CUSTOM_WALLPAPER` + `CUSTOM_WALLPAPERS` in `~/.config/rustx-shell/settings.conf`
/// while preserving all existing settings keys, then wakes `rustx-shell` live.
pub fn write_custom_wallpaper_setting(path: &Path) -> Result<(), String> {
    let home = std::env::var("HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/tmp".to_string());
    let conf_path = PathBuf::from(home).join(".config/rustx-shell/settings.conf");
    write_custom_wallpaper_to_conf(&conf_path, path)?;
    notify_shell_reload();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    #[test]
    fn notifications_are_display_scoped() {
        let dir = Path::new("/tmp/test");
        assert!(display_path(dir, "").is_err());
        assert_ne!(
            display_path(dir, ":1").unwrap(),
            display_path(dir, ":2").unwrap()
        );
        assert_eq!(display_path(dir, "unix/:0").unwrap().parent(), Some(dir));
    }

    #[test]
    fn write_custom_wallpaper_preserves_other_keys_and_dedups() {
        let nanos = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("rustx_wp_conf_{}", nanos));
        fs::create_dir_all(&dir).unwrap();
        let img1 = dir.join("wall1.png");
        let img2 = dir.join("wall2.png");
        fs::write(&img1, b"png").unwrap();
        fs::write(&img2, b"png").unwrap();
        let conf = dir.join("settings.conf");
        fs::write(
            &conf,
            format!(
                "WALLPAPER=2\nSCALE=1.25\nKEYBOARD_LAYOUT=de\nKEYBOARD_LAYOUTS=de,us\nACCENT=1\nCUSTOM_WALLPAPER={}\nCUSTOM_WALLPAPERS={}|/nonexistent/old.png\n",
                img1.display(),
                img1.display()
            ),
        )
        .unwrap();

        write_custom_wallpaper_to_conf(&conf, &img2).unwrap();
        let txt = fs::read_to_string(&conf).unwrap();
        assert!(txt.contains("WALLPAPER=2\n"));
        assert!(txt.contains("SCALE=1.25\n"));
        assert!(txt.contains("KEYBOARD_LAYOUT=de\n"));
        assert!(txt.contains("KEYBOARD_LAYOUTS=de,us\n"));
        assert!(txt.contains(&format!(
            "CUSTOM_WALLPAPER={}\n",
            fs::canonicalize(&img2).unwrap().display()
        )));
        let expected_list = format!(
            "CUSTOM_WALLPAPERS={}|{}\n",
            fs::canonicalize(&img2).unwrap().display(),
            fs::canonicalize(&img1).unwrap().display()
        );
        assert!(txt.contains(&expected_list), "got: {}", txt);
        assert!(!txt.contains("/nonexistent/old.png"));

        let _ = fs::remove_dir_all(&dir);
    }
}
