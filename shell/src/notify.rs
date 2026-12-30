use crate::apps::IconCache;
use crate::glass::BackdropBlur;
use rustx_common::gfx::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
use rustx_common::icons::{draw_symbol, Symbol};
use rustx_common::notify::{notification_path, MAX_NOTIFICATION};
use rustx_common::theme::{self as th, AccentPalette};
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

pub const TOAST_W: i32 = 340;
pub const TOAST_H: i32 = 76;
pub const TOAST_RADIUS: i32 = 20;

// Disjoint spring key namespace 0x06__ reserved for notify.rs
#[inline]
pub fn toast_y_key(id: u32) -> u64 {
    0x0600_0000_0000_0000 | (id as u64)
}

#[derive(Clone)]
pub struct ToastEvent {
    pub id: u32,
    pub close_only: bool,
    pub icon_name: String,
    pub summary: String,
    pub body: String,
    pub timeout_ms: u64,
}

pub struct LiveToast {
    pub id: u32,
    pub scale: f32,
    pub win: u32,
    pub x: i32,
    pub y: i32,
    pub target_y: i32,
    pub anim_y: f32,
    pub exiting: bool,
    pub icon_name: String,
    pub summary: String,
    pub body: String,
    pub expires_at: Instant,
    pub close_hover: bool,
    pub canvas: Canvas,
}

pub struct NotifyServer {
    rx: Receiver<ToastEvent>,
    wake: UnixDatagram,
    local: Option<(UnixDatagram, PathBuf)>,
}

impl NotifyServer {
    pub fn start() -> io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel(32);
        let (wake, writer) = UnixDatagram::pair()?;
        wake.set_nonblocking(true)?;
        writer.set_nonblocking(true)?;
        for signal in [libc::SIGCHLD, libc::SIGUSR1, libc::SIGUSR2, libc::SIGTERM, libc::SIGINT] {
            signal_hook::low_level::pipe::register(signal, writer.try_clone()?)?;
        }
        // The desktop already owns SubstructureRedirect on this display.
        let local = match bind_local() {
            Ok(local) => Some(local),
            Err(error) => {
                eprintln!("Local desktop notifications unavailable: {error}");
                None
            }
        };
        std::thread::Builder::new()
            .name("rustx-notify-dbus".to_string())
            .spawn(move || run_dbus_server(tx, writer))?;
        Ok(Self { rx, wake, local })
    }

    pub fn fds(&self) -> [i32; 2] {
        [self.wake.as_raw_fd(), self.local.as_ref().map_or(-1, |(socket, _)| socket.as_raw_fd())]
    }

    pub fn drain(&self) -> (bool, Vec<ToastEvent>) {
        for _ in 0..32 {
            if self.wake.recv(&mut [0]).is_err() { break; }
        }
        let mut events: Vec<_> = self.rx.try_iter().take(32).collect();
        let mut reload = false;
        if let Some((socket, _)) = &self.local {
            let mut bytes = [0; MAX_NOTIFICATION + 1];
            for _ in 0..16 {
                let Ok(n) = socket.recv(&mut bytes) else { break };
                if n > MAX_NOTIFICATION { continue; }
                if &bytes[..n] == b"reload" {
                    reload = true;
                } else if let Ok(line) = std::str::from_utf8(&bytes[..n]) {
                    if let Some(event) = parse_toast(line) {
                        events.push(event);
                    }
                }
            }
        }
        (reload, events)
    }
}

impl Drop for NotifyServer {
    fn drop(&mut self) {
        if let Some((_, path)) = &self.local {
            let _ = fs::remove_file(path);
        }
    }
}

fn bind_local() -> io::Result<(UnixDatagram, PathBuf)> {
    use std::os::unix::fs::FileTypeExt;
    let path = notification_path()?;
    if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_socket()) {
        fs::remove_file(&path)?;
    }
    let socket = UnixDatagram::bind(&path)?;
    socket.set_nonblocking(true)?;
    Ok((socket, path))
}

static NEXT_TOAST_ID: AtomicU32 = AtomicU32::new(1);

fn next_id() -> u32 {
    NEXT_TOAST_ID.fetch_add(1, Ordering::Relaxed)
}

fn parse_toast(line: &str) -> Option<ToastEvent> {
    let json: serde_json::Value = serde_json::from_str(line).ok()?;
    Some(ToastEvent {
        id: next_id(),
        close_only: false,
        icon_name: json["icon"].as_str().unwrap_or("rustx-logo").chars().take(512).collect(),
        summary: json["summary"].as_str()?.replace(['\n', '\r', '\t'], " "),
        body: json["body"].as_str().unwrap_or_default().replace(['\n', '\r', '\t'], " "),
        timeout_ms: json["timeout_ms"].as_u64().unwrap_or(4500).clamp(1500, 15000),
    })
}

fn connect_dbus_session() -> Option<UnixStream> {
    let addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").ok()?;
    for entry in addr.split(';') {
        if let Some(rest) = entry.strip_prefix("unix:") {
            let mut path_val = None;
            let mut abs_val = None;
            for kv in rest.split(',') {
                if let Some(v) = kv.strip_prefix("path=") {
                    path_val = Some(v);
                } else if let Some(v) = kv.strip_prefix("abstract=") {
                    abs_val = Some(v);
                }
            }
            if let Some(p) = path_val {
                if let Ok(s) = UnixStream::connect(p) {
                    return Some(s);
                }
            }
            if let Some(a) = abs_val {
                if let Some(s) = connect_abstract_unix(a) {
                    return Some(s);
                }
            }
        }
    }
    None
}

fn connect_abstract_unix(name: &str) -> Option<UnixStream> {
    use std::os::unix::io::FromRawFd;
    unsafe {
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0);
        if fd < 0 {
            return None;
        }
        let mut addr: libc::sockaddr_un = std::mem::zeroed();
        addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
        let bytes = name.as_bytes();
        let max_len = addr.sun_path.len().saturating_sub(1);
        if bytes.len() > max_len {
            libc::close(fd);
            return None;
        }
        addr.sun_path[0] = 0;
        for (i, &b) in bytes.iter().enumerate() {
            addr.sun_path[1 + i] = b as libc::c_char;
        }
        let socklen = (std::mem::size_of::<libc::sa_family_t>() + 1 + bytes.len()) as libc::socklen_t;
        if libc::connect(fd, &addr as *const libc::sockaddr_un as *const libc::sockaddr, socklen) != 0 {
            libc::close(fd);
            return None;
        }
        Some(UnixStream::from_raw_fd(fd))
    }
}

fn dbus_sasl_auth(stream: &mut UnixStream) -> bool {
    let uid = unsafe { libc::geteuid() };
    let uid_str = uid.to_string();
    let mut uid_hex = String::with_capacity(uid_str.len() * 2);
    for b in uid_str.as_bytes() {
        use std::fmt::Write;
        let _ = write!(&mut uid_hex, "{:02x}", b);
    }
    let cmd = format!("\0AUTH EXTERNAL {}\r\n", uid_hex);
    if stream.write_all(cmd.as_bytes()).is_err() {
        return false;
    }
    let mut line = Vec::with_capacity(64);
    let mut b = [0u8; 1];
    loop {
        if stream.read_exact(&mut b).is_err() {
            return false;
        }
        line.push(b[0]);
        if line.ends_with(b"\r\n") || line.len() > 256 {
            break;
        }
    }
    if !line.starts_with(b"OK ") {
        return false;
    }
    stream.write_all(b"BEGIN\r\n").is_ok()
}

fn pad_to(buf: &mut Vec<u8>, align: usize) {
    let rem = buf.len() % align;
    if rem != 0 {
        buf.resize(buf.len() + (align - rem), 0);
    }
}

fn push_dbus_str(buf: &mut Vec<u8>, s: &str) {
    pad_to(buf, 4);
    buf.extend_from_slice(&(s.len() as u32).to_le_bytes());
    buf.extend_from_slice(s.as_bytes());
    buf.push(0);
}

fn push_hdr_str_field(fields: &mut Vec<u8>, code: u8, sig: u8, val: &str) {
    pad_to(fields, 8);
    fields.push(code);
    fields.push(1);
    fields.push(sig);
    fields.push(0);
    push_dbus_str(fields, val);
}

fn push_hdr_u32_field(fields: &mut Vec<u8>, code: u8, val: u32) {
    pad_to(fields, 8);
    fields.push(code);
    fields.push(1);
    fields.push(b'u');
    fields.push(0);
    pad_to(fields, 4);
    fields.extend_from_slice(&val.to_le_bytes());
}

fn build_dbus_message(
    msg_type: u8,
    serial: u32,
    path: Option<&str>,
    iface: Option<&str>,
    member: Option<&str>,
    dest: Option<&str>,
    reply_serial: Option<u32>,
    sig: Option<&str>,
    body: &[u8],
) -> Vec<u8> {
    let mut fields = Vec::with_capacity(96);
    if let Some(p) = path {
        push_hdr_str_field(&mut fields, 1, b'o', p);
    }
    if let Some(i) = iface {
        push_hdr_str_field(&mut fields, 2, b's', i);
    }
    if let Some(m) = member {
        push_hdr_str_field(&mut fields, 3, b's', m);
    }
    if let Some(rs) = reply_serial {
        push_hdr_u32_field(&mut fields, 5, rs);
    }
    if let Some(d) = dest {
        push_hdr_str_field(&mut fields, 6, b's', d);
    }
    if let Some(sg) = sig {
        pad_to(&mut fields, 8);
        fields.push(8);
        fields.push(1);
        fields.push(b'g');
        fields.push(0);
        fields.push(sg.len() as u8);
        fields.extend_from_slice(sg.as_bytes());
        fields.push(0);
    }

    let mut pkt = Vec::with_capacity(32 + fields.len() + body.len());
    pkt.push(b'l'); // Little-endian
    pkt.push(msg_type);
    pkt.push(0); // Flags
    pkt.push(1); // Proto version
    pkt.extend_from_slice(&(body.len() as u32).to_le_bytes());
    pkt.extend_from_slice(&serial.to_le_bytes());
    pkt.extend_from_slice(&(fields.len() as u32).to_le_bytes());
    pkt.extend_from_slice(&fields);
    pad_to(&mut pkt, 8);
    pkt.extend_from_slice(body);
    pkt
}

struct DbusHeader {
    msg_type: u8,
    serial: u32,
    big_endian: bool,
    member: String,
    sender: String,
}

fn align_up(off: &mut usize, align: usize) -> Option<()> {
    let rem = *off % align;
    if rem != 0 {
        *off = off.checked_add(align - rem)?;
    }
    Some(())
}

fn read_u32_be_le(bytes: [u8; 4], big_endian: bool) -> u32 {
    if big_endian {
        u32::from_be_bytes(bytes)
    } else {
        u32::from_le_bytes(bytes)
    }
}

fn read_dbus_str_at(buf: &[u8], off: &mut usize, big_endian: bool) -> Option<String> {
    align_up(off, 4)?;
    let len_end = off.checked_add(4)?;
    if len_end > buf.len() {
        return None;
    }
    let len = read_u32_be_le([buf[*off], buf[*off + 1], buf[*off + 2], buf[*off + 3]], big_endian)
        as usize;
    *off = len_end;
    let str_end = off.checked_add(len)?;
    let nul_end = str_end.checked_add(1)?;
    if nul_end > buf.len() {
        return None;
    }
    let s = String::from_utf8_lossy(&buf[*off..str_end]).into_owned();
    *off = nul_end;
    Some(s)
}

fn read_dbus_u32_at(buf: &[u8], off: &mut usize, big_endian: bool) -> Option<u32> {
    align_up(off, 4)?;
    let end = off.checked_add(4)?;
    if end > buf.len() {
        return None;
    }
    let v = read_u32_be_le([buf[*off], buf[*off + 1], buf[*off + 2], buf[*off + 3]], big_endian);
    *off = end;
    Some(v)
}

fn read_dbus_i32_at(buf: &[u8], off: &mut usize, big_endian: bool) -> Option<i32> {
    read_dbus_u32_at(buf, off, big_endian).map(|v| v as i32)
}

fn read_dbus_sig_bytes_at<'a>(buf: &'a [u8], off: &mut usize) -> Option<&'a [u8]> {
    if *off >= buf.len() {
        return None;
    }
    let len = buf[*off] as usize;
    let start = off.checked_add(1)?;
    let str_end = start.checked_add(len)?;
    let nul_end = str_end.checked_add(1)?;
    if nul_end > buf.len() {
        return None;
    }
    *off = nul_end;
    Some(&buf[start..str_end])
}

fn parse_single_type(sig: &[u8]) -> Option<(&[u8], &[u8])> {
    let first = *sig.first()?;
    match first {
        b'y' | b'b' | b'n' | b'q' | b'i' | b'u' | b'x' | b't' | b'd' | b's' | b'o' | b'g'
        | b'h' | b'v' => Some((&sig[..1], &sig[1..])),
        b'a' => {
            let (_elem, rest) = parse_single_type(&sig[1..])?;
            let consumed = sig.len() - rest.len();
            Some((&sig[..consumed], rest))
        }
        b'(' => {
            let mut rest = &sig[1..];
            let mut count = 0usize;
            while let Some(&b) = rest.first() {
                if b == b')' {
                    if count == 0 {
                        return None;
                    }
                    let rest = &rest[1..];
                    let consumed = sig.len() - rest.len();
                    return Some((&sig[..consumed], rest));
                }
                let (_field, next) = parse_single_type(rest)?;
                rest = next;
                count += 1;
            }
            None
        }
        b'{' => {
            let (_key, rest) = parse_single_type(&sig[1..])?;
            let (_val, rest) = parse_single_type(rest)?;
            if rest.first() != Some(&b'}') {
                return None;
            }
            let rest = &rest[1..];
            let consumed = sig.len() - rest.len();
            Some((&sig[..consumed], rest))
        }
        _ => None,
    }
}

fn dbus_type_align(sig: &[u8]) -> Option<usize> {
    match *sig.first()? {
        b'y' | b'g' | b'v' => Some(1),
        b'n' | b'q' => Some(2),
        b'b' | b'i' | b'u' | b'h' | b's' | b'o' | b'a' => Some(4),
        b'x' | b't' | b'd' | b'(' | b'{' => Some(8),
        _ => None,
    }
}

fn skip_dbus_type(buf: &[u8], off: &mut usize, sig: &[u8], big_endian: bool, depth: usize) -> Option<()> {
    if depth > 64 {
        return None;
    }
    let first = *sig.first()?;
    match first {
        b'y' => *off = off.checked_add(1)?,
        b'n' | b'q' => {
            align_up(off, 2)?;
            *off = off.checked_add(2)?;
        }
        b'u' | b'i' | b'h' | b'b' => {
            align_up(off, 4)?;
            *off = off.checked_add(4)?;
        }
        b'x' | b't' | b'd' => {
            align_up(off, 8)?;
            *off = off.checked_add(8)?;
        }
        b's' | b'o' => {
            let _ = read_dbus_str_at(buf, off, big_endian)?;
        }
        b'g' => {
            let _ = read_dbus_sig_bytes_at(buf, off)?;
        }
        b'v' => {
            let inner = read_dbus_sig_bytes_at(buf, off)?;
            let (ty, rest) = parse_single_type(inner)?;
            if !rest.is_empty() {
                return None;
            }
            skip_dbus_type(buf, off, ty, big_endian, depth + 1)?;
        }
        b'a' => {
            let elem_sig = &sig[1..];
            let (_, rest) = parse_single_type(elem_sig)?;
            if !rest.is_empty() {
                return None;
            }
            let arr_len = read_dbus_u32_at(buf, off, big_endian)? as usize;
            let elem_align = dbus_type_align(elem_sig)?;
            align_up(off, elem_align)?;
            *off = off.checked_add(arr_len)?;
        }
        b'(' if sig.last() == Some(&b')') => {
            align_up(off, 8)?;
            let mut rest = &sig[1..sig.len() - 1];
            while !rest.is_empty() {
                let (field, next) = parse_single_type(rest)?;
                skip_dbus_type(buf, off, field, big_endian, depth + 1)?;
                rest = next;
            }
        }
        b'{' if sig.last() == Some(&b'}') => {
            align_up(off, 8)?;
            let rest = &sig[1..sig.len() - 1];
            let (key, next) = parse_single_type(rest)?;
            let (val, next) = parse_single_type(next)?;
            if !next.is_empty() {
                return None;
            }
            skip_dbus_type(buf, off, key, big_endian, depth + 1)?;
            skip_dbus_type(buf, off, val, big_endian, depth + 1)?;
        }
        _ => return None,
    }
    (*off <= buf.len()).then_some(())
}

fn skip_dbus_val(buf: &[u8], off: &mut usize, sig: &str, big_endian: bool) -> Option<()> {
    let bytes = sig.as_bytes();
    let (ty, rest) = parse_single_type(bytes)?;
    if !rest.is_empty() {
        return None;
    }
    skip_dbus_type(buf, off, ty, big_endian, 0)
}

struct ParsedNotify {
    app_name: String,
    replaces_id: u32,
    app_icon: String,
    summary: String,
    body: String,
    expire_timeout: i32,
}

fn sanitize_toast_text(s: &str, max_chars: usize) -> String {
    s.replace(['\n', '\r', '\t'], " ")
        .chars()
        .take(max_chars)
        .collect()
}

fn parse_notify_body(body: &[u8], big_endian: bool) -> ParsedNotify {
    let mut off = 0usize;
    let app_name = read_dbus_str_at(body, &mut off, big_endian).unwrap_or_default();
    let replaces_id = read_dbus_u32_at(body, &mut off, big_endian).unwrap_or(0);
    let app_icon = read_dbus_str_at(body, &mut off, big_endian).unwrap_or_default();
    let summary = read_dbus_str_at(body, &mut off, big_endian).unwrap_or_else(|| app_name.clone());
    let nbody = read_dbus_str_at(body, &mut off, big_endian).unwrap_or_default();
    let expire_timeout = skip_dbus_val(body, &mut off, "as", big_endian)
        .and_then(|()| skip_dbus_val(body, &mut off, "a{sv}", big_endian))
        .and_then(|()| read_dbus_i32_at(body, &mut off, big_endian))
        .unwrap_or(4500);
    ParsedNotify {
        app_name,
        replaces_id,
        app_icon,
        summary,
        body: nbody,
        expire_timeout,
    }
}

enum ReadMsg {
    Msg(DbusHeader, Vec<u8>),
    Timeout,
    Closed,
}

fn read_dbus_msg(stream: &mut UnixStream) -> ReadMsg {
    let mut fixed = [0u8; 16];
    if let Err(e) = stream.read_exact(&mut fixed) {
        return if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) {
            ReadMsg::Timeout
        } else {
            ReadMsg::Closed
        };
    }
    let big_endian = match fixed[0] {
        b'l' => false,
        b'B' => true,
        _ => return ReadMsg::Closed,
    };
    let msg_type = fixed[1];
    let body_len = read_u32_be_le([fixed[4], fixed[5], fixed[6], fixed[7]], big_endian) as usize;
    let serial = read_u32_be_le([fixed[8], fixed[9], fixed[10], fixed[11]], big_endian);
    let fields_len =
        read_u32_be_le([fixed[12], fixed[13], fixed[14], fixed[15]], big_endian) as usize;
    if fields_len > 65536 || body_len > 1024 * 1024 {
        return ReadMsg::Closed;
    }

    let padded_fields = (fields_len + 7) & !7;
    let mut rest = vec![0u8; padded_fields + body_len];
    if stream.read_exact(&mut rest).is_err() {
        return ReadMsg::Closed;
    }

    let fields_slice = &rest[..fields_len];
    let mut off = 0usize;
    let mut member = String::new();
    let mut sender = String::new();

    while off < fields_slice.len() {
        if align_up(&mut off, 8).is_none() || off + 2 > fields_slice.len() {
            break;
        }
        let code = fields_slice[off];
        off += 1;
        let slen = fields_slice[off] as usize;
        off += 1;
        if off + slen + 1 > fields_slice.len() {
            break;
        }
        let sig = String::from_utf8_lossy(&fields_slice[off..off + slen]).into_owned();
        off += slen + 1;
        if code == 3 && sig == "s" {
            let Some(m) = read_dbus_str_at(fields_slice, &mut off, big_endian) else {
                break;
            };
            member = m;
        } else if code == 7 && sig == "s" {
            let Some(s) = read_dbus_str_at(fields_slice, &mut off, big_endian) else {
                break;
            };
            sender = s;
        } else if skip_dbus_val(fields_slice, &mut off, &sig, big_endian).is_none() {
            break;
        }
    }

    let body = rest[padded_fields..].to_vec();
    ReadMsg::Msg(
        DbusHeader {
            msg_type,
            serial,
            big_endian,
            member,
            sender,
        },
        body,
    )
}

fn run_dbus_server(tx: SyncSender<ToastEvent>, wake: UnixDatagram) {
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        return;
    }
    let mut backoff = Duration::from_millis(200);
    let max_backoff = Duration::from_secs(15);

    loop {
        let Some(mut stream) = connect_dbus_session() else {
            std::thread::sleep(backoff);
            backoff = (backoff * 2).min(max_backoff);
            continue;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        if !dbus_sasl_auth(&mut stream) {
            std::thread::sleep(backoff);
            backoff = (backoff * 2).min(max_backoff);
            continue;
        }

        let connected_at = Instant::now();
        let mut serial = 1u32;
        let hello = build_dbus_message(
            1,
            serial,
            Some("/org/freedesktop/DBus"),
            Some("org.freedesktop.DBus"),
            Some("Hello"),
            Some("org.freedesktop.DBus"),
            None,
            None,
            &[],
        );
        serial += 1;
        if stream.write_all(&hello).is_err() {
            std::thread::sleep(backoff);
            backoff = (backoff * 2).min(max_backoff);
            continue;
        }

        let mut req_body = Vec::new();
        push_dbus_str(&mut req_body, "org.freedesktop.Notifications");
        pad_to(&mut req_body, 4);
        req_body.extend_from_slice(&0u32.to_le_bytes());
        let req_name = build_dbus_message(
            1,
            serial,
            Some("/org/freedesktop/DBus"),
            Some("org.freedesktop.DBus"),
            Some("RequestName"),
            Some("org.freedesktop.DBus"),
            None,
            Some("su"),
            &req_body,
        );
        serial += 1;
        if stream.write_all(&req_name).is_err() {
            std::thread::sleep(backoff);
            backoff = (backoff * 2).min(max_backoff);
            continue;
        }

        let mut disconnected = false;
        loop {
            let (hdr, body) = match read_dbus_msg(&mut stream) {
                ReadMsg::Msg(h, b) => (h, b),
                ReadMsg::Timeout => continue,
                ReadMsg::Closed => break,
            };
            if hdr.msg_type != 1 {
                continue;
            }
            let dest = if hdr.sender.is_empty() {
                None
            } else {
                Some(hdr.sender.as_str())
            };
            match hdr.member.as_str() {
                "GetServerInformation" => {
                    let mut rb = Vec::new();
                    push_dbus_str(&mut rb, "rustx-notify");
                    push_dbus_str(&mut rb, "rustx-web");
                    push_dbus_str(&mut rb, "1.0");
                    push_dbus_str(&mut rb, "1.2");
                    let rep = build_dbus_message(
                        2,
                        serial,
                        None,
                        None,
                        None,
                        dest,
                        Some(hdr.serial),
                        Some("ssss"),
                        &rb,
                    );
                    serial += 1;
                    if stream.write_all(&rep).is_err() {
                        break;
                    }
                }
                "GetCapabilities" => {
                    let mut arr = Vec::new();
                    push_dbus_str(&mut arr, "body");
                    push_dbus_str(&mut arr, "icon-static");
                    let mut rb = Vec::new();
                    rb.extend_from_slice(&(arr.len() as u32).to_le_bytes());
                    rb.extend_from_slice(&arr);
                    let rep = build_dbus_message(
                        2,
                        serial,
                        None,
                        None,
                        None,
                        dest,
                        Some(hdr.serial),
                        Some("as"),
                        &rb,
                    );
                    serial += 1;
                    if stream.write_all(&rep).is_err() {
                        break;
                    }
                }
                "Notify" => {
                    let n = parse_notify_body(&body, hdr.big_endian);
                    let timeout_ms = if n.expire_timeout <= 0 {
                        5000
                    } else {
                        (n.expire_timeout as u64).clamp(1500, 15000)
                    };
                    let id = if n.replaces_id != 0 {
                        n.replaces_id
                    } else {
                        next_id()
                    };
                    let icon_name = if !n.app_icon.is_empty() {
                        n.app_icon
                    } else if !n.app_name.is_empty() {
                        n.app_name.to_lowercase()
                    } else {
                        "rustx-logo".to_string()
                    };
                    match tx.try_send(ToastEvent {
                        id,
                        close_only: false,
                        icon_name: sanitize_toast_text(&icon_name, 512),
                        summary: sanitize_toast_text(&n.summary, 512),
                        body: sanitize_toast_text(&n.body, 2048),
                        timeout_ms,
                    }) {
                        Ok(()) => {
                            let _ = wake.send(&[1]);
                        }
                        Err(mpsc::TrySendError::Disconnected(_)) => {
                            disconnected = true;
                            break;
                        }
                        Err(mpsc::TrySendError::Full(_)) => {}
                    }

                    let rb = id.to_le_bytes();
                    let rep = build_dbus_message(
                        2,
                        serial,
                        None,
                        None,
                        None,
                        dest,
                        Some(hdr.serial),
                        Some("u"),
                        &rb,
                    );
                    serial += 1;
                    if stream.write_all(&rep).is_err() {
                        break;
                    }
                }
                "CloseNotification" => {
                    let mut off = 0usize;
                    let id = read_dbus_u32_at(&body, &mut off, hdr.big_endian).unwrap_or(0);
                    if id != 0 {
                        match tx.try_send(ToastEvent {
                            id,
                            close_only: true,
                            icon_name: String::new(),
                            summary: String::new(),
                            body: String::new(),
                            timeout_ms: 0,
                        }) {
                            Ok(()) => {
                                let _ = wake.send(&[1]);
                            }
                            Err(mpsc::TrySendError::Disconnected(_)) => {
                                disconnected = true;
                                break;
                            }
                            Err(mpsc::TrySendError::Full(_)) => {}
                        }
                    }
                    let rep = build_dbus_message(
                        2,
                        serial,
                        None,
                        None,
                        None,
                        dest,
                        Some(hdr.serial),
                        None,
                        &[],
                    );
                    serial += 1;
                    if stream.write_all(&rep).is_err() {
                        break;
                    }
                }
                _ => {}
            }
        }

        if disconnected {
            return;
        }
        if connected_at.elapsed() >= Duration::from_secs(5) {
            backoff = Duration::from_millis(200);
        }
        std::thread::sleep(backoff);
        backoff = (backoff * 2).min(max_backoff);
    }
}

pub fn draw_toast(
    toast: &mut LiveToast,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    backdrop: &BackdropBlur,
    accent: AccentPalette,
) {
    let scale = toast.scale;
    let is_light = accent.is_light();
    let card_bg = if is_light { accent.bg_header } else { 0x2A2A2E };
    let rim_col = if is_light { 0x000000 } else { 0xFFFFFF };
    backdrop.fill_frosted_panel(
        &mut toast.canvas,
        toast.x,
        toast.target_y,
        scale_i32(TOAST_RADIUS, scale),
        card_bg,
        card_bg,
        248,
        rim_col,
        if is_light { 28 } else { 26 },
        0,
    );

    let ico_px = scale_u32(34, scale);
    let mut sc = ScaledCanvas::new(&mut toast.canvas, scale);
    if let Some(ico) = icons.get(&toast.icon_name, ico_px) {
        sc.blit_rgba_scaled(18, 21, ico.width, ico.height, &ico.data);
    } else if let Some(ico) = icons.get("rustx-logo", ico_px) {
        sc.blit_rgba_scaled(18, 21, ico.width, ico.height, &ico.data);
    }

    let sum = sc.truncate_text_bold(fonts, &toast.summary, 13.0, TOAST_W - 96);
    sc.draw_text_bold(fonts, &sum, 60, 30, 13.0, accent.text_primary);

    let body = sc.truncate_text(fonts, &toast.body, 11.5, TOAST_W - 74);
    sc.draw_text(fonts, &body, 60, 52, 11.5, accent.text_secondary);

    // Monochrome circular close button (Ref 4 Libadwaita style)
    let cx = TOAST_W - 22;
    let cy = 22;
    let btn_bg = if is_light {
        if toast.close_hover { th::state_layer(card_bg, 0x000000, 14) } else { th::state_layer(card_bg, 0x000000, 7) }
    } else if toast.close_hover {
        0x48484C
    } else {
        0x3A3A3E
    };
    sc.fill_circle(cx, cy, 11.0, btn_bg, 255);
    draw_symbol(&mut sc, Symbol::Close, cx, cy, 12, accent.text_primary);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_str_be(buf: &mut Vec<u8>, s: &str) {
        pad_to(buf, 4);
        buf.extend_from_slice(&(s.len() as u32).to_be_bytes());
        buf.extend_from_slice(s.as_bytes());
        buf.push(0);
    }

    fn build_notify_body(big_endian: bool, timeout: i32) -> Vec<u8> {
        let mut body = Vec::new();
        let push_s = |b: &mut Vec<u8>, s: &str| {
            if big_endian {
                push_str_be(b, s);
            } else {
                push_dbus_str(b, s);
            }
        };
        let push_u = |b: &mut Vec<u8>, v: u32| {
            pad_to(b, 4);
            let bytes = if big_endian { v.to_be_bytes() } else { v.to_le_bytes() };
            b.extend_from_slice(&bytes);
        };

        push_s(&mut body, "TestApp");
        push_u(&mut body, 42);
        push_s(&mut body, "dialog-info");
        push_s(&mut body, "Hello\nWorld\t!");
        push_s(&mut body, "Line1\r\nLine2");

        // actions: as = ["default", "Open"]
        let mut actions = Vec::new();
        push_s(&mut actions, "default");
        push_s(&mut actions, "Open");
        push_u(&mut body, actions.len() as u32);
        body.extend_from_slice(&actions);

        // hints: a{sv} = {"urgency": variant(byte(2))}
        let mut hints = Vec::new();
        push_s(&mut hints, "urgency");
        hints.push(1);
        hints.push(b'y');
        hints.push(0);
        hints.push(2);
        push_u(&mut body, hints.len() as u32);
        pad_to(&mut body, 8);
        body.extend_from_slice(&hints);

        // expire_timeout: i
        push_u(&mut body, timeout as u32);
        body
    }

    #[test]
    fn parse_notify_body_reads_real_timeout_both_endiannesses() {
        for be in [false, true] {
            let mut body = build_notify_body(be, 3210);
            // Trailing extra bytes must not fool timeout parsing (old code read body[len-4..]).
            body.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
            let parsed = parse_notify_body(&body, be);
            assert_eq!(parsed.app_name, "TestApp");
            assert_eq!(parsed.replaces_id, 42);
            assert_eq!(parsed.app_icon, "dialog-info");
            assert_eq!(parsed.expire_timeout, 3210);
            assert_eq!(sanitize_toast_text(&parsed.summary, 512), "Hello World !");
            assert_eq!(sanitize_toast_text(&parsed.body, 2048), "Line1  Line2");
        }
    }

    #[test]
    fn skip_dbus_val_handles_containers_and_depth_limit() {
        // Struct (ys) with 8-byte alignment
        let mut buf = vec![0x00, 0x00];
        pad_to(&mut buf, 8);
        buf.push(7); // y
        push_dbus_str(&mut buf, "ok"); // s
        let mut off = 2usize;
        assert!(skip_dbus_val(&buf, &mut off, "(ys)", false).is_some());
        assert_eq!(off, buf.len());

        // Variant holding an array of strings
        let mut vbuf = Vec::new();
        vbuf.push(2);
        vbuf.extend_from_slice(b"as\0");
        let mut arr = Vec::new();
        push_dbus_str(&mut arr, "one");
        pad_to(&mut vbuf, 4);
        vbuf.extend_from_slice(&(arr.len() as u32).to_le_bytes());
        vbuf.extend_from_slice(&arr);
        let mut voff = 0usize;
        assert!(skip_dbus_val(&vbuf, &mut voff, "v", false).is_some());
        assert_eq!(voff, vbuf.len());

        // Empty array of structs still aligns to 8 after u32 length.
        let mut ebuf = vec![0, 0, 0, 0, 0, 0, 0, 0];
        ebuf[0..4].copy_from_slice(&0u32.to_le_bytes());
        let mut eoff = 0usize;
        assert!(skip_dbus_val(&ebuf, &mut eoff, "a(ii)", false).is_some());
        assert_eq!(eoff, 8);

        // Excessively nested signature is rejected instead of overflowing the stack.
        let deep = format!("{}y{}", "(".repeat(80), ")".repeat(80));
        let mut doff = 0usize;
        assert!(skip_dbus_val(&[0u8; 64], &mut doff, &deep, false).is_none());
    }

    #[test]
    fn toast_text_truncation_fits_within_toast_bounds() {
        let mut fonts = FontCache::new();
        let mut canvas = Canvas::new(TOAST_W as u32, TOAST_H as u32);
        let sc = ScaledCanvas::new(&mut canvas, 1.0);
        let wide_sum = "W".repeat(40);
        let wide_body = "M".repeat(60);
        let sum = sc.truncate_text_bold(&mut fonts, &wide_sum, 13.0, TOAST_W - 96);
        let body = sc.truncate_text(&mut fonts, &wide_body, 11.5, TOAST_W - 74);
        assert!(fonts.measure_text_w(&sum, 13.0, true) <= TOAST_W - 96);
        assert!(fonts.measure_text_w(&body, 11.5, false) <= TOAST_W - 74);
    }
}
