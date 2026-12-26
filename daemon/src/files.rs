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
use std::ffi::{CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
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

fn map_open_err(err: &std::io::Error) -> StatusCode {
    match err.raw_os_error() {
        Some(libc::ENOENT) => StatusCode::NOT_FOUND,
        Some(libc::ELOOP) | Some(libc::ENOTDIR) | Some(libc::EACCES) | Some(libc::EPERM) => {
            StatusCode::FORBIDDEN
        }
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

fn open_root_fd(root: &Path) -> Result<(PathBuf, OwnedFd), StatusCode> {
    let canon_root = std::fs::canonicalize(root).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let c_root = CString::new(canon_root.as_os_str().as_bytes())
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let fd = unsafe {
        libc::open(
            c_root.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    Ok((canon_root, unsafe { OwnedFd::from_raw_fd(fd) }))
}

fn open_dir_nofollow(parent: &OwnedFd, name: &str) -> Result<OwnedFd, StatusCode> {
    let c_name = CString::new(name).map_err(|_| StatusCode::BAD_REQUEST)?;
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            c_name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(map_open_err(&std::io::Error::last_os_error()));
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn resolve_dir_fd(root: &Path, raw_dir: Option<&str>) -> Result<(String, OwnedFd), StatusCode> {
    let rel = raw_dir.unwrap_or("Downloads");
    let parts = clean_rel_parts(rel)?;
    let (_canon_root, mut cur_fd) = open_root_fd(root)?;

    for (i, part) in parts.iter().enumerate() {
        match open_dir_nofollow(&cur_fd, part) {
            Ok(next) => cur_fd = next,
            Err(StatusCode::NOT_FOUND) if i == 0 && parts.len() == 1 && part == "Downloads" => {
                let c_name = CString::new(part.as_str()).map_err(|_| StatusCode::BAD_REQUEST)?;
                let rc = unsafe { libc::mkdirat(cur_fd.as_raw_fd(), c_name.as_ptr(), 0o755) };
                if rc != 0 {
                    let err = std::io::Error::last_os_error();
                    if err.kind() != std::io::ErrorKind::AlreadyExists {
                        return Err(map_open_err(&err));
                    }
                }
                cur_fd = open_dir_nofollow(&cur_fd, part)?;
            }
            Err(code) => return Err(code),
        }
    }

    Ok((parts.join("/"), cur_fd))
}

fn resolve_parent_fd(root: &Path, raw_path: &str) -> Result<(OwnedFd, String), StatusCode> {
    let mut parts = clean_rel_parts(raw_path)?;
    let file_name = parts.pop().ok_or(StatusCode::BAD_REQUEST)?;
    let (_canon_root, mut cur_fd) = open_root_fd(root)?;
    for part in &parts {
        cur_fd = open_dir_nofollow(&cur_fd, part)?;
    }
    Ok((cur_fd, file_name))
}

fn open_file_for_download(root: &Path, raw_path: &str) -> Result<(String, std::fs::File), StatusCode> {
    let (parent_fd, file_name) = resolve_parent_fd(root, raw_path)?;
    let c_name = CString::new(file_name.as_str()).map_err(|_| StatusCode::BAD_REQUEST)?;
    let fd = unsafe {
        libc::openat(
            parent_fd.as_raw_fd(),
            c_name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
        )
    };
    if fd < 0 {
        return Err(map_open_err(&std::io::Error::last_os_error()));
    }
    let file = unsafe { std::fs::File::from_raw_fd(fd) };
    let meta = file.metadata().map_err(|_| StatusCode::FORBIDDEN)?;
    if !meta.is_file() {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok((file_name, file))
}

fn delete_entry(root: &Path, raw_path: &str) -> Result<(), (StatusCode, Option<String>)> {
    let (parent_fd, file_name) = resolve_parent_fd(root, raw_path).map_err(|c| (c, None))?;
    let c_name = CString::new(file_name.as_str()).map_err(|_| (StatusCode::BAD_REQUEST, None))?;
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    let rc = unsafe {
        libc::fstatat(
            parent_fd.as_raw_fd(),
            c_name.as_ptr(),
            &mut st,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if rc != 0 {
        return Err((map_open_err(&std::io::Error::last_os_error()), None));
    }
    let ftype = st.st_mode & libc::S_IFMT;
    if ftype != libc::S_IFREG && ftype != libc::S_IFLNK {
        return Err((StatusCode::FORBIDDEN, None));
    }
    let rc = unsafe { libc::unlinkat(parent_fd.as_raw_fd(), c_name.as_ptr(), 0) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        let code = if err.kind() == std::io::ErrorKind::NotFound {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::INTERNAL_SERVER_ERROR
        };
        return Err((code, Some(err.to_string())));
    }
    Ok(())
}

struct DirGuard(*mut libc::DIR);

impl Drop for DirGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                libc::closedir(self.0);
            }
        }
    }
}

fn list_dir_fd(dir_fd: OwnedFd) -> std::io::Result<Vec<FileEntry>> {
    let raw_fd = dir_fd.into_raw_fd();
    let dirp = unsafe { libc::fdopendir(raw_fd) };
    if dirp.is_null() {
        let err = std::io::Error::last_os_error();
        unsafe { libc::close(raw_fd) };
        return Err(err);
    }
    let _guard = DirGuard(dirp);
    let fd = unsafe { libc::dirfd(dirp) };
    let mut items = Vec::new();
    loop {
        let ent = unsafe { libc::readdir(dirp) };
        if ent.is_null() {
            break;
        }
        let c_name = unsafe { CStr::from_ptr((*ent).d_name.as_ptr()) };
        let name_bytes = c_name.to_bytes();
        if name_bytes == b"." || name_bytes == b".." {
            continue;
        }
        let name = String::from_utf8_lossy(name_bytes).into_owned();
        if name.starts_with('.') {
            // Hide dotfiles in listing by default while keeping dotfile paths accessible.
            continue;
        }
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::fstatat(fd, c_name.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) };
        if rc != 0 {
            continue;
        }
        let is_dir = (st.st_mode & libc::S_IFMT) == libc::S_IFDIR;
        items.push(FileEntry {
            name,
            is_dir,
            size: if is_dir {
                0
            } else {
                st.st_size.max(0) as u64
            },
            mtime: st.st_mtime.max(0) as u64,
        });
    }
    items.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(items)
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

fn rfc5987_encode(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        let is_attr_char = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'!' | b'#'
                    | b'$'
                    | b'&'
                    | b'+'
                    | b'-'
                    | b'.'
                    | b'^'
                    | b'_'
                    | b'`'
                    | b'|'
                    | b'~'
            );
        if is_attr_char {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

fn format_content_disposition(raw_name: &str) -> String {
    let mut cleaned: String = raw_name
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\' && *c != '/')
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        cleaned = "download.bin".to_string();
    }
    let ascii: String = cleaned
        .chars()
        .map(|c| {
            if c.is_ascii() && (' '..='~').contains(&c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let encoded = rfc5987_encode(&cleaned);
    format!(
        "attachment; filename=\"{}\"; filename*=UTF-8''{}",
        ascii, encoded
    )
}

struct PendingUpload {
    file: tokio::fs::File,
    parent_fd: OwnedFd,
    name: String,
    committed: bool,
}

impl Drop for PendingUpload {
    fn drop(&mut self) {
        if !self.committed {
            if let Ok(c_name) = CString::new(self.name.as_str()) {
                unsafe {
                    libc::unlinkat(self.parent_fd.as_raw_fd(), c_name.as_ptr(), 0);
                }
            }
        }
    }
}

fn create_upload_in_dir(parent_fd: OwnedFd, filename: &str) -> std::io::Result<PendingUpload> {
    let p = Path::new(filename);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(filename);
    let ext = p.extension().and_then(|s| s.to_str());
    for i in 0..1000u32 {
        let name = match ext {
            _ if i == 0 => filename.to_owned(),
            Some(e) if !e.is_empty() => format!("{} ({}).{}", stem, i, e),
            _ => format!("{} ({})", stem, i),
        };
        let c_name = CString::new(name.as_str())
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        let fd = unsafe {
            libc::openat(
                parent_fd.as_raw_fd(),
                c_name.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600 as libc::mode_t,
            )
        };
        if fd >= 0 {
            let std_file = unsafe { std::fs::File::from_raw_fd(fd) };
            return Ok(PendingUpload {
                file: tokio::fs::File::from_std(std_file),
                parent_fd,
                name,
                committed: false,
            });
        }
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::AlreadyExists {
            continue;
        }
        return Err(err);
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
fn create_upload(dir: &Path, filename: &str) -> std::io::Result<PendingUpload> {
    let c_dir = CString::new(dir.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let fd = unsafe {
        libc::open(
            c_dir.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let dir_fd = unsafe { OwnedFd::from_raw_fd(fd) };
    create_upload_in_dir(dir_fd, filename)
}

fn send_upload_toast(filename: &str, dir_rel: &str) {
    let dname = if dir_rel.is_empty() {
        "~".to_string()
    } else {
        format!("~/{}", dir_rel)
    };
    // rustx_common::notify::send_toast uses a non-blocking UnixDatagram socket directly.
    rustx_common::notify::send_toast(
        "rustx-web",
        "cat-files",
        "File Uploaded",
        &format!("Saved {} to {}", filename, dname),
        5000,
    );
}

pub async fn list_files(
    Query(q): Query<DirQuery>,
    State(state): State<Arc<AppState>>,
) -> Result<Json<ListFilesResponse>, StatusCode> {
    let root = state.files_root.clone();
    let dir_query = q.dir;
    let root_name = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("home")
        .to_string();

    let (norm, entries) =
        tokio::task::spawn_blocking(move || -> Result<(String, Vec<FileEntry>), StatusCode> {
            let (norm, dir_fd) = resolve_dir_fd(&root, dir_query.as_deref())?;
            let entries = list_dir_fd(dir_fd).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            Ok((norm, entries))
        })
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)??;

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

    let raw_name = headers
        .get("x-filename")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("upload.bin");
    let clean_name = sanitize_filename(raw_name);
    let root = state.files_root.clone();
    let dir_query = q.dir;

    let (norm_dir, mut upload) = match tokio::task::spawn_blocking(
        move || -> Result<(String, PendingUpload), (StatusCode, Option<&'static str>)> {
            let (norm_dir, dir_fd) =
                resolve_dir_fd(&root, dir_query.as_deref()).map_err(|c| (c, None))?;
            let upload = create_upload_in_dir(dir_fd, &clean_name).map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    (StatusCode::CONFLICT, Some("No unused filename available"))
                } else {
                    (StatusCode::INTERNAL_SERVER_ERROR, None)
                }
            })?;
            Ok((norm_dir, upload))
        },
    )
    .await
    {
        Ok(Ok(v)) => v,
        Ok(Err((code, Some(msg)))) => {
            return (code, Json(serde_json::json!({ "ok": false, "error": msg }))).into_response();
        }
        Ok(Err((code, None))) => {
            return (code, Json(serde_json::json!({ "ok": false }))).into_response();
        }
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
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
    let root = state.files_root.clone();
    let raw_path = q.path;
    let (file_name, std_file) =
        match tokio::task::spawn_blocking(move || open_file_for_download(&root, &raw_path)).await {
            Ok(Ok(v)) => v,
            Ok(Err(code)) => return code.into_response(),
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };

    let disposition = format_content_disposition(&file_name);
    let file = tokio::fs::File::from_std(std_file);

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
        .header(header::CONTENT_DISPOSITION, disposition)
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

pub async fn delete_file(
    Query(q): Query<PathQuery>,
    State(state): State<Arc<AppState>>,
) -> Response {
    let root = state.files_root.clone();
    let raw_path = q.path;
    match tokio::task::spawn_blocking(move || delete_entry(&root, &raw_path)).await {
        Ok(Ok(())) => Json(serde_json::json!({ "ok": true })).into_response(),
        Ok(Err((code, Some(err)))) => (
            code,
            Json(serde_json::json!({ "ok": false, "error": err })),
        )
            .into_response(),
        Ok(Err((code, None))) => code.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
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
        delete_entry(&dir, "link").unwrap();
        assert!(original.is_file());
        assert!(!dir.join("link").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn content_disposition_strips_control_quotes_and_emits_rfc5987() {
        let cd = format_content_disposition("evil\r\n\"\\name/café.txt");
        assert!(!cd.contains('\r'));
        assert!(!cd.contains('\n'));
        assert!(!cd.contains('\\'));
        assert!(cd.contains("filename=\"evilnamecaf_.txt\""));
        assert!(cd.contains("filename*=UTF-8''evilnamecaf%C3%A9.txt"));
        let fallback = format_content_disposition("\r\n\"\\/");
        assert!(fallback.contains("filename=\"download.bin\""));
    }

    #[test]
    fn clean_rel_parts_allows_dotfiles_and_rejects_traversal() {
        assert_eq!(
            clean_rel_parts(".config/app/.env").unwrap(),
            vec![".config", "app", ".env"]
        );
        assert!(clean_rel_parts("../etc/passwd").is_err());
        assert!(clean_rel_parts("a\0b").is_err());
    }

    #[test]
    fn download_allows_dotfiles_and_refuses_symlinks() {
        let dir = std::env::temp_dir().join(crate::auth::random_token().unwrap());
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join(".env"), "KEY=1").unwrap();
        symlink(".env", dir.join("env-link")).unwrap();
        let (name, _f) = open_file_for_download(&dir, ".env").unwrap();
        assert_eq!(name, ".env");
        assert_eq!(
            open_file_for_download(&dir, "env-link").unwrap_err(),
            StatusCode::FORBIDDEN
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
