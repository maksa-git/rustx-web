mod io;
use crate::charts::{sample, History};
pub use io::{Device, Kind};
use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::fs;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Default)]
pub struct CpuTimes {
    pub total: u64,
    pub idle: u64,
    // Parsed from /proc/stat fields 9 and 10 (already included in user/nice on Linux).
    #[allow(dead_code)]
    pub guest: u64,
    #[allow(dead_code)]
    pub guest_nice: u64,
}

#[derive(Clone, Default)]
pub struct MemStats {
    pub total_kb: u64,
    pub avail_kb: u64,
    pub cached_kb: u64,
    pub buffers_kb: u64,
    pub swap_total_kb: u64,
    pub swap_free_kb: u64,
    pub free_kb: Option<u64>,
    pub shared_kb: Option<u64>,
    pub slab_kb: Option<u64>,
    pub has_available: bool,
    pub has_cache: bool,
    pub has_buffers: bool,
    pub has_swap_free: bool,
}

impl MemStats {
    pub fn used_kb(&self) -> u64 {
        self.total_kb.saturating_sub(self.avail_kb)
    }

    pub fn used_pct(&self) -> f32 {
        if self.total_kb == 0 {
            0.0
        } else {
            (self.used_kb() as f32 * 100.0) / self.total_kb as f32
        }
    }

    pub fn swap_used_kb(&self) -> u64 {
        self.swap_total_kb.saturating_sub(self.swap_free_kb)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProcSort {
    Cpu,
    Mem,
    Pid,
    Name,
    User,
    State,
}

#[derive(Clone)]
pub struct ProcEntry {
    pub pid: i32,
    pub ppid: i32,
    pub user: String,
    pub name: String,
    pub cmdline: std::sync::Arc<str>,
    pub state: char,
    pub cpu_pct: f32,
    pub rss_kb: u64,
    pub threads: u32,
    pub start: u64,
    pub sampled_cpu: bool,
    pub has_rss: bool,
}

impl ProcEntry {
    pub fn can_signal(&self) -> bool {
        self.pid > 1 && self.pid != std::process::id() as i32
    }

    pub fn is_current(&self) -> bool {
        fs::read(format!("/proc/{}/stat", self.pid))
            .ok()
            .and_then(|raw| process_start(&String::from_utf8_lossy(&raw)))
            == Some(self.start)
    }
}

// Keep process snapshots small and avoid echoing common credential options
// into search results or the details dialog. Treat argv as arbitrary bytes.
const CMDLINE_LIMIT: usize = 4096;

fn command_preview(input: impl Read) -> std::io::Result<String> {
    let mut bytes = Vec::new();
    input
        .take(CMDLINE_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    let truncated = bytes.len() > CMDLINE_LIMIT;
    bytes.truncate(CMDLINE_LIMIT);
    let mut text = String::new();
    let mut redact_next = false;
    for arg in String::from_utf8_lossy(&bytes)
        .trim_end_matches('\0')
        .split('\0')
    {
        if !text.is_empty() {
            text.push(' ');
        }
        if redact_next {
            text.push_str("[hidden]");
            redact_next = false;
            continue;
        }
        let (key, value) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        let option = key
            .trim_start_matches('-')
            .to_ascii_lowercase()
            .replace('_', "-");
        let sensitive = if key == "-p" {
            true
        } else if key.starts_with('-') || value.is_some() {
            matches!(
                option.as_str(),
                "password"
                    | "passwd"
                    | "db-password"
                    | "auth-password"
                    | "token"
                    | "access-token"
                    | "github-token"
                    | "api-key"
                    | "secret"
                    | "client-secret"
                    | "authorization"
            ) || option.ends_with("-password")
                || option.ends_with("-passwd")
                || option.ends_with("-token")
                || option.ends_with("-secret")
                || option.ends_with("-api-key")
        } else {
            false
        };
        if sensitive {
            text.push_str(key);
            if value.is_some() {
                text.push_str("=[hidden]");
            } else {
                redact_next = true;
            }
        } else {
            text.extend(arg.chars().map(|c| if c.is_control() { ' ' } else { c }));
        }
    }
    if truncated {
        text.push('…');
    }
    Ok(text)
}

#[derive(Clone)]
pub struct MountInfo {
    pub device: String,
    pub mount: String,
    pub fstype: String,
    pub total_bytes: u64,
    pub avail_bytes: u64,
}

#[derive(Clone)]
pub struct SystemSummary {
    pub hostname: String,
    pub os_name: String,
    pub kernel: String,
    pub cpu_model: String,
    pub uptime_secs: Option<f64>,
    pub load_avg: String,
    pub cache: Option<String>,
    pub environment: Option<String>,
}

pub fn parse_proc_stat_line(line: &str) -> Option<(String, CpuTimes)> {
    let mut parts = line.split_whitespace();
    let label = parts.next()?;
    if !label.starts_with("cpu") {
        return None;
    }
    let vals = parts
        .take(10)
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    if vals.len() < 4 {
        return None;
    }
    // Linux /proc/stat already accounts for guest in user (vals[0]) and guest_nice in nice (vals[1]);
    // parse fields 9 and 10 into CpuTimes without double-counting them in total.
    let total = vals
        .iter()
        .take(8)
        .try_fold(0u64, |sum, v| sum.checked_add(*v))?;
    let idle = vals[3].saturating_add(vals.get(4).copied().unwrap_or(0));
    let guest = vals.get(8).copied().unwrap_or(0);
    let guest_nice = vals.get(9).copied().unwrap_or(0);
    Some((
        label.to_string(),
        CpuTimes {
            total,
            idle,
            guest,
            guest_nice,
        },
    ))
}

pub fn parse_meminfo(raw: &str) -> MemStats {
    let mut m = MemStats::default();
    for line in raw.lines() {
        let Some(val) = line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u64>().ok())
        else {
            continue;
        };
        if line.starts_with("MemTotal:") {
            m.total_kb = val;
        } else if line.starts_with("MemAvailable:") {
            m.avail_kb = val;
            m.has_available = true;
        } else if line.starts_with("Cached:") {
            m.cached_kb = val;
            m.has_cache = true;
        } else if line.starts_with("Buffers:") {
            m.buffers_kb = val;
            m.has_buffers = true;
        } else if line.starts_with("SwapTotal:") {
            m.swap_total_kb = val;
        } else if line.starts_with("SwapFree:") {
            m.swap_free_kb = val;
            m.has_swap_free = true;
        } else if line.starts_with("MemFree:") {
            m.free_kb = Some(val);
        } else if line.starts_with("Shmem:") {
            m.shared_kb = Some(val);
        } else if line.starts_with("Slab:") {
            m.slab_kb = Some(val);
        }
    }
    if !m.has_available && m.has_cache && m.has_buffers {
        if let Some(free) = m.free_kb {
            m.avail_kb = free
                .saturating_add(m.cached_kb)
                .saturating_add(m.buffers_kb)
                .min(m.total_kb);
            m.has_available = true;
        }
    }
    m
}

pub fn parse_pid_stat(raw: &str) -> Option<(String, char, i32, u64)> {
    let lparen = raw.find('(')?;
    let rparen = raw.rfind(')')?;
    if rparen <= lparen {
        return None;
    }
    let name = raw[lparen + 1..rparen].to_string();
    let rest = raw.get(rparen + 1..)?.trim();
    let cols: Vec<&str> = rest.split_whitespace().collect();
    if cols.len() < 15 {
        return None;
    }
    let state = cols[0].chars().next()?;
    let ppid = cols[1].parse::<i32>().ok()?;
    let utime = cols[11].parse::<u64>().ok()?;
    let stime = cols[12].parse::<u64>().ok()?;
    Some((name, state, ppid, utime.saturating_add(stime)))
}

fn read_uid_map() -> HashMap<u32, String> {
    let mut map = HashMap::new();
    let Ok(raw) = fs::read_to_string("/etc/passwd") else {
        return map;
    };
    for line in raw.lines() {
        let cols: Vec<&str> = line.split(':').collect();
        if cols.len() >= 3 {
            if let Ok(uid) = cols[2].parse::<u32>() {
                map.insert(uid, cols[0].to_string());
            }
        }
    }
    map
}

fn is_whole_block_dev(name: &str) -> bool {
    if name.starts_with("loop") || name.starts_with("ram") || name.starts_with("zram") {
        return false;
    }
    if ["nvme", "mmcblk", "md"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
    {
        return !name.rsplit_once('p').is_some_and(|(_, suffix)| {
            !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit())
        });
    }
    if name.starts_with("sd") || name.starts_with("vd") || name.starts_with("xvd") {
        return !name.ends_with(|c: char| c.is_ascii_digit());
    }
    true
}

fn unescape_mount(value: &str) -> String {
    value
        .replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

pub fn read_mounts() -> Vec<MountInfo> {
    let Ok(raw) = fs::read_to_string("/proc/mounts") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for line in raw.lines() {
        let mut cols = line.split_whitespace();
        let (Some(dev), Some(mp), Some(fstype)) = (cols.next(), cols.next(), cols.next()) else {
            continue;
        };
        if matches!(
            fstype,
            "proc"
                | "sysfs"
                | "devpts"
                | "cgroup"
                | "cgroup2"
                | "pstore"
                | "securityfs"
                | "debugfs"
                | "tracefs"
                | "fusectl"
                | "mqueue"
                | "hugetlbfs"
                | "autofs"
                | "efivarfs"
        ) {
            continue;
        }
        if !seen.insert(mp.to_string()) {
            continue;
        }
        let mount = unescape_mount(mp);
        let Ok(cpath) = CString::new(Path::new(&mount).as_os_str().as_bytes()) else {
            continue;
        };
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(cpath.as_ptr(), &mut st) } != 0 {
            continue;
        }
        let fr = st.f_frsize;
        let total = st.f_blocks.saturating_mul(fr);
        if total == 0 {
            continue;
        }
        let avail = st.f_bavail.saturating_mul(fr);
        out.push(MountInfo {
            device: unescape_mount(dev),
            mount,
            fstype: fstype.to_string(),
            total_bytes: total,
            avail_bytes: avail,
        });
    }
    out
}

fn cpuinfo_field<'a>(raw: &'a str, name: &str) -> Option<&'a str> {
    raw.lines()
        .filter_map(|line| line.split_once(':'))
        .find_map(|(key, value)| {
            (key.trim() == name && !value.trim().is_empty()).then_some(value.trim())
        })
}

fn collect_system_summary(cpuinfo: &str) -> SystemSummary {
    let hostname = io::text("/etc/hostname")
        .or_else(|| io::text("/proc/sys/kernel/hostname"))
        .unwrap_or_default();
    let os_name = io::text("/etc/os-release")
        .and_then(|raw| {
            raw.lines().find_map(|line| {
                line.strip_prefix("PRETTY_NAME=")
                    .map(|s| s.trim_matches(['"', '\'']).to_owned())
            })
        })
        .unwrap_or_default();
    let dmi = io::text("/sys/class/dmi/id/product_name")
        .unwrap_or_default()
        .to_lowercase();
    let environment = if Path::new("/.dockerenv").exists() {
        Some("Docker".into())
    } else if Path::new("/run/.containerenv").exists() {
        Some("Podman".into())
    } else if let Some(container) = io::text("/run/systemd/container").or_else(|| {
        std::env::var("container")
            .ok()
            .filter(|s| !s.trim().is_empty())
    }) {
        Some(if container == "lxc" {
            "LXC".into()
        } else {
            container
        })
    } else if cpuinfo_field(cpuinfo, "flags")
        .is_some_and(|s| s.split_whitespace().any(|f| f == "hypervisor"))
        || ["kvm", "qemu", "vmware", "virtualbox", "virtual machine"]
            .iter()
            .any(|s| dmi.contains(s))
    {
        Some("VM".into())
    } else {
        None
    };
    SystemSummary {
        hostname,
        os_name,
        kernel: io::text("/proc/sys/kernel/osrelease").unwrap_or_default(),
        cpu_model: cpuinfo_field(cpuinfo, "model name")
            .or_else(|| cpuinfo_field(cpuinfo, "Hardware"))
            .unwrap_or_default()
            .into(),
        cache: cpuinfo_field(cpuinfo, "cache size")
            .filter(|s| !s.starts_with("0 "))
            .map(str::to_owned),
        environment,
        uptime_secs: None,
        load_avg: String::new(),
    }
}

fn memory_limit(raw: &str, total_kb: u64) -> Option<u64> {
    raw.trim()
        .parse::<u64>()
        .ok()
        .filter(|&bytes| bytes > 0 && bytes < total_kb.saturating_mul(1024))
}

fn cgroup_limit(total_kb: u64) -> Option<u64> {
    let groups = io::text("/proc/self/cgroup").unwrap_or_default();
    let mut limits = Vec::new();
    for (root, file, controller) in [
        ("/sys/fs/cgroup", "memory.max", ""),
        ("/sys/fs/cgroup/memory", "memory.limit_in_bytes", "memory"),
    ] {
        let path = groups
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(3, ':');
                parts.next()?;
                let controllers = parts.next()?;
                let path = parts.next()?;
                controllers
                    .split(',')
                    .any(|c| c == controller)
                    .then_some(path)
            })
            .next()
            .unwrap_or("/");
        for relative in Path::new(path.trim_start_matches('/')).ancestors() {
            if let Some(limit) = io::text(Path::new(root).join(relative).join(file))
                .and_then(|s| memory_limit(&s, total_kb))
            {
                limits.push(limit);
            }
        }
    }
    limits.into_iter().min()
}

fn temperature() -> Option<f32> {
    let read = |path| {
        io::text(path)
            .and_then(|s| s.parse::<f32>().ok())
            .map(|v| v / 1000.)
            .filter(|v| (-30. ..=150.).contains(v) && *v != 0.)
    };
    for entry in fs::read_dir("/sys/class/thermal")
        .into_iter()
        .flatten()
        .flatten()
    {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with("thermal_zone")
            && io::text(entry.path().join("type")).is_some_and(|s| {
                ["cpu", "pkg", "soc", "x86"]
                    .iter()
                    .any(|t| s.to_lowercase().contains(t))
            })
        {
            if let Some(value) = read(entry.path().join("temp")) {
                return Some(value);
            }
        }
    }
    for entry in fs::read_dir("/sys/class/hwmon")
        .into_iter()
        .flatten()
        .flatten()
    {
        if !io::text(entry.path().join("name")).is_some_and(|s| {
            matches!(
                s.as_str(),
                "coretemp" | "k10temp" | "zenpower" | "cpu_thermal" | "acpitz"
            )
        }) {
            continue;
        }
        for sensor in fs::read_dir(entry.path()).into_iter().flatten().flatten() {
            let name = sensor.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("temp") && name.ends_with("_input") {
                if let Some(value) = read(sensor.path()) {
                    return Some(value);
                }
            }
        }
    }
    None
}

fn process_start(raw: &str) -> Option<u64> {
    raw.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()
}

pub fn send_signal(process: &ProcEntry, sig: i32) -> Result<(), String> {
    if !process.can_signal() {
        return Err("Cannot signal the system or Monitor itself".to_string());
    }
    let pid = process.pid;
    // Fail closed if the kernel cannot pin the selected process. A plain
    // kill(pid, ...) could reach a replacement after the identity check.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        return Err(format!(
            "Cannot open PID {pid}: {}",
            std::io::Error::last_os_error()
        ));
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    if !process.is_current() {
        return Err(format!("PID {pid} has exited or changed"));
    }
    let rc = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd.as_raw_fd(),
            sig,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(format!(
            "Signal failed: {}",
            std::io::Error::last_os_error()
        ))
    }
}

#[derive(Clone)]
pub struct CoreUsage {
    pub id: u32,
    pub history: History,
    times: CpuTimes,
}

const UID_MAP_REFRESH: Duration = Duration::from_secs(60);

struct SampleSnapshot {
    cpu_pct: f32,
    cores: Vec<CoreUsage>,
    mem: MemStats,
    devices: Vec<Device>,
    ips: HashMap<String, Vec<std::net::IpAddr>>,
    cpu_ghz: Option<f32>,
    temp_c: Option<f32>,
    event_rates: [Option<f64>; 2],
    memory_limit: Option<u64>,
    procs: Vec<ProcEntry>,
    summary: SystemSummary,
    cpu_hist: History,
    mem_hist: History,
}

struct Collector {
    prev_total_cpu: Option<CpuTimes>,
    prev_proc_jiffies: HashMap<i32, (u64, u64)>,
    prev_events: [Option<u64>; 2],
    last_sample_at: Instant,
    uid_map: HashMap<u32, String>,
    uid_map_refreshed_at: Instant,
    cpu_pct: f32,
    cores: Vec<CoreUsage>,
    mem: MemStats,
    devices: Vec<Device>,
    ips: HashMap<String, Vec<std::net::IpAddr>>,
    cpu_ghz: Option<f32>,
    temp_c: Option<f32>,
    event_rates: [Option<f64>; 2],
    memory_limit: Option<u64>,
    cpuinfo_frequency: Option<f32>,
    summary: SystemSummary,
    cpu_hist: History,
    mem_hist: History,
}

impl Collector {
    fn new() -> Self {
        let cpuinfo = io::text("/proc/cpuinfo").unwrap_or_default();
        let now = Instant::now();
        Self {
            prev_total_cpu: None,
            prev_proc_jiffies: HashMap::new(),
            prev_events: [None; 2],
            last_sample_at: now,
            uid_map: read_uid_map(),
            uid_map_refreshed_at: now,
            cpu_pct: 0.0,
            cores: Vec::new(),
            mem: MemStats::default(),
            devices: Vec::new(),
            ips: HashMap::new(),
            cpu_ghz: None,
            temp_c: None,
            event_rates: [None; 2],
            memory_limit: None,
            cpuinfo_frequency: cpuinfo_field(&cpuinfo, "cpu MHz")
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|v| v.is_finite() && *v > 0.)
                .map(|v| v / 1000.),
            summary: collect_system_summary(&cpuinfo),
            cpu_hist: History::new(),
            mem_hist: History::new(),
        }
    }

    fn sample(&mut self, mounts: &[MountInfo]) -> SampleSnapshot {
        let now = Instant::now();
        let dt = now
            .duration_since(self.last_sample_at)
            .as_secs_f64()
            .max(0.001);
        self.last_sample_at = now;

        if now.duration_since(self.uid_map_refreshed_at) >= UID_MAP_REFRESH {
            self.uid_map = read_uid_map();
            self.uid_map_refreshed_at = now;
        }

        let mut total_delta = 0u64;
        let mut host_cores = 0;
        if let Ok(stat_raw) = fs::read_to_string("/proc/stat") {
            for (i, prefix) in ["ctxt ", "intr "].into_iter().enumerate() {
                let current = stat_raw.lines().find_map(|line| {
                    line.strip_prefix(prefix)?
                        .split_whitespace()
                        .next()?
                        .parse::<u64>()
                        .ok()
                });
                self.event_rates[i] = current
                    .zip(self.prev_events[i])
                    .and_then(|(new, old)| new.checked_sub(old))
                    .map(|delta| delta as f64 / dt);
                self.prev_events[i] = current;
            }
            let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
            let allowed = status
                .lines()
                .find_map(|line| line.strip_prefix("Cpus_allowed_list:"));
            let ranges: Vec<_> = allowed
                .unwrap_or_default()
                .trim()
                .split(',')
                .filter_map(|range| {
                    let (first, last) = range.split_once('-').unwrap_or((range, range));
                    Some(first.parse::<u32>().ok()?..=last.parse::<u32>().ok()?)
                })
                .collect();
            let mut previous: HashMap<_, _> =
                self.cores.drain(..).map(|core| (core.id, core)).collect();
            let mut next_cores = Vec::new();
            let mut allowed_total = 0;
            let mut allowed_busy = 0;
            let mut aggregate_pct = None;
            for line in stat_raw.lines() {
                let Some((lbl, ct)) = parse_proc_stat_line(line) else {
                    continue;
                };
                if lbl == "cpu" {
                    if let Some(prev) = self.prev_total_cpu {
                        let td = ct.total.saturating_sub(prev.total);
                        let id = ct.idle.saturating_sub(prev.idle);
                        if td > 0 {
                            aggregate_pct = Some(td.saturating_sub(id) as f32 * 100.0 / td as f32);
                            total_delta = td;
                        }
                    }
                    self.prev_total_cpu = Some(ct);
                } else if let Ok(id) = lbl[3..].parse::<u32>() {
                    host_cores += 1;
                    if !ranges.is_empty() && !ranges.iter().any(|range| range.contains(&id)) {
                        continue;
                    }
                    let mut core = previous.remove(&id).unwrap_or_else(|| CoreUsage {
                        id,
                        history: History::new(),
                        times: ct,
                    });
                    let total = ct.total.saturating_sub(core.times.total);
                    let idle = ct.idle.saturating_sub(core.times.idle);
                    if total > 0 {
                        let busy = total.saturating_sub(idle);
                        sample(
                            &mut core.history,
                            now,
                            [busy as f32 * 100.0 / total as f32, 0.],
                        );
                        allowed_total += total;
                        allowed_busy += busy;
                    }
                    core.times = ct;
                    next_cores.push(core);
                }
            }
            self.cores = next_cores;
            let percentage = if !ranges.is_empty() && self.cores.len() < host_cores {
                (allowed_total > 0).then(|| allowed_busy as f32 * 100.0 / allowed_total as f32)
            } else {
                aggregate_pct
            };
            if let Some(pct) = percentage {
                self.cpu_pct = pct;
                sample(&mut self.cpu_hist, now, [pct, 0.]);
            }
        } else {
            self.prev_total_cpu = None;
            self.prev_events = [None; 2];
            self.event_rates = [None; 2];
            self.cores.clear();
        }

        self.mem = fs::read_to_string("/proc/meminfo")
            .map(|raw| parse_meminfo(&raw))
            .unwrap_or_default();
        if self.mem.total_kb > 0 && self.mem.has_available {
            sample(&mut self.mem_hist, now, [self.mem.used_pct(), 0.]);
        }

        let mut next_jiffies = HashMap::new();
        let mut procs = Vec::new();
        let n_cores = host_cores.max(1) as f32;
        if let Ok(rd) = fs::read_dir("/proc") {
            for ent in rd.flatten() {
                let fname = ent.file_name();
                let Some(s) = fname.to_str() else { continue };
                let Ok(pid) = s.parse::<i32>() else { continue };
                let pdir = ent.path();
                let Ok(stat_bytes) = fs::read(pdir.join("stat")) else {
                    continue;
                };
                let stat_raw = String::from_utf8_lossy(&stat_bytes);
                let Some((name, state, ppid, jiff)) = parse_pid_stat(&stat_raw) else {
                    continue;
                };
                let mut rss_kb = 0u64;
                let mut threads = 0u32;
                let mut uid = None;
                let mut has_rss = false;
                let Some(start) = process_start(&stat_raw) else {
                    continue;
                };
                if let Ok(status_raw) = fs::read(pdir.join("status")) {
                    for l in String::from_utf8_lossy(&status_raw).lines() {
                        if l.starts_with("VmRSS:") {
                            if let Some(value) =
                                l.split_whitespace().nth(1).and_then(|v| v.parse().ok())
                            {
                                rss_kb = value;
                                has_rss = true;
                            }
                        } else if l.starts_with("Threads:") {
                            threads = l
                                .split_whitespace()
                                .nth(1)
                                .and_then(|v| v.parse().ok())
                                .unwrap_or(0);
                        } else if l.starts_with("Uid:") {
                            uid = l.split_whitespace().nth(1).and_then(|v| v.parse().ok());
                        }
                    }
                }
                let cmdline = fs::File::open(pdir.join("cmdline"))
                    .and_then(command_preview)
                    .unwrap_or_default()
                    .into();
                let delta = self
                    .prev_proc_jiffies
                    .get(&pid)
                    .filter(|&&(old_start, _)| old_start == start)
                    .and_then(|&(_, old)| jiff.checked_sub(old));
                let sampled_cpu = total_delta > 0 && delta.is_some();
                let cpu_pct = if sampled_cpu {
                    ((delta.unwrap_or_default() as f32 * 100.0) / total_delta as f32) * n_cores
                } else {
                    0.
                };
                next_jiffies.insert(pid, (start, jiff));
                let user = uid
                    .map(|uid| {
                        self.uid_map
                            .get(&uid)
                            .cloned()
                            .unwrap_or_else(|| uid.to_string())
                    })
                    .unwrap_or_default();
                procs.push(ProcEntry {
                    pid,
                    ppid,
                    user,
                    name,
                    cmdline,
                    state,
                    cpu_pct: cpu_pct.clamp(0.0, n_cores * 100.0),
                    rss_kb,
                    threads,
                    start,
                    sampled_cpu,
                    has_rss,
                });
            }
        }
        self.prev_proc_jiffies = next_jiffies;
        self.ips = io::addresses();
        self.devices = io::collect(
            std::mem::take(&mut self.devices),
            mounts,
            &self.ips,
            now,
            dt,
        );
        self.memory_limit = cgroup_limit(self.mem.total_kb);
        self.cpu_ghz = self
            .cores
            .iter()
            .find_map(|core| {
                io::text(format!(
                    "/sys/devices/system/cpu/cpu{}/cpufreq/scaling_cur_freq",
                    core.id
                ))
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|&v| v > 0)
                .map(|v| v as f32 / 1_000_000.)
            })
            .or(self.cpuinfo_frequency);
        self.temp_c = temperature();
        self.summary.uptime_secs = io::text("/proc/uptime")
            .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.);
        self.summary.load_avg = io::text("/proc/loadavg")
            .and_then(|s| {
                let fields: Vec<_> = s.split_whitespace().take(3).collect();
                (fields.len() == 3
                    && fields
                        .iter()
                        .all(|s| s.parse::<f64>().is_ok_and(|v| v.is_finite() && v >= 0.)))
                .then(|| fields.join(" · "))
            })
            .unwrap_or_default();

        SampleSnapshot {
            cpu_pct: self.cpu_pct,
            cores: self.cores.clone(),
            mem: self.mem.clone(),
            devices: self.devices.clone(),
            ips: self.ips.clone(),
            cpu_ghz: self.cpu_ghz,
            temp_c: self.temp_c,
            event_rates: self.event_rates,
            memory_limit: self.memory_limit,
            procs,
            summary: self.summary.clone(),
            cpu_hist: self.cpu_hist.clone(),
            mem_hist: self.mem_hist.clone(),
        }
    }
}

pub struct SysMonitorState {
    sampler_tx: mpsc::SyncSender<()>,
    mount_tx: mpsc::SyncSender<()>,
    latest_snap: std::sync::Arc<std::sync::Mutex<Option<SampleSnapshot>>>,
    latest_mounts: std::sync::Arc<std::sync::Mutex<Vec<MountInfo>>>,

    pub cpu_pct: f32,
    pub cores: Vec<CoreUsage>,
    pub mem: MemStats,
    pub devices: Vec<Device>,
    pub ips: HashMap<String, Vec<std::net::IpAddr>>,
    pub cpu_ghz: Option<f32>,
    pub temp_c: Option<f32>,
    pub event_rates: [Option<f64>; 2],
    pub memory_limit: Option<u64>,
    pub procs: Vec<ProcEntry>,
    pub mounts: Vec<MountInfo>,
    pub summary: SystemSummary,

    pub cpu_hist: History,
    pub mem_hist: History,
}

impl SysMonitorState {
    pub fn new() -> Self {
        let mut collector = Collector::new();
        // Initial snapshot populates CPU/RAM/processes without blocking on statvfs (which can stall
        // on hung NFS/FUSE mounts). Subsequent refreshes run completely off the UI thread.
        let initial = collector.sample(&[]);
        let latest_snap = std::sync::Arc::new(std::sync::Mutex::new(None));
        let latest_mounts = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));

        let (mount_tx, mount_rx) = mpsc::sync_channel::<()>(1);
        let mounts_store = latest_mounts.clone();
        let _ = std::thread::Builder::new()
            .name("sysstat-mounts".into())
            .spawn(move || {
                while mount_rx.recv().is_ok() {
                    let mounts = read_mounts();
                    *mounts_store.lock().unwrap() = mounts;
                }
            });
        let _ = mount_tx.try_send(());

        let (sampler_tx, sampler_rx) = mpsc::sync_channel::<()>(1);
        let snap_store = latest_snap.clone();
        let mounts_read = latest_mounts.clone();
        let _ = std::thread::Builder::new()
            .name("sysstat-poll".into())
            .spawn(move || {
                while sampler_rx.recv().is_ok() {
                    let mounts = mounts_read.lock().unwrap().clone();
                    let snap = collector.sample(&mounts);
                    *snap_store.lock().unwrap() = Some(snap);
                }
            });

        let mut me = Self {
            sampler_tx,
            mount_tx,
            latest_snap,
            latest_mounts,
            cpu_pct: 0.0,
            cores: Vec::new(),
            mem: MemStats::default(),
            devices: Vec::new(),
            ips: HashMap::new(),
            cpu_ghz: None,
            temp_c: None,
            event_rates: [None; 2],
            memory_limit: None,
            procs: Vec::new(),
            mounts: Vec::new(),
            summary: initial.summary.clone(),
            cpu_hist: History::new(),
            mem_hist: History::new(),
        };
        me.apply(initial);
        me
    }

    fn apply(&mut self, snap: SampleSnapshot) {
        self.cpu_pct = snap.cpu_pct;
        self.cores = snap.cores;
        self.mem = snap.mem;
        self.devices = snap.devices;
        self.ips = snap.ips;
        self.cpu_ghz = snap.cpu_ghz;
        self.temp_c = snap.temp_c;
        self.event_rates = snap.event_rates;
        self.memory_limit = snap.memory_limit;
        self.procs = snap.procs;
        self.summary = snap.summary;
        self.cpu_hist = snap.cpu_hist;
        self.mem_hist = snap.mem_hist;
    }

    pub fn refresh(&mut self) {
        if let Ok(guard) = self.latest_mounts.try_lock() {
            if !guard.is_empty() || !self.mounts.is_empty() {
                self.mounts = guard.clone();
            }
        }
        let snap = self.latest_snap.try_lock().ok().and_then(|mut g| g.take());
        if let Some(snap) = snap {
            self.apply(snap);
        }
        // Trigger background workers without blocking the UI thread.
        let _ = self.mount_tx.try_send(());
        let _ = self.sampler_tx.try_send(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_preview_masks_credentials_and_bounds_reads() {
        let raw = b"tool\0--password\0abc\0--api-key=xyz\0AUTH_PASSWORD=q\0-p\0s3cr3t\0--db-password=dbpw\0GITHUB_TOKEN=ghp_123\0more\ntext\0";
        assert_eq!(
            command_preview(&raw[..]).unwrap(),
            "tool --password [hidden] --api-key=[hidden] AUTH_PASSWORD=[hidden] -p [hidden] --db-password=[hidden] GITHUB_TOKEN=[hidden] more text"
        );
        let mut long = std::io::repeat(b'x');
        assert_eq!(
            command_preview(&mut long).unwrap().chars().count(),
            CMDLINE_LIMIT + 1
        );
    }

    #[test]
    fn process_identity_guards_monitor_and_stale_selections() {
        let st = SysMonitorState::new();
        let mut me = st
            .procs
            .iter()
            .find(|p| p.pid == std::process::id() as i32)
            .unwrap()
            .clone();
        assert!(me.is_current());
        assert!(send_signal(&me, 0).is_err());
        me.start = me.start.wrapping_add(1);
        assert!(!me.is_current());
        me.pid = 1;
        assert!(!me.can_signal());
    }

    #[test]
    fn parses_proc_stat_and_comm_with_spaces() {
        let (lbl, ct) = parse_proc_stat_line("cpu  100 20 30 500 50 0 0 0 12 7").unwrap();
        assert_eq!(lbl, "cpu");
        assert_eq!(ct.total, 700);
        assert_eq!(ct.idle, 550);
        assert_eq!(ct.guest, 12);
        assert_eq!(ct.guest_nice, 7);

        let (name, state, ppid, jiff) = parse_pid_stat(
            "123 (Web Content (1)) S 100 123 123 0 -1 4194304 10 0 0 0 42 8 0 0 20 0 4",
        )
        .unwrap();
        assert_eq!(name, "Web Content (1)");
        assert_eq!(state, 'S');
        assert_eq!(ppid, 100);
        assert_eq!(jiff, 50);
    }

    #[test]
    fn parses_meminfo_and_samples_live_system() {
        let mem = parse_meminfo(
            "MemTotal:        2048000 kB\nMemAvailable:    1536000 kB\nSwapTotal: 1024000 kB\nSwapFree: 512000 kB\n",
        );
        assert_eq!(mem.used_kb(), 512_000);
        assert!((mem.used_pct() - 25.0).abs() < 0.01);
        assert_eq!(mem.swap_used_kb(), 512_000);

        let st = SysMonitorState::new();
        assert!(!st.procs.is_empty());
        assert!(st.mem.total_kb > 0);
    }

    #[test]
    fn ignores_unlimited_or_host_sized_cgroup_limits() {
        assert_eq!(memory_limit("524288\n", 1024), Some(524288));
        for invalid in ["max", "-1", "0", "1048576", "9223372036854771712"] {
            assert_eq!(memory_limit(invalid, 1024), None);
        }
    }
}
