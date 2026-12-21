//! End-to-end WM checks on a private display. No access to the caller's X server.
use std::{
    fs,
    io::{BufRead, BufReader, ErrorKind},
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use x11rb::{
    connection::Connection, protocol::xproto::*, rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

struct Session {
    x: Child,
    shell: Option<Child>,
    home: PathBuf,
    conn: RustConnection,
    root: Window,
    display: String,
}

fn terminate(child: &mut Child) {
    if matches!(child.try_wait(), Ok(None)) {
        unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
        let deadline = Instant::now() + Duration::from_secs(3);
        while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        if matches!(child.try_wait(), Ok(None)) {
            let _ = child.kill();
        }
        let _ = child.wait();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(shell) = &mut self.shell {
            terminate(shell);
        }
        terminate(&mut self.x);
        let _ = fs::remove_dir_all(&self.home);
    }
}

fn eventually(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for X11 state");
        thread::sleep(Duration::from_millis(10));
    }
}

impl Session {
    fn start(kiosk: bool) -> Option<Self> {
        Self::start_with_options(kiosk, &[])
    }

    fn start_with_options(kiosk: bool, options: &[&str]) -> Option<Self> {
        let mut x = match Command::new("Xvfb")
            .args([
                "-displayfd",
                "1",
                "-screen",
                "0",
                "800x600x24",
                "-nolisten",
                "tcp",
            ])
            .args(options)
            .stdout(Stdio::piped())
            .spawn()
        {
            Ok(x) => x,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                eprintln!("Skipping live WM test: Xvfb unavailable");
                return None;
            }
            Err(e) => panic!("Xvfb: {e}"),
        };
        let mut number = String::new();
        BufReader::new(x.stdout.take().unwrap())
            .read_line(&mut number)
            .unwrap();
        let display = format!(":{}", number.trim().parse::<u16>().unwrap());
        let home = std::env::temp_dir().join(format!("rustx-shell-test-{}", x.id()));
        fs::create_dir(&home).unwrap();
        let (conn, index) = x11rb::connect(Some(&display)).unwrap();
        let root = conn.setup().roots[index].root;
        let mut s = Self {
            x,
            shell: None,
            home,
            conn,
            root,
            display,
        };
        let mut command = Command::new(env!("CARGO_BIN_EXE_rustx-shell"));
        command
            .env("DISPLAY", &s.display)
            .env("HOME", &s.home)
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("XAUTHORITY");
        if kiosk {
            command.args([
                "--kiosk",
                "--exec",
                r#"echo $$ > "$HOME/app.pid"; exec sleep 60"#,
            ]);
        }
        s.shell = Some(command.spawn().unwrap());
        eventually(|| {
            assert!(s.shell.as_mut().unwrap().try_wait().unwrap().is_none());
            !s.prop(s.root, "_NET_SUPPORTED").is_empty()
                && (kiosk || s.prop(s.root, "_NET_WORKAREA").len() == 16)
        });
        Some(s)
    }

    fn atom(&self, name: &str) -> Atom {
        self.conn
            .intern_atom(false, name.as_bytes())
            .unwrap()
            .reply()
            .unwrap()
            .atom
    }

    fn prop(&self, w: Window, name: &str) -> Vec<u32> {
        self.conn
            .get_property(false, w, self.atom(name), AtomEnum::ANY, 0, 64)
            .unwrap()
            .reply()
            .unwrap()
            .value32()
            .map(Iterator::collect)
            .unwrap_or_default()
    }

    fn window(&self) -> Window {
        let w = self.conn.generate_id().unwrap();
        self.conn
            .create_window(
                0,
                w,
                self.root,
                15,
                25,
                320,
                240,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::new(),
            )
            .unwrap()
            .check()
            .unwrap();
        w
    }

    fn map(&self, w: Window) {
        self.conn.map_window(w).unwrap().check().unwrap();
        eventually(|| self.prop(self.root, "_NET_CLIENT_LIST").contains(&w));
    }

    fn message(&self, w: Window, name: &str, data: [u32; 5]) {
        let event = ClientMessageEvent::new(32, w, self.atom(name), data);
        self.conn
            .send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT, event)
            .unwrap()
            .check()
            .unwrap();
    }

    fn geometry(&self, w: Window) -> (i16, i16, u16, u16) {
        let g = self.conn.get_geometry(w).unwrap().reply().unwrap();
        (g.x, g.y, g.width, g.height)
    }

    fn focused(&self, w: Window) -> bool {
        self.prop(self.root, "_NET_ACTIVE_WINDOW") == [w]
            && self.conn.get_input_focus().unwrap().reply().unwrap().focus == w
    }

    fn wait_protocol(&self, window: Window, protocol: Atom) -> Timestamp {
        let protocols = self.atom("WM_PROTOCOLS");
        let mut time = None;
        eventually(|| {
            while let Some(event) = self.conn.poll_for_event().unwrap() {
                if let x11rb::protocol::Event::ClientMessage(event) = event {
                    let data = event.data.as_data32();
                    if event.window == window && event.type_ == protocols && data[0] == protocol {
                        time = Some(data[1]);
                        return true;
                    }
                }
            }
            false
        });
        time.unwrap()
    }

    fn toast_count(&self) -> usize {
        self.conn
            .query_tree(self.root)
            .unwrap()
            .reply()
            .unwrap()
            .children
            .into_iter()
            .filter(|&w| {
                self.conn
                    .get_geometry(w)
                    .unwrap()
                    .reply()
                    .is_ok_and(|g| (g.width, g.height) == (340, 76))
            })
            .count()
    }
}

#[test]
fn both_managers_negotiate_focus_and_close_via_wm_protocols() {
    for kiosk in [false, true] {
        let Some(s) = Session::start(kiosk) else {
            return;
        };
        let w = s.window();
        let focus = s.atom("WM_TAKE_FOCUS");
        let delete = s.atom("WM_DELETE_WINDOW");
        s.conn
            .change_property32(
                PropMode::REPLACE,
                w,
                s.atom("WM_PROTOCOLS"),
                AtomEnum::ATOM,
                &[focus, delete],
            )
            .unwrap();
        s.conn
            .change_property32(
                PropMode::REPLACE,
                w,
                AtomEnum::WM_HINTS,
                AtomEnum::WM_HINTS,
                &[1, 0, 0, 0, 0, 0, 0, 0, 0],
            )
            .unwrap();
        s.map(w);
        assert_ne!(s.wait_protocol(w, focus), x11rb::CURRENT_TIME);
        assert_ne!(s.conn.get_input_focus().unwrap().reply().unwrap().focus, w);
        s.message(w, "_NET_CLOSE_WINDOW", [0; 5]);
        s.wait_protocol(w, delete);
        s.conn.unmap_window(w).unwrap().check().unwrap();
        eventually(|| s.prop(s.root, "_NET_CLIENT_LIST").is_empty());
        let attrs = s.conn.get_window_attributes(w).unwrap().reply().unwrap();
        assert!(!attrs.all_event_masks.contains(EventMask::PROPERTY_CHANGE));
        assert!(s.prop(w, "_NET_FRAME_EXTENTS").is_empty());
    }
}

#[test]
fn desktop_restores_nested_states_and_withdraws_cleanly() {
    let Some(s) = Session::start(false) else {
        return;
    };
    let work = s.prop(s.root, "_NET_WORKAREA");
    assert_eq!(work.len(), 16);
    let w = s.window();
    s.message(w, "_NET_REQUEST_FRAME_EXTENTS", [0; 5]);
    eventually(|| s.prop(w, "_NET_FRAME_EXTENTS").len() == 4);
    let normal_extents = s.prop(w, "_NET_FRAME_EXTENTS");
    let fs = s.atom("_NET_WM_STATE_FULLSCREEN");
    let max = s.atom("_NET_WM_STATE_MAXIMIZED_HORZ");
    s.conn
        .change_property32(
            PropMode::REPLACE,
            w,
            s.atom("_NET_WM_STATE"),
            AtomEnum::ATOM,
            &[fs, max],
        )
        .unwrap();
    s.map(w);
    eventually(|| s.focused(w) && s.geometry(w) == (0, 0, 800, 600));
    assert_eq!(s.prop(w, "_NET_FRAME_EXTENTS"), [0; 4]);
    let frame = s.conn.query_tree(w).unwrap().reply().unwrap().parent;
    s.message(w, "_NET_WM_STATE", [0, fs, 0, 0, 0]);
    eventually(|| s.geometry(frame) == (0, work[1] as i16, 800, work[3] as u16));
    assert_eq!(s.prop(w, "_NET_FRAME_EXTENTS"), normal_extents);
    s.message(w, "_NET_WM_STATE", [0, max, 0, 0, 0]);
    eventually(|| s.geometry(w).2 == 320 && s.geometry(w).3 == 240);

    for _ in 0..2 {
        s.message(w, "WM_CHANGE_STATE", [3, 0, 0, 0, 0]);
    }
    eventually(|| s.prop(w, "WM_STATE") == [3, 0]);
    s.message(w, "_NET_WM_DESKTOP", [2, 0, 0, 0, 0]);
    s.message(w, "_NET_ACTIVE_WINDOW", [0; 5]);
    eventually(|| s.focused(w) && s.prop(w, "WM_STATE") == [1, 0]);
    assert_eq!(s.prop(s.root, "_NET_CURRENT_DESKTOP"), [2]);
    assert_eq!(s.prop(w, "_NET_WM_DESKTOP"), [2]);
    assert!(s.prop(w, "_NET_WM_STATE").is_empty());

    s.conn.unmap_window(w).unwrap().check().unwrap();
    eventually(|| s.prop(s.root, "_NET_CLIENT_LIST").is_empty());
    assert!(s.prop(w, "WM_STATE").is_empty());
    assert_eq!(
        s.conn.query_tree(w).unwrap().reply().unwrap().parent,
        s.root
    );
    s.map(w);
    eventually(|| s.focused(w));
}

#[test]
fn desktop_respects_initial_workspace_and_preserves_mapping_order() {
    let Some(s) = Session::start(false) else {
        return;
    };
    let a = s.window();
    let b = s.window();
    let c = s.window();
    s.map(a);
    s.map(b);
    s.message(a, "_NET_ACTIVE_WINDOW", [0; 5]);
    eventually(|| s.focused(a));
    s.conn
        .change_property32(
            PropMode::REPLACE,
            c,
            s.atom("_NET_WM_DESKTOP"),
            AtomEnum::CARDINAL,
            &[3],
        )
        .unwrap();
    s.map(c);
    assert_eq!(s.prop(s.root, "_NET_CLIENT_LIST"), [a, b, c]);
    assert_eq!(s.prop(c, "_NET_WM_DESKTOP"), [3]);
    assert!(s.focused(a));
    assert_eq!(
        s.conn
            .get_window_attributes(c)
            .unwrap()
            .reply()
            .unwrap()
            .map_state,
        MapState::UNVIEWABLE
    );
    s.message(s.root, "_NET_CURRENT_DESKTOP", [3, 0, 0, 0, 0]);
    eventually(|| s.focused(c));
    s.conn.destroy_window(b).unwrap().check().unwrap();
    eventually(|| s.prop(s.root, "_NET_CLIENT_LIST") == [a, c]);
    assert!(s.focused(c));
}

#[test]
fn kiosk_without_randr_reaps_app_on_display_loss() {
    let Some(mut s) = Session::start_with_options(true, &["-extension", "RANDR"]) else {
        return;
    };
    let w = s.window();
    s.map(w);
    eventually(|| s.focused(w) && s.geometry(w) == (0, 0, 800, 600));
    let pid_file = s.home.join("app.pid");
    eventually(|| fs::metadata(&pid_file).is_ok_and(|m| m.len() > 0));
    let pid: u32 = fs::read_to_string(pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    terminate(&mut s.x);
    let shell = s.shell.as_mut().unwrap();
    eventually(|| shell.try_wait().unwrap().is_some());
    assert_eq!(shell.wait().unwrap().code(), Some(1));
    assert!(!PathBuf::from(format!("/proc/{pid}")).exists());
}

#[test]
fn kiosk_keeps_dialog_focus_and_survives_legacy_desktop_signals() {
    let Some(s) = Session::start(true) else {
        return;
    };
    let main = s.window();
    s.map(main);
    eventually(|| s.focused(main) && s.geometry(main) == (0, 0, 800, 600));
    let dialog = s.window();
    s.conn
        .change_property32(
            PropMode::REPLACE,
            dialog,
            AtomEnum::WM_TRANSIENT_FOR,
            AtomEnum::WINDOW,
            &[main],
        )
        .unwrap();
    s.map(dialog);
    eventually(|| s.focused(dialog));
    assert_eq!(s.geometry(dialog), (240, 180, 320, 240));
    unsafe { libc::kill(s.shell.as_ref().unwrap().id() as i32, libc::SIGUSR2) };
    s.message(main, "_NET_ACTIVE_WINDOW", [0; 5]);
    s.conn
        .configure_window(dialog, &ConfigureWindowAux::new().width(400u32))
        .unwrap();
    eventually(|| s.geometry(dialog) == (200, 180, 400, 240));
    assert!(s.focused(dialog));
    s.conn.destroy_window(dialog).unwrap().check().unwrap();
    eventually(|| s.focused(main));
    assert_eq!(s.prop(s.root, "_NET_CLIENT_LIST"), [main]);
}

#[test]
fn desktop_notifications_stay_on_their_own_display() {
    use rustx_common::notify::notification_path_for_display;
    use std::os::unix::{fs::PermissionsExt, net::UnixDatagram};
    let Some(a) = Session::start(false) else {
        return;
    };
    let b = Session::start(false).unwrap();
    let path_a = notification_path_for_display(&a.display).unwrap();
    let path_b = notification_path_for_display(&b.display).unwrap();
    assert_ne!(path_a, path_b);
    assert_eq!(
        fs::metadata(path_a.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o077,
        0
    );
    eventually(|| path_a.exists() && path_b.exists());
    let sender = UnixDatagram::unbound().unwrap();
    let msg = br#"{"summary":"test","body":"only on A","timeout_ms":15000}"#;
    sender.send_to(msg, &path_a).unwrap();
    eventually(|| a.toast_count() == 1);
    assert_eq!(b.toast_count(), 0);
    drop(a);
    assert!(!path_a.exists());
    assert!(path_b.exists());
}
