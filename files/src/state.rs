use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub struct Workspace<P> {
    pub tabs: Vec<Tab<P>>,
    pub active: usize,
}

pub struct Tab<P> {
    pub primary: P,
    pub secondary: Option<P>,
    pub right: bool,
}

impl<P> Tab<P> {
    pub fn active(&self) -> &P {
        if self.right {
            self.secondary.as_ref().unwrap_or(&self.primary)
        } else {
            &self.primary
        }
    }

    pub fn active_mut(&mut self) -> &mut P {
        if self.right {
            if let Some(right) = &mut self.secondary {
                return right;
            }
        }
        &mut self.primary
    }
}

impl<P> Workspace<P> {
    pub fn new(pane: P) -> Self {
        Self {
            tabs: vec![Tab {
                primary: pane,
                secondary: None,
                right: false,
            }],
            active: 0,
        }
    }

    pub fn add(&mut self, pane: P) {
        self.tabs.push(Tab {
            primary: pane,
            secondary: None,
            right: false,
        });
        self.active = self.tabs.len() - 1;
    }

    pub fn close(&mut self, index: usize) {
        if self.tabs.len() == 1 {
            return;
        }
        self.tabs.remove(index);
        if index < self.active || self.active == self.tabs.len() {
            self.active -= 1;
        }
    }
}

pub fn pins_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        })
        .join("rustx/files-pins")
}

const MAX_PINS_BYTES: u64 = 1024 * 1024;

pub fn load_pins(path: &Path) -> Vec<PathBuf> {
    use std::io::Read;
    let Ok(file) = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    if !file.metadata().is_ok_and(|meta| meta.is_file())
        || file
            .take(MAX_PINS_BYTES + 1)
            .read_to_end(&mut bytes)
            .is_err()
        || bytes.len() as u64 > MAX_PINS_BYTES
    {
        return Vec::new();
    }
    bytes
        .split(|&byte| byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| PathBuf::from(std::ffi::OsString::from_vec(entry.to_vec())))
        .collect()
}

pub fn save_pins(path: &Path, pins: &[PathBuf]) -> io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if pins
        .iter()
        .map(|p| p.as_os_str().len() as u64 + 1)
        .sum::<u64>()
        > MAX_PINS_BYTES
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Bookmarks exceed 1 MiB",
        ));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension(format!(
        "{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&temporary)?;
    let result = (|| {
        for pin in pins {
            file.write_all(pin.as_os_str().as_bytes())?;
            file.write_all(&[0])?;
        }
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_keep_independent_panes() {
        let mut workspace = Workspace::new("left");
        workspace.tabs[0].secondary = Some("right");
        workspace.tabs[0].right = true;
        workspace.add("other tab");
        *workspace.tabs[1].active_mut() = "new location";
        workspace.close(1);
        assert_eq!(*workspace.tabs[0].active(), "right");
        assert_eq!(workspace.tabs[0].primary, "left");
    }

    #[test]
    fn pins_preserve_non_utf8_and_newlines() {
        let path = std::env::temp_dir().join(format!("rustx-pins-test-{}", std::process::id()));
        let pins = vec![PathBuf::from(std::ffi::OsString::from_vec(
            b"/a\n\xff".to_vec(),
        ))];
        save_pins(&path, &pins).unwrap();
        assert_eq!(load_pins(&path), pins);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn pins_are_private_and_replace_links_without_following_them() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = std::env::temp_dir().join(format!("rustx-private-pins-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("pins");
        let other = dir.join("other");
        fs::write(&other, b"keep").unwrap();
        symlink(&other, &path).unwrap();
        assert!(load_pins(&path).is_empty());
        save_pins(&path, &[PathBuf::from("/folder")]).unwrap();
        assert_eq!(fs::read(&other).unwrap(), b"keep");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
        fs::remove_dir_all(dir).unwrap();
    }
}
