use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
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
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let lower_name = name.to_ascii_lowercase();
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if is_image_ext(&ext) {
        return FileKind::Image;
    }
    // .ts is shared by TypeScript and MPEG transport streams.
    if ext == "ts" && is_likely_text(path) {
        return FileKind::Text;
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
        if meta.is_file() && (meta.permissions().mode() & 0o111) != 0 {
            return FileKind::Executable;
        }
    }
    FileKind::Other
}

fn executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub fn command_exists(bin: &str) -> bool {
    if bin.contains('/') {
        return executable(Path::new(bin));
    }
    let path = std::env::var_os("PATH").unwrap_or_else(|| "/bin:/usr/bin".into());
    std::env::split_paths(&path).any(|dir| executable(&dir.join(bin)))
}

pub fn resolve_rustx_bin(name: &str) -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let cand = dir.join(name);
            if executable(&cand) {
                return cand.to_string_lossy().into_owned();
            }
        }
    }
    let sys = Path::new("/usr/local/bin").join(name);
    if executable(&sys) {
        return sys.to_string_lossy().into_owned();
    }
    name.to_string()
}

pub(crate) fn open_regular(path: &Path) -> std::io::Result<fs::File> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("Expected a regular file"));
    }
    Ok(file)
}

pub fn is_likely_text(path: &Path) -> bool {
    let Ok(mut f) = open_regular(path) else {
        return false;
    };
    if !f.metadata().is_ok_and(|m| m.len() <= 2 * 1024 * 1024) {
        return false;
    }
    let mut buf = [0u8; 512];
    f.read(&mut buf).is_ok_and(|n| !buf[..n].contains(&0))
}

fn launch(cmd: &mut Command) {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Ok(mut child) = cmd.spawn() {
        // Dropping Child alone leaves a zombie until the launching app exits.
        let _ = thread::Builder::new()
            .name("app-wait".into())
            .spawn(move || {
                let _ = child.wait();
            });
    }
}

pub fn launch_app_with_args(bin: &str, args: &[&Path]) {
    let resolved = resolve_rustx_bin(bin);
    let mut cmd = Command::new(&resolved);
    for a in args {
        cmd.arg(a);
    }
    launch(&mut cmd);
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
            if let Ok(path) = std::path::absolute(path) {
                launch(Command::new("xdg-open").arg(path));
            }
        }
    }
}

fn valid_package_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '+')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:+-".contains(&b))
}

fn json_summary(line: &str) -> Option<String> {
    let marker = "\"summary\":\"";
    let start = line.find(marker)? + marker.len();
    let mut result = String::new();
    let mut chars = line[start..].chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(result),
            '\\' => match chars.next()? {
                'n' => result.push('\n'),
                'r' => result.push('\r'),
                't' => result.push('\t'),
                '"' => result.push('"'),
                '\\' => result.push('\\'),
                '/' => result.push('/'),
                'u' => {
                    let hex: String = (0..4).filter_map(|_| chars.next()).collect();
                    let code = u32::from_str_radix(&hex, 16).ok()?;
                    result.push(char::from_u32(code)?);
                }
                other => result.push(other),
            },
            other => result.push(other),
        }
    }
    None
}

fn privileged_install_error(output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    if let Some(line) = stderr.lines().rev().find(|line| !line.trim().is_empty()) {
        return line.trim().chars().take(500).collect();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines().rev() {
        if let Some(summary) = json_summary(line) {
            return summary.chars().take(500).collect();
        }
    }
    "Package installation failed".into()
}

pub fn spawn_pkg_install(
    apt_pkgs: &'static [&'static str],
    pacman_pkgs: &'static [&'static str],
    dnf_pkgs: &'static [&'static str],
    apk_pkgs: &'static [&'static str],
) -> JoinHandle<Result<(), String>> {
    thread::spawn(move || {
        let choices = [
            (
                "/usr/bin/apt-get",
                &["install", "-y", "--no-install-recommends"][..],
                apt_pkgs,
            ),
            (
                "/usr/bin/pacman",
                &["-S", "--noconfirm", "--needed"][..],
                pacman_pkgs,
            ),
            ("/usr/bin/dnf", &["install", "-y"][..], dnf_pkgs),
            ("/sbin/apk", &["add", "--no-cache"][..], apk_pkgs),
        ];
        let (manager, args, pkgs) = choices
            .into_iter()
            .find(|(bin, _, packages)| executable(Path::new(bin)) && !packages.is_empty())
            .ok_or("No supported package manager found")?;
        if pkgs.iter().any(|p| !valid_package_name(p)) {
            return Err("Invalid package name".into());
        }
        if unsafe { libc::geteuid() } == 0 {
            let run = |args: &[&str], packages: &[&str]| {
                let mut cmd = Command::new(manager);
                cmd.env("DEBIAN_FRONTEND", "noninteractive");
                let out = cmd
                    .args(args)
                    .args(packages)
                    .stdout(Stdio::null())
                    .output()
                    .map_err(|e| format!("Failed to invoke installer: {e}"))?;
                if out.status.success() {
                    Ok(())
                } else {
                    let err = String::from_utf8_lossy(&out.stderr);
                    Err(if err.trim().is_empty() {
                        "Package installation failed".into()
                    } else {
                        err.trim().to_owned()
                    })
                }
            };
            if manager == "/usr/bin/apt-get" {
                run(&["update", "-y"], &[])?;
            }
            return run(args, pkgs);
        }
        let packages: Vec<String> = pkgs.iter().map(|pkg| format!("\"{pkg}\"")).collect();
        let request = format!(
            "{{\"op\":\"install_packages\",\"packages\":[{}]}}",
            packages.join(",")
        );
        let mut cmd = Command::new("sudo");
        cmd.args(["-n", "/usr/local/bin/rustx-store", "--privileged"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to invoke privileged Store helper: {e}"))?;
        let stdin_writer = child
            .stdin
            .take()
            .map(|mut stdin| thread::spawn(move || stdin.write_all(request.as_bytes())));
        let output = child
            .wait_with_output()
            .map_err(|e| format!("Failed to wait for privileged Store helper: {e}"))?;
        let write_err = stdin_writer
            .and_then(|handle| handle.join().ok())
            .and_then(Result::err);
        if output.status.success() {
            if let Some(error) = write_err {
                return Err(format!("Failed to send privileged request: {error}"));
            }
            Ok(())
        } else {
            let msg = privileged_install_error(&output);
            if msg == "Package installation failed" {
                if let Some(error) = write_err {
                    return Err(format!("Failed to send privileged request: {error}"));
                }
            }
            Err(msg)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_executable_detection_require_appropriate_files() {
        assert!(!is_likely_text(Path::new("/dev/null")));
        assert!(!is_likely_text(Path::new(".")));
        assert!(!command_exists("./Cargo.toml"));
        assert!(command_exists("/bin/sh"));
        let path = std::env::temp_dir().join(format!("rustx-typescript-{}.ts", std::process::id()));
        let file = fs::File::create_new(&path).unwrap();
        drop(file);
        fs::write(&path, "const x: number = 1;").unwrap();
        assert_eq!(classify_path(&path), FileKind::Text);
        fs::write(&path, [0x47, 0, 0]).unwrap();
        assert_eq!(classify_path(&path), FileKind::Video);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn package_helper_rejects_bad_names_and_reads_error_summary() {
        assert!(valid_package_name("poppler-utils"));
        assert!(valid_package_name("python3.12"));
        assert!(valid_package_name("g++"));
        assert!(!valid_package_name("-rf"));
        assert!(!valid_package_name("pkg-"));
        assert!(!valid_package_name("bad name"));
        assert_eq!(
            json_summary(r#"{"type":"done","ok":false,"summary":"failed: \"quoted\""}"#).as_deref(),
            Some("failed: \"quoted\"")
        );
    }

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
