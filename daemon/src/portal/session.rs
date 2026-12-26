use super::{auth, config::App};
use anyhow::{anyhow, bail, Context, Result};
use std::{
    collections::HashSet,
    fs,
    net::{SocketAddr, TcpListener},
    os::{
        fd::{AsFd, AsRawFd, OwnedFd},
        unix::fs::DirBuilderExt,
    },
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
};

// rustx-shell and the session runner both report kiosk crash-loop exhaustion.
pub(super) const KIOSK_CRASH_LOOP: i32 = 75;

pub(super) struct Session {
    child: Child,
    sid: i32,
    dir: PathBuf,
    stopped: bool,
    leader_reaped: bool,
    pub addr: SocketAddr,
    pub secret: String,
    pub started: Instant,
    activity: Arc<Mutex<Activity>>,
}

struct Activity {
    clients: usize,
    connections: usize,
    last_use: Instant,
}

pub(super) struct Client {
    activity: Arc<Mutex<Activity>>,
    video: bool,
}

impl Client {
    fn new(activity: &Arc<Mutex<Activity>>, video: bool) -> Self {
        let mut counts = activity.lock().unwrap();
        counts.connections += 1;
        counts.clients += usize::from(video);
        Self {
            activity: activity.clone(),
            video,
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let mut activity = self.activity.lock().unwrap();
        activity.connections -= 1;
        activity.clients -= usize::from(self.video);
        activity.last_use = Instant::now();
    }
}

impl Session {
    pub fn start(app: &App, resolution: &str) -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let secret = auth::random_token()?;
        // Unix socket paths (D-Bus, PulseAudio) must fit in sockaddr_un.
        let dir = std::env::temp_dir().join(format!("rustx-{}", &auth::random_token()?[..24]));
        let mut command = Command::new(std::env::current_exe()?);
        let app_json = serde_json::to_string(app)?;
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        command
            .arg("--session")
            .env("RUSTX_SESSION_APP", app_json)
            .env("RUSTX_SESSION_DIR", &dir)
            .env("RUSTX_SESSION_RESOLUTION", resolution)
            .env("RUSTX_WORKER_SECRET", &secret)
            .stdin(Stdio::from(OwnedFd::from(listener)))
            .kill_on_drop(true);
        // All normal descendants, including the kiosk app's separate process group,
        // share this session ID. Signal the full session on teardown.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                let _ = fs::remove_dir(&dir);
                return Err(error).context("Launch session runner");
            }
        };
        let Some(raw_id) = child.id() else {
            let _ = child.start_kill();
            let _ = child.try_wait();
            let _ = fs::remove_dir(&dir);
            bail!("Spawned session runner did not expose a PID");
        };
        let sid = match i32::try_from(raw_id) {
            Ok(sid) => sid,
            Err(error) => {
                let _ = child.start_kill();
                let _ = child.try_wait();
                let _ = fs::remove_dir(&dir);
                return Err(error).context("Session runner PID out of range");
            }
        };
        let now = Instant::now();
        Ok(Self {
            sid,
            child,
            dir,
            stopped: false,
            leader_reaped: false,
            addr,
            secret,
            started: now,
            activity: Arc::new(Mutex::new(Activity {
                clients: 0,
                connections: 0,
                last_use: now,
            })),
        })
    }

    pub fn ready_path(&self) -> PathBuf {
        self.dir.join("ready")
    }

    #[cfg(test)]
    pub fn ready(&self) -> bool {
        self.ready_path().is_file()
    }

    pub fn exit_code(&mut self) -> Option<i32> {
        match self.child.try_wait() {
            Ok(None) => None,
            Ok(Some(status)) => {
                self.leader_reaped = true;
                Some(status.code().unwrap_or(1))
            }
            Err(_) => Some(1),
        }
    }

    pub fn touch(&self) {
        self.activity.lock().unwrap().last_use = Instant::now();
    }

    pub fn client(&self, video: bool) -> Client {
        Client::new(&self.activity, video)
    }

    pub fn idle(&self, limit: Duration) -> bool {
        let activity = self.activity.lock().unwrap();
        activity.connections == 0 && activity.last_use.elapsed() >= limit
    }

    pub fn clients(&self) -> usize {
        self.activity.lock().unwrap().clients
    }

    pub fn session_id(&self) -> i32 {
        self.sid
    }

    pub async fn stop(mut self) {
        if self.stopped {
            return;
        }
        // Keep the session leader unreaped while signaling so the kernel cannot
        // recycle self.sid before SIGTERM/SIGKILL finishes.
        if !self.leader_reaped || processes().any(|process| process.sid == self.sid && process.live)
        {
            signal_session(self.sid, libc::SIGTERM);
            let deadline = Instant::now() + Duration::from_millis(500);
            while Instant::now() < deadline
                && processes().any(|process| process.sid == self.sid && process.live)
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            if processes().any(|process| process.sid == self.sid && process.live) {
                signal_session(self.sid, libc::SIGKILL);
            }
        }
        // The runner still belongs to us even if /proc is restricted. Don't
        // leave a restart pending forever if group discovery missed it.
        if !self.leader_reaped {
            let _ = self.child.start_kill();
            if tokio::time::timeout(Duration::from_secs(1), self.child.wait())
                .await
                .is_ok()
            {
                self.leader_reaped = true;
            } else {
                tracing::warn!("Timed out waiting for session runner {}", self.sid);
            }
        }
        // Give the kernel time to close the X server's listening socket.
        let deadline = Instant::now() + Duration::from_millis(300);
        while Instant::now() < deadline
            && processes().any(|process| process.sid == self.sid && process.live)
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // Tokio has already waited on the runner. Only reap adopted descendants
        // from this session, never children owned by another runner.
        for process in processes().filter(|process| process.sid == self.sid && !process.live) {
            unsafe { libc::waitpid(process.pid, std::ptr::null_mut(), libc::WNOHANG) };
        }
        self.stopped = true;
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if !self.stopped && !self.leader_reaped {
            signal_session(self.sid, libc::SIGKILL);
        }
        clean_display(&self.dir);
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub(super) struct Process {
    pub sid: i32,
    pub rss: u64,
    pid: i32,
    group: i32,
    live: bool,
}

pub(super) fn processes() -> impl Iterator<Item = Process> {
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(0) as u64;
    fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(move |entry| {
            let pid = entry.file_name().to_str()?.parse().ok()?;
            // A process name may contain ')' or arbitrary non-UTF-8 bytes.
            let stat = fs::read(entry.path().join("stat")).ok()?;
            let end = stat.iter().rposition(|&byte| byte == b')')?;
            let fields = std::str::from_utf8(&stat[end + 1..]).ok()?;
            let mut fields = fields.split_whitespace();
            let live = fields.next()? != "Z";
            let group = fields.nth(1)?.parse().ok()?;
            let sid = fields.next()?.parse().ok()?;
            let rss = fields
                .nth(17)?
                .parse::<u64>()
                .ok()?
                .saturating_mul(page_size);
            Some(Process {
                sid,
                rss,
                pid,
                group,
                live,
            })
        })
}

fn signal_session(sid: i32, signal: i32) {
    let groups: HashSet<_> = processes()
        .filter(|process| process.sid == sid && process.live && process.group > 1)
        .map(|process| process.group)
        .collect();
    for group in groups {
        unsafe { libc::kill(-group, signal) };
    }
}

fn clean_display(dir: &Path) {
    let Some((display, pid)) = fs::read_to_string(dir.join("x-display"))
        .ok()
        .and_then(|record| {
            let (display, pid) = record.split_once(' ')?;
            Some((display.parse::<u32>().ok()?, pid.parse::<i32>().ok()?))
        })
    else {
        return;
    };
    if unsafe { libc::kill(pid, 0) } == -1
        || processes().any(|process| process.pid == pid && !process.live)
    {
        clean_x_socket(display, pid);
    }
}

fn clean_x_socket(display: u32, pid: i32) {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;

    let lock = format!("/tmp/.X{display}-lock");
    let Ok(file) = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&lock)
    else {
        return;
    };
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return;
    }
    let mut owner = String::new();
    if file.take(64).read_to_string(&mut owner).is_err() || owner.trim().parse() != Ok(pid) {
        return;
    }
    for path in [format!("/tmp/.X11-unix/X{display}"), lock] {
        if let Err(err) = fs::remove_file(&path) {
            if err.kind() != std::io::ErrorKind::NotFound {
                tracing::debug!("Could not remove {path}: {err}");
            }
        }
    }
}

pub(crate) fn inherited_listener() -> Result<TcpListener> {
    let fd = std::io::stdin().as_fd().try_clone_to_owned()?;
    let listener = TcpListener::from(fd);
    let addr = listener.local_addr()?;
    if !addr.ip().is_loopback() {
        bail!("Internal stream listener must bind to loopback");
    }
    // Keep only the CLOEXEC duplicate. Helpers must never inherit a listening
    // socket as stdin or keep the worker port open after shutdown.
    let null = fs::File::open("/dev/null")?;
    if unsafe { libc::dup2(null.as_raw_fd(), libc::STDIN_FILENO) } == -1 {
        return Err(std::io::Error::last_os_error().into());
    }
    listener.set_nonblocking(true)?;
    Ok(listener)
}

fn write_xauthority(path: &Path) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    // FamilyWild, empty address/display, MIT-MAGIC-COOKIE-1, 16 random bytes.
    let mut record = vec![255, 255, 0, 0, 0, 0, 0, 18];
    record.extend_from_slice(b"MIT-MAGIC-COOKIE-1");
    record.extend_from_slice(&[0, 16]);
    record.extend_from_slice(&auth::random_bytes::<16>()?);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(&record)?;
    file.sync_all()?;
    Ok(())
}

async fn start_x(dir: &Path, resolution: &str, dummy: bool) -> Result<(Child, String)> {
    let mut command = if dummy {
        let mut command = Command::new("Xorg");
        command.args(["-config", "xorg-rustx-dummy.conf", "-logfile"]);
        command.arg(dir.join("Xorg.log"));
        command
    } else {
        let mut command = Command::new("Xvfb");
        command.args(["-screen", "0", &format!("{resolution}x24")]);
        command
    };
    let mut child = command
        .args(["-displayfd", "1", "-nolisten", "tcp", "-noreset", "-auth"])
        .arg(dir.join("Xauthority"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let pid = match child.id().and_then(|id| i32::try_from(id).ok()) {
        Some(pid) => pid,
        None => {
            let _ = child.kill().await;
            bail!("X server did not expose a valid PID");
        }
    };
    let stdout = match child.stdout.take() {
        Some(stdout) => stdout,
        None => {
            let _ = child.kill().await;
            bail!("Missing X server stdout");
        }
    };
    let mut output = BufReader::new(stdout);
    let mut line = String::new();
    let display =
        match tokio::time::timeout(Duration::from_secs(5), output.read_line(&mut line)).await {
            Ok(Ok(_)) => line.trim().parse::<u32>().ok(),
            _ => None,
        };
    let Some(display) = display else {
        let _ = child.kill().await;
        for entry in fs::read_dir("/tmp").into_iter().flatten().flatten() {
            if let Some(display) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_prefix(".X")?.strip_suffix("-lock")?.parse().ok())
            {
                clean_x_socket(display, pid);
            }
        }
        bail!("X server did not report a display");
    };
    fs::write(dir.join("x-display"), format!("{display} {pid}"))?;
    Ok((child, format!(":{display}")))
}

pub(crate) async fn run_session(secret: String) -> Result<i32> {
    let listener = inherited_listener()?;
    let app: App = serde_json::from_str(&std::env::var("RUSTX_SESSION_APP")?)?;
    std::env::remove_var("RUSTX_SESSION_APP");
    let dir =
        PathBuf::from(std::env::var_os("RUSTX_SESSION_DIR").context("Missing session directory")?);
    let resolution = std::env::var("RUSTX_SESSION_RESOLUTION")?;
    let xauthority = dir.join("Xauthority");
    write_xauthority(&xauthority)?;
    let dummy = Path::new("/etc/X11/xorg-rustx-dummy.conf").is_file();
    let mut using_dummy = false;
    let (mut x, display) = if dummy {
        match start_x(&dir, &resolution, true).await {
            Ok(server) => {
                using_dummy = true;
                server
            }
            Err(error) => {
                tracing::warn!("Dummy Xorg unavailable: {error:#}; trying Xvfb");
                start_x(&dir, &resolution, false).await?
            }
        }
    } else {
        start_x(&dir, &resolution, false).await?
    };
    std::env::set_var("DISPLAY", &display);
    std::env::set_var("XAUTHORITY", &xauthority);
    std::env::set_var("XDG_SESSION_TYPE", "x11");
    std::env::set_var("XDG_CURRENT_DESKTOP", "rustx-shell");
    if using_dummy {
        if let Some((width, height)) = resolution
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        {
            let _ = rustx_common::xrandr::apply_mode(Some(&display), width, height);
        }
    }
    let mut xset = Command::new("xset");
    let _ = xset
        .args(["s", "off", "-dpms", "s", "noblank"])
        .stderr(Stdio::null())
        .status()
        .await;

    let bus = format!("unix:path={}/bus", dir.display());
    let mut helpers = tokio::task::JoinSet::new();
    let dbus = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--address", &bus])
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .spawn();
    monitor_helper(&mut helpers, "D-Bus", dbus);
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus);
    let fifo = dir.join("audio.fifo");
    let fifo_name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes())?;
    if unsafe { libc::mkfifo(fifo_name.as_ptr(), 0o600) } == -1 {
        return Err(std::io::Error::last_os_error()).context("Create session audio FIFO");
    }
    let pulse = format!("unix:{}/pulse", dir.display());
    let audio = Command::new("pulseaudio")
        .args(["--daemonize=no", "--exit-idle-time=-1", "--use-pid-file=no", "-n", "-L"])
        .arg(format!("module-native-protocol-unix socket={}/pulse", dir.display()))
        .arg("-L")
        .arg(format!("module-pipe-sink sink_name=rustx_sink file={} rate=48000 channels=2 format=s16le use_system_clock_for_timing=yes", fifo.display()))
        .env("PULSE_RUNTIME_PATH", &dir)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .spawn();
    monitor_helper(&mut helpers, "PulseAudio", audio);

    let exe = std::env::current_exe()?;
    let shell = std::env::var_os("RUSTX_SHELL")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let sibling = exe.with_file_name("rustx-shell");
            if sibling.is_file() {
                sibling
            } else {
                PathBuf::from("rustx-shell")
            }
        });
    let mut wm = Command::new(shell);
    wm.envs(&app.env)
        .env("DISPLAY", &display)
        .env("XAUTHORITY", &xauthority)
        .env("DBUS_SESSION_BUS_ADDRESS", &bus)
        .env("PULSE_SERVER", pulse)
        .env("PULSE_SINK", "rustx_sink")
        .env_remove("RUSTX_WORKER_SECRET")
        .env_remove("RUSTX_SESSION_APP")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    if !app.is_desktop() {
        wm.args(["--kiosk", "--exec", &app.command]);
        if app.auto_restart {
            wm.arg("--keep-alive");
        }
    }
    let mut wm = wm.spawn().context("Start rustx-shell")?;
    let mut worker = Command::new(exe);
    worker
        .arg("--stream")
        .env("RUSTX_WORKER_SECRET", secret)
        .env("RUSTX_AUDIO_FIFO", fifo)
        .env("RUSTX_READY_FILE", dir.join("ready"))
        .env_remove("RUSTX_KIOSK")
        .stdin(Stdio::from(OwnedFd::from(listener)))
        .kill_on_drop(true);
    if !app.is_desktop() {
        worker.env("RUSTX_KIOSK", "1");
    }
    let mut worker = worker.spawn().context("Start stream worker")?;
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        biased;
        _ = terminate.recv() => {
            let _ = tokio::time::timeout(Duration::from_millis(350), async {
                tokio::join!(x.wait(), wm.wait(), worker.wait())
            }).await;
            Ok(0)
        }
        result = x.wait() => Err(anyhow!("X server exited: {}", result?)),
        result = wm.wait() => match result?.code() {
            Some(0) => Ok(0),
            Some(KIOSK_CRASH_LOOP) if !app.is_desktop() => Ok(KIOSK_CRASH_LOOP),
            _ => bail!("rustx-shell exited unsuccessfully"),
        },
        result = worker.wait() => Err(anyhow!("Stream worker exited: {}", result?)),
    }
}

fn monitor_helper(
    helpers: &mut tokio::task::JoinSet<()>,
    name: &'static str,
    child: std::io::Result<Child>,
) {
    match child {
        Ok(mut child) => {
            helpers.spawn(async move {
                let status = child.wait().await;
                if !status.is_ok_and(|status| status.success()) {
                    tracing::warn!("{name} exited unsuccessfully");
                }
            });
        }
        Err(err) => tracing::warn!("Could not start {name}: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_keeps_session_active_without_double_counting_viewers() {
        let activity = Arc::new(Mutex::new(Activity {
            clients: 0,
            connections: 0,
            last_use: Instant::now(),
        }));
        let video = Client::new(&activity, true);
        let audio = Client::new(&activity, false);
        assert_eq!(activity.lock().unwrap().clients, 1);
        drop(video);
        assert_eq!(activity.lock().unwrap().connections, 1);
        drop(audio);
        assert_eq!(activity.lock().unwrap().connections, 0);
    }

    #[test]
    fn write_xauthority_uses_0600_mode_and_cookie_record() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "rustx-xauth-test-{}",
            auth::random_token().unwrap()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Xauthority");
        write_xauthority(&path).unwrap();
        let meta = fs::metadata(&path).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(meta.len(), 44);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clean_x_socket_ignores_missing_files() {
        clean_x_socket(999_999, 123_456);
    }
}
