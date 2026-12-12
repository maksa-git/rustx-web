use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use rustx_media::classify::command_exists;
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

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
            return fname[..fname.len() - suffix.len()].to_string();
        }
    }
    archive
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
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
        if let Some((k, v)) = t.split_once(" = ") {
            match k.trim() {
                "Path" => cur_name = Some(v.trim().to_string()),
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
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let cols: Vec<&str> = t.split_whitespace().collect();
        if cols.len() >= 6 {
            let is_dir = cols[0].starts_with('d');
            let size = cols[2].parse::<u64>().unwrap_or(0);
            let name = cols[5..].join(" ");
            let clean = name.trim_start_matches("./").to_string();
            if !clean.is_empty() && clean != "." {
                out.push(ArchiveEntry {
                    name: clean,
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

pub fn list_archive(path: &Path) -> Result<(ArchiveStats, Vec<ArchiveEntry>), String> {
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
                    let out = Command::new(bin7z)
                        .args(["l", "-slt", "-ba"])
                        .arg(path)
                        .stdin(Stdio::null())
                        .output()
                        .map_err(|e| format!("Failed running {}: {}", bin7z, e))?;
                    if out.status.success() {
                        // With -ba there is no header separator; fallback to regular `l -slt` if needed.
                        let stdout = String::from_utf8_lossy(&out.stdout);
                        let mut entries = parse_7z_slt(&format!("----------\n{}", stdout));
                        if entries.is_empty() {
                            let out2 = Command::new(bin7z)
                                .args(["l", "-slt"])
                                .arg(path)
                                .stdin(Stdio::null())
                                .output()
                                .map_err(|e| e.to_string())?;
                            entries = parse_7z_slt(&String::from_utf8_lossy(&out2.stdout));
                        }
                        let total: u64 = entries.iter().map(|e| e.size).sum();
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
                    let out = Command::new(unrar)
                        .arg(arg)
                        .arg(path)
                        .stdin(Stdio::null())
                        .output()
                        .map_err(|e| format!("Failed running {}: {}", unrar, e))?;
                    if out.status.success() {
                        let entries = parse_unrar_list(&String::from_utf8_lossy(&out.stdout));
                        let total: u64 = entries.iter().map(|e| e.size).sum();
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
                let out = Command::new(bin)
                    .args(["-tvf"])
                    .arg(path)
                    .stdin(Stdio::null())
                    .output()
                    .map_err(|e| format!("Failed running {}: {}", bin, e))?;
                if out.status.success() {
                    let entries = parse_tar_tvf(&String::from_utf8_lossy(&out.stdout));
                    let total: u64 = entries.iter().map(|e| e.size).sum();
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
                    fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
                } else {
                    if let Some(parent) = out_path.parent() {
                        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                    }
                    let mut out_f = File::create(&out_path).map_err(|e| e.to_string())?;
                    io::copy(&mut entry, &mut out_f).map_err(|e| e.to_string())?;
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
                    fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
                } else if entry.header().entry_type().is_file() {
                    if let Some(parent) = out_path.parent() {
                        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                    }
                    let mut out_f = File::create(&out_path).map_err(|e| e.to_string())?;
                    io::copy(&mut entry, &mut out_f).map_err(|e| e.to_string())?;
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
            let mut out_f = File::create(&out_path).map_err(|e| e.to_string())?;
            io::copy(&mut dec, &mut out_f).map_err(|e| e.to_string())?;
            Ok(1)
        }
        ArcKind::TarExt | ArcKind::SevenZ | ArcKind::Rar | ArcKind::Other7z => {
            if kind == ArcKind::TarExt && command_exists("tar") {
                on_progress(1, 1, "Extracting via tar...");
                let mut cmd = Command::new("tar");
                cmd.arg("-xf").arg(archive).arg("-C").arg(dest_dir);
                if let Some(sel) = selected {
                    for s in sel {
                        cmd.arg(s);
                    }
                }
                let out = cmd.output().map_err(|e| e.to_string())?;
                if out.status.success() {
                    return Ok(selected.map(|s| s.len()).unwrap_or(1));
                }
            }
            if kind == ArcKind::Rar {
                if let Some(unrar) = find_unrar_bin() {
                    on_progress(1, 1, "Extracting RAR...");
                    let mut cmd = Command::new(unrar);
                    if unrar == "unrar" {
                        cmd.args(["x", "-o+"]).arg(archive);
                    } else {
                        cmd.args(["-x", "-f"]).arg(archive);
                    }
                    if let Some(sel) = selected {
                        for s in sel {
                            cmd.arg(s);
                        }
                    }
                    cmd.arg(dest_dir);
                    let out = cmd.output().map_err(|e| e.to_string())?;
                    if out.status.success() {
                        return Ok(selected.map(|s| s.len()).unwrap_or(1));
                    }
                }
            }
            if let Some(bin7z) = find_7z_bin() {
                on_progress(1, 1, "Extracting via 7-Zip...");
                let mut cmd = Command::new(bin7z);
                cmd.arg("x").arg("-y").arg(format!("-o{}", dest_dir.display())).arg(archive);
                if let Some(sel) = selected {
                    for s in sel {
                        cmd.arg(s);
                    }
                }
                let out = cmd.output().map_err(|e| e.to_string())?;
                if out.status.success() {
                    return Ok(selected.map(|s| s.len()).unwrap_or(1));
                }
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(if err.is_empty() { "7z extraction failed".into() } else { err });
            }
            if command_exists("bsdtar") {
                on_progress(1, 1, "Extracting via bsdtar...");
                let out = Command::new("bsdtar")
                    .arg("-xf")
                    .arg(archive)
                    .arg("-C")
                    .arg(dest_dir)
                    .output()
                    .map_err(|e| e.to_string())?;
                if out.status.success() {
                    return Ok(1);
                }
            }
            Err("No archive extractor installed for this format (install 7zip or unrar-free)".to_string())
        }
    }
}

fn collect_inputs(sources: &[PathBuf]) -> Result<Vec<(PathBuf, String, bool)>, String> {
    let mut out = Vec::new();
    for src in sources {
        let base_name = src
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| format!("Invalid source path: {}", src.display()))?;
        if src.is_dir() {
            walk_dir_rel(src, Path::new(base_name), &mut out)?;
        } else if src.is_file() {
            out.push((src.clone(), base_name.to_string(), false));
        }
    }
    Ok(out)
}

fn walk_dir_rel(
    abs: &Path,
    rel: &Path,
    out: &mut Vec<(PathBuf, String, bool)>,
) -> Result<(), String> {
    out.push((abs.to_path_buf(), format!("{}/", rel.to_string_lossy()), true));
    for item in fs::read_dir(abs).map_err(|e| e.to_string())?.flatten() {
        let p = item.path();
        let next_rel = rel.join(item.file_name());
        if p.is_dir() {
            walk_dir_rel(&p, &next_rel, out)?;
        } else if p.is_file() {
            out.push((p, next_rel.to_string_lossy().into_owned(), false));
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
    if let Some(parent) = dest_archive.parent() {
        let _ = fs::create_dir_all(parent);
    }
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
            cmd.arg("a").arg("-y").arg(dest_archive);
            for s in sources {
                cmd.arg(s);
            }
            let out = cmd.output().map_err(|e| e.to_string())?;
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
                if let (Some(par), Some(name)) = (s.parent(), s.file_name()) {
                    cmd.arg("-C").arg(par).arg(name);
                }
            }
            let out = cmd.output().map_err(|e| e.to_string())?;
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
                    let _ = zw.add_directory(&rel, opts);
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
            cmd.arg("a").arg("-y").arg(archive);
            for s in sources {
                cmd.arg(s);
            }
            let out = cmd.output().map_err(|e| e.to_string())?;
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
            Ok(format!("Integrity OK ({} entries verified)", entries.len()))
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
                    .arg("t")
                    .arg(archive)
                    .output()
                    .map_err(|e| e.to_string())?;
                if out.status.success() {
                    return Ok("Archive integrity OK".to_string());
                }
                return Err("Archive test reported errors".to_string());
            }
            if let Some(unrar) = find_unrar_bin() {
                let out = Command::new(unrar).arg("t").arg(archive).output().map_err(|e| e.to_string())?;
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
