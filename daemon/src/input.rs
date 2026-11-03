use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::sync::Mutex;
use tracing::{info, warn};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::ConnectionExt as XProtoExt;
use x11rb::protocol::xtest::ConnectionExt as XTestExt;
use x11rb::rust_connection::RustConnection;

// Linux input event definitions
const EV_KEY: u16 = 0x01;
const EV_ABS: u16 = 0x03;
const EV_SYN: u16 = 0x00;
const SYN_REPORT: u16 = 0x00;

// Xbox 360 controller button codes
const BTN_A: u16 = 0x130;
const BTN_B: u16 = 0x131;
const BTN_X: u16 = 0x133;
const BTN_Y: u16 = 0x134;
const BTN_TL: u16 = 0x136; // Left Bumper
const BTN_TR: u16 = 0x137; // Right Bumper
const BTN_SELECT: u16 = 0x13a; // Back
const BTN_START: u16 = 0x13b; // Start
const BTN_MODE: u16 = 0x13c; // Guide
const BTN_THUMBL: u16 = 0x13d; // Left Stick Click
const BTN_THUMBR: u16 = 0x13e; // Right Stick Click

// D-Pad buttons
const BTN_DPAD_UP: u16 = 0x220;
const BTN_DPAD_DOWN: u16 = 0x221;
const BTN_DPAD_LEFT: u16 = 0x222;
const BTN_DPAD_RIGHT: u16 = 0x223;

// Absolute axes
const ABS_X: u16 = 0x00; // Left Stick X
const ABS_Y: u16 = 0x01; // Left Stick Y
const ABS_Z: u16 = 0x02; // Left Trigger
const ABS_RX: u16 = 0x03; // Right Stick X
const ABS_RY: u16 = 0x04; // Right Stick Y
const ABS_RZ: u16 = 0x05; // Right Trigger

// ioctl request numbers for /dev/uinput
const UI_SET_EVBIT: libc::c_ulong = 1074025828;
const UI_SET_KEYBIT: libc::c_ulong = 1074025829;
const UI_SET_ABSBIT: libc::c_ulong = 1074025831;
const UI_DEV_CREATE: libc::c_ulong = 21761;
const UI_DEV_DESTROY: libc::c_ulong = 21762;

#[repr(C)]
struct UinputSetup {
    id: InputId,
    name: [libc::c_char; 80],
    ff_effects_max: u32,
}

#[repr(C)]
struct InputId {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
}

#[repr(C)]
struct InputEvent {
    time: libc::timeval,
    type_: u16,
    code: u16,
    value: i32,
}

pub struct VirtualGamepad {
    file: Option<File>,
}

impl VirtualGamepad {
    pub fn new() -> Self {
        match OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open("/dev/uinput")
        {
            Ok(file) => {
                let fd = file.as_raw_fd();
                unsafe {
                    libc::ioctl(fd, UI_SET_EVBIT, EV_KEY as libc::c_ulong);
                    libc::ioctl(fd, UI_SET_EVBIT, EV_ABS as libc::c_ulong);
                    libc::ioctl(fd, UI_SET_EVBIT, EV_SYN as libc::c_ulong);

                    // Register Xbox 360 Buttons
                    for btn in [
                        BTN_A, BTN_B, BTN_X, BTN_Y, BTN_TL, BTN_TR, BTN_SELECT, BTN_START,
                        BTN_MODE, BTN_THUMBL, BTN_THUMBR, BTN_DPAD_UP, BTN_DPAD_DOWN,
                        BTN_DPAD_LEFT, BTN_DPAD_RIGHT,
                    ] {
                        libc::ioctl(fd, UI_SET_KEYBIT, btn as libc::c_ulong);
                    }

                    // Register Axes
                    for abs in [ABS_X, ABS_Y, ABS_Z, ABS_RX, ABS_RY, ABS_RZ] {
                        libc::ioctl(fd, UI_SET_ABSBIT, abs as libc::c_ulong);
                    }

                    // Setup device description (Xbox 360 controller)
                    let mut name = [0 as libc::c_char; 80];
                    let dev_name = b"Microsoft X-Box 360 pad\0";
                    for (i, &b) in dev_name.iter().enumerate() {
                        name[i] = b as libc::c_char;
                    }

                    let setup = UinputSetup {
                        id: InputId {
                            bustype: 0x03, // BUS_USB
                            vendor: 0x045e, // Microsoft
                            product: 0x028e, // Xbox 360
                            version: 0x0114,
                        },
                        name,
                        ff_effects_max: 0,
                    };

                    let ptr = &setup as *const UinputSetup as *const libc::c_void;
                    if libc::ioctl(fd, 1074287875, ptr) < 0 { // UI_DEV_SETUP
                        // Fallback: older uinput struct write if needed
                    }

                    if libc::ioctl(fd, UI_DEV_CREATE) < 0 {
                        warn!("Failed to create /dev/uinput device");
                        return Self { file: None };
                    }
                }
                info!("Virtual Xbox 360 Gamepad created via /dev/uinput");
                Self { file: Some(file) }
            }
            Err(e) => {
                warn!("/dev/uinput not available: {}. Gamepads disabled in browser.", e);
                Self { file: None }
            }
        }
    }

    pub fn emit_event(&mut self, type_: u16, code: u16, value: i32) {
        if let Some(ref mut file) = self.file {
            let event = InputEvent {
                time: libc::timeval {
                    tv_sec: 0,
                    tv_usec: 0,
                },
                type_,
                code,
                value,
            };
            let slice = unsafe {
                std::slice::from_raw_parts(
                    &event as *const InputEvent as *const u8,
                    std::mem::size_of::<InputEvent>(),
                )
            };
            let _ = file.write_all(slice);
        }
    }

    pub fn sync(&mut self) {
        self.emit_event(EV_SYN, SYN_REPORT, 0);
    }

    pub fn update_gamepad(&mut self, axes: &[f32], buttons: &[bool]) {
        // Map axes: [-1.0, 1.0] to [-32768, 32767]
        if axes.len() >= 4 {
            let lx = (axes[0] * 32767.0) as i32;
            let ly = (axes[1] * 32767.0) as i32;
            let rx = (axes[2] * 32767.0) as i32;
            let ry = (axes[3] * 32767.0) as i32;

            self.emit_event(EV_ABS, ABS_X, lx);
            self.emit_event(EV_ABS, ABS_Y, ly);
            self.emit_event(EV_ABS, ABS_RX, rx);
            self.emit_event(EV_ABS, ABS_RY, ry);
        }

        // Standard Gamepad Button mapping (W3C Standard Gamepad layout)
        let btn_map = [
            BTN_A,          // 0: A
            BTN_B,          // 1: B
            BTN_X,          // 2: X
            BTN_Y,          // 3: Y
            BTN_TL,         // 4: LB
            BTN_TR,         // 5: RB
            ABS_Z,          // 6: LT (treated as trigger or button)
            ABS_RZ,         // 7: RT
            BTN_SELECT,     // 8: Back
            BTN_START,      // 9: Start
            BTN_THUMBL,     // 10: Left Stick
            BTN_THUMBR,     // 11: Right Stick
            BTN_DPAD_UP,    // 12: Dpad Up
            BTN_DPAD_DOWN,  // 13: Dpad Down
            BTN_DPAD_LEFT,  // 14: Dpad Left
            BTN_DPAD_RIGHT, // 15: Dpad Right
            BTN_MODE,       // 16: Guide/Xbox
        ];

        for (i, &pressed) in buttons.iter().enumerate() {
            if i < btn_map.len() {
                let code = btn_map[i];
                if code == ABS_Z || code == ABS_RZ {
                    self.emit_event(EV_ABS, code, if pressed { 255 } else { 0 });
                } else {
                    self.emit_event(EV_KEY, code, if pressed { 1 } else { 0 });
                }
            }
        }

        self.sync();
    }
}

impl Drop for VirtualGamepad {
    fn drop(&mut self) {
        if let Some(file) = self.file.take() {
            unsafe {
                libc::ioctl(file.as_raw_fd(), UI_DEV_DESTROY);
            }
        }
    }
}

pub struct InputManager {
    conn: Mutex<Option<RustConnection>>,
    gamepad: Mutex<VirtualGamepad>,
    display_num: String,
}

impl InputManager {
    pub fn new(display_num: &str) -> Self {
        let conn = match x11rb::connect(Some(display_num)) {
            Ok((c, _)) => Some(c),
            Err(e) => {
                warn!("X11 connection for input failed: {}. Retrying on demand.", e);
                None
            }
        };

        Self {
            conn: Mutex::new(conn),
            gamepad: Mutex::new(VirtualGamepad::new()),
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

    pub fn handle_gamepad(&self, axes: &[f32], buttons: &[bool]) {
        let mut pad = self.gamepad.lock().unwrap();
        pad.update_gamepad(axes, buttons);
    }

    pub fn handle_paste(&self, text: &str) {
        let display = self.display_num.clone();
        let text = text.to_string();
        std::thread::spawn(move || {
            let _ = std::process::Command::new("xdotool")
                .env("DISPLAY", &display)
                .args(["type", "--clearmodifiers", "--delay", "5", "--", &text])
                .status();
        });
    }
}
