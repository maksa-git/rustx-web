use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use rustx_common::shell_files::publish_file;
use rustx_media::classify::command_exists;
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub struct ScratchDir(pub PathBuf);

impl ScratchDir {
    pub fn create(parent: &Path) -> Result<Self, String> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        for _ in 0..64 {
            let name = format!(".rustx-archive-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
            let dir = parent.join(name);
            match fs::DirBuilder::new().mode(0o700).create(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("Cannot allocate private archive directory".into())
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Create one level at a time so a pre-existing link cannot redirect a
// subsequent create_dir_all outside the selected extraction directory.
fn ensure_directory(root: &Path, path: &Path) -> Result<(), String> {
    let mut current = root.to_owned();
    for part in path.strip_prefix(root).map_err(|e| e.to_string())?.components() {
        if !matches!(part, Component::Normal(_)) { return Err("Invalid directory".into()); }
        current.push(part);
        match fs::create_dir(&current) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists
                && fs::symlink_metadata(&current).is_ok_and(|m| m.is_dir()) => {}
            Err(e) => return Err(format!("Cannot extract into {}: {e}", current.display())),
        }
    }
    Ok(())
}

fn extract_file(root: &Path, dest: &Path, reader: &mut impl Read) -> Result<(), String> {
    if dest == root { return Err("Missing archive entry name".into()); }
    ensure_directory(root, dest.parent().ok_or("Invalid entry path")?)?;
    if dest.try_exists().map_err(|e| e.to_string())? {
        return Err(format!("Destination already exists: {}", dest.display()));
    }
    publish_file(dest, false, |out| io::copy(reader, out).map(|_| ()))
        .map_err(|e| format!("Cannot extract {}: {e}", dest.display()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateFormat {
    Zip,
    SevenZ,
    TarGz,
    TarXz,
}

impl CreateFormat {
    pub fn label(self) -> &'static str {
        match self {
            CreateFormat::Zip => "ZIP (.zip)",
            CreateFormat::SevenZ => "7-Zip (.7z)",
            CreateFormat::TarGz => "TAR.GZ (.tar.gz)",
            CreateFormat::TarXz => "TAR.XZ (.tar.xz)",
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            CreateFormat::Zip => "zip",
            CreateFormat::SevenZ => "7z",
            CreateFormat::TarGz => "tar.gz",
            CreateFormat::TarXz => "tar.xz",
        }
    }

    pub fn next(self) -> Self {
        match self {
            CreateFormat::Zip => CreateFormat::SevenZ,
            CreateFormat::SevenZ => CreateFormat::TarGz,
            CreateFormat::TarGz => CreateFormat::TarXz,
            CreateFormat::TarXz => CreateFormat::Zip,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ArchiveEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub compressed_size: u64,
    pub encrypted: bool,
}

#[derive(Clone, Debug)]
pub struct ArchiveStats {
    pub format_label: String,
    pub entry_count: usize,
    pub total_size: u64,
    pub compressed_size: u64,
    pub backend: String,
}

#[derive(Clone, Copy, Debug)]
pub struct BackendCaps {
    pub has_7z: bool,
    pub has_unrar: bool,
    pub has_tar: bool,
    pub has_bsdtar: bool,
}

pub fn detect_backends() -> BackendCaps {
    BackendCaps {
        has_7z: find_7z_bin().is_some(),
        has_unrar: find_unrar_bin().is_some(),
        has_tar: command_exists("tar"),
        has_bsdtar: command_exists("bsdtar"),
    }
}

fn find_7z_bin() -> Option<&'static str> {
    for bin in ["7z", "7zz", "7za"] {
        if command_exists(bin) {
            return Some(bin);
        }
    }
    None
}

fn find_unrar_bin() -> Option<&'static str> {
    for bin in ["unrar", "unrar-free"] {
        if command_exists(bin) {
            return Some(bin);
        }
    }
    None
}

/// Validates and joins a relative archive entry path onto `base`, blocking path traversal ("zip-slip").
pub fn safe_extract_path(base: &Path, rel: &str) -> Result<PathBuf, String> {
    if rel.contains('\0') {
        return Err("Archive entry contains NUL byte".to_string());
    }
    let clean = rel.replace('\\', "/");
    let p = Path::new(&clean);
    let mut out = base.to_path_buf();
    let mut pushed = false;
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => {
                out.push(seg);
                pushed = true;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("Blocked unsafe archive path: {}", rel));
            }
        }
    }
    if !pushed {
        return Ok(base.to_path_buf());
    }
    Ok(out)
}

pub fn archive_stem(archive: &Path) -> String {
    let fname = archive
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("archive");
    let lower = fname.to_ascii_lowercase();
    for suffix in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tar.lz"] {
        if lower.ends_with(suffix) && fname.len() > suffix.len() {
            let stem = &fname[..fname.len() - suffix.len()];
            return if matches!(stem, "." | "..") { "extracted" } else { stem }.to_string();
        }
    }
    archive
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !matches!(*s, "" | "." | ".."))
        .unwrap_or("extracted")
        .to_string()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArcKind {
    Zip,
    Tar,
    TarGz,
    TarExt,
    SevenZ,
    Rar,
    SingleGz,
    Other7z,
}

fn classify_archive(path: &Path) -> ArcKind {
    let lower = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if lower.ends_with(".zip") {
        ArcKind::Zip
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        ArcKind::TarGz
    } else if lower.ends_with(".tar") {
        ArcKind::Tar
    } else if lower.ends_with(".tar.xz")
        || lower.ends_with(".txz")
        || lower.ends_with(".tar.bz2")
        || lower.ends_with(".tbz2")
        || lower.ends_with(".tar.zst")
        || lower.ends_with(".tzst")
    {
        ArcKind::TarExt
    } else if lower.ends_with(".7z") {
        ArcKind::SevenZ
    } else if lower.ends_with(".rar") {
        ArcKind::Rar
    } else if lower.ends_with(".gz") {
        ArcKind::SingleGz
    } else {
        ArcKind::Other7z
    }
}

pub fn parse_7z_slt(stdout: &str) -> Vec<ArchiveEntry> {
    let mut out = Vec::new();
    let mut cur_name: Option<String> = None;
    let mut cur_size = 0u64;
    let mut cur_packed = 0u64;
    let mut cur_dir = false;
    let mut cur_enc = false;

    let flush = |out: &mut Vec<ArchiveEntry>,
                 name: &mut Option<String>,
                 size: &mut u64,
                 packed: &mut u64,
                 is_dir: &mut bool,
                 enc: &mut bool| {
        if let Some(n) = name.take() {
            if !n.is_empty() {
                out.push(ArchiveEntry {
                    name: n,
                    is_dir: *is_dir,
                    size: *size,
                    compressed_size: *packed,
                    encrypted: *enc,
                });
            }
        }
        *size = 0;
        *packed = 0;
        *is_dir = false;
        *enc = false;
    };

    let mut in_entries = false;
    for line in stdout.lines() {
        let t = line.trim();
        if t == "----------" {
            in_entries = true;
            continue;
        }
        if !in_entries {
            continue;
        }
        if t.is_empty() {
            flush(&mut out, &mut cur_name, &mut cur_size, &mut cur_packed, &mut cur_dir, &mut cur_enc);
            continue;
        }
        if let Some((k, v)) = line.split_once(" = ") {
            match k.trim() {
                "Path" => cur_name = Some(v.to_string()),
                "Size" => cur_size = v.trim().parse().unwrap_or(0),
                "Packed Size" => cur_packed = v.trim().parse().unwrap_or(0),
                "Folder" => cur_dir = v.trim() == "+",
                "Encrypted" => cur_enc = v.trim() == "+",
                "Attributes" => {
                    if v.contains('D') {
                        cur_dir = true;
                    }
                }
                _ => {}
            }
        }
    }
    flush(&mut out, &mut cur_name, &mut cur_size, &mut cur_packed, &mut cur_dir, &mut cur_enc);
    out
}

pub fn parse_tar_tvf(stdout: &str) -> Vec<ArchiveEntry> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        // GNU tar prints owner/group and an ISO date. bsdtar adds the link
        // count, separates owner and group, and uses three date fields.
        let mut rest = line;
        let mut cols = std::iter::from_fn(|| {
            let (field, tail) = rest.trim_start().split_once(char::is_whitespace)?;
            rest = tail;
            Some(field)
        });
        let Some(mode) = cols.next() else { continue };
        if !mode.starts_with(['d', '-']) { continue; }
        let Some(owner_or_links) = cols.next() else { continue };
        let gnu = owner_or_links.contains('/');
        let Some(size) = cols.nth(if gnu { 0 } else { 2 }).and_then(|s| s.parse::<u64>().ok()) else { continue };
        if cols.nth(if gnu { 1 } else { 2 }).is_none() { continue; }
        // Keep repeated spaces in filenames so selection matches extracted paths.
        let clean = rest.trim_start_matches("./").trim_end_matches('/');
        if !clean.is_empty() && clean != "." {
            out.push(ArchiveEntry {
                name: clean.to_owned(),
                is_dir: mode.starts_with('d'),
                size,
                compressed_size: size,
                encrypted: false,
            });
        }
    }
    out
}

pub fn parse_unrar_list(stdout: &str) -> Vec<ArchiveEntry> {
    let mut out = Vec::new();
    let mut in_table = false;
    for line in stdout.lines() {
        let t = line.trim();
        if t.starts_with("-----------") {
            in_table = !in_table;
            continue;
        }
        if !in_table || t.is_empty() {
            continue;
        }
        let cols: Vec<&str> = t.split_whitespace().collect();
        if cols.len() >= 5 {
            let attrs = cols[0];
            let is_dir = attrs.contains('d') || attrs.contains('D');
            let size = cols[1].parse::<u64>().unwrap_or(0);
            let name = cols[4..].join(" ");
            if !name.is_empty() {
                out.push(ArchiveEntry {
                    name,
                    is_dir,
                    size,
                    compressed_size: size,
                    encrypted: false,
                });
            }
        }
    }
    out
}

fn external_listing(cmd: &mut Command) -> Result<Option<String>, String> {
    const LIMIT: u64 = 32 * 1024 * 1024;
    let mut child = cmd.env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    let read = child.stdout.take().unwrap().take(LIMIT + 1).read_to_end(&mut bytes);
    if read.is_err() || bytes.len() as u64 > LIMIT {
        let _ = child.kill();
        let _ = child.wait();
        return Err(read.err().map_or_else(|| "Archive listing exceeds 32 MiB".into(), |e| e.to_string()));
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    Ok(status.success().then(|| String::from_utf8_lossy(&bytes).into_owned()))
}

pub fn list_archive(path: &Path) -> Result<(ArchiveStats, Vec<ArchiveEntry>), String> {
    let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
    let path = absolute.as_path();
    if !path.is_file() { return Err("Expected a regular archive file".into()); }
    let arc_file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let kind = classify_archive(path);

    match kind {
        ArcKind::Zip => {
            let f = File::open(path).map_err(|e| format!("Open failed: {}", e))?;
            let mut za = ZipArchive::new(BufReader::new(f))
                .map_err(|e| format!("Invalid ZIP archive: {}", e))?;
            let mut entries = Vec::with_capacity(za.len());
            let mut total_size = 0u64;
            let mut comp_size = 0u64;
            for i in 0..za.len() {
                let entry = za.by_index(i).map_err(|e| e.to_string())?;
                let sz = entry.size();
                let csz = entry.compressed_size();
                total_size = total_size.saturating_add(sz);
                comp_size = comp_size.saturating_add(csz);
                entries.push(ArchiveEntry {
                    name: entry.name().trim_end_matches('/').to_string(),
                    is_dir: entry.is_dir(),
                    size: sz,
                    compressed_size: csz,
                    encrypted: entry.encrypted(),
                });
            }
            entries.retain(|e| !e.name.is_empty());
            Ok((
                ArchiveStats {
                    format_label: "ZIP".to_string(),
                    entry_count: entries.len(),
                    total_size,
                    compressed_size: arc_file_bytes.max(comp_size),
                    backend: "Pure Rust (zip)".to_string(),
                },
                entries,
            ))
        }
        ArcKind::Tar | ArcKind::TarGz => {
            let f = File::open(path).map_err(|e| format!("Open failed: {}", e))?;
            let reader: Box<dyn Read> = if kind == ArcKind::TarGz {
                Box::new(GzDecoder::new(BufReader::new(f)))
            } else {
                Box::new(BufReader::new(f))
            };
            let mut ar = tar::Archive::new(reader);
            let mut entries = Vec::new();
            let mut total_size = 0u64;
            for item in ar.entries().map_err(|e| format!("Invalid TAR archive: {}", e))? {
                let entry = item.map_err(|e| format!("TAR entry error: {}", e))?;
                if !entry.header().entry_type().is_file() && !entry.header().entry_type().is_dir() {
                    continue;
                }
                let name = entry
                    .path()
                    .map(|p| p.to_string_lossy().trim_start_matches("./").trim_end_matches('/').to_string())
                    .unwrap_or_default();
                if name.is_empty() || name == "." {
                    continue;
                }
                let is_dir = entry.header().entry_type().is_dir();
                let sz = entry.header().size().unwrap_or(0);
                total_size = total_size.saturating_add(sz);
                entries.push(ArchiveEntry {
                    name,
                    is_dir,
                    size: sz,
                    compressed_size: sz,
                    encrypted: false,
                });
            }
            Ok((
                ArchiveStats {
                    format_label: if kind == ArcKind::TarGz { "TAR.GZ" } else { "TAR" }.to_string(),
                    entry_count: entries.len(),
                    total_size,
                    compressed_size: arc_file_bytes,
                    backend: "Pure Rust (tar + flate2)".to_string(),
                },
                entries,
            ))
        }
        ArcKind::SingleGz => {
            let inner = archive_stem(path);
            let entries = vec![ArchiveEntry {
                name: inner,
                is_dir: false,
                size: arc_file_bytes,
                compressed_size: arc_file_bytes,
                encrypted: false,
            }];
            Ok((
                ArchiveStats {
                    format_label: "GZIP".to_string(),
                    entry_count: 1,
                    total_size: arc_file_bytes,
                    compressed_size: arc_file_bytes,
                    backend: "Pure Rust (flate2)".to_string(),
                },
                entries,
            ))
        }
        ArcKind::TarExt | ArcKind::SevenZ | ArcKind::Rar | ArcKind::Other7z => {
            if let Some(bin7z) = find_7z_bin() {
                if kind != ArcKind::TarExt {
                    if let Some(stdout) = external_listing(Command::new(bin7z).args(["l", "-slt", "-spd", "--"]).arg(path))? {
                        let entries = parse_7z_slt(&stdout);
                        let total = entries.iter().fold(0u64, |n, e| n.saturating_add(e.size));
                        return Ok((
                            ArchiveStats {
                                format_label: if kind == ArcKind::Rar { "RAR" } else { "7Z / Archive" }.to_string(),
                                entry_count: entries.len(),
                                total_size: total,
                                compressed_size: arc_file_bytes,
                                backend: bin7z.to_string(),
                            },
                            entries,
                        ));
                    }
                }
            }
            if kind == ArcKind::Rar {
                if let Some(unrar) = find_unrar_bin() {
                    let arg = if unrar == "unrar" { "l" } else { "-t" };
                    let abs_path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
                    if let Some(stdout) = external_listing(Command::new(unrar).arg(arg).arg("--").arg(&abs_path))? {
                        let entries = parse_unrar_list(&stdout);
                        let total = entries.iter().fold(0u64, |n, e| n.saturating_add(e.size));
                        return Ok((
                            ArchiveStats {
                                format_label: "RAR".to_string(),
                                entry_count: entries.len(),
                                total_size: total,
                                compressed_size: arc_file_bytes,
                                backend: unrar.to_string(),
                            },
                            entries,
                        ));
                    }
                }
            }
            if command_exists("bsdtar") || (kind == ArcKind::TarExt && command_exists("tar")) {
                let bin = if command_exists("bsdtar") { "bsdtar" } else { "tar" };
                let abs_path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
                // `-f` consumes the next argv slot, so pass an absolute path (never starts with `-`)
                // and place `--` after it to terminate option parsing.
                if let Some(stdout) = external_listing(Command::new(bin).arg("-tvf").arg(&abs_path).arg("--"))? {
                    let entries = parse_tar_tvf(&stdout);
                    let total = entries.iter().fold(0u64, |n, e| n.saturating_add(e.size));
                    return Ok((
                        ArchiveStats {
                            format_label: "TAR / Libarchive".to_string(),
                            entry_count: entries.len(),
                            total_size: total,
                            compressed_size: arc_file_bytes,
                            backend: bin.to_string(),
                        },
                        entries,
                    ));
                }
            }
            Err("Install 7zip or unrar-free to open this archive format".to_string())
        }
    }
}

pub fn extract_archive(
    archive: &Path,
    dest_dir: &Path,
    selected: Option<&[String]>,
    on_progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<usize, String> {
    if !archive.is_file() { return Err("Expected a regular archive file".into()); }
    if selected.is_some_and(|s| s.is_empty()) { return Err("No entries selected".into()); }
    let dest_dir = if dest_dir.as_os_str().is_empty() { Path::new(".") } else { dest_dir };
    if dest_dir.is_symlink() { return Err("Cannot extract into a symbolic link".into()); }
    fs::create_dir_all(dest_dir).map_err(|e| format!("Cannot create {}: {}", dest_dir.display(), e))?;
    let kind = classify_archive(archive);

    match kind {
        ArcKind::Zip => {
            let f = File::open(archive).map_err(|e| format!("Open failed: {}", e))?;
            let mut za = ZipArchive::new(BufReader::new(f)).map_err(|e| e.to_string())?;
            let total = za.len();
            let mut extracted = 0usize;
            for i in 0..total {
                let mut entry = za.by_index(i).map_err(|e| e.to_string())?;
                let raw_name = entry.name().to_string();
                let clean = raw_name.trim_end_matches('/');
                if let Some(sel) = selected {
                    if !sel.iter().any(|s| clean == s || clean.starts_with(&format!("{}/", s))) {
                        continue;
                    }
                }
                let out_path = safe_extract_path(dest_dir, &raw_name)?;
                on_progress(i + 1, total, clean);
                if entry.is_dir() {
                    ensure_directory(dest_dir, &out_path)?;
                } else {
                    extract_file(dest_dir, &out_path, &mut entry)?;
                    extracted += 1;
                }
            }
            Ok(extracted)
        }
        ArcKind::Tar | ArcKind::TarGz => {
            let f = File::open(archive).map_err(|e| format!("Open failed: {}", e))?;
            let reader: Box<dyn Read> = if kind == ArcKind::TarGz {
                Box::new(GzDecoder::new(BufReader::new(f)))
            } else {
                Box::new(BufReader::new(f))
            };
            let mut ar = tar::Archive::new(reader);
            let mut extracted = 0usize;
            for (idx, item) in ar.entries().map_err(|e| e.to_string())?.enumerate() {
                let mut entry = item.map_err(|e| e.to_string())?;
                let raw_name = entry
                    .path()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let clean = raw_name.trim_start_matches("./").trim_end_matches('/').to_string();
                if clean.is_empty() || clean == "." {
                    continue;
                }
                if let Some(sel) = selected {
                    if !sel.iter().any(|s| clean == *s || clean.starts_with(&format!("{}/", s))) {
                        continue;
                    }
                }
                let out_path = safe_extract_path(dest_dir, &clean)?;
                on_progress(idx + 1, idx + 1, &clean);
                if entry.header().entry_type().is_dir() {
                    ensure_directory(dest_dir, &out_path)?;
                } else if entry.header().entry_type().is_file() {
                    extract_file(dest_dir, &out_path, &mut entry)?;
                    extracted += 1;
                }
            }
            Ok(extracted)
        }
        ArcKind::SingleGz => {
            let out_name = archive_stem(archive);
            let out_path = safe_extract_path(dest_dir, &out_name)?;
            on_progress(1, 1, &out_name);
            let f = File::open(archive).map_err(|e| e.to_string())?;
            let mut dec = GzDecoder::new(BufReader::new(f));
            extract_file(dest_dir, &out_path, &mut dec)?;
            Ok(1)
        }
        ArcKind::TarExt | ArcKind::SevenZ | ArcKind::Rar | ArcKind::Other7z => {
            let scratch = ScratchDir::create(dest_dir)?;
            let archive = std::path::absolute(archive).map_err(|e| e.to_string())?;
            let stage = std::path::absolute(&scratch.0).map_err(|e| e.to_string())?;
            // Keep member names out of command-line option and wildcard parsing.
            // Only copy selected regular files out of the private staging area.
            let mut cmd;
            if kind == ArcKind::TarExt && command_exists("tar") {
                on_progress(1, 1, "Extracting via tar...");
                cmd = Command::new("tar");
                // `-f` consumes the next argv slot; `archive` is already absolute (starts with `/`).
                cmd.args(["--no-same-owner", "--no-same-permissions", "-xf"]).arg(&archive).arg("--");
            } else if let Some(unrar) = find_unrar_bin().filter(|_| kind == ArcKind::Rar) {
                on_progress(1, 1, "Extracting RAR...");
                cmd = Command::new(unrar);
                cmd.args(if unrar == "unrar" { ["x", "-o-", "--"] } else { ["-x", "-f", "--"] }).arg(&archive);
            } else if command_exists("bsdtar") {
                cmd = Command::new("bsdtar");
                cmd.arg("-xf").arg(&archive).arg("--");
            } else if let Some(bin7z) = find_7z_bin() {
                on_progress(1, 1, "Extracting via 7-Zip...");
                cmd = Command::new(bin7z);
                cmd.args(["x", "-y", "-spd", "--"]).arg(&archive);
            } else {
                return Err("No archive extractor installed for this format".into());
            }
            let status = cmd.current_dir(&stage).stdin(Stdio::null()).stdout(Stdio::null())
                .status().map_err(|e| e.to_string())?;
            if !status.success() { return Err(format!("Extraction failed ({status})")); }
            let mut entries = Vec::new();
            walk_dir_rel_inner(&stage, Path::new(""), &mut entries, true)?;
            let mut count = 0;
            for (path, name, is_dir) in entries.into_iter().skip(1) {
                let clean = name.trim_end_matches('/');
                if selected.is_some_and(|sel| !sel.iter().any(|s| clean == s || clean.starts_with(&format!("{s}/")))) {
                    continue;
                }
                let out = safe_extract_path(dest_dir, clean)?;
                if is_dir {
                    ensure_directory(dest_dir, &out)?;
                } else {
                    extract_file(dest_dir, &out, &mut File::open(path).map_err(|e| e.to_string())?)?;
                    count += 1;
                }
            }
            Ok(count)
        }
    }
}

fn collect_inputs(sources: &[PathBuf]) -> Result<Vec<(PathBuf, String, bool)>, String> {
    let mut out = Vec::new();
    for src in sources {
        if src.is_symlink() { return Err(format!("Cannot archive a symbolic link: {}", src.display())); }
        let base_name = src
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| format!("Invalid source path: {}", src.display()))?;
        if src.is_dir() {
            walk_dir_rel(src, Path::new(base_name), &mut out)?;
        } else if src.is_file() {
            out.push((src.clone(), base_name.to_string(), false));
        } else {
            return Err(format!("Invalid source: {}", src.display()));
        }
    }
    Ok(out)
}

fn walk_dir_rel(
    abs: &Path,
    rel: &Path,
    out: &mut Vec<(PathBuf, String, bool)>,
) -> Result<(), String> {
    walk_dir_rel_inner(abs, rel, out, false)
}

fn walk_dir_rel_inner(
    abs: &Path,
    rel: &Path,
    out: &mut Vec<(PathBuf, String, bool)>,
    skip_special: bool,
) -> Result<(), String> {
    if rel.components().count() > 128 { return Err("Directory tree too deep".into()); }
    out.push((abs.to_path_buf(), format!("{}/", rel.to_string_lossy()), true));
    for item in fs::read_dir(abs).map_err(|e| e.to_string())? {
        let item = item.map_err(|e| e.to_string())?;
        let kind = item.file_type().map_err(|e| e.to_string())?;
        let p = item.path();
        let next_rel = rel.join(item.file_name());
        if kind.is_dir() {
            walk_dir_rel_inner(&p, &next_rel, out, skip_special)?;
        } else if kind.is_file() {
            out.push((p, next_rel.to_string_lossy().into_owned(), false));
        } else if skip_special {
            eprintln!("Skipping unsupported link or special file: {}", p.display());
        } else {
            return Err(format!("Unsupported link or special file: {}", p.display()));
        }
    }
    Ok(())
}

pub fn create_archive(
    dest_archive: &Path,
    sources: &[PathBuf],
    fmt: CreateFormat,
    on_progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<(), String> {
    if sources.is_empty() {
        return Err("No source files selected".to_string());
    }
    if fs::symlink_metadata(dest_archive).is_ok() {
        return Err(format!("Archive already exists: {}", dest_archive.display()));
    }
    let parent = std::path::absolute(dest_archive).map_err(|e| e.to_string())?;
    let parent = parent.parent().ok_or("Invalid archive destination")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let parent = parent.canonicalize().map_err(|e| e.to_string())?;
    check_sources(&parent, sources)?;
    let scratch = ScratchDir::create(&parent)?;
    let staged = scratch.0.join(format!("archive.{}", fmt.ext()));
    write_archive(&staged, sources, fmt, on_progress)?;
    fs::set_permissions(&staged, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    rustx_common::transfer::rename_no_replace(&staged, dest_archive)
        .map_err(|e| format!("Could not publish archive: {e}"))
}

fn check_sources(parent: &Path, sources: &[PathBuf]) -> Result<(), String> {
    for src in sources {
        if src.is_symlink() || !(src.is_file() || src.is_dir()) {
            return Err(format!("Unsupported archive source: {}", src.display()));
        }
        if src.is_dir() && parent.starts_with(src.canonicalize().map_err(|e| e.to_string())?) {
            return Err("Choose a destination outside the source folder".into());
        }
    }
    Ok(())
}

fn write_archive(
    dest_archive: &Path,
    sources: &[PathBuf],
    fmt: CreateFormat,
    on_progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<(), String> {
    match fmt {
        CreateFormat::Zip => {
            let items = collect_inputs(sources)?;
            let total = items.len().max(1);
            let f = File::create(dest_archive).map_err(|e| format!("Create ZIP failed: {}", e))?;
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for (idx, (abs, rel, is_dir)) in items.iter().enumerate() {
                on_progress(idx + 1, total, rel);
                if *is_dir {
                    zw.add_directory(rel, opts).map_err(|e| e.to_string())?;
                } else {
                    zw.start_file(rel, opts).map_err(|e| e.to_string())?;
                    let mut inf = File::open(abs).map_err(|e| e.to_string())?;
                    io::copy(&mut inf, &mut zw).map_err(|e| e.to_string())?;
                }
            }
            zw.finish().map_err(|e| e.to_string())?;
            Ok(())
        }
        CreateFormat::TarGz => {
            let items = collect_inputs(sources)?;
            let total = items.len().max(1);
            let f = File::create(dest_archive).map_err(|e| format!("Create TAR.GZ failed: {}", e))?;
            let enc = GzEncoder::new(f, Compression::default());
            let mut tb = tar::Builder::new(enc);
            for (idx, (abs, rel, is_dir)) in items.iter().enumerate() {
                on_progress(idx + 1, total, rel);
                let clean = rel.trim_end_matches('/');
                if *is_dir {
                    tb.append_dir(clean, abs).map_err(|e| e.to_string())?;
                } else {
                    tb.append_path_with_name(abs, clean).map_err(|e| e.to_string())?;
                }
            }
            let enc = tb.into_inner().map_err(|e| e.to_string())?;
            enc.finish().map_err(|e| e.to_string())?;
            Ok(())
        }
        CreateFormat::SevenZ => {
            let bin7z = find_7z_bin().ok_or_else(|| "7-Zip (7z/7zz) is not installed".to_string())?;
            on_progress(1, 1, "Compressing with 7-Zip...");
            let mut cmd = Command::new(bin7z);
            cmd.args(["a", "-y", "-spd", "--"]).arg(dest_archive);
            for s in sources {
                cmd.arg(std::path::absolute(s).map_err(|e| e.to_string())?);
            }
            let out = cmd.stdout(Stdio::null()).output().map_err(|e| e.to_string())?;
            if out.status.success() {
                Ok(())
            } else {
                Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
            }
        }
        CreateFormat::TarXz => {
            if !command_exists("tar") {
                return Err("tar command unavailable".to_string());
            }
            on_progress(1, 1, "Compressing TAR.XZ...");
            let mut cmd = Command::new("tar");
            cmd.arg("-cJf").arg(dest_archive);
            for s in sources {
                let s = std::path::absolute(s).map_err(|e| e.to_string())?;
                if let (Some(par), Some(name)) = (s.parent(), s.file_name()) {
                    cmd.arg("-C").arg(par).arg(Path::new(".").join(name));
                }
            }
            let out = cmd.stdout(Stdio::null()).output().map_err(|e| e.to_string())?;
            if out.status.success() {
                Ok(())
            } else {
                Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
            }
        }
    }
}

pub fn add_files_to_archive(archive: &Path, sources: &[PathBuf]) -> Result<(), String> {
    if sources.is_empty() {
        return Ok(());
    }
    let meta = fs::symlink_metadata(archive).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.permissions().readonly() {
        return Err("Expected writable regular archive".into());
    }
    fs::OpenOptions::new().write(true).open(archive).map_err(|e| e.to_string())?;
    let abs = archive.canonicalize().map_err(|e| e.to_string())?;
    let parent = abs.parent().ok_or("Invalid archive path")?;
    check_sources(parent, sources)?;
    if sources.iter().any(|s| s.canonicalize().is_ok_and(|p| p == abs)) {
        return Err("Cannot add an archive to itself".into());
    }
    let scratch = ScratchDir::create(parent)?;
    let staged = scratch.0.join(abs.file_name().ok_or("Invalid archive filename")?);
    fs::copy(archive, &staged).map_err(|e| e.to_string())?;
    append_to_copy(&staged, sources)?;
    fs::set_permissions(&staged, fs::Permissions::from_mode(meta.permissions().mode() & 0o777))
        .map_err(|e| e.to_string())?;
    fs::rename(staged, archive).map_err(|e| e.to_string())
}

fn append_to_copy(archive: &Path, sources: &[PathBuf]) -> Result<(), String> {
    match classify_archive(archive) {
        ArcKind::Zip => {
            let items = collect_inputs(sources)?;
            let f = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(archive)
                .map_err(|e| format!("Open ZIP for append failed: {}", e))?;
            let mut zw = ZipWriter::new_append(f).map_err(|e| e.to_string())?;
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for (abs, rel, is_dir) in items {
                if is_dir {
                    zw.add_directory(&rel, opts).map_err(|e| e.to_string())?;
                } else {
                    zw.start_file(&rel, opts).map_err(|e| e.to_string())?;
                    let mut inf = File::open(&abs).map_err(|e| e.to_string())?;
                    io::copy(&mut inf, &mut zw).map_err(|e| e.to_string())?;
                }
            }
            zw.finish().map_err(|e| e.to_string())?;
            Ok(())
        }
        ArcKind::SevenZ => {
            let bin7z = find_7z_bin().ok_or_else(|| "7-Zip is not installed".to_string())?;
            let mut cmd = Command::new(bin7z);
            cmd.args(["a", "-y", "-spd", "--"]).arg(archive);
            for s in sources {
                cmd.arg(std::path::absolute(s).map_err(|e| e.to_string())?);
            }
            let out = cmd.stdout(Stdio::null()).output().map_err(|e| e.to_string())?;
            if out.status.success() {
                Ok(())
            } else {
                Err("Failed adding files to 7z archive".to_string())
            }
        }
        _ => Err("Adding files is supported for ZIP and 7Z archives".to_string()),
    }
}

pub fn test_archive(archive: &Path) -> Result<String, String> {
    let abs = std::path::absolute(archive).map_err(|e| e.to_string())?;
    let archive = abs.as_path();
    match classify_archive(archive) {
        ArcKind::Zip => {
            let f = File::open(archive).map_err(|e| e.to_string())?;
            let mut za = ZipArchive::new(BufReader::new(f)).map_err(|e| e.to_string())?;
            let mut sink = io::sink();
            for i in 0..za.len() {
                let mut e = za.by_index(i).map_err(|e| e.to_string())?;
                if !e.is_dir() {
                    io::copy(&mut e, &mut sink).map_err(|err| format!("CRC error in {}: {}", e.name(), err))?;
                }
            }
            Ok(format!("Integrity OK ({} entries verified)", za.len()))
        }
        ArcKind::Tar | ArcKind::TarGz => {
            let (_, entries) = list_archive(archive)?;
            if classify_archive(archive) == ArcKind::TarGz {
                let file = File::open(archive).map_err(|e| e.to_string())?;
                io::copy(&mut GzDecoder::new(file), &mut io::sink()).map_err(|e| format!("Corrupt GZIP stream: {e}"))?;
            }
            Ok(format!("TAR structure OK ({} entries)", entries.len()))
        }
        ArcKind::SingleGz => {
            let f = File::open(archive).map_err(|e| e.to_string())?;
            let mut dec = GzDecoder::new(BufReader::new(f));
            io::copy(&mut dec, &mut io::sink()).map_err(|e| format!("Corrupt GZIP stream: {}", e))?;
            Ok("GZIP integrity OK".to_string())
        }
        _ => {
            if let Some(bin7z) = find_7z_bin() {
                let out = Command::new(bin7z)
                    .args(["t", "-spd", "--"])
                    .arg(archive)
                    .stdout(Stdio::null())
                    .output()
                    .map_err(|e| e.to_string())?;
                if out.status.success() {
                    return Ok("Archive integrity OK".to_string());
                }
                return Err("Archive test reported errors".to_string());
            }
            if let Some(unrar) = find_unrar_bin() {
                let abs_archive = std::path::absolute(archive).unwrap_or_else(|_| archive.to_path_buf());
                let out = Command::new(unrar).args(["t", "--"]).arg(&abs_archive).output().map_err(|e| e.to_string())?;
                if out.status.success() {
                    return Ok("RAR integrity OK".to_string());
                }
            }
            Err("No integrity tester available for this format".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extraction_and_creation_do_not_replace_existing_files_or_follow_links() {
        use std::os::unix::fs::symlink;
        let dir = ScratchDir::create(&std::env::temp_dir()).unwrap();
        let src = dir.0.join("src");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("hello"), "source").unwrap();
        let archive = dir.0.join("test.zip");
        let create = || create_archive(&archive, std::slice::from_ref(&src), CreateFormat::Zip, &mut |_, _, _| {});
        create().unwrap();
        let before = fs::read(&archive).unwrap();
        assert!(create().is_err());
        assert!(add_files_to_archive(&archive, std::slice::from_ref(&archive)).is_err());
        assert_eq!(fs::read(&archive).unwrap(), before);
        let out = dir.0.join("out");
        fs::create_dir(&out).unwrap();
        symlink(&src, out.join("src")).unwrap();
        let extract = || extract_archive(&archive, &out, None, &mut |_, _, _| {});
        assert!(extract().is_err());
        fs::remove_file(out.join("src")).unwrap();
        fs::create_dir(out.join("src")).unwrap();
        fs::write(out.join("src/hello"), "existing").unwrap();
        assert!(extract().is_err());
        assert_eq!(fs::read_to_string(out.join("src/hello")).unwrap(), "existing");
        symlink(&src, src.join("cycle")).unwrap();
        assert!(collect_inputs(&[src]).is_err());
        assert_eq!(archive_stem(Path::new("...tar.gz")), "extracted");
    }

    #[test]
    fn staged_append_roundtrips_and_failed_append_preserves_original() {
        let dir = ScratchDir::create(&std::env::temp_dir()).unwrap();
        let a = dir.0.join("first file");
        let b = dir.0.join("second file");
        fs::write(&a, "one").unwrap();
        fs::write(&b, "two").unwrap();
        for format in [CreateFormat::Zip, CreateFormat::SevenZ] {
            if format == CreateFormat::SevenZ && find_7z_bin().is_none() { continue; }
            let archive = dir.0.join(format!("pack.{}", format.ext()));
            create_archive(&archive, std::slice::from_ref(&a), format, &mut |_, _, _| {}).unwrap();
            add_files_to_archive(&archive, std::slice::from_ref(&b)).unwrap();
            assert_eq!(list_archive(&archive).unwrap().1.len(), 2);
            let before = fs::read(&archive).unwrap();
            assert!(add_files_to_archive(&archive, &[dir.0.join("missing")]).is_err());
            assert_eq!(fs::read(&archive).unwrap(), before);
            let out = dir.0.join(format.ext());
            extract_archive(&archive, &out, None, &mut |_, _, _| {}).unwrap();
            assert_eq!(fs::read_to_string(out.join("first file")).unwrap(), "one");
            assert_eq!(fs::read_to_string(out.join("second file")).unwrap(), "two");
        }
    }

    #[test]
    fn tar_listing_preserves_names_across_gnu_and_bsd_formats() {
        let entries = parse_tar_tvf(concat!(
            "-rw-r--r-- user/group 45 2026-12-21 10:30 ./a  file\n",
            "drwxr-xr-x  0 user group 0 Dec 21 10:30 ./b  dir/\n",
        ));
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "a  file");
        assert_eq!(entries[0].size, 45);
        assert_eq!(entries[1].name, "b  dir");
        assert!(entries[1].is_dir);
    }

    #[test]
    fn external_tar_extracts_only_the_selected_files() {
        if !command_exists("tar") || !command_exists("xz") { return; }
        let dir = ScratchDir::create(&std::env::temp_dir()).unwrap();
        let a = dir.0.join("a.txt");
        let b = dir.0.join("b.txt");
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        let archive = dir.0.join("test.tar.xz");
        create_archive(&archive, &[a, b], CreateFormat::TarXz, &mut |_, _, _| {}).unwrap();
        assert!(list_archive(&archive).unwrap().1.iter().any(|e| e.name == "a.txt"));
        let out = dir.0.join("out");
        let count = extract_archive(&archive, &out, Some(&["a.txt".into()]), &mut |_, _, _| {}).unwrap();
        assert_eq!(count, 1);
        assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
        assert_eq!(fs::read_to_string(out.join("a.txt")).unwrap(), "a");
    }

    #[test]
    fn walk_dir_rel_skips_special_files_only_when_extracting() {
        use std::os::unix::fs::symlink;
        let dir = ScratchDir::create(&std::env::temp_dir()).unwrap();
        let stage = dir.0.join("stage");
        fs::create_dir(&stage).unwrap();
        fs::write(stage.join("ok.txt"), "safe").unwrap();
        symlink(dir.0.join("nonexistent"), stage.join("link")).unwrap();

        let mut extracted = Vec::new();
        walk_dir_rel_inner(&stage, Path::new(""), &mut extracted, true).unwrap();
        assert!(extracted.iter().any(|(_, name, is_dir)| !is_dir && name == "ok.txt"));
        assert!(!extracted.iter().any(|(_, name, _)| name == "link"));

        let mut strict = Vec::new();
        assert!(walk_dir_rel(&stage, Path::new(""), &mut strict).is_err());
    }

    #[test]
    fn safe_extract_path_blocks_traversal() {
        let base = Path::new("/tmp/arc");
        assert!(safe_extract_path(base, "../etc/passwd").is_err());
        assert!(safe_extract_path(base, "/etc/passwd").is_err());
        assert!(safe_extract_path(base, "sub/../../evil").is_err());
        assert_eq!(safe_extract_path(base, "sub/file.txt").unwrap(), PathBuf::from("/tmp/arc/sub/file.txt"));
    }

    #[test]
    fn pure_rust_zip_and_targz_roundtrip() {
        let dir = PathBuf::from(format!("/tmp/rustx-arc-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let src_dir = dir.join("src");
        fs::create_dir_all(src_dir.join("nested")).unwrap();
        fs::write(src_dir.join("hello.txt"), b"hello rustx archive!").unwrap();
        fs::write(src_dir.join("nested/data.json"), b"{\"ok\":true}").unwrap();

        let zip_path = dir.join("pack.zip");
        create_archive(&zip_path, &[src_dir.clone()], CreateFormat::Zip, &mut |_, _, _| {}).unwrap();
        let (stats, entries) = list_archive(&zip_path).unwrap();
        assert_eq!(stats.format_label, "ZIP");
        assert!(entries.iter().any(|e| e.name.ends_with("hello.txt")));
        assert!(test_archive(&zip_path).is_ok());

        let out_zip = dir.join("out_zip");
        extract_archive(&zip_path, &out_zip, None, &mut |_, _, _| {}).unwrap();
        assert_eq!(fs::read_to_string(out_zip.join("src/hello.txt")).unwrap(), "hello rustx archive!");

        let tgz_path = dir.join("pack.tar.gz");
        create_archive(&tgz_path, &[src_dir], CreateFormat::TarGz, &mut |_, _, _| {}).unwrap();
        let (tstats, tentries) = list_archive(&tgz_path).unwrap();
        assert_eq!(tstats.format_label, "TAR.GZ");
        assert!(tentries.iter().any(|e| e.name.ends_with("data.json")));

        let out_tgz = dir.join("out_tgz");
        extract_archive(&tgz_path, &out_tgz, None, &mut |_, _, _| {}).unwrap();
        assert_eq!(fs::read_to_string(out_tgz.join("src/nested/data.json")).unwrap(), "{\"ok\":true}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_7z_slt_and_unrar_outputs() {
        let slt = "----------\nPath = foo/bar.txt\nSize = 1234\nPacked Size = 400\nFolder = -\nEncrypted = +\n\nPath = foo\nSize = 0\nFolder = +\n";
        let e7 = parse_7z_slt(slt);
        assert_eq!(e7.len(), 2);
        assert_eq!(e7[0].name, "foo/bar.txt");
        assert_eq!(e7[0].size, 1234);
        assert!(e7[0].encrypted);
        assert!(e7[1].is_dir);

        let rar = "-----------\n..A....    2048  2026-12-12 10:00  docs/readme.md\n...D...       0  2026-12-12 10:00  docs\n-----------\n";
        let er = parse_unrar_list(rar);
        assert_eq!(er.len(), 2);
        assert_eq!(er[0].name, "docs/readme.md");
        assert_eq!(er[0].size, 2048);
        assert!(er[1].is_dir);
    }
}
