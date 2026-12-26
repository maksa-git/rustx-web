use crate::transfer::{delete_recursive, staged_transfer, transfer, TransferError};
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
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

impl TrashEntry {
    /// Returns `true` when `.trashinfo` supplied a valid absolute original path.
    /// Entries without metadata must not be restored automatically.
    pub fn is_restorable(&self) -> bool {
        self.orig_path.is_absolute()
            && self.orig_path.file_name().is_some()
            && !self
                .orig_path
                .components()
                .any(|c| c == Component::ParentDir)
            && !self.orig_path.as_os_str().as_bytes().contains(&0)
    }
}

/// Returns the base XDG Trash directory (`$XDG_DATA_HOME/Trash` or `~/.local/share/Trash`).
pub fn trash_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return xdg.join("Trash");
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join(".local/share/Trash"))
        .unwrap_or_else(|| {
            PathBuf::from(format!("/tmp/rustx-trash-{}", unsafe { libc::geteuid() }))
        })
}

fn is_exclusive_primary_upg(gid: u32) -> bool {
    use std::ffi::CStr;
    let euid = unsafe { libc::geteuid() };
    let egid = unsafe { libc::getegid() };
    if gid != egid {
        return false;
    }

    let mut pw_buf = vec![0u8; 4096];
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut pw_ptr: *mut libc::passwd = std::ptr::null_mut();
    let user_name = loop {
        let rc = unsafe {
            libc::getpwuid_r(
                euid,
                &mut pw,
                pw_buf.as_mut_ptr() as *mut libc::c_char,
                pw_buf.len(),
                &mut pw_ptr,
            )
        };
        if rc == libc::ERANGE && pw_buf.len() < 1024 * 1024 {
            pw_buf.resize(pw_buf.len() * 2, 0);
            continue;
        }
        if rc != 0 || pw_ptr.is_null() || pw.pw_gid != egid || pw.pw_name.is_null() {
            return false;
        }
        break unsafe { CStr::from_ptr(pw.pw_name) }.to_bytes().to_vec();
    };

    let mut gr_buf = vec![0u8; 4096];
    let mut gr: libc::group = unsafe { std::mem::zeroed() };
    let mut gr_ptr: *mut libc::group = std::ptr::null_mut();
    loop {
        let rc = unsafe {
            libc::getgrgid_r(
                egid,
                &mut gr,
                gr_buf.as_mut_ptr() as *mut libc::c_char,
                gr_buf.len(),
                &mut gr_ptr,
            )
        };
        if rc == libc::ERANGE && gr_buf.len() < 1024 * 1024 {
            gr_buf.resize(gr_buf.len() * 2, 0);
            continue;
        }
        if rc != 0 || gr_ptr.is_null() || gr.gr_name.is_null() {
            return false;
        }
        let gr_name = unsafe { CStr::from_ptr(gr.gr_name) }.to_bytes();
        if gr_name != user_name.as_slice() {
            return false;
        }
        if !gr.gr_mem.is_null() {
            let mut idx = 0usize;
            loop {
                let member = unsafe { *gr.gr_mem.add(idx) };
                if member.is_null() {
                    break;
                }
                let member_bytes = unsafe { CStr::from_ptr(member) }.to_bytes();
                if !member_bytes.is_empty() && member_bytes != user_name.as_slice() {
                    return false;
                }
                idx += 1;
            }
        }
        break;
    }

    // Ensure no other passwd account shares this primary GID.
    let Ok(passwd) = fs::read_to_string("/etc/passwd") else {
        return false;
    };
    for line in passwd.lines() {
        let mut fields = line.split(':');
        let (Some(name), Some(_pw), Some(uid_s), Some(gid_s)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if gid_s.parse::<u32>().ok() == Some(egid)
            && (uid_s.parse::<u32>().ok() != Some(euid) || name.as_bytes() != user_name.as_slice())
        {
            return false;
        }
    }
    true
}

fn is_safe_trash_dir_meta(m: &fs::Metadata) -> bool {
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } {
        return false;
    }
    let mode = m.mode();
    if mode & 0o002 != 0 {
        return false;
    }
    if mode & 0o020 == 0 {
        return true;
    }
    // Allow 0o775 / group-writable Trash dirs only when group-owned exclusively by primary UPG.
    is_exclusive_primary_upg(m.gid())
}

// Never walk through redirected files/ or info/ directories, even when emptying.
fn check_layout(root: &Path, create: bool) -> io::Result<()> {
    for path in [root.to_owned(), root.join("files"), root.join("info")] {
        if create {
            fs::DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(&path)?;
        }
        match fs::symlink_metadata(&path) {
            Ok(m) if is_safe_trash_dir_meta(&m) => {}
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Unsafe Trash directory",
                ))
            }
            Err(e) if !create && e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

// A cross-device move reserves its metadata before a payload becomes visible.
// Do not let another RustX writer sweep that reservation or reuse its slot.
fn lock_root(root: &Path) -> Result<fs::File, String> {
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(root)
        .map_err(|e| e.to_string())?;
    const BACKOFF_MS: &[u64] = &[5, 10, 20, 40, 80, 100, 100, 100];
    let mut attempt = 0usize;
    loop {
        match dir.try_lock() {
            Ok(()) => return Ok(dir),
            Err(fs::TryLockError::WouldBlock) if attempt < BACKOFF_MS.len() => {
                std::thread::sleep(std::time::Duration::from_millis(BACKOFF_MS[attempt]));
                attempt += 1;
            }
            Err(e) => return Err(format!("Cannot lock Trash: {e}")),
        }
    }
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
    if check_layout(root, false).is_err() {
        return 0;
    }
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

fn parse_trashinfo(info_path: &Path) -> (Option<PathBuf>, String) {
    if !fs::symlink_metadata(info_path).is_ok_and(|m| m.is_file()) {
        return (None, String::new());
    }
    let Ok(raw) = crate::shell_files::read_config(info_path) else {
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
                if p.is_absolute()
                    && p.file_name().is_some()
                    && !p.components().any(|c| c == Component::ParentDir)
                    && !p.as_os_str().as_bytes().contains(&0)
                {
                    orig = Some(p);
                }
            }
        } else if let Some(val) = trimmed.strip_prefix("DeletionDate=") {
            deleted = val.trim().to_string();
        }
    }
    (orig, deleted)
}

fn info_for(root: &Path, name: &OsStr) -> PathBuf {
    let mut filename = name.to_owned();
    filename.push(".trashinfo");
    root.join("info").join(filename)
}

fn lock_entry(entry: &TrashEntry) -> Result<fs::File, String> {
    let path = &entry.file_path;
    let root = path
        .parent()
        .and_then(Path::parent)
        .ok_or("Invalid Trash path")?;
    let name = path.file_name().ok_or("Invalid Trash name")?;
    if root.join("files").join(name) != *path || entry.info_path != info_for(root, name) {
        return Err("Mismatched Trash paths".into());
    }
    check_layout(root, false).map_err(|e| e.to_string())?;
    let lock = lock_root(root)?;
    let (orig, date) = parse_trashinfo(&entry.info_path);
    let matches_orig = match orig {
        Some(ref p) => *p == entry.orig_path,
        None => entry.orig_path.as_os_str().is_empty(),
    };
    if !matches_orig || date != entry.deleted_at {
        return Err("Trash entry changed; refresh and retry".into());
    }
    Ok(lock)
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
    if check_layout(root, false).is_err() {
        return Vec::new();
    }
    let files_dir = root.join("files");
    let Ok(rd) = fs::read_dir(&files_dir) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in rd.flatten() {
        let file_path = item.path();
        let trash_name = item.file_name().to_string_lossy().into_owned();
        let info_path = info_for(root, &item.file_name());
        let (parsed_orig, deleted_at) = parse_trashinfo(&info_path);
        // Never fabricate $HOME/<name> when .trashinfo is missing; leave empty
        // so the entry is marked un-restorable without an explicit target picker.
        let orig_path = parsed_orig.unwrap_or_default();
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
        b.deleted_at.cmp(&a.deleted_at).then_with(|| {
            a.trash_name
                .to_lowercase()
                .cmp(&b.trash_name.to_lowercase())
        })
    });
    out
}

/// Moves `src` into the FreeDesktop XDG Trash and notifies `rustx-shell`.
pub fn trash_move(src: &Path) -> Result<TrashEntry, String> {
    trash_move_in(&trash_dir(), src, true)
}

pub fn trash_move_in(root: &Path, src: &Path, notify: bool) -> Result<TrashEntry, String> {
    if src.file_name().is_none() {
        return Err("Expected a named file or directory".into());
    }
    // Resolve intermediate symlinks (including link/..) but move the final link itself.
    let src = std::path::absolute(src).map_err(|e| e.to_string())?;
    let name = src
        .file_name()
        .ok_or("Cannot trash a filesystem root or parent")?;
    let abs_src = fs::canonicalize(src.parent().ok_or("Missing source parent")?)
        .map_err(|e| e.to_string())?
        .join(name);
    let root = std::path::absolute(root).map_err(|e| e.to_string())?;
    if root.starts_with(&abs_src) {
        return Err("Cannot move Trash or its parent into itself".into());
    }
    check_layout(&root, true).map_err(|e| e.to_string())?;
    let _lock = lock_root(&root)?;
    let abs_root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    if abs_src.starts_with(&abs_root) || abs_root.starts_with(&abs_src) {
        return Err("Cannot move items within Trash or its ancestors".into());
    }
    let meta = fs::symlink_metadata(&abs_src)
        .map_err(|e| format!("Cannot stat {}: {}", abs_src.display(), e))?;
    let is_dir = meta.is_dir();
    let size = if is_dir { 0 } else { meta.len() };

    let files_dir = abs_root.join("files");
    let info_dir = abs_root.join("info");
    // The slot is a display name. The metadata retains the exact original bytes.
    let mut base_name = name.to_string_lossy().into_owned();
    while base_name.len() > 238 {
        base_name.pop();
    }
    let deleted_at = format_local_iso8601_now();
    let info_body = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode_path(&abs_src),
        deleted_at
    );

    let mut chosen: Option<(String, PathBuf, PathBuf)> = None;
    for idx in 1..10_000usize {
        let name = candidate_name(&base_name, idx, is_dir);
        let dst_file = files_dir.join(&name);
        let dst_info = info_dir.join(format!("{}.trashinfo", name));
        if fs::symlink_metadata(&dst_file).is_ok() || fs::symlink_metadata(&dst_info).is_ok() {
            continue;
        }
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&dst_info)
        {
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

    if let Err(e) = staged_transfer(&abs_src, &file_path, &abs_root, true, &|| false) {
        if matches!(e, TransferError::Unpublished(_)) {
            let _ = fs::remove_file(&info_path);
        }
        return Err(e.message());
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
    let _lock = lock_entry(entry)?;
    if !entry.is_restorable() {
        return Err(
            "Trash entry is missing metadata and cannot be restored without an explicit destination"
                .to_string(),
        );
    }
    if fs::symlink_metadata(&entry.file_path).is_err() {
        return Err("Trashed file no longer exists".to_string());
    }
    if let Some(parent) = entry.orig_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating {}: {}", parent.display(), e))?;
    }
    let dest = unique_restore_dest(&entry.orig_path, entry.is_dir);
    transfer(&entry.file_path, &dest, true, &|| false)?;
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
    let _lock = lock_entry(entry)?;
    delete_recursive(&entry.file_path)?;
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
    check_layout(root, false).map_err(|e| e.to_string())?;
    if !root.try_exists().map_err(|e| e.to_string())? {
        return Ok(0);
    }
    let _lock = lock_root(root)?;
    let mut removed = 0usize;
    for subdir in ["files", "info"] {
        let rd = match fs::read_dir(root.join(subdir)) {
            Ok(rd) => rd,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.to_string()),
        };
        for item in rd {
            let item = item.map_err(|e| e.to_string())?;
            if subdir == "files" {
                delete_recursive(&item.path())?;
                removed += 1;
            } else if let Some(name) = item.file_name().as_bytes().strip_suffix(b".trashinfo") {
                let payload = root.join("files").join(OsStr::from_bytes(name));
                if matches!(fs::symlink_metadata(payload), Err(e) if e.kind() == io::ErrorKind::NotFound)
                {
                    fs::remove_file(item.path()).map_err(|e| e.to_string())?;
                }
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
        let dir = std::env::temp_dir().join(format!(
            "rustx_trash_{}_{}_{}",
            tag,
            std::process::id(),
            nanos
        ));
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
    fn empty_does_not_sweep_an_active_reservation() {
        let base = temp_workspace("reservation");
        let root = base.join("Trash");
        assert_eq!(trash_empty_in(&root, false), Ok(0));
        check_layout(&root, true).unwrap();
        let lock = lock_root(&root).unwrap();
        let info = root.join("info/item.trashinfo");
        fs::write(&info, b"pending").unwrap();
        assert!(trash_empty_in(&root, false).is_err());
        assert!(info.exists());
        drop(lock);
        assert_eq!(trash_empty_in(&root, false), Ok(0));
        assert!(!info.exists());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn rejects_trash_ancestors_and_redirected_storage() {
        let base = temp_workspace("layout");
        let trash = base.join("Trash");
        let keep = base.join("keep");
        fs::write(&keep, b"safe").unwrap();
        assert!(trash_move_in(&trash, &base, false).is_err());
        assert!(!trash.exists());
        fs::create_dir(&trash).unwrap();
        std::os::unix::fs::symlink(&base, trash.join("files")).unwrap();
        assert!(trash_move_in(&trash, &keep, false).is_err());
        assert!(trash_empty_in(&trash, false).is_err());
        assert_eq!(fs::read(keep).unwrap(), b"safe");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn resolves_parent_links_but_preserves_leaf_links_and_raw_names() {
        let base = temp_workspace("paths");
        let trash = base.join("Trash");
        fs::create_dir_all(base.join("a/b")).unwrap();
        std::os::unix::fs::symlink("a/b", base.join("link")).unwrap();
        fs::write(base.join("keep"), b"original").unwrap();
        std::os::unix::fs::symlink("../keep", base.join("a/keep")).unwrap();
        let entry = trash_move_in(&trash, &base.join("link/../keep"), false).unwrap();
        assert_eq!(fs::read(base.join("keep")).unwrap(), b"original");
        assert_eq!(
            fs::read_link(&entry.file_path).unwrap(),
            Path::new("../keep")
        );
        assert_eq!(fs::metadata(&trash).unwrap().mode() & 0o077, 0);
        assert_eq!(fs::metadata(&entry.info_path).unwrap().mode() & 0o077, 0);
        trash_restore_in(&entry, false).unwrap();
        for name in [OsStr::from_bytes(b"bad\xff"), OsStr::new(&"z".repeat(255))] {
            let path = base.join(name);
            fs::write(&path, b"data").unwrap();
            trash_move_in(&trash, &path, false).unwrap();
            assert_eq!(
                trash_restore_in(&trash_list_in(&trash)[0], false).unwrap(),
                path
            );
        }
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn cross_device_trash_stages_copies_and_preserves_unsupported_sources() {
        let shared = Path::new("/dev/shm");
        let base = temp_workspace("cross_device");
        let trash = base.join("Trash");
        let work = shared.join(base.file_name().unwrap());
        if !shared
            .metadata()
            .is_ok_and(|m| m.dev() != base.metadata().unwrap().dev())
            || fs::create_dir(&work).is_err()
        {
            fs::remove_dir_all(base).unwrap();
            return;
        }
        let source = work.join("folder");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("data"), b"copy").unwrap();
        let socket = std::os::unix::net::UnixListener::bind(source.join("socket")).unwrap();
        assert!(trash_move_in(&trash, &source, false).is_err());
        assert!(source.join("data").is_file());
        assert_eq!(trash_count_in(&trash), 0);
        assert_eq!(fs::read_dir(trash.join("info")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(&trash).unwrap().count(), 2);
        drop(socket);
        fs::remove_file(source.join("socket")).unwrap();
        let entry = trash_move_in(&trash, &source, false).unwrap();
        assert!(!source.exists());
        assert_eq!(fs::read(entry.file_path.join("data")).unwrap(), b"copy");
        assert_eq!(trash_restore_in(&entry, false).unwrap(), source);
        assert_eq!(fs::read(source.join("data")).unwrap(), b"copy");
        fs::remove_dir_all(work).unwrap();
        fs::remove_dir_all(base).unwrap();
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

    #[test]
    fn trash_mode_checks_upg_0775_and_rejects_world_writable() {
        use std::os::unix::fs::PermissionsExt;
        let base = temp_workspace("modes");
        let trash = base.join("Trash");
        check_layout(&trash, true).unwrap();

        fs::set_permissions(&trash, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(check_layout(&trash, false).is_err());

        fs::set_permissions(&trash, fs::Permissions::from_mode(0o775)).unwrap();
        let meta = fs::symlink_metadata(&trash).unwrap();
        let expected_ok = is_exclusive_primary_upg(meta.gid());
        assert_eq!(check_layout(&trash, false).is_ok(), expected_ok);

        fs::set_permissions(&trash, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(check_layout(&trash, false).is_ok());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn missing_trashinfo_is_not_restorable_and_never_fabricates_home() {
        let base = temp_workspace("orphan");
        let trash = base.join("Trash");
        check_layout(&trash, true).unwrap();
        let orphan = trash.join("files/orphan.txt");
        fs::write(&orphan, b"data").unwrap();

        let listed = trash_list_in(&trash);
        assert_eq!(listed.len(), 1);
        assert!(listed[0].orig_path.as_os_str().is_empty());
        assert!(!listed[0].is_restorable());
        assert!(trash_restore_in(&listed[0], false).is_err());
        assert!(orphan.exists());

        // Even a crafted orig_path must be rejected when .trashinfo is absent.
        let mut forged = listed[0].clone();
        forged.orig_path = base.join("target.txt");
        assert!(trash_restore_in(&forged, false).is_err());
        assert!(!forged.orig_path.exists());

        // Permanent deletion of orphan entries remains allowed.
        trash_delete_permanent_in(&listed[0], false).unwrap();
        assert!(!orphan.exists());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn lock_root_retries_briefly_for_concurrent_ops() {
        let base = temp_workspace("lock_retry");
        let trash = base.join("Trash");
        check_layout(&trash, true).unwrap();
        let held = lock_root(&trash).unwrap();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(40));
            drop(held);
        });
        let reacquired = lock_root(&trash);
        releaser.join().unwrap();
        assert!(reacquired.is_ok());
        fs::remove_dir_all(base).unwrap();
    }
}
