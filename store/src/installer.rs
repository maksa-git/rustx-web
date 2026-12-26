use crate::catalog::{
    installed_dpkg_meta, installed_dpkg_set, Catalog, InstalledPkgMeta, StoreApp,
};
use rustx_common::app::SelfPipe;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::SyncSender as Sender;
use std::sync::OnceLock;
use std::thread;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PkgMgr {
    Apt,
    Pacman,
    Dnf,
    Apk,
}

impl PkgMgr {
    pub fn detect() -> Self {
        if Path::new("/usr/bin/apt-get").exists() {
            PkgMgr::Apt
        } else if Path::new("/usr/bin/pacman").exists() {
            PkgMgr::Pacman
        } else if Path::new("/usr/bin/dnf").exists() {
            PkgMgr::Dnf
        } else {
            PkgMgr::Apk
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            PkgMgr::Apt => "APT (Debian/Ubuntu)",
            PkgMgr::Pacman => "Pacman (Arch)",
            PkgMgr::Dnf => "DNF (Fedora)",
            PkgMgr::Apk => "APK (Alpine)",
        }
    }

    pub fn installed_meta(self) -> HashMap<String, InstalledPkgMeta> {
        let (program, args): (_, &[&str]) = match self {
            Self::Apt => return installed_dpkg_meta(),
            Self::Pacman => ("pacman", &["-Q"]),
            Self::Dnf => (
                "rpm",
                &["-qa", "--qf", "%{NAME} %{VERSION}-%{RELEASE} %{SIZE}\n"],
            ),
            Self::Apk => ("apk", &["info", "-v"]),
        };
        let Ok(output) = Command::new(program).args(args).output() else {
            return HashMap::new();
        };
        if !output.status.success() {
            return HashMap::new();
        }
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                let (name, version) = if self == Self::Apk {
                    let (name_version, _) = line.rsplit_once("-r")?;
                    let (name, _) = name_version.rsplit_once('-')?;
                    (name, line.strip_prefix(name)?.strip_prefix('-')?)
                } else {
                    (fields.next()?, fields.next()?)
                };
                let size_kb = fields
                    .next()
                    .and_then(|bytes| bytes.parse::<u64>().ok())
                    .map_or(0, |bytes| bytes / 1024);
                Some((
                    name.to_owned(),
                    InstalledPkgMeta {
                        version: version.to_owned(),
                        size_kb,
                    },
                ))
            })
            .collect()
    }
}

#[derive(Clone, serde::Serialize)]
pub struct AptSearchHit {
    pub pkg: String,
    pub desc: String,
}

#[derive(Clone)]
pub struct UpgradablePkg {
    pub pkg: String,
    pub current_ver: String,
    pub new_ver: String,
}

pub enum WorkerMsg {
    Log(String),
    Progress {
        done: usize,
        total: usize,
        stage: String,
    },
    Done {
        ok: bool,
        summary: String,
    },
    AptResults(Result<Vec<AptSearchHit>, String>),
    UpdatesChecked(Result<Vec<UpgradablePkg>, String>),
    CatalogRefreshed(Result<Catalog, String>),
}

pub(crate) const MAX_HELPER_INPUT: usize = 256 * 1024;
const MAX_HELPER_TARGETS: usize = 256;
const MAX_HELPER_TEXT: usize = 256;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PrivilegedRequest {
    Install {
        apps: Vec<String>,
        #[serde(default)]
        apt_pkgs: Vec<String>,
        #[serde(default)]
        upgrades: Vec<String>,
    },
    Remove {
        id: String,
    },
    InstallPackages {
        packages: Vec<String>,
    },
    RefreshApt,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum PrivilegedEvent {
    Log {
        line: String,
    },
    Progress {
        done: usize,
        total: usize,
        stage: String,
    },
    Done {
        ok: bool,
        summary: String,
    },
}

fn send_desktop_toast(summary: &str, body: &str) {
    rustx_common::notify::send_toast("RustX Store", "rustx-store", summary, body, 5000);
}

fn send_msg<'a>(tx: &Sender<WorkerMsg>, pipe: impl Into<Option<&'a SelfPipe>>, msg: WorkerMsg) {
    let _ = tx.send(msg);
    if let Some(pipe) = pipe.into() {
        pipe.wake();
    }
}

pub fn is_root() -> bool {
    extern "C" {
        fn geteuid() -> u32;
    }
    // SAFETY: geteuid(2) is always safe and returns the effective UID (u32 on Linux).
    unsafe { geteuid() == 0 }
}

fn root_shell() -> Command {
    // Only the root helper or a root invocation reaches these actions. Non-root
    // requests use the fixed `--privileged` helper configured in sudoers.
    debug_assert!(is_root());
    Command::new("bash")
}

fn valid_helper_list(items: &[String]) -> bool {
    items.len() <= MAX_HELPER_TARGETS
        && items
            .iter()
            .all(|item| item.len() <= MAX_HELPER_TEXT && valid_name(item))
}

fn validate_privileged_request(request: &PrivilegedRequest) -> Result<(), String> {
    match request {
        PrivilegedRequest::Install {
            apps,
            apt_pkgs,
            upgrades,
        } => {
            if apps.len() > MAX_HELPER_TARGETS
                || apps
                    .iter()
                    .any(|id| id.is_empty() || id.len() > MAX_HELPER_TEXT)
            {
                return Err("Invalid app list".into());
            }
            if !valid_helper_list(apt_pkgs) || !valid_helper_list(upgrades) {
                return Err("Invalid package name".into());
            }
        }
        PrivilegedRequest::Remove { id } => {
            if id.is_empty() || id.len() > MAX_HELPER_TEXT {
                return Err("Invalid app ID".into());
            }
        }
        PrivilegedRequest::InstallPackages { packages } => {
            if packages.is_empty() || !valid_helper_list(packages) {
                return Err("Invalid package name".into());
            }
        }
        PrivilegedRequest::RefreshApt => {}
    }
    Ok(())
}

fn parse_privileged_request(input: &[u8]) -> Result<PrivilegedRequest, String> {
    if input.len() > MAX_HELPER_INPUT {
        return Err("Privileged request too large".into());
    }
    let request: PrivilegedRequest = serde_json::from_slice(input)
        .map_err(|error| format!("Invalid privileged request: {error}"))?;
    validate_privileged_request(&request)?;
    Ok(request)
}

fn encode_privileged_request(request: &PrivilegedRequest) -> Result<Vec<u8>, String> {
    let bytes = serde_json::to_vec(request)
        .map_err(|error| format!("Cannot encode privileged request: {error}"))?;
    if bytes.len() > MAX_HELPER_INPUT {
        return Err("Privileged request too large".into());
    }
    Ok(bytes)
}

fn helper_command() -> Result<Command, String> {
    let current =
        std::env::current_exe().map_err(|error| format!("Cannot locate rustx-store: {error}"))?;
    let mut command = if is_root() {
        Command::new(&current)
    } else {
        let mut command = Command::new("sudo");
        command.arg("-n").arg(&current);
        command
    };
    command.arg("--privileged");
    Ok(command)
}

fn refresh_apt() -> Result<(), String> {
    let status = Command::new("apt-get")
        .args(["update", "-qq", "-o", "APT::Update::Error-Mode=any"])
        .env("DEBIAN_FRONTEND", "noninteractive")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("Cannot run apt-get: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("apt-get update failed: {status}"))
    }
}

fn lookup_app(id: &str) -> Result<StoreApp, String> {
    crate::catalog::embedded_catalog()
        .apps
        .into_iter()
        .find(|app| app.id == id)
        .ok_or_else(|| format!("Unknown app ID: {id}"))
}

pub fn run_privileged(input: &[u8]) -> Result<bool, String> {
    if !is_root() {
        return Err("rustx-store --privileged requires root".into());
    }
    let request = parse_privileged_request(input)?;
    let mgr = PkgMgr::detect();
    let mut stdout = std::io::stdout().lock();
    let mut emit = |event: PrivilegedEvent| -> Result<(), String> {
        let line = serde_json::to_string(&event)
            .map_err(|error| format!("Cannot encode helper event: {error}"))?;
        writeln!(stdout, "{line}")
            .and_then(|()| stdout.flush())
            .map_err(|error| format!("Cannot write helper event: {error}"))
    };

    let (tx, rx) = std::sync::mpsc::sync_channel(256);
    match request {
        PrivilegedRequest::Install {
            apps,
            apt_pkgs,
            upgrades,
        } => {
            let curated = apps
                .iter()
                .map(|id| lookup_app(id))
                .collect::<Result<Vec<_>, _>>()?;
            spawn_batch_install(curated, apt_pkgs, upgrades, mgr, tx, None);
        }
        PrivilegedRequest::Remove { id } => {
            spawn_remove_app(lookup_app(&id)?, mgr, tx, None);
        }
        PrivilegedRequest::InstallPackages { packages } => {
            spawn_batch_install(Vec::new(), packages, Vec::new(), mgr, tx, None);
        }
        PrivilegedRequest::RefreshApt => {
            let (ok, summary) = match refresh_apt() {
                Ok(()) => (true, "APT package lists refreshed".to_owned()),
                Err(error) => (false, error),
            };
            emit(PrivilegedEvent::Done { ok, summary })?;
            return Ok(ok);
        }
    }

    let mut result = None;
    while let Ok(message) = rx.recv() {
        match message {
            WorkerMsg::Log(line) => emit(PrivilegedEvent::Log { line })?,
            WorkerMsg::Progress { done, total, stage } => {
                emit(PrivilegedEvent::Progress { done, total, stage })?
            }
            WorkerMsg::Done { ok, summary } => {
                emit(PrivilegedEvent::Done { ok, summary })?;
                result = Some(ok);
            }
            _ => {}
        }
    }
    result.ok_or_else(|| "Privileged worker ended without a result".into())
}

const MAX_HELPER_LINE_BYTES: usize = 8192;

fn spawn_stdin_writer(
    stdin: Option<std::process::ChildStdin>,
    input: Vec<u8>,
) -> Option<thread::JoinHandle<std::io::Result<()>>> {
    stdin.map(|mut stdin| thread::spawn(move || stdin.write_all(&input)))
}

fn join_stdin_writer(
    handle: Option<thread::JoinHandle<std::io::Result<()>>>,
) -> Option<std::io::Result<()>> {
    handle.map(|h| {
        h.join()
            .unwrap_or_else(|_| Err(std::io::Error::other("stdin writer thread panicked")))
    })
}

/// Reads at most `max_bytes` of a line ending in `\n` or EOF.
/// Returns `Ok(None)` on EOF, `Ok(Some(true))` if the line exceeded `max_bytes`
/// (with the remainder discarded up to the next `\n`), and `Ok(Some(false))` otherwise.
fn read_bounded_line(
    reader: &mut impl BufRead,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> std::io::Result<Option<bool>> {
    buf.clear();
    let read = reader
        .by_ref()
        .take((max_bytes + 1) as u64)
        .read_until(b'\n', buf)?;
    if read == 0 {
        return Ok(None);
    }
    if buf.len() > max_bytes {
        let ended = buf.ends_with(b"\n");
        buf.truncate(max_bytes);
        if !ended {
            loop {
                let avail = reader.fill_buf()?;
                if avail.is_empty() {
                    break;
                }
                if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
                    reader.consume(pos + 1);
                    break;
                }
                let n = avail.len();
                reader.consume(n);
            }
        }
        return Ok(Some(true));
    }
    Ok(Some(false))
}

fn run_helper_collect(request: &PrivilegedRequest) -> Result<(), String> {
    let input = encode_privileged_request(request)?;
    let mut command = helper_command()?;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("Cannot start privileged helper: {error}"))?;
    let writer_handle = spawn_stdin_writer(child.stdin.take(), input);
    let output = child
        .wait_with_output()
        .map_err(|error| format!("Cannot wait for privileged helper: {error}"))?;
    let write_result = join_stdin_writer(writer_handle);
    if let Some(Err(error)) = write_result {
        if output.status.success() {
            return Err(format!("Cannot write privileged request: {error}"));
        }
    }
    let mut result = None;
    for line in output.stdout.split(|&byte| byte == b'\n') {
        if line.is_empty() {
            continue;
        }
        match serde_json::from_slice::<PrivilegedEvent>(line) {
            Ok(PrivilegedEvent::Done { ok, summary }) => result = Some((ok, summary)),
            Ok(_) => {}
            Err(error) => return Err(format!("Invalid privileged helper response: {error}")),
        }
    }
    match result {
        Some((true, _)) => Ok(()),
        Some((false, summary)) => Err(summary),
        None => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let detail = stderr
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("privileged helper exited without a result");
            Err(format!("Administrative access failed: {detail}"))
        }
    }
}

fn run_helper_streaming(
    request: &PrivilegedRequest,
    tx: &Sender<WorkerMsg>,
    pipe: Option<&SelfPipe>,
) {
    let input = match encode_privileged_request(request) {
        Ok(input) => input,
        Err(error) => {
            send_msg(
                tx,
                pipe,
                WorkerMsg::Done {
                    ok: false,
                    summary: error,
                },
            );
            return;
        }
    };
    let mut command = match helper_command() {
        Ok(command) => command,
        Err(error) => {
            send_msg(
                tx,
                pipe,
                WorkerMsg::Done {
                    ok: false,
                    summary: error,
                },
            );
            return;
        }
    };
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let summary = format!("Cannot start privileged helper: {error}");
            send_msg(tx, pipe, WorkerMsg::Done { ok: false, summary });
            return;
        }
    };
    let writer_handle = spawn_stdin_writer(child.stdin.take(), input);
    let stderr = child.stderr.take();
    let tx_err = tx.clone();
    let pipe_err = pipe.cloned();
    let err_handle = thread::spawn(move || {
        if let Some(stderr) = stderr {
            stream_lines(stderr, &tx_err, pipe_err.as_ref());
        }
    });

    let mut result = None;
    if let Some(stdout) = child.stdout.take() {
        let mut reader = BufReader::new(stdout);
        let mut line = Vec::new();
        loop {
            match read_bounded_line(&mut reader, &mut line, MAX_HELPER_LINE_BYTES) {
                Ok(None) | Err(_) => break,
                Ok(Some(true)) => send_msg(
                    tx,
                    pipe,
                    WorkerMsg::Log(format!(
                        "Invalid privileged helper output: line exceeds {MAX_HELPER_LINE_BYTES} bytes"
                    )),
                ),
                Ok(Some(false)) => {
                    if line.iter().all(|byte| byte.is_ascii_whitespace()) {
                        continue;
                    }
                    match serde_json::from_slice::<PrivilegedEvent>(&line) {
                        Ok(PrivilegedEvent::Log { line }) => {
                            send_msg(tx, pipe, WorkerMsg::Log(line))
                        }
                        Ok(PrivilegedEvent::Progress { done, total, stage }) => {
                            send_msg(tx, pipe, WorkerMsg::Progress { done, total, stage })
                        }
                        Ok(PrivilegedEvent::Done { ok, summary }) => {
                            result = Some((ok, summary.clone()));
                            send_msg(tx, pipe, WorkerMsg::Done { ok, summary });
                        }
                        Err(error) => send_msg(
                            tx,
                            pipe,
                            WorkerMsg::Log(format!("Invalid privileged helper output: {error}")),
                        ),
                    }
                }
            }
        }
    }
    let _ = err_handle.join();
    let write_result = join_stdin_writer(writer_handle);
    let status = child.wait();
    let write_error = write_result.and_then(Result::err);
    match result {
        Some((true, _)) if write_error.is_some() => {
            let error = write_error.expect("checked above");
            let summary = format!("Cannot write privileged request: {error}");
            send_msg(tx, pipe, WorkerMsg::Done { ok: false, summary });
        }
        Some(_) => {}
        None => {
            let summary = match status {
                Ok(status) => format!(
                    "Privileged Store helper exited with {status}. Check that scoped sudo rules are installed."
                ),
                Err(error) => format!("Cannot wait for privileged Store helper: {error}"),
            };
            send_msg(tx, pipe, WorkerMsg::Done { ok: false, summary });
        }
    }
}

fn stream_lines(reader: impl Read, tx: &Sender<WorkerMsg>, pipe: Option<&SelfPipe>) {
    let mut reader = BufReader::new(reader);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.by_ref().take(8192).read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&buf);
                if !text.trim().is_empty() {
                    send_msg(tx, pipe, WorkerMsg::Log(text.trim().to_owned()));
                }
            }
        }
    }
}

fn run_streaming_shell(
    script: &str,
    tx: &Sender<WorkerMsg>,
    pipe: Option<&SelfPipe>,
) -> Result<(), String> {
    let mut cmd = root_shell();
    cmd.args(["-eo", "pipefail", "-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start installer: {e}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let tx_err = tx.clone();
    let pipe_err = pipe.cloned();
    let err_handle = thread::spawn(move || {
        if let Some(se) = stderr {
            stream_lines(se, &tx_err, pipe_err.as_ref());
        }
    });

    if let Some(so) = stdout {
        stream_lines(so, tx, pipe);
    }

    let _ = err_handle.join();
    let status = child.wait().map_err(|e| format!("wait failed: {}", e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Command exited with status {}", status))
    }
}

pub fn packages_for_distro(app: &StoreApp, mgr: PkgMgr) -> &[String] {
    match mgr {
        PkgMgr::Apt => &app.apt,
        PkgMgr::Pacman => &app.pacman,
        PkgMgr::Dnf => &app.dnf,
        PkgMgr::Apk => &app.apk,
    }
}

pub fn package_meta<'a>(
    app: &StoreApp,
    mgr: PkgMgr,
    metadata: &'a HashMap<String, InstalledPkgMeta>,
) -> Option<&'a InstalledPkgMeta> {
    let packages = packages_for_distro(app, mgr);
    metadata.get(&app.check_pkg).or_else(|| {
        metadata
            .get(packages.first()?)
            .filter(|_| packages.iter().all(|pkg| metadata.contains_key(pkg)))
    })
}

fn is_valid_arch(arch: &str) -> bool {
    matches!(
        arch,
        "all"
            | "any"
            | "native"
            | "amd64"
            | "i386"
            | "arm64"
            | "armhf"
            | "armel"
            | "ppc64el"
            | "s390x"
            | "riscv64"
            | "mips64el"
            | "mipsel"
            | "loong64"
            | "alpha"
            | "hppa"
            | "m68k"
            | "powerpc"
            | "ppc64"
            | "sh4"
            | "sparc64"
            | "x32"
            | "hurd-i386"
            | "hurd-amd64"
            | "kfreebsd-amd64"
            | "kfreebsd-i386"
    )
}

fn valid_pkg_stem(stem: &str) -> bool {
    !stem.is_empty()
        && stem.starts_with(|c: char| c.is_ascii_alphanumeric())
        && stem.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '+')
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
}

fn valid_name(name: &str) -> bool {
    match name.split_once(':') {
        Some((stem, arch)) => valid_pkg_stem(stem) && is_valid_arch(arch),
        None => valid_pkg_stem(name),
    }
}

fn validate_packages(pkgs: &[String], tx: &Sender<WorkerMsg>, pipe: Option<&SelfPipe>) -> bool {
    if pkgs.iter().all(|p| valid_name(p)) {
        return true;
    }
    send_msg(
        tx,
        pipe,
        WorkerMsg::Done {
            ok: false,
            summary: "Invalid package name; no changes made".into(),
        },
    );
    false
}

fn patch_desktop_exec_no_sandbox(desktop_stems: &[String]) {
    if desktop_stems.is_empty() || !desktop_stems.iter().all(|s| valid_name(s)) {
        return;
    }
    let stems_joined = desktop_stems.join(" ");
    let script = format!(
        "for stem in {}; do \
           for f in /usr/share/applications/\"$stem\"*.desktop; do \
             [ -f \"$f\" ] || continue; \
             if grep -q '^Exec=' \"$f\" && ! grep -q -- '--no-sandbox' \"$f\"; then \
               sed -i 's|^Exec=\\(.*\\)$|Exec=\\1 --no-sandbox --disable-dev-shm-usage|' \"$f\"; \
             fi; \
           done; \
         done; \
         touch /usr/share/applications 2>/dev/null || true",
        stems_joined
    );
    let _ = root_shell()
        .args(["-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn run_batch_install(
    curated: Vec<StoreApp>,
    raw_apt_pkgs: Vec<String>,
    upgrades: Vec<String>,
    mgr: PkgMgr,
    tx: Sender<WorkerMsg>,
    pipe: Option<&SelfPipe>,
) {
    let mut native_pkgs: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    let mut upstream_apps: Vec<StoreApp> = Vec::new();
    let mut fix_stems: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();

    for app in &curated {
        for stem in &app.desktop_fix {
            if !fix_stems.contains(stem) {
                fix_stems.push(stem.clone());
            }
        }
        let use_native = app.source != "upstream" || mgr != PkgMgr::Apt;
        if use_native {
            let pkgs = packages_for_distro(app, mgr);
            if !pkgs.is_empty() {
                for p in pkgs {
                    if seen.insert(p.clone()) {
                        native_pkgs.push(p.clone());
                    }
                }
                continue;
            }
        }
        if !app.upstream_cmd.is_empty() {
            upstream_apps.push(app.clone());
        } else {
            let error = format!("{} has no install recipe for {}", app.name, mgr.name());
            send_msg(&tx, pipe, WorkerMsg::Log(error.clone()));
            failures.push(error);
        }
    }

    for p in &raw_apt_pkgs {
        if seen.insert(p.clone()) {
            native_pkgs.push(p.clone());
        }
    }
    if !validate_packages(&native_pkgs, &tx, pipe) || !validate_packages(&upgrades, &tx, pipe) {
        return;
    }

    let total_steps = usize::from(!native_pkgs.is_empty())
        + usize::from(!upgrades.is_empty())
        + upstream_apps.len();
    if total_steps == 0 {
        send_msg(
            &tx,
            pipe,
            WorkerMsg::Done {
                ok: false,
                summary: "Nothing selected for this distro".to_string(),
            },
        );
        return;
    }

    let mut done = 0usize;

    if let Some(cmd) = upgrade_command(mgr, &upgrades) {
        send_msg(
            &tx,
            pipe,
            WorkerMsg::Progress {
                done,
                total: total_steps,
                stage: format!("Upgrading {} package(s)...", upgrades.len()),
            },
        );
        send_msg(
            &tx,
            pipe,
            WorkerMsg::Log(format!("==> Upgrade: {}", upgrades.join(" "))),
        );
        if let Err(error) = run_streaming_shell(&cmd, &tx, pipe) {
            failures.push(format!("Upgrade failed: {error}"));
        }
        done += 1;
    }

    if !native_pkgs.is_empty() {
        let pkg_list = native_pkgs.join(" ");
        send_msg(
            &tx,
            pipe,
            WorkerMsg::Progress {
                done,
                total: total_steps,
                stage: format!(
                    "Installing {} package(s) via {}...",
                    native_pkgs.len(),
                    mgr.name()
                ),
            },
        );
        send_msg(
            &tx,
            pipe,
            WorkerMsg::Log(format!("==> Batch install: {}", pkg_list)),
        );

        let cmd = match mgr {
            PkgMgr::Apt => format!(
                "DEBIAN_FRONTEND=noninteractive apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends {}",
                pkg_list
            ),
            PkgMgr::Pacman => format!("pacman -S --noconfirm --needed {}", pkg_list),
            PkgMgr::Dnf => format!("dnf install -y {}", pkg_list),
            PkgMgr::Apk => format!("apk add --no-cache {}", pkg_list),
        };
        if let Err(e) = run_streaming_shell(&cmd, &tx, pipe) {
            failures.push(format!("Repo batch: {}", e));
        }
        done += 1;
    }

    for app in &upstream_apps {
        send_msg(
            &tx,
            pipe,
            WorkerMsg::Progress {
                done,
                total: total_steps,
                stage: format!("Installing {} (upstream)...", app.name),
            },
        );
        send_msg(
            &tx,
            pipe,
            WorkerMsg::Log(format!("==> Upstream recipe: {}", app.name)),
        );
        if let Err(e) = run_streaming_shell(&app.upstream_cmd, &tx, pipe) {
            failures.push(format!("{}: {}", app.name, e));
        }
        done += 1;
    }

    if failures.is_empty() {
        patch_desktop_exec_no_sandbox(&fix_stems);
    }
    let _ = root_shell()
        .args(["-c", "touch /usr/share/applications"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    send_msg(
        &tx,
        pipe,
        WorkerMsg::Progress {
            done: total_steps,
            total: total_steps,
            stage: "Finishing up...".to_string(),
        },
    );

    let total_selected = curated.len() + raw_apt_pkgs.len() + upgrades.len();
    if failures.is_empty() {
        let summary = format!("Completed {total_selected} selected item(s)");
        if pipe.is_some() {
            send_desktop_toast("RustX Store", &summary);
        }
        send_msg(&tx, pipe, WorkerMsg::Done { ok: true, summary });
    } else {
        let summary = format!("Completed with errors: {}", failures[0]);
        if pipe.is_some() {
            send_desktop_toast("Install Error", &summary);
        }
        send_msg(&tx, pipe, WorkerMsg::Done { ok: false, summary });
    }
}

pub fn spawn_batch_install(
    curated: Vec<StoreApp>,
    raw_apt_pkgs: Vec<String>,
    upgrades: Vec<String>,
    mgr: PkgMgr,
    tx: Sender<WorkerMsg>,
    pipe: impl Into<Option<SelfPipe>>,
) {
    let pipe = pipe.into();
    thread::spawn(move || {
        let pipe = pipe.as_ref();
        if !is_root() {
            let request = PrivilegedRequest::Install {
                apps: curated.iter().map(|app| app.id.clone()).collect(),
                apt_pkgs: raw_apt_pkgs,
                upgrades,
            };
            let _ = run_helper_streaming(&request, &tx, pipe);
            return;
        }
        run_batch_install(curated, raw_apt_pkgs, upgrades, mgr, tx, pipe);
    });
}

fn run_remove_app(app: StoreApp, mgr: PkgMgr, tx: Sender<WorkerMsg>, pipe: Option<&SelfPipe>) {
    send_msg(
        &tx,
        pipe,
        WorkerMsg::Progress {
            done: 0,
            total: 1,
            stage: format!("Removing {}...", app.name),
        },
    );

    let native = packages_for_distro(&app, mgr);
    let cmd = if !app.remove_cmd.is_empty() && (mgr == PkgMgr::Apt || native.is_empty()) {
        app.remove_cmd.clone()
    } else {
        let mut pkgs = native.to_vec();
        if pkgs.is_empty() && !app.check_pkg.is_empty() {
            pkgs.push(app.check_pkg.clone());
        }
        if pkgs.is_empty() {
            send_msg(
                &tx,
                pipe,
                WorkerMsg::Done {
                    ok: false,
                    summary: format!("No remove recipe for {}", app.name),
                },
            );
            return;
        }
        if !validate_packages(&pkgs, &tx, pipe) {
            return;
        }
        let list = pkgs.join(" ");
        match mgr {
            PkgMgr::Apt => format!("DEBIAN_FRONTEND=noninteractive apt-get remove -y {}", list),
            PkgMgr::Pacman => format!("pacman -Rs --noconfirm {}", list),
            PkgMgr::Dnf => format!("dnf remove -y {}", list),
            PkgMgr::Apk => format!("apk del {}", list),
        }
    };

    send_msg(
        &tx,
        pipe,
        WorkerMsg::Log(format!("==> Remove {}", app.name)),
    );
    let res = run_streaming_shell(&cmd, &tx, pipe);
    let _ = root_shell()
        .args(["-c", "touch /usr/share/applications"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    match res {
        Ok(()) => {
            let summary = format!("Removed {}", app.name);
            if pipe.is_some() {
                send_desktop_toast("App Removed", &summary);
            }
            send_msg(&tx, pipe, WorkerMsg::Done { ok: true, summary });
        }
        Err(e) => send_msg(
            &tx,
            pipe,
            WorkerMsg::Done {
                ok: false,
                summary: format!("Remove failed: {}", e),
            },
        ),
    }
}

pub fn spawn_remove_app(
    app: StoreApp,
    mgr: PkgMgr,
    tx: Sender<WorkerMsg>,
    pipe: impl Into<Option<SelfPipe>>,
) {
    let pipe = pipe.into();
    thread::spawn(move || {
        let pipe = pipe.as_ref();
        if !is_root() {
            let request = PrivilegedRequest::Remove { id: app.id.clone() };
            run_helper_streaming(&request, &tx, pipe);
            return;
        }
        run_remove_app(app, mgr, tx, pipe);
    });
}

pub fn spawn_apt_search(query: String, tx: Sender<WorkerMsg>, pipe: SelfPipe) {
    thread::spawn(move || {
        let hits = search_apt(&query);
        send_msg(&tx, &pipe, WorkerMsg::AptResults(hits));
    });
}

pub fn search_apt(query: &str) -> Result<Vec<AptSearchHit>, String> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let mut child = Command::new("apt-cache")
        .args(["search", "--", query])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Cannot run apt-cache: {error}"))?;
    let output = search_output(child.stdout.take().unwrap());
    let status = child
        .wait()
        .map_err(|e| format!("Cannot wait for apt-cache: {e}"))?;
    if !status.success() {
        return Err(format!("APT search failed: {status}"));
    }
    let output = output.map_err(|e| format!("Cannot read apt-cache results: {e}"))?;
    let installed = installed_dpkg_set();
    Ok(String::from_utf8_lossy(&output)
        .lines()
        .filter_map(|line| {
            let (pkg, desc) = line.split_once(" - ")?;
            let pkg = pkg.trim().to_owned();
            if !valid_name(&pkg) {
                return None;
            }
            let desc = if installed.contains(&pkg) {
                format!("[Installed] {}", desc.trim())
            } else {
                desc.trim().to_owned()
            };
            Some(AptSearchHit { pkg, desc })
        })
        .take(80)
        .collect())
}

// Broad queries can match the entire repository. Keep a bounded prefix of
// complete records and drain the rest so the child's exit status is reliable.
fn search_output(mut reader: impl Read) -> std::io::Result<Vec<u8>> {
    const LIMIT: u64 = 1024 * 1024;
    let mut bytes = Vec::new();
    reader.by_ref().take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        bytes.truncate(bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1));
        std::io::copy(&mut reader, &mut std::io::sink())?;
    }
    Ok(bytes)
}

pub fn spawn_catalog_refresh(tx: Sender<WorkerMsg>, pipe: SelfPipe) {
    thread::spawn(move || {
        let res = crate::catalog::fetch_remote_catalog();
        send_msg(&tx, &pipe, WorkerMsg::CatalogRefreshed(res));
    });
}

pub fn spawn_check_updates(mgr: PkgMgr, tx: Sender<WorkerMsg>, pipe: SelfPipe) {
    thread::spawn(move || {
        send_msg(&tx, &pipe, WorkerMsg::UpdatesChecked(check_updates(mgr)));
    });
}

fn check_updates(mgr: PkgMgr) -> Result<Vec<UpgradablePkg>, String> {
    let (program, args): (&str, &[&str]) = match mgr {
        PkgMgr::Apt => {
            run_helper_collect(&PrivilegedRequest::RefreshApt)
                .map_err(|error| format!("APT refresh failed: {error}"))?;
            ("apt", &["list", "--upgradable"])
        }
        PkgMgr::Pacman => ("pacman", &["-Qu"]),
        PkgMgr::Dnf => ("dnf", &["check-update", "-q"]),
        PkgMgr::Apk => ("apk", &["version", "-l", "<"]),
    };
    let output = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| format!("Cannot run {program}: {e}"))?;
    let success = output.status.success()
        || (mgr == PkgMgr::Dnf && output.status.code() == Some(100))
        || (mgr == PkgMgr::Pacman
            && output.status.code() == Some(1)
            && output.stdout.is_empty()
            && output.stderr.is_empty());
    if !success {
        return Err(format!("{program} update check failed: {}", output.status));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| parse_update(mgr, line))
        .collect())
}

fn parse_update(mgr: PkgMgr, line: &str) -> Option<UpgradablePkg> {
    let mut fields = line.split_whitespace();
    let first = fields.next()?;
    let (name, current, new) = match mgr {
        PkgMgr::Apt => (
            first.split_once('/')?.0,
            line.split_once("upgradable from: ")?
                .1
                .trim_end_matches(']'),
            fields.next()?,
        ),
        PkgMgr::Pacman => {
            let current = fields.next()?;
            if fields.next()? != "->" {
                return None;
            }
            (first, current, fields.next()?)
        }
        PkgMgr::Dnf => (first.rsplit_once('.')?.0, "", fields.next()?),
        PkgMgr::Apk => {
            let (name, version) = first.rsplit_once("-r")?.0.rsplit_once('-')?;
            if fields.next()? != "<" || !version.starts_with(|c: char| c.is_ascii_digit()) {
                return None;
            }
            (name, &first[name.len() + 1..], fields.next()?)
        }
    };
    valid_name(name).then(|| UpgradablePkg {
        pkg: name.into(),
        current_ver: current.into(),
        new_ver: new.into(),
    })
}

fn upgrade_command(mgr: PkgMgr, pkgs: &[String]) -> Option<String> {
    if pkgs.is_empty() {
        return None;
    }
    let list = pkgs.join(" ");
    Some(match mgr {
        PkgMgr::Apt => format!("DEBIAN_FRONTEND=noninteractive apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --only-upgrade {list}"),
        PkgMgr::Pacman => format!("pacman -S --noconfirm --needed {list}"),
        PkgMgr::Dnf => format!("dnf upgrade -y {list}"),
        PkgMgr::Apk => format!("apk upgrade {list}"),
    })
}

pub fn launch_command(app: &StoreApp) -> String {
    if !app.launch.is_empty() && !app.desktop_fix.is_empty() {
        format!("{} --no-sandbox --disable-dev-shm-usage", app.launch)
    } else {
        app.launch.clone()
    }
}

fn reap_child(child: std::process::Child) {
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Duration;

    type Queue = Arc<(Mutex<Vec<std::process::Child>>, Condvar)>;
    static REAPER: OnceLock<Queue> = OnceLock::new();
    let queue = REAPER.get_or_init(|| {
        let queue: Queue = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        let bg = Arc::clone(&queue);
        let _ = thread::Builder::new()
            .name("store-reaper".into())
            .spawn(move || loop {
                let (lock, wake) = &*bg;
                let mut children = match lock.lock() {
                    Ok(g) => g,
                    Err(e) => e.into_inner(),
                };
                children.retain_mut(|child| !matches!(child.try_wait(), Ok(Some(_)) | Err(_)));
                if children.is_empty() {
                    drop(wake.wait(children));
                } else {
                    drop(wake.wait_timeout(children, Duration::from_millis(500)));
                }
            });
        queue
    });
    let (lock, wake) = &**queue;
    let mut children = match lock.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    children.push(child);
    wake.notify_one();
}

pub fn launch_app(app: &StoreApp) {
    let launch_cmd = launch_command(app);
    let full_cmd = if app.terminal {
        let term = if Path::new("/usr/local/bin/rustx-terminal").is_file() {
            "/usr/local/bin/rustx-terminal"
        } else {
            "rustx-terminal"
        };
        format!(
            "{} -e bash -lc '{}'",
            term,
            launch_cmd.replace('\'', "'\\''")
        )
    } else {
        launch_cmd
    };

    if let Ok(child) = Command::new("sh")
        .arg("-c")
        .arg(format!("exec nohup {full_cmd}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        reap_child(child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_arguments_are_single_names() {
        for app in crate::catalog::embedded_catalog().apps {
            for names in [app.apt, app.pacman, app.dnf, app.apk, app.desktop_fix] {
                assert!(names.iter().all(|s| valid_name(s)), "{names:?}");
            }
        }
        for valid in [
            "g++",
            "libsigc++-2.0",
            "python3.12",
            "libc6:i386",
            "libstdc++6:amd64",
            "foo:arm64",
            "pkg:hurd-i386",
        ] {
            assert!(valid_name(valid), "expected valid: {valid}");
        }
        for invalid in [
            "",
            "-option",
            "two names",
            "name;other",
            "../path",
            "a\nb",
            "sudo-",
            "openssh-server-",
            "rustx-web-",
            "pkg--",
            "pkg.",
            "pkg_",
            "pkg:",
            ":amd64",
            "pkg:badarch",
            "pkg:1.0",
            "pkg:amd64-",
            "pkg:amd64:i386",
            "pkg-:amd64",
        ] {
            assert!(!valid_name(invalid), "expected invalid: {invalid}");
        }
    }

    #[test]
    fn bounded_helper_line_cap_truncates_and_discards_remainder() {
        let mut input = vec![b'a'; MAX_HELPER_LINE_BYTES + 200];
        input.push(b'\n');
        input.extend_from_slice(b"{\"type\":\"log\",\"line\":\"ok\"}\n");
        let mut reader = BufReader::new(input.as_slice());
        let mut buf = Vec::new();
        assert_eq!(
            read_bounded_line(&mut reader, &mut buf, MAX_HELPER_LINE_BYTES).unwrap(),
            Some(true)
        );
        assert_eq!(buf.len(), MAX_HELPER_LINE_BYTES);
        assert_eq!(
            read_bounded_line(&mut reader, &mut buf, MAX_HELPER_LINE_BYTES).unwrap(),
            Some(false)
        );
        assert_eq!(buf, b"{\"type\":\"log\",\"line\":\"ok\"}\n");
        assert_eq!(
            read_bounded_line(&mut reader, &mut buf, MAX_HELPER_LINE_BYTES).unwrap(),
            None
        );

        let exact = vec![b'b'; MAX_HELPER_LINE_BYTES];
        let mut exact_reader = BufReader::new(exact.as_slice());
        assert_eq!(
            read_bounded_line(&mut exact_reader, &mut buf, MAX_HELPER_LINE_BYTES).unwrap(),
            Some(false)
        );
        assert_eq!(buf.len(), MAX_HELPER_LINE_BYTES);
    }

    #[test]
    fn parses_native_update_names() {
        for (mgr, line, pkg) in [
            (PkgMgr::Apk, "lib-x-1.2.3-r0 < 1.2.3-r1", "lib-x"),
            (
                PkgMgr::Dnf,
                "python3.12.x86_64 3.12.2 updates",
                "python3.12",
            ),
            (PkgMgr::Pacman, "bash 5.1 -> 5.2", "bash"),
            (
                PkgMgr::Apt,
                "libc6/stable 2.4 amd64 [upgradable from: 2.3]",
                "libc6",
            ),
        ] {
            assert_eq!(parse_update(mgr, line).unwrap().pkg, pkg);
        }
        assert!(parse_update(PkgMgr::Apk, "Installed: Available:").is_none());
    }

    #[test]
    fn upgrades_only_target_selected_packages() {
        for mgr in [PkgMgr::Apt, PkgMgr::Pacman, PkgMgr::Dnf, PkgMgr::Apk] {
            assert!(upgrade_command(mgr, &[]).is_none());
            assert!(upgrade_command(mgr, &["pkg".into()])
                .unwrap()
                .ends_with(" pkg"));
        }
        assert!(upgrade_command(PkgMgr::Apt, &["pkg".into()])
            .unwrap()
            .contains("--only-upgrade"));
    }

    #[test]
    fn logs_survive_invalid_utf8_and_long_lines() {
        let (tx, rx) = std::sync::mpsc::sync_channel(4);
        let mut input = vec![b'x'; 9000];
        input.extend_from_slice(b"\xff\nlast\n");
        stream_lines(input.as_slice(), &tx, None);
        let logs: Vec<_> = rx
            .try_iter()
            .filter_map(|m| match m {
                WorkerMsg::Log(line) => Some(line),
                _ => None,
            })
            .collect();
        assert_eq!(logs[0].len(), 8192);
        assert_eq!(logs.last().unwrap(), "last");
    }

    #[test]
    fn apt_search_discards_incomplete_records_and_drains_output() {
        let mut bytes = b"one - package\n".to_vec();
        bytes.resize(2 * 1024 * 1024, b'x');
        let mut input = bytes.as_slice();
        assert_eq!(search_output(&mut input).unwrap(), b"one - package\n");
        assert!(input.is_empty());
    }

    #[test]
    fn privileged_requests_are_bounded_and_validated() {
        let install =
            br#"{"op":"install","apps":["firefox"],"apt_pkgs":["curl"],"upgrades":["bash"]}"#;
        assert!(matches!(
            parse_privileged_request(install).unwrap(),
            PrivilegedRequest::Install { .. }
        ));
        let remove = br#"{"op":"remove","id":"firefox"}"#;
        assert!(matches!(
            parse_privileged_request(remove).unwrap(),
            PrivilegedRequest::Remove { .. }
        ));
        let packages = br#"{"op":"install_packages","packages":["ffmpeg","poppler-utils"]}"#;
        assert!(matches!(
            parse_privileged_request(packages).unwrap(),
            PrivilegedRequest::InstallPackages { .. }
        ));
        assert!(matches!(
            parse_privileged_request(br#"{"op":"refresh_apt"}"#).unwrap(),
            PrivilegedRequest::RefreshApt
        ));
        let invalid: &[&[u8]] = &[
            b"not json",
            br#"{"op":"install","apps":[],"apt_pkgs":["-rf"]}"#,
            br#"{"op":"install","apps":[],"apt_pkgs":["pkg;reboot"]}"#,
            br#"{"op":"remove","id":""}"#,
            br#"{"op":"install_packages","packages":[]}"#,
            br#"{"op":"install_packages","packages":["bad name"]}"#,
        ];
        for request in invalid {
            assert!(
                parse_privileged_request(request).is_err(),
                "{:?}",
                String::from_utf8_lossy(request)
            );
        }
        let oversized = vec![b' '; MAX_HELPER_INPUT + 1];
        assert!(parse_privileged_request(&oversized).is_err());
        let mut too_many = String::from("{\"op\":\"install_packages\",\"packages\":[");
        for index in 0..=MAX_HELPER_TARGETS {
            if index > 0 {
                too_many.push(',');
            }
            too_many.push_str("\"pkg\"");
        }
        too_many.push_str("]}");
        assert!(parse_privileged_request(too_many.as_bytes()).is_err());
    }
}
