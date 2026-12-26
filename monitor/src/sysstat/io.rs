use super::{is_whole_block_dev, MountInfo};
use crate::charts::{sample, History};
use std::{
    collections::HashMap,
    ffi::CStr,
    fs,
    net::{Ipv4Addr, Ipv6Addr},
    time::Instant,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Disk,
    Network,
    Gpu,
}

#[derive(Clone)]
pub struct Device {
    pub kind: Kind,
    pub name: String,
    pub totals: [u64; 2],
    pub history: History,
    pub fields: Vec<(&'static str, String)>,
    pub mounts: Vec<MountInfo>,
    cgroup_io: bool,
}

pub fn text(path: impl AsRef<std::path::Path>) -> Option<String> {
    let text = fs::read_to_string(path).ok()?.trim().to_owned();
    (!text.is_empty()
        && !["unknown", "n/a"]
            .iter()
            .any(|value| text.eq_ignore_ascii_case(value)))
    .then_some(text)
}

unsafe fn ifa_name_str<'a>(ptr: *const libc::c_char) -> Option<std::borrow::Cow<'a, str>> {
    (!ptr.is_null()).then(|| unsafe { CStr::from_ptr(ptr).to_string_lossy() })
}

pub fn addresses() -> HashMap<String, Vec<std::net::IpAddr>> {
    let mut result: HashMap<String, Vec<_>> = HashMap::new();
    let mut head = std::ptr::null_mut();
    // getifaddrs owns the linked list until freeifaddrs; the family identifies the socket layout.
    unsafe {
        if libc::getifaddrs(&mut head) != 0 {
            return result;
        }
        let mut current = head;
        while let Some(entry) = current.as_ref() {
            current = entry.ifa_next;
            let Some(addr) = entry.ifa_addr.as_ref() else {
                continue;
            };
            let ip = match addr.sa_family as i32 {
                libc::AF_INET => Ipv4Addr::from(
                    (*(entry.ifa_addr.cast::<libc::sockaddr_in>()))
                        .sin_addr
                        .s_addr
                        .to_ne_bytes(),
                )
                .into(),
                libc::AF_INET6 => Ipv6Addr::from(
                    (*(entry.ifa_addr.cast::<libc::sockaddr_in6>()))
                        .sin6_addr
                        .s6_addr,
                )
                .into(),
                _ => continue,
            };
            let Some(name) = ifa_name_str(entry.ifa_name) else {
                continue;
            };
            if name != "lo" {
                result.entry(name.into_owned()).or_default().push(ip);
            }
        }
        libc::freeifaddrs(head);
    }
    result
}

fn net_row(line: &str) -> Option<(&str, [u64; 2])> {
    let (name, rest) = line.split_once(':')?;
    let name = name.trim();
    if name.is_empty() || name == "lo" {
        return None;
    }
    let mut cols = rest.split_whitespace();
    Some((
        name,
        [cols.next()?.parse().ok()?, cols.nth(7)?.parse().ok()?],
    ))
}

fn disk_row(line: &str) -> Option<(&str, [u64; 2])> {
    let cols: Vec<_> = line.split_whitespace().collect();
    Some((
        *cols.get(2)?,
        [
            cols.get(5)?.parse::<u64>().ok()?.saturating_mul(512),
            cols.get(9)?.parse::<u64>().ok()?.saturating_mul(512),
        ],
    ))
}

fn whole(name: &str) -> bool {
    let path = std::path::Path::new("/sys/class/block").join(name);
    if path.exists() {
        !path.join("partition").exists()
            && !["loop", "zram", "ram"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
    } else {
        is_whole_block_dev(name)
    }
}

fn device(kind: Kind, name: &str, totals: [u64; 2]) -> Device {
    Device {
        kind,
        name: name.into(),
        totals,
        history: History::new(),
        fields: Vec::new(),
        mounts: Vec::new(),
        cgroup_io: false,
    }
}

fn belongs(name: &str, mount: &MountInfo) -> bool {
    let path = std::path::Path::new(&mount.device);
    let canonical = fs::canonicalize(path).ok();
    let leaf = canonical
        .as_deref()
        .unwrap_or(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if leaf == name {
        return true;
    }
    let sys = std::path::Path::new("/sys/class/block").join(leaf);
    if sys.join("partition").exists() {
        return fs::canonicalize(sys)
            .ok()
            .and_then(|path| path.parent()?.file_name().map(|s| s == name))
            .unwrap_or(false);
    }
    leaf.strip_prefix(name).is_some_and(|suffix| {
        let suffix = if name.ends_with(|c: char| c.is_ascii_digit()) {
            suffix.strip_prefix('p').unwrap_or("")
        } else {
            suffix
        };
        !suffix.is_empty() && suffix.bytes().all(|c| c.is_ascii_digit())
    })
}

fn parse_io_stat(raw: &str) -> Option<[u64; 2]> {
    raw.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            fields.next()?.split_once(':')?;
            let mut totals = [None; 2];
            for field in fields {
                let Some((key, value)) = field.split_once('=') else {
                    continue;
                };
                match key {
                    "rbytes" => totals[0] = value.parse::<u64>().ok(),
                    "wbytes" => totals[1] = value.parse::<u64>().ok(),
                    _ => {}
                }
            }
            Some([totals[0]?, totals[1]?])
        })
        .reduce(|a, b| [a[0].saturating_add(b[0]), a[1].saturating_add(b[1])])
}

fn cgroup_io() -> Option<[u64; 2]> {
    let raw = text("/proc/self/cgroup")?;
    let path = raw.lines().find_map(|line| line.strip_prefix("0::/"))?;
    let root = std::path::Path::new("/sys/fs/cgroup");
    text(root.join(path).join("io.stat"))
        .or_else(|| text(root.join("io.stat")))
        .and_then(|raw| parse_io_stat(&raw))
}

pub fn collect(
    previous: Vec<Device>,
    mounts: &[MountInfo],
    ips: &HashMap<String, Vec<std::net::IpAddr>>,
    now: Instant,
    dt: f64,
) -> Vec<Device> {
    let mut next = Vec::new();
    if let Some(raw) = text("/proc/diskstats") {
        let mut aggregate = [0u64; 2];
        for (name, totals) in raw.lines().filter_map(disk_row) {
            if !whole(name) {
                if !["loop", "zram", "ram"].iter().any(|p| name.starts_with(p)) {
                    for i in 0..2 {
                        aggregate[i] = aggregate[i].saturating_add(totals[i]);
                    }
                }
                continue;
            }
            let mut disk = device(Kind::Disk, name, totals);
            disk.mounts
                .extend(mounts.iter().filter(|m| belongs(name, m)).cloned());
            if totals != [0, 0] || !disk.mounts.is_empty() {
                next.push(disk);
            }
        }
        if next.is_empty() && aggregate != [0, 0] {
            next.push(device(Kind::Disk, "Disk I/O", aggregate));
        }
    }
    if next.is_empty() {
        if let Some(totals) = cgroup_io() {
            let mut disk = device(Kind::Disk, "Disk I/O", totals);
            disk.cgroup_io = true;
            next.push(disk);
        }
    }
    if let Some(raw) = text("/proc/net/dev") {
        for (name, totals) in raw.lines().filter_map(net_row) {
            let sys = format!("/sys/class/net/{name}");
            let state = text(format!("{sys}/operstate"));
            let up = text(format!("{sys}/flags"))
                .and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok())
                .is_some_and(|flags| flags & libc::IFF_UP as u32 != 0);
            if totals == [0, 0] && !up && state.as_deref() != Some("up") && !ips.contains_key(name)
            {
                continue;
            }
            let mut net = device(Kind::Network, name, totals);
            net.fields.extend(state.map(|s| ("Operstate", s)));
            net.fields.extend(
                text(format!("{sys}/mtu"))
                    .filter(|s| s.parse::<u32>().is_ok_and(|v| v > 0))
                    .map(|s| ("MTU", s)),
            );
            net.fields.extend(
                text(format!("{sys}/address"))
                    .filter(|s| s != "00:00:00:00:00:00")
                    .map(|s| ("MAC address", s)),
            );
            net.fields.extend(
                text(format!("{sys}/speed"))
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|&v| v > 0)
                    .map(|v| ("Link speed", format!("{v} Mb/s"))),
            );
            if let Some(addrs) = ips.get(name) {
                net.fields.extend(
                    addrs
                        .iter()
                        .map(|ip| (if ip.is_ipv4() { "IPv4" } else { "IPv6" }, ip.to_string())),
                );
            }
            next.push(net);
        }
    }
    if let Ok(cards) = fs::read_dir("/sys/class/drm") {
        for card in cards.flatten() {
            let name = card.file_name();
            let Some(name) = name.to_str() else { continue };
            if !name
                .strip_prefix("card")
                .is_some_and(|s| s.parse::<u32>().is_ok())
            {
                continue;
            }
            if let Some(busy) = text(card.path().join("device/gpu_busy_percent"))
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|&v| v <= 100)
            {
                next.push(device(Kind::Gpu, name, [busy, 0]));
            }
        }
    }
    next.sort_by(|a, b| (a.kind as u8, &a.name).cmp(&(b.kind as u8, &b.name)));
    let mut previous = previous
        .into_iter()
        .map(|d| ((d.kind as u8, d.name.clone()), d))
        .collect::<HashMap<_, _>>();
    for dev in &mut next {
        let old = previous.remove(&(dev.kind as u8, dev.name.clone()));
        if dev.kind == Kind::Gpu {
            dev.history = old.map(|d| d.history).unwrap_or_default();
            sample(&mut dev.history, now, [dev.totals[0] as f32, 0.]);
        } else if let Some(old) = old.filter(|old| {
            old.cgroup_io == dev.cgroup_io && (0..2).all(|i| dev.totals[i] >= old.totals[i])
        }) {
            dev.history = old.history;
            let rates = std::array::from_fn(|i| {
                (dev.totals[i].saturating_sub(old.totals[i]) as f64 / dt) as f32
            });
            sample(&mut dev.history, now, rates);
        }
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_and_disk_rows() {
        assert!(net_row("lo: 1 2 3 4 5 6 7 8 9").is_none());
        assert_eq!(net_row(" eth0: 1 2 3 4 5 6 7 8 9"), Some(("eth0", [1, 9])));
        assert_eq!(
            disk_row("8 0 sda 1 2 3 4 5 6 7"),
            Some(("sda", [1536, 3584]))
        );
        for name in ["sda1", "nvme0n1p1", "mmcblk0p1", "loop0"] {
            assert!(!is_whole_block_dev(name));
        }
        for name in ["sda", "nvme0n1", "mmcblk0", "dm-0"] {
            assert!(is_whole_block_dev(name));
        }
    }

    #[test]
    fn aggregates_container_io_without_synthesizing_missing_counters() {
        assert_eq!(
            parse_io_stat("8:0 rbytes=100 wbytes=20\n8:16 wbytes=15 rbytes=5"),
            Some([105, 35])
        );
        assert_eq!(parse_io_stat("8:0 rbytes=100"), None);
    }

    #[test]
    fn ifa_name_str_handles_null_and_valid_cstr() {
        assert!(unsafe { ifa_name_str(std::ptr::null()) }.is_none());
        let name = std::ffi::CString::new("eth0").unwrap();
        assert_eq!(
            unsafe { ifa_name_str(name.as_ptr()) }.as_deref(),
            Some("eth0")
        );
    }
}
