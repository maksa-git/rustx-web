use super::{auth, check_auth, ApiError, ApiResult, Shared};
use axum::{
    extract::{Path as RoutePath, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader},
    process::Command,
};

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    #[default]
    Idle,
    Running,
    Succeeded,
    Failed,
}

#[derive(Clone, Default, Serialize)]
pub(super) struct Job {
    status: Phase,
    id: Option<String>,
    operation: &'static str,
    targets: Vec<String>,
    lines: VecDeque<String>,
}

impl Job {
    pub(super) fn running(&self) -> bool {
        self.status == Phase::Running
    }

    fn log(&mut self, line: &str) {
        if self.lines.len() == 200 {
            self.lines.pop_front();
        }
        self.lines.push_back(line.trim_end().chars().take(1000).collect());
    }
}

fn command(flag: &str) -> Command {
    let binary = std::env::current_exe()
        .ok()
        .map(|exe| exe.with_file_name("rustx-store"))
        .filter(|sibling| sibling.is_file())
        .unwrap_or_else(|| PathBuf::from("/usr/local/bin/rustx-store"));
    let mut cmd = Command::new(binary);
    cmd.arg(flag)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    cmd
}

#[derive(Deserialize)]
pub(super) struct CatalogQuery {
    refresh: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Catalog {
    version: u32,
    apps: Vec<Value>,
    bundles: Vec<Value>,
    pkg_mgr: String,
    installed: BTreeMap<String, Option<Value>>,
}

fn parse_catalog(bytes: &[u8]) -> serde_json::Result<Catalog> {
    serde_json::from_slice(bytes)
}

pub(super) async fn catalog(Query(query): Query<CatalogQuery>) -> ApiResult<Json<Catalog>> {
    let flag = if query.refresh.as_deref() == Some("1") {
        "--cli-refresh"
    } else {
        "--cli-catalog"
    };
    let output = tokio::time::timeout(Duration::from_secs(20), command(flag).output())
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::internal)?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        return Err(ApiError(
            StatusCode::BAD_GATEWAY,
            format!("Store catalog unavailable: {}", error.trim().chars().take(500).collect::<String>()),
        ));
    }
    parse_catalog(&output.stdout).map(Json).map_err(ApiError::internal)
}

#[derive(Deserialize)]
pub(super) struct Install {
    ids: Vec<String>,
}

#[derive(Deserialize)]
pub(super) struct Remove {
    id: String,
}

pub(super) async fn install(
    State(portal): State<Shared>,
    Extension(auth): Extension<auth::Grant>,
    Json(body): Json<Install>,
) -> ApiResult<StatusCode> {
    start_job(portal, auth, "install", body.ids).await
}

pub(super) async fn remove(
    State(portal): State<Shared>,
    Extension(auth): Extension<auth::Grant>,
    Json(body): Json<Remove>,
) -> ApiResult<StatusCode> {
    start_job(portal, auth, "remove", vec![body.id]).await
}

pub(super) async fn job(State(portal): State<Shared>) -> Json<Job> {
    Json(portal.store_job.lock().await.clone())
}

async fn start_job(
    portal: Shared,
    auth: auth::Grant,
    operation: &'static str,
    targets: Vec<String>,
) -> ApiResult<StatusCode> {
    if targets.is_empty()
        || targets.len() > 128
        || targets.iter().any(|id| {
            id.is_empty() || id.len() > 256 || id.contains(',') || id.chars().any(char::is_control)
        })
        || (targets.iter().any(|id| id.starts_with("bundle:"))
            && (operation != "install" || targets.len() != 1))
    {
        return Err(ApiError::invalid("Provide app IDs or one bundle ID"));
    }
    let state = portal.state.lock().await;
    check_auth(&state, &auth)?;
    if portal.update.lock().await.applying() {
        return Err(ApiError(StatusCode::CONFLICT, "A system update is running".into()));
    }
    let mut job = portal.store_job.lock().await;
    if job.running() {
        return Err(ApiError(StatusCode::CONFLICT, "A Store job is already running".into()));
    }
    let job_id = auth::random_token().map_err(ApiError::internal)?;
    let mut child = command(if operation == "install" { "--cli-install" } else { "--cli-remove" })
        .arg(targets.join(","))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(ApiError::internal)?;
    *job = Job {
        status: Phase::Running,
        id: Some(job_id),
        operation,
        targets,
        lines: VecDeque::new(),
    };
    let portal = portal.clone();
    tokio::spawn(async move {
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let (out, err, result) = tokio::join!(
            stream_log(&portal, stdout),
            stream_log(&portal, stderr),
            child.wait(),
        );
        let mut job = portal.store_job.lock().await;
        job.status = match (out, err, result) {
            (Ok(()), Ok(()), Ok(status)) if status.success() => Phase::Succeeded,
            (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => {
                job.log(&error.to_string());
                Phase::Failed
            }
            (_, _, Ok(status)) => {
                job.log(&format!("Store exited with {status}"));
                Phase::Failed
            }
        };
    });
    Ok(StatusCode::ACCEPTED)
}

async fn stream_log(portal: &Shared, source: impl AsyncRead + Unpin) -> io::Result<()> {
    let mut reader = BufReader::new(source);
    let mut line = Vec::new();
    // Some package managers emit progress updates without a newline. Limit
    // each read before allocating, even if the child never terminates a line.
    while (&mut reader).take(4096).read_until(b'\n', &mut line).await? != 0 {
        portal.store_job.lock().await.log(&String::from_utf8_lossy(&line));
        line.clear();
    }
    Ok(())
}

fn icon_type(name: &str) -> Option<&'static str> {
    if name.len() > 160 || name.starts_with('.') || name.contains("..")
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return None;
    }
    match name.rsplit_once('.')?.1 {
        "svg" => Some("image/svg+xml"),
        "png" => Some("image/png"),
        _ => None,
    }
}

fn read_icon(root: &Path, name: &str) -> Option<Vec<u8>> {
    const MAX_ICON: u64 = 512 * 1024;
    let root = root.canonicalize().ok()?;
    let path = root.join(name).canonicalize().ok()?;
    if !path.starts_with(&root) {
        return None;
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_ICON + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= MAX_ICON).then_some(bytes)
}

pub(super) async fn icon(RoutePath(name): RoutePath<String>) -> ApiResult<Response> {
    let mime = icon_type(&name).ok_or_else(|| ApiError::invalid("Invalid icon filename"))?;
    let bytes = tokio::task::spawn_blocking(move || {
        read_icon(Path::new("/usr/local/share/rustx-icons"), &name)
            .or_else(|| read_icon(Path::new("icons"), &name))
    })
    .await
    .map_err(ApiError::internal)?
    .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Icon not found".into()))?;
    Ok(([
        (header::CONTENT_TYPE, mime),
        (header::CACHE_CONTROL, "private, max-age=3600"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CONTENT_SECURITY_POLICY, "sandbox; default-src 'none'; style-src 'unsafe-inline'"),
    ], bytes).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_names_are_single_image_filenames() {
        assert_eq!(icon_type("rustx_store.svg"), Some("image/svg+xml"));
        assert_eq!(icon_type("app-logo.png"), Some("image/png"));
        for invalid in ["../x.svg", "foo/x.png", "foo\\x.png", "%2e%2e%2fx.svg", ".svg", "x.svg.html", "x\0.svg", "x..png"] {
            assert_eq!(icon_type(invalid), None, "{invalid:?}");
        }
    }

    #[test]
    fn parses_cli_json_and_rejects_log_noise_or_bad_schema() {
        let bytes = br#"{"version":1,"apps":[{"id":"foo"}],"bundles":[],"pkg_mgr":"APT","installed":{"foo":{"version":"2","size_kb":3},"bar":null}}"#;
        let catalog = parse_catalog(bytes).unwrap();
        assert_eq!(catalog.apps[0]["id"], "foo");
        assert_eq!(catalog.installed["foo"].as_ref().unwrap()["version"], "2");
        assert!(parse_catalog(br#"{"apps":[],"installed":[]}"#).is_err());
        assert!(parse_catalog(&[b"log\n", &bytes[..]].concat()).is_err());
    }
}
