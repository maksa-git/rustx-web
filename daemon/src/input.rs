use std::sync::Mutex;
use tracing::{info, warn};
use x11rb::connection::Connection;
use x11rb::protocol::xtest::ConnectionExt as XTestExt;
use x11rb::rust_connection::RustConnection;

pub struct InputManager {
    conn: Mutex<Option<(RustConnection, u32)>>, // connection + root window id
    display_num: String,
}

impl InputManager {
    pub fn new(display_num: &str) -> Self {
        let conn = Self::connect_x11(display_num);
        Self {
            conn: Mutex::new(conn),
            display_num: display_num.to_string(),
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

    /// Direct clipboard typing using xdotool
    pub fn handle_paste(&self, text: &str) {
        let display = self.display_num.clone();
        let text = text.to_string();
        std::thread::spawn(move || {
            let _ = std::process::Command::new("xdotool")
                .env("DISPLAY", &display)
                .args(["type", "--clearmodifiers", "--delay", "2", "--", &text])
                .status();
        });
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
