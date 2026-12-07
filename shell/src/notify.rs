use crate::apps::IconCache;
use rustx_common::gfx::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
pub use rustx_common::notify::NOTIFY_SOCK_PATH;
use rustx_common::theme::{self as th, AccentPalette};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

pub const TOAST_W: i32 = 340;
pub const TOAST_H: i32 = 76;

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
    pub win: u32,
    pub icon_name: String,
    pub summary: String,
    pub body: String,
    pub expires_at: Instant,
    pub close_hover: bool,
    pub canvas: Canvas,
}

pub struct NotifyServer {
    pub rx: Receiver<ToastEvent>,
    pub pipe_rd: i32,
}

impl NotifyServer {
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel::<ToastEvent>();
        let mut fds = [0i32; 2];
        unsafe {
            if libc::pipe(fds.as_mut_ptr()) == 0 {
                for fd in fds {
                    let fl = libc::fcntl(fd, libc::F_GETFL);
                    libc::fcntl(fd, libc::F_SETFL, fl | libc::O_NONBLOCK | libc::O_CLOEXEC);
                }
            }
        }
        let pipe_rd = fds[0];
        let pipe_wr = fds[1];

        let tx_sock = tx.clone();
        std::thread::Builder::new()
            .name("rustx-notify-sock".to_string())
            .spawn(move || run_sock_server(tx_sock, pipe_wr))
            .expect("Failed to spawn notify socket thread");

        std::thread::Builder::new()
            .name("rustx-notify-dbus".to_string())
            .spawn(move || run_dbus_server(tx, pipe_wr))
            .expect("Failed to spawn notify dbus thread");

        Self { rx, pipe_rd }
    }

    pub fn drain_pipe(&self) {
        if self.pipe_rd < 0 {
            return;
        }
        let mut buf = [0u8; 64];
        loop {
            let n = unsafe { libc::read(self.pipe_rd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
            if n <= 0 {
                break;
            }
        }
    }
}

fn wake_pipe(pipe_wr: i32) {
    if pipe_wr >= 0 {
        let b = [1u8; 1];
        unsafe {
            libc::write(pipe_wr, b.as_ptr() as *const libc::c_void, 1);
        }
    }
}

static NEXT_TOAST_ID: AtomicU32 = AtomicU32::new(1);

fn next_id() -> u32 {
    NEXT_TOAST_ID.fetch_add(1, Ordering::Relaxed)
}

fn unescape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push(' '),
                Some('r') => {}
                Some('t') => out.push(' '),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('/') => out.push('/'),
                Some(o) => out.push(o),
                None => break,
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn json_extract_str(line: &str, key: &str) -> Option<String> {
    let pat = format!("\"{}\"", key);
    let pos = line.find(&pat)?;
    let rest = line[pos + pat.len()..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut end = 0usize;
    let bytes = rest.as_bytes();
    while end < bytes.len() {
        if bytes[end] == b'\\' {
            end += 2;
            continue;
        }
        if bytes[end] == b'"' {
            return Some(unescape_json_str(&rest[..end]));
        }
        end += 1;
    }
    None
}

fn json_extract_u64(line: &str, key: &str) -> Option<u64> {
    let pat = format!("\"{}\"", key);
    let pos = line.find(&pat)?;
    let rest = line[pos + pat.len()..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u64>().ok()
}

fn run_sock_server(tx: Sender<ToastEvent>, pipe_wr: i32) {
    let _ = fs::remove_file(NOTIFY_SOCK_PATH);
    let Ok(listener) = UnixListener::bind(NOTIFY_SOCK_PATH) else {
        return;
    };
    let c_path = std::ffi::CString::new(NOTIFY_SOCK_PATH).unwrap();
    unsafe {
        libc::chmod(c_path.as_ptr(), 0o666);
    }

    for stream in listener.incoming().flatten() {
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                let summary = json_extract_str(trimmed, "summary").unwrap_or_else(|| "Notification".to_string());
                let body = json_extract_str(trimmed, "body").unwrap_or_default();
                let icon = json_extract_str(trimmed, "icon").unwrap_or_else(|| "preferences-system".to_string());
                let timeout_ms = json_extract_u64(trimmed, "timeout_ms").unwrap_or(4500).clamp(1500, 15000);
                let _ = tx.send(ToastEvent {
                    id: next_id(),
                    close_only: false,
                    icon_name: icon,
                    summary,
                    body,
                    timeout_ms,
                });
                wake_pipe(pipe_wr);
            }
            line.clear();
        }
    }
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
    member: String,
    sender: String,
}

fn read_dbus_str_at(buf: &[u8], off: &mut usize) -> Option<String> {
    *off = (*off + 3) & !3;
    if *off + 4 > buf.len() {
        return None;
    }
    let len = u32::from_le_bytes([buf[*off], buf[*off + 1], buf[*off + 2], buf[*off + 3]]) as usize;
    *off += 4;
    if *off + len + 1 > buf.len() {
        return None;
    }
    let s = String::from_utf8_lossy(&buf[*off..*off + len]).into_owned();
    *off += len + 1;
    Some(s)
}

fn read_dbus_u32_at(buf: &[u8], off: &mut usize) -> Option<u32> {
    *off = (*off + 3) & !3;
    if *off + 4 > buf.len() {
        return None;
    }
    let v = u32::from_le_bytes([buf[*off], buf[*off + 1], buf[*off + 2], buf[*off + 3]]);
    *off += 4;
    Some(v)
}

fn skip_dbus_val(buf: &[u8], off: &mut usize, sig: &str) -> Option<()> {
    match sig {
        "u" | "i" | "h" => {
            *off = (*off + 3) & !3;
            *off += 4;
        }
        "s" | "o" => {
            let _ = read_dbus_str_at(buf, off)?;
        }
        "g" => {
            if *off >= buf.len() {
                return None;
            }
            let len = buf[*off] as usize;
            *off += 1 + len + 1;
        }
        "y" => *off += 1,
        "b" => {
            *off = (*off + 3) & !3;
            *off += 4;
        }
        "n" | "q" => {
            *off = (*off + 1) & !1;
            *off += 2;
        }
        "x" | "t" | "d" => {
            *off = (*off + 7) & !7;
            *off += 8;
        }
        _ => return None,
    }
    (*off <= buf.len()).then_some(())
}

fn read_dbus_msg(stream: &mut UnixStream) -> Option<(DbusHeader, Vec<u8>)> {
    let mut fixed = [0u8; 16];
    stream.read_exact(&mut fixed).ok()?;
    let msg_type = fixed[1];
    let body_len = u32::from_le_bytes([fixed[4], fixed[5], fixed[6], fixed[7]]) as usize;
    let serial = u32::from_le_bytes([fixed[8], fixed[9], fixed[10], fixed[11]]);
    let fields_len = u32::from_le_bytes([fixed[12], fixed[13], fixed[14], fixed[15]]) as usize;
    if fields_len > 65536 || body_len > 1024 * 1024 {
        return None;
    }

    let padded_fields = (fields_len + 7) & !7;
    let mut rest = vec![0u8; padded_fields + body_len];
    stream.read_exact(&mut rest).ok()?;

    let fields_slice = &rest[..fields_len];
    let mut off = 0usize;
    let mut member = String::new();
    let mut sender = String::new();

    while off < fields_slice.len() {
        off = (off + 7) & !7;
        if off + 2 > fields_slice.len() {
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
            if let Some(m) = read_dbus_str_at(fields_slice, &mut off) {
                member = m;
            }
        } else if code == 7 && sig == "s" {
            if let Some(s) = read_dbus_str_at(fields_slice, &mut off) {
                sender = s;
            }
        } else if skip_dbus_val(fields_slice, &mut off, &sig).is_none() {
            break;
        }
    }

    let body = rest[padded_fields..].to_vec();
    Some((
        DbusHeader {
            msg_type,
            serial,
            member,
            sender,
        },
        body,
    ))
}

fn run_dbus_server(tx: Sender<ToastEvent>, pipe_wr: i32) {
    for _ in 0..20 {
        if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }

    let Some(mut stream) = connect_dbus_session() else {
        return;
    };
    if !dbus_sasl_auth(&mut stream) {
        return;
    }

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
    let _ = stream.write_all(&hello);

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
    let _ = stream.write_all(&req_name);

    let _ = stream.as_raw_fd();
    while let Some((hdr, body)) = read_dbus_msg(&mut stream) {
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
                let _ = stream.write_all(&rep);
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
                let _ = stream.write_all(&rep);
            }
            "Notify" => {
                let mut off = 0usize;
                let app_name = read_dbus_str_at(&body, &mut off).unwrap_or_default();
                let replaces_id = read_dbus_u32_at(&body, &mut off).unwrap_or(0);
                let app_icon = read_dbus_str_at(&body, &mut off).unwrap_or_default();
                let summary = read_dbus_str_at(&body, &mut off).unwrap_or_else(|| app_name.clone());
                let nbody = read_dbus_str_at(&body, &mut off).unwrap_or_default();
                let expire = if body.len() >= 4 {
                    i32::from_le_bytes([
                        body[body.len() - 4],
                        body[body.len() - 3],
                        body[body.len() - 2],
                        body[body.len() - 1],
                    ])
                } else {
                    4500
                };
                let timeout_ms = if expire <= 0 { 5000 } else { (expire as u64).clamp(1500, 15000) };
                let id = if replaces_id != 0 { replaces_id } else { next_id() };
                let icon_name = if !app_icon.is_empty() {
                    app_icon
                } else if !app_name.is_empty() {
                    app_name.to_lowercase()
                } else {
                    "preferences-system".to_string()
                };
                let _ = tx.send(ToastEvent {
                    id,
                    close_only: false,
                    icon_name,
                    summary,
                    body: nbody,
                    timeout_ms,
                });
                wake_pipe(pipe_wr);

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
                let _ = stream.write_all(&rep);
            }
            "CloseNotification" => {
                let mut off = 0usize;
                let id = read_dbus_u32_at(&body, &mut off).unwrap_or(0);
                if id != 0 {
                    let _ = tx.send(ToastEvent {
                        id,
                        close_only: true,
                        icon_name: String::new(),
                        summary: String::new(),
                        body: String::new(),
                        timeout_ms: 0,
                    });
                    wake_pipe(pipe_wr);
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
                let _ = stream.write_all(&rep);
            }
            _ => {}
        }
    }
}

pub fn draw_toast(
    toast: &mut LiveToast,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    scale: f32,
    accent: AccentPalette,
) {
    let w = toast.canvas.width as i32;
    let h = toast.canvas.height as i32;
    let b = scale_i32(1, scale).max(1);
    toast.canvas.fill_vgradient_rect(0, 0, w, h, th::SURFACE_ELEVATED, th::BG_SIDEBAR, 255);
    toast.canvas.fill_rect(0, 0, w, b, th::BORDER_STRONG, 255);
    toast.canvas.fill_rect(0, h - b, w, b, th::BORDER_STRONG, 255);
    toast.canvas.fill_rect(0, 0, b, h, th::BORDER_STRONG, 255);
    toast.canvas.fill_rect(w - b, 0, b, h, th::BORDER_STRONG, 255);
    toast.canvas.fill_rect(b, b, (w - b * 2).max(0), 1, 0xFFFFFF, 20);
    toast.canvas.fill_rect(b, b, scale_i32(3, scale).max(2), h - b * 2, accent.primary, 255);

    let ico_px = scale_u32(34, scale);
    let mut sc = ScaledCanvas::new(&mut toast.canvas, scale);
    if let Some(ico) = icons.get(&toast.icon_name, ico_px) {
        sc.blit_rgba_scaled(14, 21, ico.width, ico.height, &ico.data);
    } else if let Some(ico) = icons.get("preferences-system", ico_px) {
        sc.blit_rgba_scaled(14, 21, ico.width, ico.height, &ico.data);
    }

    let sum = truncate_chars(&toast.summary, 30);
    sc.draw_text_bold(fonts, &sum, 58, 30, 13.0, th::TEXT_PRIMARY);

    let body = truncate_chars(&toast.body, 40);
    sc.draw_text(fonts, &body, 58, 52, 11.5, th::TEXT_SECONDARY);

    // Close button
    let cx = TOAST_W - 20;
    let cy = 18;
    let col = if toast.close_hover { th::DANGER_SOFT } else { th::TEXT_MUTED };
    for d in -4i32..=4 {
        sc.draw_stroke_dot(cx + d, cy + d, col, 255);
        sc.draw_stroke_dot(cx + d, cy - d, col, 255);
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
