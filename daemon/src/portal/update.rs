use super::{auth, check_auth, ApiError, ApiResult, Shared};
use axum::{extract::State, http::StatusCode, Extension, Json};
use serde::Serialize;
use serde_json::{json, Value};
use std::{fs, io, path::Path, process::Stdio, sync::Arc, time::Duration};
use tokio::process::Command;

const UPDATER: &str = "/usr/local/bin/rustx-update";
const UPDATE_UNIT: &str = "rustx-web-update.service";
const START_MARKER: &str = "rustx-update-started";

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available,
    Applying,
    Applied,
    Error,
}

#[derive(Default)]
pub(super) struct Update {
    phase: Phase,
    check_output: String,
    apply_error: Option<String>,
}

impl Update {
    pub(super) fn applying(&self) -> bool {
        self.phase == Phase::Applying
    }
}

fn check_result(code: Option<i32>) -> Phase {
    match code {
        Some(0) => Phase::UpToDate,
        Some(10) => Phase::Available,
        _ => Phase::Error,
    }
}

pub(super) async fn status(State(portal): State<Shared>) -> Json<Value> {
    let update = portal.update.lock().await;
    let version = fs::read_to_string("/etc/rustx-web/version").ok();
    Json(json!({
        "state": update.phase,
        "local_version": version.as_deref().map(str::trim).filter(|value| !value.is_empty()),
        "last_check_output": update.check_output,
        "apply_error": update.apply_error,
        "applying": update.applying(),
        "boot_id": portal.boot_id,
    }))
}

fn busy() -> ApiError {
    ApiError(StatusCode::CONFLICT, "An update operation is already running".into())
}

pub(super) async fn check(
    State(portal): State<Shared>,
    Extension(auth): Extension<Arc<auth::AuthManager>>,
) -> ApiResult<StatusCode> {
    let state = portal.state.lock().await;
    check_auth(&state, &auth)?;
    let mut update = portal.update.lock().await;
    if update.applying() || update.phase == Phase::Checking {
        return Err(busy());
    }
    update.phase = Phase::Checking;
    update.apply_error = None;
    let portal = portal.clone();
    tokio::spawn(async move {
        let mut cmd = Command::new(UPDATER);
        cmd.arg("--check").stdin(Stdio::null()).kill_on_drop(true);
        let result = tokio::time::timeout(Duration::from_secs(30), cmd.output()).await;
        let (phase, output) = match result {
            Ok(Ok(out)) => {
                let phase = check_result(out.status.code());
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                let text = format!("{stdout}{stderr}");
                if text.trim().is_empty() && phase == Phase::Error {
                    (phase, format!("Updater exited with {}", out.status))
                } else {
                    (phase, text.trim().chars().take(4096).collect())
                }
            }
            Ok(Err(error)) => (Phase::Error, format!("Cannot run rustx-update: {error}")),
            Err(_) => (Phase::Error, "Update check timed out".into()),
        };
        let mut update = portal.update.lock().await;
        update.phase = phase;
        update.check_output = output;
    });
    Ok(StatusCode::ACCEPTED)
}

fn systemd_command(euid: libc::uid_t) -> Command {
    let mut command = if euid == 0 {
        Command::new("/usr/bin/systemd-run")
    } else {
        let mut command = Command::new("sudo");
        command.args(["-n", "/usr/bin/systemd-run"]);
        command
    };
    // The transient unit leaves the daemon's cgroup. Its only piped output is a
    // start marker; updater output goes to the journal and survives the daemon.
    command
        .arg(format!("--unit={UPDATE_UNIT}"))
        .args([
            "--quiet",
            "--wait",
            "--pipe",
            "--collect",
            "--property=Type=exec",
            "/bin/sh",
            "-c",
            "printf '%s\\n' \"$1\" || :; shift; exec /usr/bin/systemd-cat -t rustx-web-update \"$@\"",
            "rustx-web-update",
            START_MARKER,
            UPDATER,
            "--apply",
        ]);
    command
}

fn detach(command: &mut Command) {
    command.stdin(Stdio::null());
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

async fn run_apply() -> Result<(), String> {
    if Path::new("/run/systemd/system").is_dir() {
        let mut launcher = systemd_command(unsafe { libc::geteuid() });
        detach(&mut launcher);
        match launcher.output().await {
            Ok(output) if output.status.success() => return Ok(()),
            Ok(output) if String::from_utf8_lossy(&output.stdout).lines().any(|line| line == START_MARKER) => {
                return Err(format!("Update failed ({}). See the {UPDATE_UNIT} journal.", output.status));
            }
            result => {
                let detail = match result {
                    Ok(output) => String::from_utf8_lossy(&output.stderr).trim().to_owned(),
                    Err(error) => error.to_string(),
                };
                // A launch can also be rejected because the fixed unit name is
                // already in use by an update started by a previous daemon.
                let active = Command::new("/usr/bin/systemctl")
                    .args(["show", "--property=ActiveState", "--value", UPDATE_UNIT])
                    .output()
                    .await
                    .is_ok_and(|out| matches!(
                        String::from_utf8_lossy(&out.stdout).trim(),
                        "active" | "activating" | "reloading" | "deactivating"
                    ));
                if active {
                    return Err("The systemd updater service is already running.".into());
                }
                tracing::warn!("Could not launch the systemd updater: {detail}; starting a detached updater");
            }
        }
    }
    // This stays in the original cgroup on systemd. rustx-update finishes
    // writing files and cleaning up before handing off its restart request.
    let mut command = Command::new(UPDATER);
    command.arg("--apply");
    detach(&mut command);
    let status = command.status().await.map_err(|error| format!("Cannot run rustx-update: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Update failed ({status}). See the service log."))
    }
}

pub(super) async fn apply(
    State(portal): State<Shared>,
    Extension(auth): Extension<Arc<auth::AuthManager>>,
) -> ApiResult<StatusCode> {
    let state = portal.state.lock().await;
    check_auth(&state, &auth)?;
    let mut update = portal.update.lock().await;
    if update.applying() || update.phase == Phase::Checking {
        return Err(busy());
    }
    if portal.store_job.lock().await.running() {
        return Err(ApiError(StatusCode::CONFLICT, "A Store job is running".into()));
    }
    if !Path::new(UPDATER).is_file() {
        return Err(ApiError::internal("rustx-update is not installed"));
    }
    update.phase = Phase::Applying;
    update.apply_error = None;
    let portal = portal.clone();
    tokio::spawn(async move {
        let result = run_apply().await;
        let mut update = portal.update.lock().await;
        if let Err(error) = result {
            update.phase = Phase::Error;
            update.apply_error = Some(error);
        } else {
            update.phase = Phase::Applied;
        }
    });
    Ok(StatusCode::ACCEPTED)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn systemd_launch_uses_noninteractive_sudo_only_for_non_root() {
        let non_root = systemd_command(1000);
        let non_root = non_root.as_std();
        let root = systemd_command(0);
        let root = root.as_std();
        let mut args = non_root.get_args();
        assert_eq!(non_root.get_program(), "sudo");
        assert_eq!(args.next().unwrap(), "-n");
        assert_eq!(args.next().unwrap(), root.get_program());
        assert!(args.eq(root.get_args()));
    }

    #[test]
    fn check_status_distinguishes_available_from_error() {
        for (code, label) in [
            (Some(0), "up_to_date"),
            (Some(10), "available"),
            (Some(2), "error"),
            (None, "error"),
        ] {
            assert_eq!(json!(check_result(code)), label);
        }
        assert!(!Update::default().applying());
        assert!(Update { phase: Phase::Applying, ..Update::default() }.applying());
    }
}
