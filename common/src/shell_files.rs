//! Bounded reads for desktop resources and atomic publication of shell settings.
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn read_regular(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    // Opening a FIFO can otherwise block the event loop before metadata is checked.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a regular file within size limit",
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "file grew beyond size limit",
        ));
    }
    Ok(bytes)
}

const MAX_CONFIG: u64 = 1024 * 1024;

pub fn read_config(path: &Path) -> io::Result<String> {
    String::from_utf8(read_regular(path, MAX_CONFIG)?)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn write_config(path: &Path, contents: &str) -> io::Result<()> {
    if contents.len() as u64 > MAX_CONFIG {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "configuration exceeds 1 MiB",
        ));
    }
    publish_file(path, true, |file| {
        file.write_all(contents.as_bytes())?;
        file.sync_all()
    })
}

fn sync_parent_dir(path: &Path) -> io::Result<()> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let dir = fs::File::open(parent)?;
    match dir.sync_all() {
        Ok(()) => Ok(()),
        Err(e)
            if e.raw_os_error() == Some(libc::EINVAL) || e.raw_os_error() == Some(libc::EROFS) =>
        {
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// Preserve ordinary permission bits and check write access before replacing a
/// user document. Refuse special files and links at the destination.
pub fn save_document(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let mode = match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && !m.permissions().readonly() => {
            OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)?;
            Some(m.permissions().mode() & 0o777)
        }
        Ok(_) => return Err(io::Error::other("expected a writable regular destination")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    publish_file(path, true, |file| {
        write(file)?;
        if let Some(mode) = mode {
            file.set_permissions(fs::Permissions::from_mode(mode))?;
        }
        file.sync_all()
    })
}

/// Stage a private file beside its destination. With `replace` disabled even a
/// concurrent creator wins; a failed writer never publishes partial contents.
pub fn publish_file(
    path: &Path,
    replace: bool,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    for _ in 0..64 {
        let tmp = path.with_file_name(format!(
            ".rustx-stage.{}.{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        if tmp == path {
            continue;
        }
        let mut file = match OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)
        {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let result = write(&mut file).and_then(|_| file.flush()).and_then(|_| {
            if replace {
                fs::rename(&tmp, path)
            } else {
                crate::transfer::rename_no_replace(&tmp, path)
            }
        });
        if result.is_err() {
            let _ = fs::remove_file(tmp);
            return result;
        }
        return sync_parent_dir(path);
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free temporary file",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn private_snapshots_replace_files_without_changing_open_readers() {
        let dir = std::env::temp_dir().join(format!("rustx-snapshots-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("settings.conf");
        write_config(&path, "old").unwrap();
        assert!(publish_file(&path, false, |f| f.write_all(b"new")).is_err());
        assert!(publish_file(&path, true, |f| {
            f.write_all(b"incomplete")?;
            Err(io::Error::other("cancelled"))
        })
        .is_err());
        let mut previous = fs::File::open(&path).unwrap();
        write_config(&path, "new").unwrap();
        let mut old = String::new();
        previous.read_to_string(&mut old).unwrap();
        assert_eq!(old, "old");
        assert_eq!(read_config(&path).unwrap(), "new");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
        assert!(read_regular(&path, 2).is_err());
        assert!(read_regular(Path::new("/dev/null"), 64).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
