use std::{
    error::Error,
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    process::{Child, Command},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use x11rb::{
    connection::Connection,
    protocol::{
        randr::{ConnectionExt as RandrExt, NotifyMask},
        xproto::*,
        Event,
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as PropertyExt,
    COPY_DEPTH_FROM_PARENT, CURRENT_TIME, NONE,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        WM_TAKE_FOCUS,
        WM_STATE,
        _RUSTX_FOCUS_TIME,
        _NET_SUPPORTED,
        _NET_SUPPORTING_WM_CHECK,
        _NET_WM_NAME,
        UTF8_STRING,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DIALOG,
        _NET_WM_WINDOW_TYPE_UTILITY,
        _NET_WM_WINDOW_TYPE_SPLASH,
        _NET_WM_WINDOW_TYPE_MENU,
        _NET_WM_WINDOW_TYPE_DROPDOWN_MENU,
        _NET_WM_WINDOW_TYPE_POPUP_MENU,
        _NET_WM_WINDOW_TYPE_TOOLTIP,
        _NET_WM_WINDOW_TYPE_COMBO,
        _NET_WM_WINDOW_TYPE_DND,
        _NET_WM_WINDOW_TYPE_NOTIFICATION,
        _NET_ACTIVE_WINDOW,
        _NET_CLOSE_WINDOW,
        _NET_REQUEST_FRAME_EXTENTS,
        _NET_FRAME_EXTENTS,
        _NET_CLIENT_LIST,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Main,
    Dialog,
    Popup,
}

fn classify(transient: bool, dialog: bool, popup: bool) -> Kind {
    if popup {
        Kind::Popup
    } else if transient || dialog {
        Kind::Dialog
    } else {
        Kind::Main
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Geometry {
    x: i32,
    y: i32,
    width: u16,
    height: u16,
}

fn geometry(kind: Kind, screen: (u16, u16), requested: Geometry) -> Geometry {
    let (width, height) = screen;
    match kind {
        Kind::Main => Geometry {
            x: 0,
            y: 0,
            width,
            height,
        },
        Kind::Dialog => {
            let dialog_w = requested.width.min(width);
            let dialog_h = requested.height.min(height);
            Geometry {
                x: i32::from((width - dialog_w) / 2),
                y: i32::from((height - dialog_h) / 2),
                width: dialog_w,
                height: dialog_h,
            }
        }
        Kind::Popup => requested,
    }
}

struct Managed {
    window: Window,
    kind: Kind,
    requested: Geometry,
}

struct Wm {
    conn: RustConnection,
    root: Window,
    support: Window,
    screen: (u16, u16),
    atoms: Atoms,
    windows: Vec<Managed>,
    active: Window,
    input: crate::focus::Focus,
}

impl Wm {
    fn new() -> Result<Self> {
        let (conn, screen_num) = x11rb::connect(None)?;
        let screen = &conn.setup().roots[screen_num];
        let root = screen.root;
        let size = (screen.width_in_pixels, screen.height_in_pixels);
        conn.change_window_attributes(
            root,
            &ChangeWindowAttributesAux::new().event_mask(
                EventMask::SUBSTRUCTURE_REDIRECT
                    | EventMask::SUBSTRUCTURE_NOTIFY
                    | EventMask::STRUCTURE_NOTIFY,
            ),
        )?
        .check()?;
        // Root ConfigureNotify also covers servers without RandR.
        if let Ok(cookie) = conn.randr_select_input(root, NotifyMask::SCREEN_CHANGE) {
            let _ = cookie.check();
        }
        let atoms = Atoms::new(&conn)?.reply()?;
        let support = conn.generate_id()?;
        conn.create_window(
            COPY_DEPTH_FROM_PARENT,
            support,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )?;
        for window in [root, support] {
            conn.change_property32(
                PropMode::REPLACE,
                window,
                atoms._NET_SUPPORTING_WM_CHECK,
                AtomEnum::WINDOW,
                &[support],
            )?;
        }
        conn.change_property8(
            PropMode::REPLACE,
            support,
            atoms._NET_WM_NAME,
            atoms.UTF8_STRING,
            b"RustX Kiosk",
        )?;
        conn.change_property32(
            PropMode::REPLACE,
            root,
            atoms._NET_SUPPORTED,
            AtomEnum::ATOM,
            &[
                atoms._NET_SUPPORTING_WM_CHECK,
                atoms._NET_WM_NAME,
                atoms._NET_WM_WINDOW_TYPE,
                atoms._NET_ACTIVE_WINDOW,
                atoms._NET_CLOSE_WINDOW,
                atoms._NET_CLIENT_LIST,
                atoms._NET_REQUEST_FRAME_EXTENTS,
                atoms._NET_FRAME_EXTENTS,
            ],
        )?;
        let mut wm = Self {
            conn,
            root,
            support,
            screen: size,
            input: crate::focus::Focus::new(support, atoms.WM_PROTOCOLS, atoms.WM_TAKE_FOCUS, atoms._RUSTX_FOCUS_TIME),
            atoms,
            windows: Vec::new(),
            active: NONE,
        };
        let existing = wm.conn.query_tree(root)?.reply()?.children;
        for window in existing {
            let viewable = wm
                .conn
                .get_window_attributes(window)?
                .reply()
                .is_ok_and(|attrs| {
                    !attrs.override_redirect
                        && attrs.map_state == MapState::VIEWABLE
                        && attrs.class == WindowClass::INPUT_OUTPUT
                });
            if viewable {
                wm.map(window)?;
            }
        }
        if wm.windows.is_empty() {
            wm.publish_windows()?;
            wm.focus(NONE, CURRENT_TIME)?;
        }
        wm.conn.flush()?;
        Ok(wm)
    }

    fn property(&self, window: Window, property: Atom, kind: AtomEnum) -> Vec<u32> {
        self.conn
            .get_property(false, window, property, kind, 0, 64)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .and_then(|reply| reply.value32().map(Iterator::collect))
            .unwrap_or_default()
    }

    fn kind(&self, window: Window) -> Kind {
        let a = &self.atoms;
        let transient = self
            .property(window, AtomEnum::WM_TRANSIENT_FOR.into(), AtomEnum::WINDOW)
            .first()
            .is_some_and(|&window| window != NONE);
        let types = self.property(window, a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM);
        let dialog = [
            a._NET_WM_WINDOW_TYPE_DIALOG,
            a._NET_WM_WINDOW_TYPE_UTILITY,
            a._NET_WM_WINDOW_TYPE_SPLASH,
        ]
        .iter()
        .any(|kind| types.contains(kind));
        let popup = [
            a._NET_WM_WINDOW_TYPE_MENU,
            a._NET_WM_WINDOW_TYPE_DROPDOWN_MENU,
            a._NET_WM_WINDOW_TYPE_POPUP_MENU,
            a._NET_WM_WINDOW_TYPE_TOOLTIP,
            a._NET_WM_WINDOW_TYPE_COMBO,
            a._NET_WM_WINDOW_TYPE_DND,
            a._NET_WM_WINDOW_TYPE_NOTIFICATION,
        ]
        .iter()
        .any(|kind| types.contains(kind));
        classify(transient, dialog, popup)
    }

    fn frame_extents(&self, window: Window) -> Result<()> {
        self.conn.change_property32(
            PropMode::REPLACE,
            window,
            self.atoms._NET_FRAME_EXTENTS,
            AtomEnum::CARDINAL,
            &[0; 4],
        )?;
        Ok(())
    }

    fn place(&self, managed: &Managed, notify: bool) -> Result<()> {
        let Geometry {
            x,
            y,
            width,
            height,
        } = geometry(managed.kind, self.screen, managed.requested);
        let window = managed.window;
        self.conn.configure_window(
            window,
            &ConfigureWindowAux::new()
                .x(x)
                .y(y)
                .width(u32::from(width))
                .height(u32::from(height))
                .border_width(0),
        )?;
        if notify {
            self.conn.send_event(
                false,
                window,
                EventMask::STRUCTURE_NOTIFY,
                ConfigureNotifyEvent {
                    response_type: CONFIGURE_NOTIFY_EVENT,
                    sequence: 0,
                    event: window,
                    window,
                    above_sibling: NONE,
                    x: x as i16,
                    y: y as i16,
                    width,
                    height,
                    border_width: 0,
                    override_redirect: false,
                },
            )?;
        }
        Ok(())
    }

    fn publish_windows(&self) -> Result<()> {
        let windows: Vec<_> = self.windows.iter().map(|managed| managed.window).collect();
        self.conn.change_property32(
            PropMode::REPLACE,
            self.root,
            self.atoms._NET_CLIENT_LIST,
            AtomEnum::WINDOW,
            &windows,
        )?;
        Ok(())
    }

    fn focus(&mut self, window: Window, time: Timestamp) -> Result<()> {
        if window != NONE {
            self.conn.configure_window(
                window,
                &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
            )?;
            self.input.request(&self.conn, window, time)?;
        } else {
            self.conn
                .set_input_focus(InputFocus::POINTER_ROOT, self.root, time)?;
        }
        self.active = window;
        self.conn.change_property32(
            PropMode::REPLACE,
            self.root,
            self.atoms._NET_ACTIVE_WINDOW,
            AtomEnum::WINDOW,
            &[window],
        )?;
        Ok(())
    }

    fn send_protocol(&self, window: Window, protocol: Atom, time: Timestamp) -> Result<()> {
        self.conn.send_event(
            false,
            window,
            EventMask::NO_EVENT,
            ClientMessageEvent::new(
                32,
                window,
                self.atoms.WM_PROTOCOLS,
                [protocol, time, 0, 0, 0],
            ),
        )?;
        Ok(())
    }

    fn map(&mut self, window: Window) -> Result<()> {
        let Ok(attrs) = self.conn.get_window_attributes(window)?.reply() else {
            return Ok(());
        };
        if attrs.override_redirect || attrs.class != WindowClass::INPUT_OUTPUT {
            self.conn.map_window(window)?;
            return Ok(());
        }
        let Ok(current) = self.conn.get_geometry(window)?.reply() else {
            return Ok(());
        };
        let kind = self.kind(window);
        self.windows.retain(|managed| managed.window != window);
        let managed = Managed {
            window,
            kind,
            requested: Geometry {
                x: i32::from(current.x),
                y: i32::from(current.y),
                width: current.width,
                height: current.height,
            },
        };
        self.conn.change_window_attributes(
            window,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )?;
        self.frame_extents(window)?;
        self.conn.change_property32(
            PropMode::REPLACE,
            window,
            self.atoms.WM_STATE,
            self.atoms.WM_STATE,
            &[1, NONE],
        )?;
        self.place(&managed, false)?;
        self.conn.map_window(window)?;
        self.windows.push(managed);
        self.publish_windows()?;
        match kind {
            Kind::Popup => {
                self.conn.configure_window(
                    window,
                    &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                )?;
            }
            Kind::Dialog => self.focus(window, CURRENT_TIME)?,
            Kind::Main => {
                // A newly created main window starts above existing dialogs.
                // Raise it first so that closing the dialog reveals the right app.
                self.conn.configure_window(window, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
                self.restore_focus()?;
            }
        }
        Ok(())
    }

    fn restore_focus(&mut self) -> Result<()> {
        let target = self
            .windows
            .iter()
            .rev()
            .find(|managed| managed.kind == Kind::Dialog)
            .or_else(|| {
                self.windows
                    .iter()
                    .rev()
                    .find(|managed| managed.kind == Kind::Main)
            })
            .map_or(NONE, |managed| managed.window);
        self.focus(target, CURRENT_TIME)
    }

    fn remove(&mut self, window: Window) -> Result<()> {
        let before = self.windows.len();
        self.windows.retain(|managed| managed.window != window);
        if self.windows.len() != before {
            self.publish_windows()?;
            if self.active == window {
                self.restore_focus()?;
            }
        }
        Ok(())
    }

    fn configure(&mut self, event: ConfigureRequestEvent) -> Result<()> {
        let Some(index) = self
            .windows
            .iter()
            .position(|managed| managed.window == event.window)
        else {
            self.conn.configure_window(
                event.window,
                &ConfigureWindowAux::from_configure_request(&event),
            )?;
            return Ok(());
        };
        let managed = &mut self.windows[index];
        if event.value_mask.contains(ConfigWindow::WIDTH) {
            managed.requested.width = event.width.max(1);
        }
        if event.value_mask.contains(ConfigWindow::HEIGHT) {
            managed.requested.height = event.height.max(1);
        }
        if event.value_mask.contains(ConfigWindow::X) {
            managed.requested.x = event.x.into();
        }
        if event.value_mask.contains(ConfigWindow::Y) {
            managed.requested.y = event.y.into();
        }
        if managed.kind == Kind::Popup {
            let aux = ConfigureWindowAux::from_configure_request(&event).border_width(0);
            self.conn.configure_window(event.window, &aux)?;
        } else {
            self.place(&self.windows[index], true)?;
        }
        Ok(())
    }

    fn resize(&mut self, width: u16, height: u16) -> Result<()> {
        if self.screen != (width, height) && width != 0 && height != 0 {
            self.screen = (width, height);
            for managed in self
                .windows
                .iter()
                .filter(|managed| managed.kind != Kind::Popup)
            {
                self.place(managed, false)?;
            }
        }
        Ok(())
    }

    fn event(&mut self, event: Event) -> Result<()> {
        match event {
            Event::MapRequest(event) => self.map(event.window)?,
            Event::ConfigureRequest(event) => self.configure(event)?,
            Event::UnmapNotify(event) => {
                if self
                    .windows
                    .iter()
                    .any(|managed| managed.window == event.window)
                {
                    self.conn
                        .delete_property(event.window, self.atoms.WM_STATE)?;
                    self.conn.delete_property(event.window, self.atoms._NET_FRAME_EXTENTS)?;
                    self.conn.change_window_attributes(event.window,
                        &ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT))?;
                }
                self.remove(event.window)?;
            }
            Event::DestroyNotify(event) => self.remove(event.window)?,
            Event::RandrScreenChangeNotify(event) if event.response_type & 0x80 == 0 => self.resize(event.width, event.height)?,
            Event::ConfigureNotify(event) if event.window == self.root && event.response_type & 0x80 == 0 => {
                self.resize(event.width, event.height)?
            }
            Event::PropertyNotify(event)
                if event.window == self.support && event.atom == self.atoms._RUSTX_FOCUS_TIME =>
            {
                self.input.property_changed(&self.conn, &event, Some(self.active))?;
            }
            Event::PropertyNotify(event)
                if event.atom == self.atoms._NET_WM_WINDOW_TYPE
                    || event.atom == u32::from(AtomEnum::WM_TRANSIENT_FOR) =>
            {
                if let Some(index) = self
                    .windows
                    .iter()
                    .position(|managed| managed.window == event.window)
                {
                    let kind = self.kind(event.window);
                    if self.windows[index].kind == kind {
                        return Ok(());
                    }
                    self.windows[index].kind = kind;
                    self.place(&self.windows[index], false)?;
                    self.restore_focus()?;
                    if kind == Kind::Popup {
                        self.conn.configure_window(event.window,
                            &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
                    }
                }
            }
            Event::ClientMessage(event) if event.format != 32 => {}
            Event::ClientMessage(event) if event.type_ == self.atoms._NET_REQUEST_FRAME_EXTENTS => {
                self.frame_extents(event.window)?;
            }
            Event::ClientMessage(event) if event.type_ == self.atoms._NET_CLOSE_WINDOW
                && self.windows.iter().any(|w| w.window == event.window) => {
                let protocols =
                    self.property(event.window, self.atoms.WM_PROTOCOLS, AtomEnum::ATOM);
                if protocols.contains(&self.atoms.WM_DELETE_WINDOW) {
                    self.send_protocol(
                        event.window,
                        self.atoms.WM_DELETE_WINDOW,
                        event.data.as_data32()[0],
                    )?;
                } else {
                    self.conn.kill_client(event.window)?;
                }
            }
            Event::ClientMessage(event) if event.type_ == self.atoms._NET_ACTIVE_WINDOW => {
                if let Some(managed) = self
                    .windows
                    .iter()
                    .find(|managed| managed.window == event.window)
                {
                    if managed.kind == Kind::Dialog
                        || (managed.kind == Kind::Main
                            && !self
                                .windows
                                .iter()
                                .any(|managed| managed.kind == Kind::Dialog))
                    {
                        self.focus(event.window, event.data.as_data32()[1])?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

struct AppChild {
    child: Child,
    group: i32,
    started: Instant,
}

impl AppChild {
    fn launch(command: &str) -> io::Result<Self> {
        let child = Command::new("sh")
            .args(["-c", command])
            .process_group(0)
            .spawn()?;
        Ok(Self {
            group: child.id() as i32,
            child,
            started: Instant::now(),
        })
    }
}

impl Drop for AppChild {
    fn drop(&mut self) {
        if unsafe { libc::kill(-self.group, libc::SIGTERM) } == 0 {
            let deadline = Instant::now() + Duration::from_millis(200);
            while Instant::now() < deadline && unsafe { libc::kill(-self.group, 0) } == 0 {
                let _ = self.child.try_wait();
                std::thread::sleep(Duration::from_millis(20));
            }
            if unsafe { libc::kill(-self.group, 0) } == 0 {
                unsafe { libc::kill(-self.group, libc::SIGKILL) };
            }
        }
        let _ = self.child.wait();
    }
}

fn reopen_delay(lifetime: Duration, rapid_exits: &mut u8) -> Option<Duration> {
    if lifetime >= Duration::from_secs(5) {
        *rapid_exits = 0;
        return Some(Duration::from_millis(150));
    }
    *rapid_exits += 1;
    match *rapid_exits {
        1 => Some(Duration::from_secs(1)),
        2 => Some(Duration::from_secs(2)),
        3 | 4 => Some(Duration::from_secs(5)),
        _ => None,
    }
}

// False signals crash-loop exhaustion to the session supervisor.
pub(crate) fn run(command: &str, keep_alive: bool) -> Result<bool> {
    use signal_hook::consts::{SIGCHLD, SIGINT, SIGTERM, SIGUSR1, SIGUSR2};
    // Older desktop tools broadcast these signals to every rustx-shell process.
    for signal in [SIGUSR1, SIGUSR2] {
        signal_hook::flag::register(signal, Arc::new(AtomicBool::new(false)))?;
    }
    let mut wm = Wm::new()?;
    let (mut wake, notify) = UnixStream::pair()?;
    wake.set_nonblocking(true)?;
    let stop = Arc::new(AtomicBool::new(false));
    for signal in [SIGTERM, SIGINT] {
        signal_hook::flag::register(signal, stop.clone())?;
    }
    for signal in [SIGCHLD, SIGTERM, SIGINT] {
        signal_hook::low_level::pipe::register(signal, notify.try_clone()?)?;
    }
    let mut app = None;
    let mut reopen_at = Instant::now();
    let mut rapid_exits = 0;
    let mut fds = [
        libc::pollfd {
            fd: wm.conn.stream().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: wake.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(true);
        }
        if app.is_none() && Instant::now() >= reopen_at {
            app = Some(AppChild::launch(command)?);
        }
        if let Some(running) = app.as_mut() {
            if let Some(status) = running.child.try_wait()? {
                if !keep_alive {
                    return if status.success() {
                        Ok(true)
                    } else {
                        Err(format!("App exited with {status}").into())
                    };
                }
                let Some(delay) = reopen_delay(running.started.elapsed(), &mut rapid_exits) else {
                    eprintln!("rustx-shell kiosk: app exited rapidly five times ({status})");
                    return Ok(false);
                };
                app = None;
                reopen_at = Instant::now() + delay;
            }
        }
        let mut drained = false;
        for _ in 0..256 {
            let Some(event) = wm.conn.poll_for_event()? else {
                drained = true;
                break;
            };
            wm.event(event)?;
        }
        wm.conn.flush()?;
        if !drained {
            continue;
        }
        let timeout = if app.is_some() {
            -1
        } else {
            (reopen_at.saturating_duration_since(Instant::now()).as_millis() + 1) as i32
        };
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error.into());
            }
            continue;
        }
        if fds.iter().any(|fd| fd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0) {
            return Err("Kiosk event connection closed".into());
        }
        if fds[1].revents & libc::POLLIN != 0 {
            let _ = wake.read(&mut [0; 64]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapid_exits_back_off_and_stop_until_a_healthy_run_resets_the_count() {
        let mut rapid = 0;
        for seconds in [1, 2, 5, 5] {
            assert_eq!(reopen_delay(Duration::ZERO, &mut rapid), Some(Duration::from_secs(seconds)));
        }
        assert_eq!(reopen_delay(Duration::ZERO, &mut rapid), None);
        assert_eq!(reopen_delay(Duration::from_secs(5), &mut rapid), Some(Duration::from_millis(150)));
        assert_eq!(reopen_delay(Duration::from_millis(4999), &mut rapid), Some(Duration::from_secs(1)));
    }
    #[test]
    fn fills_screen_with_main_and_centers_dialog() {
        let requested = Geometry {
            x: 100,
            y: 100,
            width: 400,
            height: 300,
        };
        assert_eq!(
            geometry(Kind::Main, (800, 600), requested),
            Geometry {
                x: 0,
                y: 0,
                width: 800,
                height: 600
            }
        );
        assert_eq!(
            geometry(Kind::Dialog, (800, 600), requested),
            Geometry {
                x: 200,
                y: 150,
                width: 400,
                height: 300
            }
        );
        assert_eq!(
            geometry(Kind::Dialog, (200, 500), requested),
            Geometry {
                x: 0,
                y: 100,
                width: 200,
                height: 300
            }
        );
        assert_eq!(geometry(Kind::Popup, (800, 600), requested), requested);
    }

    #[test]
    fn transient_and_declared_dialogs_are_managed_without_repositioning_popups() {
        assert_eq!(classify(false, false, false), Kind::Main);
        assert_eq!(classify(true, false, false), Kind::Dialog);
        assert_eq!(classify(false, true, false), Kind::Dialog);
        assert_eq!(classify(true, true, true), Kind::Popup);
    }
}
