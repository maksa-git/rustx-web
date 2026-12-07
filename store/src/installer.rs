use crate::catalog::{installed_dpkg_set, Catalog, StoreApp};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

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
}

#[derive(Clone)]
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
    Progress { done: usize, total: usize, stage: String },
    Done { ok: bool, summary: String },
    AptResults(Vec<AptSearchHit>),
    UpdatesChecked(Vec<UpgradablePkg>),
    CatalogRefreshed(Result<Catalog, String>),
}

fn json_esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', " ")
}

fn send_desktop_toast(summary: &str, body: &str) {
    let Ok(mut stream) = UnixStream::connect("/tmp/rustx-notify.sock") else {
        return;
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
    let _ = writeln!(
        stream,
        "{{\"app\":\"RustX Store\",\"icon\":\"rustx-store\",\"summary\":\"{}\",\"body\":\"{}\",\"timeout_ms\":5000}}",
        json_esc(summary),
        json_esc(body)
    );
}

#[derive(Clone)]
pub struct SelfPipe {
    pub rd: i32,
    wr: i32,
}

impl SelfPipe {
    pub fn new() -> Result<Self, String> {
        let mut fds = [0i32; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err("Failed to create notification pipe".to_string());
        }
        unsafe {
            for fd in fds {
                let flags = libc::fcntl(fd, libc::F_GETFL);
                libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK | libc::O_CLOEXEC);
            }
        }
        Ok(Self { rd: fds[0], wr: fds[1] })
    }

    pub fn notify(&self) {
        let b: [u8; 1] = [1];
        unsafe {
            libc::write(self.wr, b.as_ptr() as *const libc::c_void, 1);
        }
    }

    pub fn drain(&self) {
        let mut buf = [0u8; 64];
        loop {
            let n = unsafe { libc::read(self.rd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
            if n <= 0 {
                break;
            }
        }
    }
}

impl Drop for SelfPipe {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.rd);
            libc::close(self.wr);
        }
    }
}

fn send_msg(tx: &Sender<WorkerMsg>, pipe: &SelfPipe, msg: WorkerMsg) {
    let _ = tx.send(msg);
    pipe.notify();
}

fn run_streaming_shell(script: &str, tx: &Sender<WorkerMsg>, pipe: &SelfPipe) -> Result<(), String> {
    let mut cmd = Command::new("sudo");
    cmd.args(["bash", "-eo", "pipefail", "-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("Failed to spawn sudo bash: {}", e))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let tx_err = tx.clone();
    let pipe_err = pipe.clone();
    let err_handle = thread::spawn(move || {
        if let Some(se) = stderr {
            let reader = BufReader::new(se);
            for line in reader.lines().map_while(Result::ok) {
                let clean = line.trim().to_string();
                if !clean.is_empty() {
                    send_msg(&tx_err, &pipe_err, WorkerMsg::Log(clean));
                }
            }
        }
    });

    if let Some(so) = stdout {
        let reader = BufReader::new(so);
        for line in reader.lines().map_while(Result::ok) {
            let clean = line.trim().to_string();
            if !clean.is_empty() {
                send_msg(tx, pipe, WorkerMsg::Log(clean));
            }
        }
    }

    let _ = err_handle.join();
    let status = child.wait().map_err(|e| format!("wait failed: {}", e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Command exited with status {}", status))
    }
}

fn packages_for_distro(app: &StoreApp, mgr: PkgMgr) -> &[String] {
    match mgr {
        PkgMgr::Apt => &app.apt,
        PkgMgr::Pacman => &app.pacman,
        PkgMgr::Dnf => &app.dnf,
        PkgMgr::Apk => &app.apk,
    }
}

fn patch_desktop_exec_no_sandbox(desktop_stems: &[String]) {
    if desktop_stems.is_empty() {
        return;
    }
    let stems_joined = desktop_stems
        .iter()
        .map(|s| s.replace('\'', ""))
        .collect::<Vec<_>>()
        .join(" ");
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
    let _ = Command::new("sudo")
        .args(["bash", "-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

pub fn spawn_batch_install(
    curated: Vec<StoreApp>,
    raw_apt_pkgs: Vec<String>,
    mgr: PkgMgr,
    tx: Sender<WorkerMsg>,
    pipe: SelfPipe,
) {
    thread::spawn(move || {
        let mut native_pkgs: Vec<String> = Vec::new();
        let mut seen = HashSet::new();
        let mut upstream_apps: Vec<StoreApp> = Vec::new();
        let mut fix_stems: Vec<String> = Vec::new();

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
            }
        }

        for p in &raw_apt_pkgs {
            if seen.insert(p.clone()) {
                native_pkgs.push(p.clone());
            }
        }

        let total_steps = (if native_pkgs.is_empty() { 0 } else { 1 }) + upstream_apps.len();
        if total_steps == 0 {
            send_msg(
                &tx,
                &pipe,
                WorkerMsg::Done {
                    ok: false,
                    summary: "Nothing selected for this distro".to_string(),
                },
            );
            return;
        }

        let mut done = 0usize;
        let mut failures: Vec<String> = Vec::new();

        if !native_pkgs.is_empty() {
            let pkg_list = native_pkgs.join(" ");
            send_msg(
                &tx,
                &pipe,
                WorkerMsg::Progress {
                    done,
                    total: total_steps,
                    stage: format!("Installing {} package(s) via {}...", native_pkgs.len(), mgr.name()),
                },
            );
            send_msg(
                &tx,
                &pipe,
                WorkerMsg::Log(format!("==> Batch install: {}", pkg_list)),
            );

            let cmd = match mgr {
                PkgMgr::Apt => format!(
                    "DEBIAN_FRONTEND=noninteractive apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends {}",
                    pkg_list
                ),
                PkgMgr::Pacman => format!("pacman -Syu --noconfirm --needed {}", pkg_list),
                PkgMgr::Dnf => format!("dnf install -y {}", pkg_list),
                PkgMgr::Apk => format!("apk add --no-cache {}", pkg_list),
            };
            if let Err(e) = run_streaming_shell(&cmd, &tx, &pipe) {
                failures.push(format!("Repo batch: {}", e));
            }
            done += 1;
        }

        for app in &upstream_apps {
            send_msg(
                &tx,
                &pipe,
                WorkerMsg::Progress {
                    done,
                    total: total_steps,
                    stage: format!("Installing {} (upstream)...", app.name),
                },
            );
            send_msg(
                &tx,
                &pipe,
                WorkerMsg::Log(format!("==> Upstream recipe: {}", app.name)),
            );
            if let Err(e) = run_streaming_shell(&app.upstream_cmd, &tx, &pipe) {
                failures.push(format!("{}: {}", app.name, e));
            }
            done += 1;
        }

        patch_desktop_exec_no_sandbox(&fix_stems);
        let _ = Command::new("sudo")
            .args(["touch", "/usr/share/applications"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();

        send_msg(
            &tx,
            &pipe,
            WorkerMsg::Progress {
                done: total_steps,
                total: total_steps,
                stage: "Finishing up...".to_string(),
            },
        );

        let total_selected = curated.len() + raw_apt_pkgs.len();
        if failures.is_empty() {
            let summary = format!("Installed {} item(s) cleanly", total_selected);
            send_desktop_toast("RustX Store", &summary);
            send_msg(
                &tx,
                &pipe,
                WorkerMsg::Done {
                    ok: true,
                    summary,
                },
            );
        } else {
            let summary = format!("Completed with errors: {}", failures[0]);
            send_desktop_toast("Install Error", &summary);
            send_msg(
                &tx,
                &pipe,
                WorkerMsg::Done {
                    ok: false,
                    summary,
                },
            );
        }
    });
}

pub fn spawn_remove_app(app: StoreApp, mgr: PkgMgr, tx: Sender<WorkerMsg>, pipe: SelfPipe) {
    thread::spawn(move || {
        send_msg(
            &tx,
            &pipe,
            WorkerMsg::Progress {
                done: 0,
                total: 1,
                stage: format!("Removing {}...", app.name),
            },
        );

        let cmd = if !app.remove_cmd.is_empty() {
            app.remove_cmd.clone()
        } else {
            let mut pkgs = packages_for_distro(&app, mgr).to_vec();
            if pkgs.is_empty() && !app.check_pkg.is_empty() {
                pkgs.push(app.check_pkg.clone());
            }
            if pkgs.is_empty() {
                send_msg(
                    &tx,
                    &pipe,
                    WorkerMsg::Done {
                        ok: false,
                        summary: format!("No remove recipe for {}", app.name),
                    },
                );
                return;
            }
            let list = pkgs.join(" ");
            match mgr {
                PkgMgr::Apt => format!(
                    "DEBIAN_FRONTEND=noninteractive apt-get remove -y {} && DEBIAN_FRONTEND=noninteractive apt-get autoremove -y",
                    list
                ),
                PkgMgr::Pacman => format!("pacman -Rs --noconfirm {}", list),
                PkgMgr::Dnf => format!("dnf remove -y {}", list),
                PkgMgr::Apk => format!("apk del {}", list),
            }
        };

        send_msg(&tx, &pipe, WorkerMsg::Log(format!("==> Remove {}", app.name)));
        let res = run_streaming_shell(&cmd, &tx, &pipe);
        let _ = Command::new("sudo")
            .args(["touch", "/usr/share/applications"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();

        match res {
            Ok(()) => {
                let summary = format!("Removed {}", app.name);
                send_desktop_toast("App Removed", &summary);
                send_msg(
                    &tx,
                    &pipe,
                    WorkerMsg::Done {
                        ok: true,
                        summary,
                    },
                );
            }
            Err(e) => send_msg(
                &tx,
                &pipe,
                WorkerMsg::Done {
                    ok: false,
                    summary: format!("Remove failed: {}", e),
                },
            ),
        }
    });
}

pub fn spawn_apt_search(query: String, tx: Sender<WorkerMsg>, pipe: SelfPipe) {
    thread::spawn(move || {
        let q = query.trim().to_string();
        if q.is_empty() {
            send_msg(&tx, &pipe, WorkerMsg::AptResults(Vec::new()));
            return;
        }
        let installed = installed_dpkg_set();
        let Ok(out) = Command::new("apt-cache")
            .args(["search", "--", &q])
            .output()
        else {
            send_msg(&tx, &pipe, WorkerMsg::AptResults(Vec::new()));
            return;
        };
        let mut hits = Vec::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if let Some((pkg, desc)) = line.split_once(" - ") {
                let p = pkg.trim().to_string();
                let mut d = desc.trim().to_string();
                if installed.contains(&p) {
                    d = format!("[Installed] {}", d);
                }
                hits.push(AptSearchHit { pkg: p, desc: d });
                if hits.len() >= 80 {
                    break;
                }
            }
        }
        send_msg(&tx, &pipe, WorkerMsg::AptResults(hits));
    });
}

pub fn spawn_catalog_refresh(tx: Sender<WorkerMsg>, pipe: SelfPipe) {
    thread::spawn(move || {
        let res = crate::catalog::fetch_remote_catalog();
        send_msg(&tx, &pipe, WorkerMsg::CatalogRefreshed(res));
    });
}

pub fn spawn_check_updates(mgr: PkgMgr, tx: Sender<WorkerMsg>, pipe: SelfPipe) {
    thread::spawn(move || {
        let mut list = Vec::new();
        match mgr {
            PkgMgr::Apt => {
                let _ = Command::new("sudo")
                    .args(["-n", "apt-get", "update", "-qq"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                if let Ok(out) = Command::new("apt").args(["list", "--upgradable"]).output() {
                    for line in String::from_utf8_lossy(&out.stdout).lines() {
                        if line.starts_with("Listing") || !line.contains('/') {
                            continue;
                        }
                        let mut parts = line.split_whitespace();
                        let pkg_suite = parts.next().unwrap_or("");
                        let new_ver = parts.next().unwrap_or("").to_string();
                        let pkg = pkg_suite.split('/').next().unwrap_or("").trim().to_string();
                        let cur_ver = line
                            .split("upgradable from: ")
                            .nth(1)
                            .map(|s| s.trim_end_matches(']').trim().to_string())
                            .unwrap_or_default();
                        if !pkg.is_empty() && !new_ver.is_empty() {
                            list.push(UpgradablePkg {
                                pkg,
                                current_ver: cur_ver,
                                new_ver,
                            });
                        }
                    }
                }
            }
            PkgMgr::Pacman => {
                if let Ok(out) = Command::new("pacman").arg("-Qu").output() {
                    for line in String::from_utf8_lossy(&out.stdout).lines() {
                        let toks: Vec<&str> = line.split_whitespace().collect();
                        if toks.len() >= 4 {
                            list.push(UpgradablePkg {
                                pkg: toks[0].to_string(),
                                current_ver: toks[1].to_string(),
                                new_ver: toks[3].to_string(),
                            });
                        }
                    }
                }
            }
            PkgMgr::Dnf => {
                if let Ok(out) = Command::new("dnf").args(["check-update", "-q"]).output() {
                    for line in String::from_utf8_lossy(&out.stdout).lines() {
                        let toks: Vec<&str> = line.split_whitespace().collect();
                        if toks.len() >= 2 && toks[0].contains('.') {
                            list.push(UpgradablePkg {
                                pkg: toks[0].split('.').next().unwrap_or(toks[0]).to_string(),
                                current_ver: String::new(),
                                new_ver: toks[1].to_string(),
                            });
                        }
                    }
                }
            }
            PkgMgr::Apk => {
                if let Ok(out) = Command::new("apk").args(["version", "-l", "<"]).output() {
                    for line in String::from_utf8_lossy(&out.stdout).lines() {
                        if let Some((left, right)) = line.split_once('<') {
                            list.push(UpgradablePkg {
                                pkg: left.trim().to_string(),
                                current_ver: String::new(),
                                new_ver: right.trim().to_string(),
                            });
                        }
                    }
                }
            }
        }
        send_msg(&tx, &pipe, WorkerMsg::UpdatesChecked(list));
    });
}

pub fn spawn_upgrade_packages(pkgs: Vec<String>, mgr: PkgMgr, tx: Sender<WorkerMsg>, pipe: SelfPipe) {
    thread::spawn(move || {
        send_msg(
            &tx,
            &pipe,
            WorkerMsg::Progress {
                done: 0,
                total: 1,
                stage: if pkgs.is_empty() {
                    "Upgrading system packages...".to_string()
                } else {
                    format!("Upgrading {} package(s)...", pkgs.len())
                },
            },
        );
        let list = pkgs.join(" ");
        let cmd = match mgr {
            PkgMgr::Apt => {
                if list.is_empty() {
                    "DEBIAN_FRONTEND=noninteractive apt-get update && DEBIAN_FRONTEND=noninteractive apt-get upgrade -y".to_string()
                } else {
                    format!(
                        "DEBIAN_FRONTEND=noninteractive apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --only-upgrade {}",
                        list
                    )
                }
            }
            PkgMgr::Pacman => {
                if list.is_empty() {
                    "pacman -Syu --noconfirm".to_string()
                } else {
                    format!("pacman -S --noconfirm {}", list)
                }
            }
            PkgMgr::Dnf => {
                if list.is_empty() {
                    "dnf upgrade -y".to_string()
                } else {
                    format!("dnf upgrade -y {}", list)
                }
            }
            PkgMgr::Apk => {
                if list.is_empty() {
                    "apk upgrade".to_string()
                } else {
                    format!("apk add --upgrade {}", list)
                }
            }
        };
        send_msg(&tx, &pipe, WorkerMsg::Log(format!("==> Upgrade: {}", if list.is_empty() { "all" } else { &list })));
        let res = run_streaming_shell(&cmd, &tx, &pipe);
        match res {
            Ok(()) => {
                let summary = "System packages upgraded cleanly".to_string();
                send_desktop_toast("Updates Complete", &summary);
                send_msg(
                    &tx,
                    &pipe,
                    WorkerMsg::Done {
                        ok: true,
                        summary,
                    },
                );
            }
            Err(e) => {
                let summary = format!("Upgrade failed: {}", e);
                send_desktop_toast("Upgrade Error", &summary);
                send_msg(
                    &tx,
                    &pipe,
                    WorkerMsg::Done {
                        ok: false,
                        summary,
                    },
                );
            }
        }
    });
}

pub fn launch_app(app: &StoreApp) {
    let needs_sandbox_flag = !app.desktop_fix.is_empty();
    let launch_cmd = if needs_sandbox_flag {
        format!("{} --no-sandbox --disable-dev-shm-usage", app.launch)
    } else {
        app.launch.clone()
    };

    let full_cmd = if app.terminal {
        let term = if Path::new("/usr/local/bin/rustx-terminal").is_file() {
            "/usr/local/bin/rustx-terminal"
        } else {
            "rustx-terminal"
        };
        format!("{} -e bash -lc '{}'", term, launch_cmd.replace('\'', "'\\''"))
    } else {
        launch_cmd
    };

    let _ = Command::new("sh")
        .arg("-c")
        .arg(format!("nohup {} >/dev/null 2>&1 &", full_cmd))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}
