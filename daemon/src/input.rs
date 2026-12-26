use std::process::{Command, Stdio};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};
use tracing::{info, warn};
use x11rb::connection::Connection;
use x11rb::protocol::xtest::ConnectionExt as XTestExt;
use x11rb::rust_connection::RustConnection;

const MAX_PASTE_BYTES: usize = 64 * 1024;
const MAX_PENDING_PASTES: usize = 4;
const PASTE_TIMEOUT: Duration = Duration::from_secs(15);
const MIN_MOUSE_BUTTON: u8 = 1;
const MAX_MOUSE_BUTTON: u8 = 9;

fn is_valid_mouse_button(button: u8) -> bool {
    (MIN_MOUSE_BUTTON..=MAX_MOUSE_BUTTON).contains(&button)
}

fn validate_paste_payload(text: &str) -> Result<&str, &'static str> {
    if text.is_empty() {
        return Err("empty paste payload");
    }
    if text.len() > MAX_PASTE_BYTES {
        return Err("paste payload exceeds 64 KiB limit");
    }
    if text.contains('\0') {
        return Err("paste payload contains NUL byte");
    }
    Ok(text)
}

fn run_xdotool_paste(display: &str, text: &str, timeout: Duration) {
    let mut child = match Command::new("xdotool")
        .env("DISPLAY", display)
        .args(["type", "--clearmodifiers", "--delay", "2", "--", text])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            warn!("Failed to spawn xdotool for paste: {}", e);
            return;
        }
    };

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) => {
                if Instant::now() >= deadline {
                    warn!("xdotool paste timed out after {:?}; terminating", timeout);
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                warn!("Failed waiting on xdotool paste: {}", e);
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        }
    }
}

fn spawn_paste_worker(display: String) -> Option<mpsc::SyncSender<String>> {
    let (tx, rx) = mpsc::sync_channel::<String>(MAX_PENDING_PASTES);
    let spawned = std::thread::Builder::new()
        .name("rustx-paste".to_string())
        .spawn(move || {
            while let Ok(text) = rx.recv() {
                run_xdotool_paste(&display, &text, PASTE_TIMEOUT);
            }
        });
    match spawned {
        Ok(_) => Some(tx),
        Err(e) => {
            warn!("Failed to spawn paste worker thread: {}", e);
            None
        }
    }
}

pub struct InputManager {
    conn: Mutex<Option<(RustConnection, u32)>>, // connection + root window id
    display_num: String,
    paste_tx: Mutex<Option<mpsc::SyncSender<String>>>,
}

impl InputManager {
    pub fn new(display_num: &str) -> Self {
        let conn = Self::connect_x11(display_num);
        Self {
            conn: Mutex::new(conn),
            display_num: display_num.to_string(),
            paste_tx: Mutex::new(None),
        }
    }

    fn connect_x11(display_num: &str) -> Option<(RustConnection, u32)> {
        match x11rb::connect(Some(display_num)) {
            Ok((c, screen_num)) => {
                let root = c.setup().roots[screen_num].root;
                Some((c, root))
            }
            Err(e) => {
                warn!("X11 input connection to '{}' failed: {}. Retrying on demand.", display_num, e);
                None
            }
        }
    }

    fn with_conn<F>(&self, f: F)
    where
        F: FnOnce(&RustConnection, u32) -> Result<(), x11rb::errors::ConnectionError>,
    {
        let mut conn_guard = self.conn.lock().unwrap();
        if conn_guard.is_none() {
            *conn_guard = Self::connect_x11(&self.display_num);
        }

        if let Some((ref conn, root)) = *conn_guard {
            // Drain any pending X events to keep socket buffer empty
            while let Ok(Some(_)) = conn.poll_for_event() {}

            if let Err(e) = f(conn, root) {
                warn!("X11 input dispatch error: {}. Resetting connection.", e);
                *conn_guard = None; // Reset so next call will reconnect
            }
        }
    }

    /// Absolute hardware mouse motion simulation via XTest (type 6 = MotionNotify, root = NONE)
    pub fn handle_mouse_move(&self, x: i16, y: i16) {
        self.with_conn(|conn, _| {
            // type 6 = MotionNotify, detail 0 = absolute coordinates, root = NONE (current screen)
            let _ = conn.xtest_fake_input(6, 0, 0, x11rb::NONE, x, y, 0)?;
            conn.flush()
        });
    }

    /// Mouse button press/release via XTest (type 4 = ButtonPress, 5 = ButtonRelease)
    pub fn handle_mouse_button(&self, button: u8, down: bool) {
        if !is_valid_mouse_button(button) {
            warn!("Ignoring out-of-range mouse button {}", button);
            return;
        }
        self.with_conn(|conn, _| {
            let type_ = if down { 4 } else { 5 };
            let _ = conn.xtest_fake_input(type_, button, 0, x11rb::NONE, 0, 0, 0)?;
            conn.flush()
        });
    }

    /// Atomic scroll wheel press+release via XTest (no client-side timer lag).
    pub fn handle_wheel(&self, button: u8) {
        let btn = button.clamp(4, 7);
        self.with_conn(|conn, _| {
            let _ = conn.xtest_fake_input(4, btn, 0, x11rb::NONE, 0, 0, 0)?;
            let _ = conn.xtest_fake_input(5, btn, 0, x11rb::NONE, 0, 0, 0)?;
            conn.flush()
        });
    }

    /// Keyboard key press/release via XTest (type 2 = KeyPress, 3 = KeyRelease)
    pub fn handle_key(&self, keycode: u8, down: bool) {
        self.with_conn(|conn, _| {
            let type_ = if down { 2 } else { 3 };
            let _ = conn.xtest_fake_input(type_, keycode, 0, x11rb::NONE, 0, 0, 0)?;
            conn.flush()
        });
    }

    /// Direct clipboard typing using xdotool on a single bounded worker thread.
    pub fn handle_paste(&self, text: &str) {
        let valid = match validate_paste_payload(text) {
            Ok(t) => t,
            Err(reason) => {
                warn!("Dropping paste request: {} ({} bytes)", reason, text.len());
                return;
            }
        };
        let payload = valid.to_string();
        let mut guard = self.paste_tx.lock().unwrap();
        if guard.is_none() {
            *guard = spawn_paste_worker(self.display_num.clone());
        }
        if let Some(ref tx) = *guard {
            match tx.try_send(payload) {
                Ok(()) => {}
                Err(mpsc::TrySendError::Full(_)) => {
                    warn!("Dropping paste request: paste queue is full");
                }
                Err(mpsc::TrySendError::Disconnected(payload)) => {
                    *guard = spawn_paste_worker(self.display_num.clone());
                    if let Some(ref new_tx) = *guard {
                        let _ = new_tx.try_send(payload);
                    }
                }
            }
        }
    }

    /// Reset any stuck mouse buttons or modifier keys on client connect/disconnect
    pub fn reset_state(&self) {
        info!("Resetting X11 input state (releasing buttons & stuck keys)...");
        self.with_conn(|conn, _| {
            // Release mouse buttons 1-5
            for btn in 1..=5 {
                let _ = conn.xtest_fake_input(5, btn, 0, x11rb::NONE, 0, 0, 0)?;
            }
            // Release all modifiers and functional keys that might get stuck:
            // Escape (9), Ctrl (37, 105), Shift (50, 62), Alt (64, 108), F11 (95), Super (133)
            for key in [9, 37, 50, 62, 64, 95, 105, 108, 133] {
                let _ = conn.xtest_fake_input(3, key, 0, x11rb::NONE, 0, 0, 0)?;
            }
            conn.flush()
        });
    }

    pub fn handle_gamepad(&self, _axes: &[f32], _buttons: &[bool]) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_button_validation_accepts_one_through_nine() {
        assert!(!is_valid_mouse_button(0));
        for btn in 1..=9 {
            assert!(is_valid_mouse_button(btn));
        }
        assert!(!is_valid_mouse_button(10));
        assert!(!is_valid_mouse_button(u8::MAX));
    }

    #[test]
    fn paste_payload_validation_enforces_size_and_nul_limits() {
        assert!(validate_paste_payload("").is_err());
        assert!(validate_paste_payload("hello").is_ok());
        assert!(validate_paste_payload("a\0b").is_err());
        let ok_max = "x".repeat(MAX_PASTE_BYTES);
        assert!(validate_paste_payload(&ok_max).is_ok());
        let too_big = "x".repeat(MAX_PASTE_BYTES + 1);
        assert!(validate_paste_payload(&too_big).is_err());
    }
}
