use rustx_media::classify::{classify_path, FileKind};
use std::ffi::CString;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Size,
    Modified,
    Type,
}

impl SortKey {
    pub fn next(self) -> Self {
        match self {
            SortKey::Name => SortKey::Size,
            SortKey::Size => SortKey::Modified,
            SortKey::Modified => SortKey::Type,
            SortKey::Type => SortKey::Name,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SortKey::Name => "Name",
            SortKey::Size => "Size",
            SortKey::Modified => "Modified",
            SortKey::Type => "Type",
        }
    }
}

#[derive(Clone)]
pub struct FileItem {
    pub name: String,
    pub path: PathBuf,
    pub kind: FileKind,
    pub is_dir: bool,
    pub size: u64,
    pub modified_secs: u64,
    pub modified_at: Option<SystemTime>,
    pub is_hidden: bool,
    pub mode: u32,
    pub is_symlink: bool,
}

impl FileItem {
    pub fn type_label(&self) -> &'static str {
        if self.is_symlink {
            return "Symlink";
        }
        if self.is_dir {
            return "Folder";
        }
        let ext = self
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "png" => "PNG Image",
            "jpg" | "jpeg" => "JPEG Image",
            "svg" => "SVG Vector",
            "gif" => "GIF Image",
            "webp" => "WebP Image",
            "avif" => "AVIF Image",
            "heic" | "heif" => "HEIF Image",
            "tif" | "tiff" => "TIFF Image",
            "bmp" => "Bitmap Image",
            "ico" => "Windows Icon",
            "pdf" => "PDF Document",
            "doc" | "docx" => "Word Document",
            "odt" => "OpenDocument Text",
            "xlsx" | "xls" => "Excel Spreadsheet",
            "ods" => "OpenDocument Spreadsheet",
            "epub" => "EPUB Book",
            "md" | "markdown" => "Markdown",
            "rs" => "Rust Source",
            "sh" | "bash" => "Shell Script",
            "txt" => "Text File",
            "html" | "htm" => "HTML Document",
            "css" => "CSS Stylesheet",
            "js" => "JavaScript",
            "ts" if self.kind == FileKind::Video => "MPEG Transport Stream",
            "ts" => "TypeScript",
            "py" => "Python Source",
            "zip" => "ZIP Archive",
            "7z" => "7-Zip Archive",
            "tar" => "TAR Archive",
            "gz" => "Gzip Archive",
            "rar" => "RAR Archive",
            "xz" => "XZ Archive",
            "mp4" => "MP4 Video",
            "mkv" => "Matroska Video",
            "webm" => "WebM Video",
            "mov" => "QuickTime Video",
            "avi" => "AVI Video",
            "mp3" => "MP3 Audio",
            "flac" => "FLAC Audio",
            "wav" => "WAV Audio",
            "ogg" | "oga" => "Ogg Audio",
            "opus" => "Opus Audio",
            "m4a" => "MPEG-4 Audio",
            _ => self.kind.label(),
        }
    }
}

pub fn scan_dir(
    dir: &Path,
    show_hidden: bool,
    sort_key: SortKey,
    sort_asc: bool,
) -> Result<Vec<FileItem>, String> {
    let rd = fs::read_dir(dir).map_err(|e| format!("Cannot read {}: {}", dir.display(), e))?;
    let mut items = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_hidden = name.starts_with('.');
        if !show_hidden && is_hidden {
            continue;
        }
        let path = entry.path();
        let is_symlink = fs::symlink_metadata(&path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        let meta = fs::metadata(&path).ok();
        let is_dir = meta
            .as_ref()
            .map(|m| m.is_dir())
            .unwrap_or_else(|| path.is_dir());
        let kind = if is_dir {
            FileKind::Directory
        } else {
            classify_path(&path)
        };
        let size = if is_dir {
            0
        } else {
            meta.as_ref().map(|m| m.len()).unwrap_or(0)
        };
        let modified_at = meta.as_ref().and_then(|m| m.modified().ok());
        let modified_secs = modified_at
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mode = meta
            .as_ref()
            .map(|m| m.permissions().mode() & 0o777)
            .unwrap_or(0o644);
        items.push(FileItem {
            name,
            path,
            kind,
            is_dir,
            size,
            modified_secs,
            modified_at,
            is_hidden,
            mode,
            is_symlink,
        });
    }

    items.sort_by(|a, b| {
        let dir_ord = b.is_dir.cmp(&a.is_dir);
        if dir_ord != std::cmp::Ordering::Equal {
            return dir_ord;
        }
        let ord = match sort_key {
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortKey::Size => a
                .size
                .cmp(&b.size)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
            SortKey::Modified => a
                .modified_secs
                .cmp(&b.modified_secs)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
            SortKey::Type => a
                .type_label()
                .cmp(b.type_label())
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
        };
        if sort_asc {
            ord
        } else {
            ord.reverse()
        }
    });
    Ok(items)
}

/// Returns `(available_bytes, total_bytes)` for the filesystem hosting `path`.
pub fn disk_usage(path: &Path) -> Option<(u64, u64)> {
    let cpath = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(cpath.as_ptr(), &mut stat) };
    if rc != 0 {
        return None;
    }
    let fr = stat.f_frsize as u64;
    let total = (stat.f_blocks as u64).saturating_mul(fr);
    let avail = (stat.f_bavail as u64).saturating_mul(fr);
    Some((avail, total))
}

pub fn discover_mounts() -> Vec<(String, PathBuf)> {
    let Ok(raw) = fs::read_to_string("/proc/mounts") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in raw.lines() {
        let mut cols = line.split_whitespace();
        let (Some(_dev), Some(mp), Some(fstype)) = (cols.next(), cols.next(), cols.next()) else {
            continue;
        };
        if matches!(
            fstype,
            "proc"
                | "sysfs"
                | "tmpfs"
                | "devtmpfs"
                | "devpts"
                | "cgroup"
                | "cgroup2"
                | "pstore"
                | "securityfs"
                | "debugfs"
                | "tracefs"
                | "fusectl"
                | "mqueue"
                | "hugetlbfs"
                | "autofs"
        ) {
            continue;
        }
        if mp == "/" || mp.starts_with("/mnt/") || mp.starts_with("/media/") {
            let p = PathBuf::from(mp);
            if p.is_dir() && seen.insert(p.clone()) {
                let lbl = if mp == "/" {
                    "Root /".to_string()
                } else {
                    p.file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(mp)
                        .to_string()
                };
                out.push((lbl, p));
            }
        }
    }
    out
}

#[cfg(test)]
pub fn copy_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    copy_checked(src, dst, &|| false)
}

fn copy_checked(src: &Path, dst: &Path, cancelled: &impl Fn() -> bool) -> Result<(), String> {
    if cancelled() {
        return Err("Cancelled".into());
    }
    let meta =
        fs::symlink_metadata(src).map_err(|e| format!("Cannot read {}: {}", src.display(), e))?;
    if meta.file_type().is_symlink() {
        let target = fs::read_link(src).map_err(|e| e.to_string())?;
        std::os::unix::fs::symlink(target, dst)
            .map_err(|e| format!("Copy symlink failed: {}", e))?;
    } else if meta.is_dir() {
        let source = fs::canonicalize(src).map_err(|e| e.to_string())?;
        let parent = dst.parent().ok_or("Invalid destination")?;
        let dest_parent = fs::canonicalize(parent).map_err(|e| e.to_string())?;
        if dest_parent.starts_with(&source) {
            return Err("Cannot copy a folder into itself".to_string());
        }
        fs::create_dir(dst).map_err(|e| format!("mkdir {} failed: {}", dst.display(), e))?;
        for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let child_src = entry.path();
            let child_dst = dst.join(entry.file_name());
            copy_checked(&child_src, &child_dst, cancelled)?;
        }
        fs::set_permissions(dst, meta.permissions()).map_err(|e| e.to_string())?;
    } else if meta.is_file() {
        let mut source = fs::File::open(src).map_err(|e| format!("Copy failed: {}", e))?;
        let mut target = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dst)
            .map_err(|e| format!("Copy failed: {}", e))?;
        let mut buffer = [0; 64 * 1024];
        loop {
            if cancelled() {
                return Err("Cancelled".into());
            }
            let count = source.read(&mut buffer).map_err(|e| e.to_string())?;
            if count == 0 {
                break;
            }
            target
                .write_all(&buffer[..count])
                .map_err(|e| e.to_string())?;
        }
        fs::set_permissions(dst, meta.permissions())
            .map_err(|e| format!("Copy permissions failed: {}", e))?;
    } else {
        return Err(format!("Unsupported file type: {}", src.display()));
    }
    Ok(())
}

pub fn delete_recursive(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if meta.is_dir() {
        fs::remove_dir_all(path).map_err(|e| format!("Delete folder failed: {}", e))
    } else {
        fs::remove_file(path).map_err(|e| format!("Delete file failed: {}", e))
    }
}

#[cfg(test)]
pub fn move_item(src: &Path, dst: &Path) -> Result<(), String> {
    transfer(src, dst, true, &|| false)
}

pub fn transfer(
    src: &Path,
    dst: &Path,
    cut: bool,
    cancelled: &impl Fn() -> bool,
) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    if cancelled() {
        return Err("Cancelled".into());
    }
    if cut {
        match rename_no_replace(src, dst) {
            Ok(()) => return Ok(()),
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {}
            Err(e) => return Err(format!("Move failed: {e}")),
        }
    }
    let parent = dst.parent().ok_or("Invalid destination")?;
    let staging = loop {
        let path = parent.join(format!(
            ".rustx-copy-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => break path,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    };
    let item = staging.join("item");
    let result = copy_checked(src, &item, cancelled).and_then(|()| {
        if cancelled() {
            return Err("Cancelled".into());
        }
        rename_no_replace(&item, dst).map_err(|e| e.to_string())?;
        if cut {
            delete_recursive(src)?;
        }
        Ok(())
    });
    if result.is_err() {
        // A completed child folder can already carry the source's read-only
        // permissions even if its parent copy was cancelled.
        make_staging_removable(&staging);
    }
    let _ = fs::remove_dir_all(staging);
    result
}

fn make_staging_removable(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if !meta.is_dir() {
        return;
    }
    let mut mode = meta.permissions();
    mode.set_mode(mode.mode() | 0o700);
    let _ = fs::set_permissions(path, mode);
    if let Ok(entries) = fs::read_dir(path) {
        for child in entries.flatten() {
            make_staging_removable(&child.path());
        }
    }
}

/// Atomically refuse to overwrite existing destinations, including dangling symlinks.
pub fn rename_no_replace(src: &Path, dst: &Path) -> io::Result<()> {
    let src = CString::new(src.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid source"))?;
    let dst = CString::new(dst.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid destination"))?;
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            src.as_ptr(),
            libc::AT_FDCWD,
            dst.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub fn unique_copy_name(dir: &Path, orig_name: impl AsRef<std::ffi::OsStr>) -> PathBuf {
    let orig_name = orig_name.as_ref();
    let base_path = dir.join(orig_name);
    if fs::symlink_metadata(&base_path).is_err() {
        return base_path;
    }
    let orig = Path::new(orig_name);
    let stem = orig.file_stem().unwrap_or(orig_name);
    let ext = orig.extension().filter(|_| !base_path.is_dir());
    for i in 1u64.. {
        let suffix = if i == 1 {
            "copy".to_string()
        } else {
            format!("copy {}", i)
        };
        let mut cand_name = if ext.is_some() { stem } else { orig_name }.to_os_string();
        cand_name.push(format!(" ({suffix})"));
        if let Some(ext) = ext {
            cand_name.push(".");
            cand_name.push(ext);
        }
        let cand = dir.join(cand_name);
        if fs::symlink_metadata(&cand).is_err() {
            return cand;
        }
    }
    unreachable!("exhausted copy-name counter")
}

pub fn format_mode(mode: u32, is_dir: bool) -> String {
    let mut s = String::with_capacity(10);
    s.push(if is_dir { 'd' } else { '-' });
    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 7;
        s.push(if bits & 4 != 0 { 'r' } else { '-' });
        s.push(if bits & 2 != 0 { 'w' } else { '-' });
        s.push(if bits & 1 != 0 { 'x' } else { '-' });
    }
    s
}

pub fn toggle_executable(path: &Path) -> io::Result<()> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut permissions = meta.permissions();
    permissions.set_mode(permissions.mode() ^ 0o100);
    file.set_permissions(permissions)
}

pub fn format_rel_age(modified_secs: u64, now_secs: u64) -> String {
    if modified_secs == 0 {
        return "—".to_string();
    }
    let diff = now_secs.saturating_sub(modified_secs);
    if diff < 60 {
        "Just now".to_string()
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86400 {
        format!("{}h ago", diff / 3600)
    } else {
        format!("{}d ago", diff / 86400)
    }
}

pub fn format_timestamp(seconds: u64) -> String {
    if seconds == 0 {
        return "Modified: —".into();
    }
    let Ok(timestamp) = seconds.try_into() else {
        return "Modified: —".into();
    };
    let mut date = std::mem::MaybeUninit::<libc::tm>::uninit();
    let mut text = [0u8; 64];
    let count = unsafe {
        if libc::localtime_r(&timestamp, date.as_mut_ptr()).is_null() {
            return "Modified: —".into();
        }
        libc::strftime(
            text.as_mut_ptr().cast(),
            text.len(),
            c"Modified: %Y-%m-%d %H:%M".as_ptr(),
            date.as_ptr(),
        )
    };
    String::from_utf8_lossy(&text[..count]).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_during_copy_keeps_source_and_removes_staging() {
        let dir = std::env::temp_dir().join(format!("rustx-files-cancel-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let source = dir.join("source");
        let target = dir.join("target");
        fs::write(&source, vec![0u8; 256 * 1024]).unwrap();
        let checks = std::cell::Cell::new(0);
        let result = transfer(&source, &target, false, &|| {
            checks.set(checks.get() + 1);
            checks.get() >= 4
        });
        assert!(result.is_err());
        assert_eq!(fs::metadata(source).unwrap().len(), 256 * 1024);
        assert!(!target.exists());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        delete_recursive(&dir).unwrap();
    }

    #[test]
    fn scan_copy_unique_and_delete_work() {
        let dir = PathBuf::from(format!("/tmp/rustx-files-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("alpha")).unwrap();
        fs::write(dir.join("beta.txt"), b"hello").unwrap();
        fs::write(dir.join(".secret"), b"hid").unwrap();

        let items = scan_dir(&dir, false, SortKey::Name, true).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items[0].is_dir);
        assert_eq!(items[0].name, "alpha");
        assert_eq!(items[1].name, "beta.txt");

        let all = scan_dir(&dir, true, SortKey::Name, true).unwrap();
        assert_eq!(all.len(), 3);

        let copy_p = unique_copy_name(&dir, "beta.txt");
        assert!(copy_p
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .contains("copy"));
        copy_recursive(&dir.join("beta.txt"), &copy_p).unwrap();
        assert!(copy_p.is_file());
        delete_recursive(&dir).unwrap();
        assert!(!dir.exists());
    }

    #[test]
    fn labels_and_broken_symlinks_are_preserved() {
        let dir = std::env::temp_dir().join(format!("rustx-files-links-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("photo.PNG"), b"image").unwrap();
        std::os::unix::fs::symlink("missing", dir.join("broken")).unwrap();
        let items = scan_dir(&dir, false, SortKey::Type, true).unwrap();
        assert_eq!(
            items
                .iter()
                .find(|i| i.name == "photo.PNG")
                .unwrap()
                .type_label(),
            "PNG Image"
        );
        assert_eq!(
            items
                .iter()
                .find(|i| i.name == "broken")
                .unwrap()
                .type_label(),
            "Symlink"
        );
        assert_ne!(unique_copy_name(&dir, "broken"), dir.join("broken"));
        copy_recursive(&dir.join("broken"), &dir.join("copied")).unwrap();
        assert_eq!(
            fs::read_link(dir.join("copied")).unwrap(),
            PathBuf::from("missing")
        );
        delete_recursive(&dir).unwrap();
    }

    #[test]
    fn deleting_directory_symlink_does_not_delete_target() {
        let dir = std::env::temp_dir().join(format!("rustx-files-dir-link-{}", std::process::id()));
        fs::create_dir_all(dir.join("target")).unwrap();
        fs::write(dir.join("target/file"), b"keep").unwrap();
        std::os::unix::fs::symlink("target", dir.join("link")).unwrap();
        copy_recursive(&dir.join("link"), &dir.join("copy")).unwrap();
        assert!(fs::symlink_metadata(dir.join("copy"))
            .unwrap()
            .file_type()
            .is_symlink());
        delete_recursive(&dir.join("link")).unwrap();
        assert!(dir.join("target/file").exists());
        delete_recursive(&dir).unwrap();
    }

    #[test]
    fn copy_and_move_never_overwrite_existing_destinations() {
        let dir =
            std::env::temp_dir().join(format!("rustx-files-conflicts-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("source"), b"source").unwrap();
        fs::write(dir.join("target"), b"target").unwrap();
        assert!(copy_recursive(&dir.join("source"), &dir.join("target")).is_err());
        assert!(move_item(&dir.join("source"), &dir.join("target")).is_err());
        assert_eq!(fs::read(dir.join("target")).unwrap(), b"target");
        assert_eq!(fs::read(dir.join("source")).unwrap(), b"source");
        std::os::unix::fs::symlink("missing", dir.join("dangling")).unwrap();
        assert!(move_item(&dir.join("source"), &dir.join("dangling")).is_err());
        assert!(fs::symlink_metadata(dir.join("dangling"))
            .unwrap()
            .file_type()
            .is_symlink());
        delete_recursive(&dir).unwrap();
    }

    #[test]
    fn copy_rejects_child_destination_through_symlink() {
        let dir =
            std::env::temp_dir().join(format!("rustx-files-recursive-{}", std::process::id()));
        fs::create_dir_all(dir.join("source/sub")).unwrap();
        std::os::unix::fs::symlink("source/sub", dir.join("alias")).unwrap();
        assert!(copy_recursive(&dir.join("source"), &dir.join("alias/copy")).is_err());
        assert!(!dir.join("source/sub/copy").exists());
        delete_recursive(&dir).unwrap();
    }
}
