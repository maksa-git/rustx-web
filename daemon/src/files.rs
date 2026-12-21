use crate::AppState;
use axum::{
    body::Body,
    extract::{Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use bytes::Bytes;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MAX_UPLOAD_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Deserialize)]
pub struct DirQuery {
    pub dir: Option<String>,
}

#[derive(Deserialize)]
pub struct PathQuery {
    pub path: String,
}

#[derive(Serialize)]
pub struct FileEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: u64,
}

#[derive(Serialize)]
pub struct ListFilesResponse {
    pub dir: String,
    pub root_name: String,
    pub entries: Vec<FileEntry>,
}

fn clean_rel_parts(rel: &str) -> Result<Vec<String>, StatusCode> {
    let mut parts = Vec::new();
    for s in rel.split('/') {
        if s.is_empty() || s == "." {
            continue;
        }
        if s == ".." || s.contains('\0') {
            return Err(StatusCode::BAD_REQUEST);
        }
        parts.push(s.to_string());
    }
    Ok(parts)
}

fn resolve_dir(root: &Path, raw_dir: Option<&str>) -> Result<(String, PathBuf), StatusCode> {
    let rel = raw_dir.unwrap_or("Downloads");
    let parts = clean_rel_parts(rel)?;
    let mut target = root.to_path_buf();
    for p in &parts {
        target.push(p);
    }

    if parts.len() == 1 && parts[0] == "Downloads" && !target.exists() {
        let _ = std::fs::create_dir_all(&target);
    }

    let canon_root = std::fs::canonicalize(root).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let canon_dir = std::fs::canonicalize(&target).map_err(|_| StatusCode::NOT_FOUND)?;
    if !canon_dir.starts_with(&canon_root) || !canon_dir.is_dir() {
        return Err(StatusCode::FORBIDDEN);
    }
    let norm = parts.join("/");
    Ok((norm, canon_dir))
}

fn resolve_file(root: &Path, raw_path: &str, deleting: bool) -> Result<PathBuf, StatusCode> {
    let parts = clean_rel_parts(raw_path)?;
    if parts.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut target = root.to_path_buf();
    for p in &parts {
        target.push(p);
    }
    let canon_root = std::fs::canonicalize(root).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if deleting {
        // Delete the directory entry selected in the file browser, never the
        // file to which a selected link points.
        let parent = target
            .parent()
            .ok_or(StatusCode::BAD_REQUEST)?
            .canonicalize()
            .map_err(|_| StatusCode::NOT_FOUND)?;
        if !parent.starts_with(&canon_root) {
            return Err(StatusCode::FORBIDDEN);
        }
        let path = parent.join(target.file_name().ok_or(StatusCode::BAD_REQUEST)?);
        let meta = path.symlink_metadata().map_err(|_| StatusCode::NOT_FOUND)?;
        if !meta.is_file() && !meta.is_symlink() {
            return Err(StatusCode::FORBIDDEN);
        }
        return Ok(path);
    }
    let canon_file = std::fs::canonicalize(&target).map_err(|_| StatusCode::NOT_FOUND)?;
    if !canon_file.starts_with(&canon_root) || !canon_file.is_file() {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(canon_file)
}

fn decode_percent(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn sanitize_filename(raw: &str) -> String {
    let decoded = decode_percent(raw);
    let base = decoded
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("upload.bin")
        .trim();
    let mut cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && *c != '/' && *c != '\\' && *c != '\0')
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        cleaned = "upload.bin".to_string();
    }
    cleaned
}

struct PendingUpload {
    file: tokio::fs::File,
    path: PathBuf,
    name: String,
    committed: bool,
}

impl Drop for PendingUpload {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn create_upload(dir: &Path, filename: &str) -> std::io::Result<PendingUpload> {
    use std::os::unix::fs::OpenOptionsExt;
    let p = Path::new(filename);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(filename);
    let ext = p.extension().and_then(|s| s.to_str());
    for i in 0..1000u32 {
        let name = match ext {
            _ if i == 0 => filename.to_owned(),
            Some(e) if !e.is_empty() => format!("{} ({}).{}", stem, i, e),
            _ => format!("{} ({})", stem, i),
        };
        let path = dir.join(&name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(file) => {
                return Ok(PendingUpload {
                    file: tokio::fs::File::from_std(file),
                    path,
                    name,
                    committed: false,
                })
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

fn send_upload_toast(filename: &str, dir_rel: &str) {
    let fname = filename.to_string();
    let dname = if dir_rel.is_empty() {
        "~".to_string()
    } else {
        format!("~/{}", dir_rel)
    };
    tokio::task::spawn_blocking(move || {
        rustx_common::notify::send_toast(
            "rustx-web",
            "cat-files",
            "File Uploaded",
            &format!("Saved {} to {}", fname, dname),
            5000,
        );
    });
}

pub async fn list_files(
    Query(q): Query<DirQuery>,
    State(state): State<Arc<AppState>>,
) -> Result<Json<ListFilesResponse>, StatusCode> {
    let root = state.files_root.clone();
    let (norm, dir_path) = resolve_dir(&root, q.dir.as_deref())?;
    let root_name = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("home")
        .to_string();

    let entries = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<FileEntry>> {
        let mut items = Vec::new();
        for entry in std::fs::read_dir(&dir_path)? {
            let Ok(entry) = entry else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                // Hide dotfiles by default? No: let's keep dotfiles only if requested? Keep clean by hiding `.` files
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            items.push(FileEntry {
                name,
                is_dir: meta.is_dir(),
                size: if meta.is_dir() { 0 } else { meta.len() },
                mtime,
            });
        }
        items.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(items)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(Json(ListFilesResponse {
        dir: norm,
        root_name,
        entries,
    }))
}

pub async fn upload_file(
    Query(q): Query<DirQuery>,
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    body: Body,
) -> Response {
    if let Some(len) = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
    {
        if len > MAX_UPLOAD_BYTES {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(serde_json::json!({ "ok": false, "error": "File exceeds 512 MB limit" })),
            )
                .into_response();
        }
    }

    let (norm_dir, dir_path) = match resolve_dir(&state.files_root, q.dir.as_deref()) {
        Ok(v) => v,
        Err(code) => return (code, Json(serde_json::json!({ "ok": false }))).into_response(),
    };

    let raw_name = headers
        .get("x-filename")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("upload.bin");
    let clean_name = sanitize_filename(raw_name);
    let mut upload =
        match tokio::task::spawn_blocking(move || create_upload(&dir_path, &clean_name)).await {
            Ok(Ok(upload)) => upload,
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                return (
                    StatusCode::CONFLICT,
                    Json(serde_json::json!({"ok":false,"error":"No unused filename available"})),
                )
                    .into_response()
            }
            _ => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };

    let mut written: u64 = 0;
    let mut stream = body.into_data_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({ "ok": false, "error": e.to_string() })),
                )
                    .into_response();
            }
        };
        written = written.saturating_add(chunk.len() as u64);
        if written > MAX_UPLOAD_BYTES {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(serde_json::json!({ "ok": false, "error": "Upload exceeded 512 MB" })),
            )
                .into_response();
        }
        if let Err(e) = upload.file.write_all(&chunk).await {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "ok": false, "error": e.to_string() })),
            )
                .into_response();
        }
    }

    if upload.file.flush().await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    upload.committed = true;
    send_upload_toast(&upload.name, &norm_dir);

    Json(serde_json::json!({
        "ok": true,
        "name": upload.name,
        "dir": norm_dir,
        "size": written,
    }))
    .into_response()
}

pub async fn download_file(
    Query(q): Query<PathQuery>,
    State(state): State<Arc<AppState>>,
) -> Response {
    let file_path = match resolve_file(&state.files_root, &q.path, false) {
        Ok(p) => p,
        Err(code) => return code.into_response(),
    };

    let filename = file_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("download.bin")
        .replace('"', "_");

    let file = match tokio::fs::File::open(&file_path).await {
        Ok(f) => f,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };

    let stream = futures_util::stream::unfold(file, |mut f| async move {
        let mut buf = vec![0u8; 64 * 1024];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<Bytes, std::io::Error>(Bytes::from(buf)), f))
            }
            Err(e) => Some((Err(e), f)),
        }
    });

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{}\"", filename),
        )
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

pub async fn delete_file(
    Query(q): Query<PathQuery>,
    State(state): State<Arc<AppState>>,
) -> Response {
    let file_path = match resolve_file(&state.files_root, &q.path, true) {
        Ok(p) => p,
        Err(code) => return code.into_response(),
    };
    match tokio::fs::remove_file(&file_path).await {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[tokio::test]
    async fn uploads_claim_names_exclusively_and_clean_up_on_cancellation() {
        let dir = std::env::temp_dir().join(crate::auth::random_token().unwrap());
        fs::create_dir(&dir).unwrap();
        let original = dir.join("note.txt");
        symlink("missing", &original).unwrap();
        let mut first = create_upload(&dir, "note.txt").unwrap();
        let other = create_upload(&dir, "note.txt").unwrap();
        assert_eq!(first.name, "note (1).txt");
        assert_eq!(other.name, "note (2).txt");
        first.committed = true;
        drop(first);
        drop(other);
        assert!(dir.join("note (1).txt").is_file());
        assert!(!dir.join("note (2).txt").exists());
        assert!(!dir.join("missing").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn deleting_a_link_preserves_the_original_file() {
        let dir = std::env::temp_dir().join(crate::auth::random_token().unwrap());
        fs::create_dir(&dir).unwrap();
        let original = dir.join("file");
        fs::write(&original, "original").unwrap();
        symlink("file", dir.join("link")).unwrap();
        fs::remove_file(resolve_file(&dir, "link", true).unwrap()).unwrap();
        assert!(original.is_file());
        fs::remove_dir_all(dir).unwrap();
    }
}
