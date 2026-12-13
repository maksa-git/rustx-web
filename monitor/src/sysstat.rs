use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Instant;

#[derive(Clone, Copy, Default)]
pub struct CpuTimes {
    pub total: u64,
    pub idle: u64,
}

#[derive(Clone, Default)]
pub struct MemStats {
    pub total_kb: u64,
    pub avail_kb: u64,
    pub cached_kb: u64,
    pub buffers_kb: u64,
    pub swap_total_kb: u64,
    pub swap_free_kb: u64,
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
}

#[derive(Clone)]
pub struct ProcEntry {
    pub pid: i32,
    pub ppid: i32,
    pub user: String,
    pub name: String,
    pub cmdline: String,
    pub state: char,
    pub cpu_pct: f32,
    pub rss_kb: u64,
    pub threads: u32,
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
    pub cores: usize,
    pub uptime_secs: u64,
    pub load_avg: String,
}

pub fn parse_proc_stat_line(line: &str) -> Option<(String, CpuTimes)> {
    let mut parts = line.split_whitespace();
    let label = parts.next()?;
    if !label.starts_with("cpu") {
        return None;
    }
    let vals: Vec<u64> = parts.filter_map(|s| s.parse::<u64>().ok()).collect();
    if vals.len() < 4 {
        return None;
    }
    let total: u64 = vals.iter().sum();
    let idle = vals[3].saturating_add(vals.get(4).copied().unwrap_or(0));
    Some((label.to_string(), CpuTimes { total, idle }))
}

pub fn parse_meminfo(raw: &str) -> MemStats {
    let mut m = MemStats::default();
    for line in raw.lines() {
        let val = line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        if line.starts_with("MemTotal:") {
            m.total_kb = val;
        } else if line.starts_with("MemAvailable:") {
            m.avail_kb = val;
        } else if line.starts_with("Cached:") {
            m.cached_kb = val;
        } else if line.starts_with("Buffers:") {
            m.buffers_kb = val;
        } else if line.starts_with("SwapTotal:") {
            m.swap_total_kb = val;
        } else if line.starts_with("SwapFree:") {
            m.swap_free_kb = val;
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
    let rest = raw[rparen + 2..].trim();
    let cols: Vec<&str> = rest.split_whitespace().collect();
    if cols.len() < 15 {
        return None;
    }
    let state = cols[0].chars().next().unwrap_or('?');
    let ppid = cols[1].parse::<i32>().unwrap_or(0);
    let utime = cols[11].parse::<u64>().unwrap_or(0);
    let stime = cols[12].parse::<u64>().unwrap_or(0);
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

fn read_net_totals() -> (u64, u64) {
    let Ok(raw) = fs::read_to_string("/proc/net/dev") else {
        return (0, 0);
    };
    let mut rx = 0u64;
    let mut tx = 0u64;
    for line in raw.lines().skip(2) {
        let Some((iface, rest)) = line.split_once(':') else {
            continue;
        };
        if iface.trim() == "lo" {
            continue;
        }
        let nums: Vec<u64> = rest
            .split_whitespace()
            .filter_map(|s| s.parse::<u64>().ok())
            .collect();
        if nums.len() >= 9 {
            rx = rx.saturating_add(nums[0]);
            tx = tx.saturating_add(nums[8]);
        }
    }
    (rx, tx)
}

fn is_whole_block_dev(name: &str) -> bool {
    if name.starts_with("loop") || name.starts_with("ram") || name.starts_with("zram") {
        return false;
    }
    if name.starts_with("nvme") {
        return !name.contains('p') || name.rsplit('n').next().is_some_and(|s| !s.contains('p'));
    }
    if name.starts_with("sd") || name.starts_with("vd") || name.starts_with("xvd") {
        return !name.ends_with(|c: char| c.is_ascii_digit());
    }
    true
}

fn read_disk_sectors() -> (u64, u64) {
    let Ok(raw) = fs::read_to_string("/proc/diskstats") else {
        return (0, 0);
    };
    let mut rd = 0u64;
    let mut wr = 0u64;
    for line in raw.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 10 && is_whole_block_dev(cols[2]) {
            rd = rd.saturating_add(cols[5].parse::<u64>().unwrap_or(0));
            wr = wr.saturating_add(cols[9].parse::<u64>().unwrap_or(0));
        }
    }
    (rd, wr)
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
            "proc" | "sysfs" | "devpts" | "cgroup" | "cgroup2" | "pstore" | "securityfs" | "debugfs" | "tracefs" | "fusectl" | "mqueue" | "hugetlbfs" | "autofs" | "efivarfs"
        ) {
            continue;
        }
        if !seen.insert(mp.to_string()) {
            continue;
        }
        let Ok(cpath) = CString::new(Path::new(mp).as_os_str().as_bytes()) else {
            continue;
        };
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(cpath.as_ptr(), &mut st) } != 0 {
            continue;
        }
        let fr = st.f_frsize as u64;
        let total = (st.f_blocks as u64).saturating_mul(fr);
        if total == 0 {
            continue;
        }
        let avail = (st.f_bavail as u64).saturating_mul(fr);
        out.push(MountInfo {
            device: dev.to_string(),
            mount: mp.to_string(),
            fstype: fstype.to_string(),
            total_bytes: total,
            avail_bytes: avail,
        });
    }
    out
}

pub fn collect_system_summary() -> SystemSummary {
    let hostname = fs::read_to_string("/etc/hostname")
        .unwrap_or_else(|_| "rustx".to_string())
        .trim()
        .to_string();
    let mut os_name = "Linux".to_string();
    if let Ok(osr) = fs::read_to_string("/etc/os-release") {
        for line in osr.lines() {
            if let Some(v) = line.strip_prefix("PRETTY_NAME=") {
                os_name = v.trim_matches('"').to_string();
                break;
            }
        }
    }
    let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")
        .unwrap_or_else(|_| "unknown".to_string())
        .trim()
        .to_string();
    let mut cpu_model = "x86_64 Processor".to_string();
    let mut cores = 0usize;
    if let Ok(ci) = fs::read_to_string("/proc/cpuinfo") {
        for line in ci.lines() {
            if line.starts_with("model name") && cpu_model == "x86_64 Processor" {
                if let Some((_, v)) = line.split_once(':') {
                    cpu_model = v.trim().to_string();
                }
            } else if line.starts_with("processor") {
                cores += 1;
            }
        }
    }
    let uptime_secs = fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|n| n.parse::<f64>().ok()))
        .unwrap_or(0.0) as u64;
    let load_avg = fs::read_to_string("/proc/loadavg")
        .ok()
        .map(|s| s.split_whitespace().take(3).collect::<Vec<_>>().join(" · "))
        .unwrap_or_else(|| "0.00 · 0.00 · 0.00".to_string());

    SystemSummary {
        hostname,
        os_name,
        kernel,
        cpu_model,
        cores: cores.max(1),
        uptime_secs,
        load_avg,
    }
}

pub fn send_signal(pid: i32, sig: i32) -> Result<(), String> {
    if pid <= 1 {
        return Err("Refusing to signal system PID <= 1".to_string());
    }
    let rc = unsafe { libc::kill(pid, sig) };
    if rc == 0 {
        Ok(())
    } else {
        Err(format!("Signal failed: {}", std::io::Error::last_os_error()))
    }
}

pub struct CoreUsage {
    pub id: u32,
    pub history: VecDeque<f32>,
    times: CpuTimes,
}

pub struct SysMonitorState {
    prev_total_cpu: CpuTimes,
    prev_net: (u64, u64),
    prev_disk: (u64, u64),
    prev_proc_jiffies: HashMap<i32, u64>,
    last_sample_at: Instant,
    uid_map: HashMap<u32, String>,

    pub cpu_pct: f32,
    pub cores: Vec<CoreUsage>,
    pub mem: MemStats,
    pub net_rx_bps: f64,
    pub net_tx_bps: f64,
    pub disk_read_bps: f64,
    pub disk_write_bps: f64,
    pub procs: Vec<ProcEntry>,
    pub mounts: Vec<MountInfo>,
    pub summary: SystemSummary,

    pub cpu_hist: VecDeque<f32>,
    pub mem_hist: VecDeque<f32>,
    pub net_hist: VecDeque<f32>,
}

impl SysMonitorState {
    pub fn new() -> Self {
        let mut me = Self {
            prev_total_cpu: CpuTimes::default(),
            prev_net: read_net_totals(),
            prev_disk: read_disk_sectors(),
            prev_proc_jiffies: HashMap::new(),
            last_sample_at: Instant::now(),
            uid_map: read_uid_map(),
            cpu_pct: 0.0,
            cores: Vec::new(),
            mem: MemStats::default(),
            net_rx_bps: 0.0,
            net_tx_bps: 0.0,
            disk_read_bps: 0.0,
            disk_write_bps: 0.0,
            procs: Vec::new(),
            mounts: read_mounts(),
            summary: collect_system_summary(),
            cpu_hist: VecDeque::from(vec![0.0; 60]),
            mem_hist: VecDeque::from(vec![0.0; 60]),
            net_hist: VecDeque::from(vec![0.0; 60]),
        };
        me.refresh();
        me
    }

    pub fn refresh(&mut self) {
        let dt = self.last_sample_at.elapsed().as_secs_f64().max(0.05);
        self.last_sample_at = Instant::now();

        let mut total_delta = 1u64;
        let mut host_cores = self.summary.cores;
        if let Ok(stat_raw) = fs::read_to_string("/proc/stat") {
            let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
            let allowed = status.lines().find_map(|line| line.strip_prefix("Cpus_allowed_list:"));
            let ranges: Vec<_> = allowed.unwrap_or_default().trim().split(',').filter_map(|range| {
                let (first, last) = range.split_once('-').unwrap_or((range, range));
                Some(first.parse::<u32>().ok()?..=last.parse::<u32>().ok()?)
            }).collect();
            let mut previous: HashMap<_, _> = self.cores.drain(..).map(|core| (core.id, core)).collect();
            let mut next_cores = Vec::new();
            host_cores = 0;
            for line in stat_raw.lines() {
                let Some((lbl, ct)) = parse_proc_stat_line(line) else {
                    continue;
                };
                if lbl == "cpu" {
                    let td = ct.total.saturating_sub(self.prev_total_cpu.total);
                    let id = ct.idle.saturating_sub(self.prev_total_cpu.idle);
                    if td > 0 {
                        self.cpu_pct = ((td.saturating_sub(id)) as f32 * 100.0) / td as f32;
                        total_delta = td;
                    }
                    self.prev_total_cpu = ct;
                } else if let Ok(id) = lbl[3..].parse::<u32>() {
                    host_cores += 1;
                    if !ranges.is_empty() && !ranges.iter().any(|range| range.contains(&id)) {
                        continue;
                    }
                    let mut core = previous.remove(&id).unwrap_or_else(|| CoreUsage {
                        id,
                        history: VecDeque::from(vec![0.0; 60]),
                        times: ct,
                    });
                    let total = ct.total.saturating_sub(core.times.total);
                    let idle = ct.idle.saturating_sub(core.times.idle);
                    let pct = total.saturating_sub(idle) as f32 * 100.0 / total.max(1) as f32;
                    core.history.pop_front();
                    core.history.push_back(pct);
                    core.times = ct;
                    next_cores.push(core);
                }
            }
            self.cores = next_cores;
        }

        if let Ok(mem_raw) = fs::read_to_string("/proc/meminfo") {
            self.mem = parse_meminfo(&mem_raw);
        }

        let cur_net = read_net_totals();
        self.net_rx_bps = cur_net.0.saturating_sub(self.prev_net.0) as f64 / dt;
        self.net_tx_bps = cur_net.1.saturating_sub(self.prev_net.1) as f64 / dt;
        self.prev_net = cur_net;

        let cur_disk = read_disk_sectors();
        self.disk_read_bps = (cur_disk.0.saturating_sub(self.prev_disk.0) as f64 * 512.0) / dt;
        self.disk_write_bps = (cur_disk.1.saturating_sub(self.prev_disk.1) as f64 * 512.0) / dt;
        self.prev_disk = cur_disk;

        let mut next_jiffies = HashMap::new();
        let mut procs = Vec::new();
        let n_cores = host_cores.max(1) as f32;
        if let Ok(rd) = fs::read_dir("/proc") {
            for ent in rd.flatten() {
                let fname = ent.file_name();
                let Some(s) = fname.to_str() else { continue };
                let Ok(pid) = s.parse::<i32>() else { continue };
                let pdir = ent.path();
                let Ok(stat_raw) = fs::read_to_string(pdir.join("stat")) else {
                    continue;
                };
                let Some((name, state, ppid, jiff)) = parse_pid_stat(&stat_raw) else {
                    continue;
                };
                let mut rss_kb = 0u64;
                let mut threads = 1u32;
                let mut uid = 0u32;
                if let Ok(status_raw) = fs::read_to_string(pdir.join("status")) {
                    for l in status_raw.lines() {
                        if l.starts_with("VmRSS:") {
                            rss_kb = l.split_whitespace().nth(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                        } else if l.starts_with("Threads:") {
                            threads = l.split_whitespace().nth(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                        } else if l.starts_with("Uid:") {
                            uid = l.split_whitespace().nth(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                        }
                    }
                }
                let cmdline = fs::read(pdir.join("cmdline"))
                    .map(|b| {
                        let txt = String::from_utf8_lossy(&b).replace('\0', " ").trim().to_string();
                        if txt.is_empty() {
                            format!("[{}]", name)
                        } else {
                            txt
                        }
                    })
                    .unwrap_or_else(|_| name.clone());
                let prev_j = self.prev_proc_jiffies.get(&pid).copied().unwrap_or(jiff);
                let dj = jiff.saturating_sub(prev_j);
                let cpu_pct = if total_delta > 1 {
                    ((dj as f32 * 100.0) / total_delta as f32) * n_cores
                } else {
                    0.0
                };
                next_jiffies.insert(pid, jiff);
                let user = self
                    .uid_map
                    .get(&uid)
                    .cloned()
                    .unwrap_or_else(|| uid.to_string());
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
                });
            }
        }
        self.prev_proc_jiffies = next_jiffies;
        self.procs = procs;
        self.mounts = read_mounts();
        self.summary = collect_system_summary();

        if self.cpu_hist.len() >= 60 {
            self.cpu_hist.pop_front();
        }
        self.cpu_hist.push_back(self.cpu_pct);
        if self.mem_hist.len() >= 60 {
            self.mem_hist.pop_front();
        }
        self.mem_hist.push_back(self.mem.used_pct());
        if self.net_hist.len() >= 60 {
            self.net_hist.pop_front();
        }
        let net_kbs = ((self.net_rx_bps + self.net_tx_bps) / 1024.0) as f32;
        self.net_hist.push_back(net_kbs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_stat_and_comm_with_spaces() {
        let (lbl, ct) = parse_proc_stat_line("cpu  100 20 30 500 50 0 0 0").unwrap();
        assert_eq!(lbl, "cpu");
        assert_eq!(ct.total, 700);
        assert_eq!(ct.idle, 550);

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
}
