use std::io::Write;
use std::os::unix::net::UnixStream;
use std::time::Duration;

pub const NOTIFY_SOCK_PATH: &str = "/tmp/rustx-notify.sock";

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Sends a best-effort notification toast to the active `rustx-shell` socket listener.
pub fn send_toast(app: &str, icon: &str, summary: &str, body: &str, timeout_ms: u64) {
    let Ok(mut stream) = UnixStream::connect(NOTIFY_SOCK_PATH) else {
        return;
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
    let _ = writeln!(
        stream,
        "{{\"app\":\"{}\",\"icon\":\"{}\",\"summary\":\"{}\",\"body\":\"{}\",\"timeout_ms\":{}}}",
        escape_json(app),
        escape_json(icon),
        escape_json(summary),
        escape_json(body),
        timeout_ms
    );
}
