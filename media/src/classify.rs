use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread::{self, JoinHandle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Directory,
    Text,
    Document,
    Image,
    Video,
    Audio,
    Archive,
    Executable,
    Other,
}

impl FileKind {
    pub fn label(self) -> &'static str {
        match self {
            FileKind::Directory => "Folder",
            FileKind::Text => "Text / Code",
            FileKind::Document => "Document",
            FileKind::Image => "Image",
            FileKind::Video => "Video",
            FileKind::Audio => "Audio",
            FileKind::Archive => "Archive",
            FileKind::Executable => "Executable",
            FileKind::Other => "File",
        }
    }
}

pub fn is_archive_path(path: &Path) -> bool {
    let lower = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    for suffix in [
        ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tar.lz", ".tgz", ".tbz2", ".txz", ".tzst",
        ".zip", ".7z", ".rar", ".tar", ".gz", ".bz2", ".xz", ".zst", ".iso", ".cab",
    ] {
        if lower.ends_with(suffix) {
            return true;
        }
    }
    false
}

pub fn is_image_ext(ext: &str) -> bool {
    matches!(
        ext,
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "bmp"
            | "ico"
            | "svg"
            | "tif"
            | "tiff"
            | "tga"
            | "pnm"
            | "ppm"
            | "pgm"
            | "pbm"
            | "qoi"
            | "heic"
            | "heif"
            | "avif"
    )
}

pub fn is_video_ext(ext: &str) -> bool {
    matches!(
        ext,
        "mp4"
            | "mkv"
            | "webm"
            | "avi"
            | "mov"
            | "m4v"
            | "flv"
            | "wmv"
            | "ts"
            | "mts"
            | "m2ts"
            | "ogv"
            | "mpg"
            | "mpeg"
            | "3gp"
    )
}

pub fn is_audio_ext(ext: &str) -> bool {
    matches!(
        ext,
        "mp3"
            | "flac"
            | "ogg"
            | "oga"
            | "opus"
            | "wav"
            | "wave"
            | "aac"
            | "m4a"
            | "alac"
            | "aiff"
            | "aif"
            | "wma"
            | "mka"
            | "caf"
    )
}

pub fn is_document_ext(ext: &str) -> bool {
    matches!(
        ext,
        "pdf"
            | "docx"
            | "odt"
            | "rtf"
            | "xlsx"
            | "xlsm"
            | "xlsb"
            | "xls"
            | "ods"
            | "pptx"
            | "odp"
            | "epub"
            | "fb2"
            | "cbz"
            | "cbr"
            | "cbt"
            | "xps"
            | "oxps"
            | "djvu"
            | "ps"
            | "eps"
            | "doc"
            | "ppt"
    )
}

pub fn classify_path(path: &Path) -> FileKind {
    if path.is_dir() {
        return FileKind::Directory;
    }
    if is_archive_path(path) {
        return FileKind::Archive;
    }
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let lower_name = name.to_ascii_lowercase();
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if is_image_ext(&ext) {
        return FileKind::Image;
    }
    if is_video_ext(&ext) {
        return FileKind::Video;
    }
    if is_audio_ext(&ext) {
        return FileKind::Audio;
    }
    if is_document_ext(&ext) {
        return FileKind::Document;
    }
    if matches!(
        ext.as_str(),
        "txt"
            | "md"
            | "markdown"
            | "rs"
            | "py"
            | "js"
            | "jsx"
            | "ts"
            | "tsx"
            | "json"
            | "toml"
            | "yaml"
            | "yml"
            | "ini"
            | "conf"
            | "cfg"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "c"
            | "h"
            | "cpp"
            | "hpp"
            | "cc"
            | "go"
            | "java"
            | "kt"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "xml"
            | "sql"
            | "csv"
            | "tsv"
            | "log"
            | "env"
            | "desktop"
            | "service"
            | "lua"
            | "rb"
            | "php"
            | "pl"
            | "nix"
            | "diff"
            | "patch"
            | "lock"
    ) || matches!(
        lower_name.as_str(),
        "makefile"
            | "dockerfile"
            | "readme"
            | "license"
            | "changelog"
            | ".bashrc"
            | ".profile"
            | ".gitignore"
            | "cargo.toml"
            | "cargo.lock"
    ) {
        return FileKind::Text;
    }

    if let Ok(meta) = fs::metadata(path) {
        if (meta.permissions().mode() & 0o111) != 0 {
            return FileKind::Executable;
        }
    }
    FileKind::Other
}

pub fn command_exists(bin: &str) -> bool {
    if bin.contains('/') {
        return Path::new(bin).is_file();
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in path_var.split(':') {
            if Path::new(dir).join(bin).is_file() {
                return true;
            }
        }
    }
    for extra in ["/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin"] {
        if Path::new(extra).join(bin).is_file() {
            return true;
        }
    }
    false
}

pub fn resolve_rustx_bin(name: &str) -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let cand = dir.join(name);
            if cand.is_file() {
                return cand.to_string_lossy().into_owned();
            }
        }
    }
    let sys = Path::new("/usr/local/bin").join(name);
    if sys.is_file() {
        return sys.to_string_lossy().into_owned();
    }
    name.to_string()
}

pub fn is_likely_text(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.len() > 2 * 1024 * 1024 {
        return false;
    }
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 512];
    let n = f.read(&mut buf).unwrap_or(0);
    !buf[..n].contains(&0)
}

pub fn launch_app_with_args(bin: &str, args: &[&Path]) {
    let resolved = resolve_rustx_bin(bin);
    let mut cmd = Command::new(&resolved);
    for a in args {
        cmd.arg(a);
    }
    let _ = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn open_file_in_rustx(path: &Path) {
    match classify_path(path) {
        FileKind::Image => launch_app_with_args("rustx-photo", &[path]),
        FileKind::Video => launch_app_with_args("rustx-video", &[path]),
        FileKind::Audio => launch_app_with_args("rustx-audio", &[path]),
        FileKind::Archive => launch_app_with_args("rustx-archive", &[path]),
        FileKind::Document => launch_app_with_args("rustx-documents", &[path]),
        FileKind::Text => launch_app_with_args("rustx-notepad", &[path]),
        FileKind::Other if is_likely_text(path) => launch_app_with_args("rustx-notepad", &[path]),
        _ => {
            let _ = Command::new("xdg-open")
                .arg(path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
    }
}

pub fn spawn_pkg_install(
    apt_pkgs: &'static [&'static str],
    pacman_pkgs: &'static [&'static str],
    dnf_pkgs: &'static [&'static str],
    apk_pkgs: &'static [&'static str],
) -> JoinHandle<Result<(), String>> {
    thread::spawn(move || {
        let script = if Path::new("/usr/bin/apt-get").exists() && !apt_pkgs.is_empty() {
            format!(
                "DEBIAN_FRONTEND=noninteractive apt-get update -y && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends {}",
                apt_pkgs.join(" ")
            )
        } else if Path::new("/usr/bin/pacman").exists() && !pacman_pkgs.is_empty() {
            format!(
                "pacman -Sy --noconfirm --needed {}",
                pacman_pkgs.join(" ")
            )
        } else if Path::new("/usr/bin/dnf").exists() && !dnf_pkgs.is_empty() {
            format!("dnf install -y {}", dnf_pkgs.join(" "))
        } else if Path::new("/sbin/apk").exists() && !apk_pkgs.is_empty() {
            format!("apk add --no-cache {}", apk_pkgs.join(" "))
        } else {
            return Err("No supported package manager found".to_string());
        };

        let is_root = unsafe { libc::geteuid() } == 0;
        let out = if is_root {
            Command::new("sh").args(["-c", &script]).output()
        } else {
            Command::new("sudo")
                .args(["-n", "sh", "-c", &script])
                .output()
        }
        .map_err(|e| format!("Failed to invoke installer: {}", e))?;

        if out.status.success() {
            Ok(())
        } else {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if err.is_empty() {
                "Package installation failed".to_string()
            } else {
                err
            })
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_path_recognizes_all_kinds() {
        assert_eq!(classify_path(Path::new("/tmp")), FileKind::Directory);
        assert_eq!(classify_path(Path::new("main.rs")), FileKind::Text);
        assert_eq!(classify_path(Path::new("Makefile")), FileKind::Text);
        assert_eq!(classify_path(Path::new("photo.webp")), FileKind::Image);
        assert_eq!(classify_path(Path::new("logo.svg")), FileKind::Image);
        assert_eq!(classify_path(Path::new("clip.mkv")), FileKind::Video);
        assert_eq!(classify_path(Path::new("song.flac")), FileKind::Audio);
        assert_eq!(classify_path(Path::new("backup.tar.gz")), FileKind::Archive);
        assert_eq!(classify_path(Path::new("pack.7z")), FileKind::Archive);
        assert_eq!(classify_path(Path::new("mods.rar")), FileKind::Archive);
        assert!(is_archive_path(Path::new("test.TAR.XZ")));
        for doc in [
            "report.pdf",
            "spec.docx",
            "budget.xlsx",
            "deck.pptx",
            "novel.epub",
            "issue.cbz",
            "notes.odt",
            "sheet.ods",
            "slides.odp",
            "letter.rtf",
            "book.fb2",
        ] {
            assert_eq!(classify_path(Path::new(doc)), FileKind::Document);
        }
    }
}
