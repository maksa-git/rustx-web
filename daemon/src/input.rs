use std::sync::Mutex;
use tracing::warn;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::ConnectionExt as XProtoExt;
use x11rb::protocol::xtest::ConnectionExt as XTestExt;
use x11rb::rust_connection::RustConnection;

pub struct InputManager {
    conn: Mutex<Option<RustConnection>>,
    display_num: String,
}

impl InputManager {
    pub fn new(display_num: &str) -> Self {
        let conn = match x11rb::connect(Some(display_num)) {
            Ok((c, _)) => Some(c),
            Err(e) => {
                warn!("X11 input connection to '{}' failed: {}. Retrying on demand.", display_num, e);
                None
            }
        };

        Self {
            conn: Mutex::new(conn),
            display_num: display_num.to_string(),
        }
    }

    fn ensure_conn(&self) -> bool {
        let mut conn_guard = self.conn.lock().unwrap();
        if conn_guard.is_none() {
            if let Ok((c, _)) = x11rb::connect(Some(&self.display_num)) {
                *conn_guard = Some(c);
            }
        }
        conn_guard.is_some()
    }

    pub fn handle_mouse_move(&self, x: i16, y: i16) {
        if !self.ensure_conn() {
            return;
        }
        let conn_guard = self.conn.lock().unwrap();
        if let Some(ref conn) = *conn_guard {
            let root = conn.setup().roots[0].root;
            let _ = conn.warp_pointer(x11rb::NONE, root, 0, 0, 0, 0, x, y);
            let _ = conn.flush();
        }
    }

    pub fn handle_mouse_button(&self, button: u8, down: bool) {
        if !self.ensure_conn() {
            return;
        }
        let conn_guard = self.conn.lock().unwrap();
        if let Some(ref conn) = *conn_guard {
            let _ = conn.xtest_fake_input(
                if down { 4 } else { 5 }, // 4 = ButtonPress, 5 = ButtonRelease
                button,
                0,
                x11rb::NONE,
                0,
                0,
                0,
            );
            let _ = conn.flush();
        }
    }

    pub fn handle_key(&self, keycode: u8, down: bool) {
        if !self.ensure_conn() {
            return;
        }
        let conn_guard = self.conn.lock().unwrap();
        if let Some(ref conn) = *conn_guard {
            let _ = conn.xtest_fake_input(
                if down { 2 } else { 3 }, // 2 = KeyPress, 3 = KeyRelease
                keycode,
                0,
                x11rb::NONE,
                0,
                0,
                0,
            );
            let _ = conn.flush();
        }
    }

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

    pub fn handle_gamepad(&self, _axes: &[f32], _buttons: &[bool]) {
        // Gamepad stub for lite profile
    }
}
