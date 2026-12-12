use rustx_media::classify::{classify_path, FileKind};
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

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
    pub is_hidden: bool,
    pub mode: u32,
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
        let meta = fs::metadata(&path).ok();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or_else(|| path.is_dir());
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
        let modified_secs = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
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
            is_hidden,
            mode,
        });
    }

    items.sort_by(|a, b| {
        let dir_ord = b.is_dir.cmp(&a.is_dir);
        if dir_ord != std::cmp::Ordering::Equal {
            return dir_ord;
        }
        let ord = match sort_key {
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortKey::Size => a.size.cmp(&b.size).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
            SortKey::Modified => a.modified_secs.cmp(&b.modified_secs).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
            SortKey::Type => a.kind.label().cmp(b.kind.label()).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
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
            "proc" | "sysfs" | "tmpfs" | "devtmpfs" | "devpts" | "cgroup" | "cgroup2" | "pstore" | "securityfs" | "debugfs" | "tracefs" | "fusectl" | "mqueue" | "hugetlbfs" | "autofs"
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

pub fn copy_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    if src == dst {
        return Ok(());
    }
    if src.is_dir() {
        if dst.starts_with(src) {
            return Err("Cannot copy a folder into itself".to_string());
        }
        fs::create_dir_all(dst).map_err(|e| format!("mkdir {} failed: {}", dst.display(), e))?;
        for entry in fs::read_dir(src).map_err(|e| e.to_string())?.flatten() {
            let child_src = entry.path();
            let child_dst = dst.join(entry.file_name());
            copy_recursive(&child_src, &child_dst)?;
        }
    } else {
        fs::copy(src, dst).map_err(|e| format!("Copy failed: {}", e))?;
    }
    Ok(())
}

pub fn delete_recursive(path: &Path) -> Result<(), String> {
    if path.is_dir() {
        fs::remove_dir_all(path).map_err(|e| format!("Delete folder failed: {}", e))
    } else {
        fs::remove_file(path).map_err(|e| format!("Delete file failed: {}", e))
    }
}

pub fn move_item(src: &Path, dst: &Path) -> Result<(), String> {
    if src == dst {
        return Ok(());
    }
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    copy_recursive(src, dst)?;
    delete_recursive(src)
}

pub fn unique_copy_name(dir: &Path, orig_name: &str) -> PathBuf {
    let base_path = dir.join(orig_name);
    if !base_path.exists() {
        return base_path;
    }
    let orig = Path::new(orig_name);
    let stem = orig.file_stem().and_then(|s| s.to_str()).unwrap_or(orig_name);
    let ext = orig.extension().and_then(|s| s.to_str());
    for i in 1..1000 {
        let suffix = if i == 1 {
            "copy".to_string()
        } else {
            format!("copy {}", i)
        };
        let cand_name = match ext {
            Some(e) if !base_path.is_dir() => format!("{} ({}).{}", stem, suffix, e),
            _ => format!("{} ({})", orig_name, suffix),
        };
        let cand = dir.join(cand_name);
        if !cand.exists() {
            return cand;
        }
    }
    dir.join(format!("{}.copy", orig_name))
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

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(copy_p.file_name().unwrap().to_str().unwrap().contains("copy"));
        copy_recursive(&dir.join("beta.txt"), &copy_p).unwrap();
        assert!(copy_p.is_file());
        delete_recursive(&dir).unwrap();
        assert!(!dir.exists());
    }
}
