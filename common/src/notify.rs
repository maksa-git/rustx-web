use std::fs;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub const NOTIFY_SOCK_PATH: &str = "/tmp/rustx-notify.sock";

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
    let Ok(mut stream) = UnixStream::connect(NOTIFY_SOCK_PATH) else {
        return;
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
    let _ = writeln!(
        stream,
        "{{\"app\":\"{}\",\"icon\":\"{}\",\"summary\":\"{}\",\"body\":\"{}\",\"timeout_ms\":{}}}",
        escape_json(app),
        escape_json(icon),
        escape_json(summary),
        escape_json(body),
        timeout_ms
    );
}

/// Signals any running `rustx-shell` instance (`SIGUSR2`) to reload trash badge & custom wallpaper.
pub fn notify_shell_reload() {
    let _ = Command::new("pkill")
        .args(["-USR2", "-x", "rustx-shell"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

pub fn write_custom_wallpaper_to_conf(conf_path: &Path, img_path: &Path) -> Result<(), String> {
    let abs = fs::canonicalize(img_path).unwrap_or_else(|_| img_path.to_path_buf());
    if !abs.is_file() {
        return Err(format!("Image file not found: {}", abs.display()));
    }
    let abs_str = abs.to_string_lossy().into_owned();
    if let Some(parent) = conf_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let mut lines = Vec::new();
    let mut saved: Vec<String> = vec![abs_str.clone()];
    if let Ok(raw) = fs::read_to_string(conf_path) {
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
    }

    lines.push(format!("CUSTOM_WALLPAPER={}", abs_str));
    lines.push(format!("CUSTOM_WALLPAPERS={}", saved.join("|")));

    let mut out = lines.join("\n");
    out.push('\n');
    let tmp = conf_path.with_extension("conf.tmp");
    if fs::write(&tmp, &out).is_ok() && fs::rename(&tmp, conf_path).is_ok() {
        return Ok(());
    }
    let _ = fs::remove_file(&tmp);
    fs::write(conf_path, out).map_err(|e| format!("Failed saving wallpaper config: {}", e))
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
        assert!(txt.contains(&format!("CUSTOM_WALLPAPER={}\n", fs::canonicalize(&img2).unwrap().display())));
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
