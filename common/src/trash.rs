use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

/// One item stored in the FreeDesktop XDG Trash (`$XDG_DATA_HOME/Trash`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashEntry {
    pub trash_name: String,
    pub file_path: PathBuf,
    pub info_path: PathBuf,
    pub orig_path: PathBuf,
    pub deleted_at: String,
    pub size: u64,
    pub is_dir: bool,
}

/// Returns the base XDG Trash directory (`$XDG_DATA_HOME/Trash` or `~/.local/share/Trash`).
pub fn trash_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("Trash");
        }
    }
    let home = std::env::var("HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/tmp".to_string());
    PathBuf::from(home).join(".local/share/Trash")
}

/// Returns the XDG Trash `files/` directory.
pub fn trash_files_dir() -> PathBuf {
    trash_dir().join("files")
}

/// Returns the XDG Trash `info/` directory.
pub fn trash_info_dir() -> PathBuf {
    trash_dir().join("info")
}

/// Returns the number of top-level entries currently in Trash (`0` if absent).
pub fn trash_count() -> usize {
    trash_count_in(&trash_dir())
}

pub fn trash_count_in(root: &Path) -> usize {
    let Ok(rd) = fs::read_dir(root.join("files")) else {
        return 0;
    };
    rd.flatten().count()
}

fn format_local_iso8601_now() -> String {
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return "1970-01-01T00:00:00".to_string();
        }
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        )
    }
}

fn percent_encode_path(path: &Path) -> String {
    let bytes = path.as_os_str().as_bytes();
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        let safe = matches!(
            b,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/'
        );
        if safe {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_path(raw: &str) -> PathBuf {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    PathBuf::from(OsStr::from_bytes(&out))
}

fn normalize_abs_path(path: &Path) -> Result<PathBuf, String> {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| format!("Failed resolving working dir: {}", e))?
            .join(path)
    };
    let mut out = PathBuf::new();
    for comp in joined.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(s) => out.push(s),
        }
    }
    if out.as_os_str().is_empty() {
        Ok(PathBuf::from("/"))
    } else {
        Ok(out)
    }
}

fn parse_trashinfo(info_path: &Path) -> (Option<PathBuf>, String) {
    let Ok(raw) = fs::read_to_string(info_path) else {
        return (None, String::new());
    };
    let mut in_section = false;
    let mut orig = None;
    let mut deleted = String::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_section = trimmed == "[Trash Info]";
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some(val) = trimmed.strip_prefix("Path=") {
            if !val.is_empty() {
                let p = percent_decode_path(val);
                if p.is_absolute() {
                    orig = Some(p);
                }
            }
        } else if let Some(val) = trimmed.strip_prefix("DeletionDate=") {
            deleted = val.trim().to_string();
        }
    }
    (orig, deleted)
}

fn copy_path_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(src).map_err(|e| format!("Stat {} failed: {}", src.display(), e))?;
    if meta.file_type().is_symlink() {
        let target = fs::read_link(src).map_err(|e| format!("Readlink failed: {}", e))?;
        std::os::unix::fs::symlink(&target, dst).map_err(|e| format!("Symlink failed: {}", e))?;
        return Ok(());
    }
    if meta.is_dir() {
        fs::create_dir_all(dst).map_err(|e| format!("mkdir {} failed: {}", dst.display(), e))?;
        for entry in fs::read_dir(src).map_err(|e| e.to_string())?.flatten() {
            copy_path_recursive(&entry.path(), &dst.join(entry.file_name()))?;
        }
    } else {
        fs::copy(src, dst).map_err(|e| format!("Copy {} failed: {}", src.display(), e))?;
    }
    Ok(())
}

fn remove_path_recursive(path: &Path) -> Result<(), String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("Stat {} failed: {}", path.display(), e)),
    };
    if meta.file_type().is_dir() {
        fs::remove_dir_all(path).map_err(|e| format!("Remove dir {} failed: {}", path.display(), e))
    } else {
        fs::remove_file(path).map_err(|e| format!("Remove {} failed: {}", path.display(), e))
    }
}

fn move_across_filesystems(src: &Path, dst: &Path) -> Result<(), String> {
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    copy_path_recursive(src, dst)?;
    if let Err(e) = remove_path_recursive(src) {
        let _ = remove_path_recursive(dst);
        return Err(e);
    }
    Ok(())
}

fn candidate_name(base: &str, idx: usize, is_dir: bool) -> String {
    if idx <= 1 {
        return base.to_string();
    }
    if is_dir {
        return format!("{} ({})", base, idx);
    }
    let p = Path::new(base);
    match (
        p.file_stem().and_then(|s| s.to_str()),
        p.extension().and_then(|s| s.to_str()),
    ) {
        (Some(stem), Some(ext)) if !stem.is_empty() && !ext.is_empty() => {
            format!("{} ({}).{}", stem, idx, ext)
        }
        _ => format!("{} ({})", base, idx),
    }
}

fn unique_restore_dest(orig: &Path, is_dir: bool) -> PathBuf {
    if fs::symlink_metadata(orig).is_err() {
        return orig.to_path_buf();
    }
    let parent = orig.parent().unwrap_or_else(|| Path::new("/"));
    let name = orig
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("restored");
    for idx in 2..10_000usize {
        let cand = parent.join(candidate_name(name, idx, is_dir));
        if fs::symlink_metadata(&cand).is_err() {
            return cand;
        }
    }
    parent.join(format!("{}.restored", name))
}

/// Lists all entries currently inside XDG Trash, sorted newest deletion first.
pub fn trash_list() -> Vec<TrashEntry> {
    trash_list_in(&trash_dir())
}

pub fn trash_list_in(root: &Path) -> Vec<TrashEntry> {
    let files_dir = root.join("files");
    let info_dir = root.join("info");
    let Ok(rd) = fs::read_dir(&files_dir) else {
        return Vec::new();
    };
    let home_fallback = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/"));

    let mut out = Vec::new();
    for item in rd.flatten() {
        let file_path = item.path();
        let trash_name = item.file_name().to_string_lossy().into_owned();
        let info_path = info_dir.join(format!("{}.trashinfo", trash_name));
        let (parsed_orig, deleted_at) = parse_trashinfo(&info_path);
        let orig_path = parsed_orig.unwrap_or_else(|| home_fallback.join(&trash_name));
        let meta = fs::symlink_metadata(&file_path).ok();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        let size = if is_dir {
            0
        } else {
            meta.as_ref().map(|m| m.len()).unwrap_or(0)
        };
        out.push(TrashEntry {
            trash_name,
            file_path,
            info_path,
            orig_path,
            deleted_at,
            size,
            is_dir,
        });
    }

    out.sort_by(|a, b| {
        b.deleted_at
            .cmp(&a.deleted_at)
            .then_with(|| a.trash_name.to_lowercase().cmp(&b.trash_name.to_lowercase()))
    });
    out
}

/// Moves `src` into the FreeDesktop XDG Trash and notifies `rustx-shell`.
pub fn trash_move(src: &Path) -> Result<TrashEntry, String> {
    trash_move_in(&trash_dir(), src, true)
}

pub fn trash_move_in(root: &Path, src: &Path, notify: bool) -> Result<TrashEntry, String> {
    let abs_src = normalize_abs_path(src)?;
    if abs_src == Path::new("/") {
        return Err("Cannot move / to Trash".to_string());
    }
    let abs_root = normalize_abs_path(root)?;
    if abs_src == abs_root || abs_src.starts_with(&abs_root) {
        return Err("Item is already inside Trash".to_string());
    }
    let meta =
        fs::symlink_metadata(&abs_src).map_err(|e| format!("Cannot stat {}: {}", abs_src.display(), e))?;
    let is_dir = meta.is_dir();
    let size = if is_dir { 0 } else { meta.len() };

    let files_dir = abs_root.join("files");
    let info_dir = abs_root.join("info");
    fs::create_dir_all(&files_dir).map_err(|e| format!("Trash files mkdir failed: {}", e))?;
    fs::create_dir_all(&info_dir).map_err(|e| format!("Trash info mkdir failed: {}", e))?;

    let base_name = abs_src
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Invalid file name".to_string())?;
    let deleted_at = format_local_iso8601_now();
    let info_body = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode_path(&abs_src),
        deleted_at
    );

    let mut chosen: Option<(String, PathBuf, PathBuf)> = None;
    for idx in 1..10_000usize {
        let name = candidate_name(base_name, idx, is_dir);
        let dst_file = files_dir.join(&name);
        let dst_info = info_dir.join(format!("{}.trashinfo", name));
        if fs::symlink_metadata(&dst_file).is_ok() || fs::symlink_metadata(&dst_info).is_ok() {
            continue;
        }
        match OpenOptions::new().write(true).create_new(true).open(&dst_info) {
            Ok(mut f) => {
                if let Err(e) = f.write_all(info_body.as_bytes()) {
                    let _ = fs::remove_file(&dst_info);
                    return Err(format!("Failed writing trash metadata: {}", e));
                }
                chosen = Some((name, dst_file, dst_info));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Failed creating trash metadata: {}", e)),
        }
    }

    let (trash_name, file_path, info_path) =
        chosen.ok_or_else(|| "Unable to allocate unique Trash slot".to_string())?;

    if let Err(e) = move_across_filesystems(&abs_src, &file_path) {
        let _ = fs::remove_file(&info_path);
        return Err(e);
    }

    if notify {
        crate::notify::notify_shell_reload();
    }

    Ok(TrashEntry {
        trash_name,
        file_path,
        info_path,
        orig_path: abs_src,
        deleted_at,
        size,
        is_dir,
    })
}

/// Restores a trashed item back to its original path (uniquifying if occupied).
pub fn trash_restore(entry: &TrashEntry) -> Result<PathBuf, String> {
    trash_restore_in(entry, true)
}

pub fn trash_restore_in(entry: &TrashEntry, notify: bool) -> Result<PathBuf, String> {
    if !entry.orig_path.is_absolute() {
        return Err("Trash entry has no valid original path".to_string());
    }
    if fs::symlink_metadata(&entry.file_path).is_err() {
        let _ = fs::remove_file(&entry.info_path);
        return Err("Trashed file no longer exists".to_string());
    }
    if let Some(parent) = entry.orig_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating {}: {}", parent.display(), e))?;
    }
    let dest = unique_restore_dest(&entry.orig_path, entry.is_dir);
    move_across_filesystems(&entry.file_path, &dest)?;
    let _ = fs::remove_file(&entry.info_path);
    if notify {
        crate::notify::notify_shell_reload();
    }
    Ok(dest)
}

/// Permanently removes a single entry from XDG Trash.
pub fn trash_delete_permanent(entry: &TrashEntry) -> Result<(), String> {
    trash_delete_permanent_in(entry, true)
}

pub fn trash_delete_permanent_in(entry: &TrashEntry, notify: bool) -> Result<(), String> {
    remove_path_recursive(&entry.file_path)?;
    let _ = fs::remove_file(&entry.info_path);
    if notify {
        crate::notify::notify_shell_reload();
    }
    Ok(())
}

/// Permanently clears every item and metadata file from XDG Trash.
pub fn trash_empty() -> Result<usize, String> {
    trash_empty_in(&trash_dir(), true)
}

pub fn trash_empty_in(root: &Path, notify: bool) -> Result<usize, String> {
    let mut removed = 0usize;
    if let Ok(rd) = fs::read_dir(root.join("files")) {
        for item in rd.flatten() {
            remove_path_recursive(&item.path())?;
            removed += 1;
        }
    }
    if let Ok(rd) = fs::read_dir(root.join("info")) {
        for item in rd.flatten() {
            let p = item.path();
            if p.extension().and_then(|s| s.to_str()) == Some("trashinfo") {
                let _ = remove_path_recursive(&p);
            }
        }
    }
    if notify {
        crate::notify::notify_shell_reload();
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_workspace(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("rustx_trash_{}_{}_{}", tag, std::process::id(), nanos));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn percent_encode_and_decode_roundtrip_spaces_and_utf8() {
        let orig = Path::new("/home/desk/Docs 100%/résumé ☕.txt");
        let enc = percent_encode_path(orig);
        assert!(enc.contains("Docs%20100%25"));
        assert!(!enc.contains(' '));
        let dec = percent_decode_path(&enc);
        assert_eq!(dec, orig);
    }

    #[test]
    fn move_list_restore_collision_and_empty_work() {
        let base = temp_workspace("lifecycle");
        let trash = base.join("Trash");
        let work = base.join("work");
        fs::create_dir_all(&work).unwrap();

        let file_a = work.join("hello world.txt");
        fs::write(&file_a, b"first version").unwrap();
        let entry1 = trash_move_in(&trash, &file_a, false).unwrap();
        assert!(!file_a.exists());
        assert_eq!(trash_count_in(&trash), 1);

        let folder = work.join("my dir");
        fs::create_dir_all(folder.join("sub")).unwrap();
        fs::write(folder.join("sub/a.bin"), b"1234").unwrap();
        let entry_dir = trash_move_in(&trash, &folder, false).unwrap();
        assert!(entry_dir.is_dir);
        assert!(!folder.exists());
        assert_eq!(trash_count_in(&trash), 2);

        // Collision on trash name + restore collision uniquifying
        fs::write(&file_a, b"replacement").unwrap();
        let restored = trash_restore_in(&entry1, false).unwrap();
        assert_ne!(restored, file_a);
        assert_eq!(fs::read(&restored).unwrap(), b"first version");
        assert_eq!(fs::read(&file_a).unwrap(), b"replacement");
        assert!(!entry1.info_path.exists());
        assert_eq!(trash_count_in(&trash), 1);

        // Permanent delete of folder entry
        let listed = trash_list_in(&trash);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].orig_path, folder);
        trash_delete_permanent_in(&listed[0], false).unwrap();
        assert_eq!(trash_count_in(&trash), 0);

        // Add another file and test trash_empty
        fs::write(&file_a, b"bye").unwrap();
        trash_move_in(&trash, &file_a, false).unwrap();
        assert_eq!(trash_count_in(&trash), 1);
        let cleared = trash_empty_in(&trash, false).unwrap();
        assert_eq!(cleared, 1);
        assert_eq!(trash_count_in(&trash), 0);

        let _ = fs::remove_dir_all(&base);
    }
}
