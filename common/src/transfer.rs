//! Files and Trash share the same no-overwrite and cross-device move rules.
use std::ffi::CString;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Atomically refuse to overwrite existing destinations, including dangling symlinks.
pub fn rename_no_replace(src: &Path, dst: &Path) -> io::Result<()> {
    let src = CString::new(src.as_os_str().as_bytes())?;
    let dst = CString::new(dst.as_os_str().as_bytes())?;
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

pub fn delete_recursive(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if meta.is_dir() {
        fs::remove_dir_all(path).map_err(|e| format!("Delete folder failed: {e}"))
    } else {
        fs::remove_file(path).map_err(|e| format!("Delete file failed: {e}"))
    }
}

fn copy_checked(src: &Path, dst: &Path, cancelled: &impl Fn() -> bool) -> io::Result<()> {
    enum WorkItem {
        Copy {
            src: PathBuf,
            dst: PathBuf,
        },
        FinalizeDir {
            src: PathBuf,
            dst: PathBuf,
            meta: fs::Metadata,
        },
    }

    let identity = |m: &fs::Metadata| (m.dev(), m.ino(), m.ctime(), m.ctime_nsec(), m.len());
    let mut stack = vec![WorkItem::Copy {
        src: src.to_path_buf(),
        dst: dst.to_path_buf(),
    }];
    let mut buffer = vec![0u8; 64 * 1024];

    while let Some(item) = stack.pop() {
        match item {
            WorkItem::FinalizeDir { src, dst, meta } => {
                fs::set_permissions(&dst, meta.permissions())?;
                let current = fs::symlink_metadata(&src)?;
                if identity(&meta) != identity(&current) {
                    return Err(io::Error::other("Source changed during copy"));
                }
            }
            WorkItem::Copy { src, dst } => {
                if cancelled() {
                    return Err(io::Error::other("Cancelled"));
                }
                let meta = fs::symlink_metadata(&src)?;
                if meta.is_symlink() {
                    std::os::unix::fs::symlink(fs::read_link(&src)?, &dst)?;
                    let current = fs::symlink_metadata(&src)?;
                    if identity(&meta) != identity(&current) {
                        return Err(io::Error::other("Source changed during copy"));
                    }
                } else if meta.is_dir() {
                    fs::create_dir(&dst)?;
                    let mut children = Vec::new();
                    for entry in fs::read_dir(&src)? {
                        let entry = entry?;
                        children.push(WorkItem::Copy {
                            src: entry.path(),
                            dst: dst.join(entry.file_name()),
                        });
                    }
                    stack.push(WorkItem::FinalizeDir { src, dst, meta });
                    stack.extend(children);
                } else if meta.is_file() {
                    let mut source = fs::OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
                        .open(&src)?;
                    let opened = source.metadata()?;
                    if !opened.is_file() || (opened.dev(), opened.ino()) != (meta.dev(), meta.ino())
                    {
                        return Err(io::Error::other("Source file changed during copy"));
                    }
                    let mut target = fs::File::create_new(&dst)?;
                    loop {
                        if cancelled() {
                            return Err(io::Error::other("Cancelled"));
                        }
                        let count = source.read(&mut buffer)?;
                        if count == 0 {
                            break;
                        }
                        target.write_all(&buffer[..count])?;
                    }
                    target.set_permissions(meta.permissions())?;
                    let current = fs::symlink_metadata(&src)?;
                    if identity(&meta) != identity(&current) {
                        return Err(io::Error::other("Source changed during copy"));
                    }
                } else {
                    return Err(io::Error::other(format!(
                        "Unsupported file type: {}",
                        src.display()
                    )));
                }
            }
        }
    }
    Ok(())
}

fn make_staging_removable(path: &Path) {
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(meta) = fs::symlink_metadata(&dir) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let mut mode = meta.permissions();
        mode.set_mode(mode.mode() | 0o700);
        let _ = fs::set_permissions(&dir, mode);
        if let Ok(entries) = fs::read_dir(&dir) {
            for child in entries.flatten() {
                stack.push(child.path());
            }
        }
    }
}

/// A failed removal may already have deleted part of a tree. Callers must
/// preserve the published copy and any metadata needed to recover it.
pub(crate) enum TransferError {
    Unpublished(String),
    Published(String),
}

impl From<io::Error> for TransferError {
    fn from(err: io::Error) -> Self {
        Self::Unpublished(err.to_string())
    }
}

impl TransferError {
    pub(crate) fn message(self) -> String {
        match self {
            Self::Unpublished(msg) | Self::Published(msg) => msg,
        }
    }
}

pub(crate) fn staged_transfer(
    src: &Path,
    dst: &Path,
    staging_parent: &Path,
    cut: bool,
    cancelled: &impl Fn() -> bool,
) -> Result<(), TransferError> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    if cancelled() {
        return Err(TransferError::Unpublished("Cancelled".into()));
    }
    if cut {
        match rename_no_replace(src, dst) {
            Ok(()) => return Ok(()),
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {}
            Err(e) => return Err(e.into()),
        }
    }
    if fs::symlink_metadata(src)?.is_dir()
        && fs::canonicalize(staging_parent)?.starts_with(fs::canonicalize(src)?)
    {
        return Err(TransferError::Unpublished(
            "Cannot copy a folder into itself".into(),
        ));
    }
    let staging = loop {
        let path = staging_parent.join(format!(
            ".rustx-copy-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => break path,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    };
    let item = staging.join("item");
    let result = copy_checked(src, &item, cancelled).and_then(|()| {
        if cancelled() {
            return Err(io::Error::other("Cancelled"));
        }
        rename_no_replace(&item, dst)
    });
    if result.is_err() {
        make_staging_removable(&staging);
    }
    let _ = fs::remove_dir_all(staging);
    result?;
    if cut {
        delete_recursive(src).map_err(|err| {
            TransferError::Published(format!(
                "Copied to {}, but source cleanup failed: {err}",
                dst.display()
            ))
        })?;
    }
    Ok(())
}

pub fn transfer(
    src: &Path,
    dst: &Path,
    cut: bool,
    cancelled: &impl Fn() -> bool,
) -> Result<(), String> {
    let parent = dst.parent().ok_or("Invalid destination")?;
    staged_transfer(src, dst, parent, cut, cancelled).map_err(TransferError::message)
}

#[test]
fn changed_source_is_not_published() {
    let dir = std::env::temp_dir().join(format!("rustx-copy-change-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let src = dir.join("src");
    let dst = dir.join("dst");
    fs::write(&src, b"original").unwrap();
    let checks = std::cell::Cell::new(0);
    let result = transfer(&src, &dst, false, &|| {
        checks.set(checks.get() + 1);
        if checks.get() == 3 {
            fs::write(&src, b"new").unwrap();
        }
        false
    });
    assert!(result.is_err());
    assert_eq!(fs::read(src).unwrap(), b"new");
    assert!(!dst.exists());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn copy_checked_handles_deep_directory_tree() {
    let dir = std::env::temp_dir().join(format!("rustx-copy-deep-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir(&dir).unwrap();
    let src = dir.join("src");
    let dst = dir.join("dst");
    let mut leaf = src.clone();
    const DEPTH: usize = 600;
    for _ in 0..DEPTH {
        leaf.push("d");
    }
    fs::create_dir_all(&leaf).unwrap();
    let leaf_file = leaf.join("leaf.txt");
    fs::write(&leaf_file, b"deep-ok").unwrap();

    let src_t = src.clone();
    let dst_t = dst.clone();
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || copy_checked(&src_t, &dst_t, &|| false))
        .unwrap()
        .join()
        .unwrap()
        .unwrap();

    let mut copied_leaf = dst.clone();
    for _ in 0..DEPTH {
        copied_leaf.push("d");
    }
    assert_eq!(fs::read(copied_leaf.join("leaf.txt")).unwrap(), b"deep-ok");
    fs::remove_dir_all(dir).unwrap();
}
