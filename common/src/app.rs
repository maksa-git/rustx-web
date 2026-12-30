use crate::gfx::{scale_u32, union_expose_rect, Canvas};
use crate::theme::{self as th, load_active_theme, AccentPalette};
use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::sync::Arc;
use x11rb::connection::Connection;
use x11rb::errors::ConnectionError;
use x11rb::protocol::xfixes::ConnectionExt as XFixesExt;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperExt;

const DEFAULT_VERTICAL_MARGIN: u32 = 96;

pub const KEY_BACKSPACE: u32 = 0xFF08;
pub const KEY_TAB: u32 = 0xFF09;
pub const KEY_RETURN: u32 = 0xFF0D;
pub const KEY_ESCAPE: u32 = 0xFF1B;
pub const KEY_HOME: u32 = 0xFF50;
pub const KEY_LEFT: u32 = 0xFF51;
pub const KEY_UP: u32 = 0xFF52;
pub const KEY_RIGHT: u32 = 0xFF53;
pub const KEY_DOWN: u32 = 0xFF54;
pub const KEY_PAGE_UP: u32 = 0xFF55;
pub const KEY_PAGE_DOWN: u32 = 0xFF56;
pub const KEY_END: u32 = 0xFF57;
pub const KEY_INSERT: u32 = 0xFF63;
pub const KEY_KP_ENTER: u32 = 0xFF8D;
pub const KEY_DELETE: u32 = 0xFFFF;
pub const KEY_SPACE: u32 = 0x0020;

struct SelfPipeInner {
    rd: i32,
    wr: i32,
}

impl Drop for SelfPipeInner {
    fn drop(&mut self) {
        unsafe {
            if self.rd >= 0 {
                libc::close(self.rd);
            }
            if self.wr >= 0 {
                libc::close(self.wr);
            }
        }
    }
}

/// Ref-counted non-blocking self-pipe for waking X11 `poll()` loops from worker threads.
#[derive(Clone)]
pub struct SelfPipe {
    inner: Arc<SelfPipeInner>,
}

impl SelfPipe {
    pub fn new() -> Result<Self, String> {
        let mut fds = [-1i32; 2];
        // Set both flags before another thread can spawn an application.
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
            return Err(format!(
                "Failed to create notification pipe: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(Self {
            inner: Arc::new(SelfPipeInner {
                rd: fds[0],
                wr: fds[1],
            }),
        })
    }

    pub fn fd(&self) -> i32 {
        self.inner.rd
    }

    pub fn wake(&self) {
        let b = [1u8; 1];
        while unsafe { libc::write(self.inner.wr, b.as_ptr().cast(), 1) } < 0
            && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
        {}
    }

    pub fn drain(&self) {
        let mut buf = [0u8; 4096];
        loop {
            let n = unsafe {
                libc::read(
                    self.inner.rd,
                    buf.as_mut_ptr() as *mut libc::c_void,
                    buf.len(),
                )
            };
            if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            if n < buf.len() as isize {
                break;
            }
        }
    }
}

/// Polls the X11 socket FD and an optional worker self-pipe FD, returning `(x11_in, pipe_in, x11_err)`.
pub fn wait_x11_or_pipe(x11_fd: i32, pipe_fd: i32, timeout_ms: i32) -> (bool, bool, bool) {
    let mut fds = [
        libc::pollfd {
            fd: x11_fd,
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: pipe_fd,
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    let nfds = if pipe_fd >= 0 { 2 } else { 1 };
    let rc = unsafe { libc::poll(fds.as_mut_ptr(), nfds, timeout_ms) };
    if rc < 0 {
        return (false, false, false);
    }
    let x_err = (fds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0;
    let x_in = (fds[0].revents & libc::POLLIN) != 0;
    let p_in = nfds == 2 && (fds[1].revents & libc::POLLIN) != 0;
    (x_in, p_in, x_err)
}

/// Returns `ACTIVE_TICK_MS` while animations are active, otherwise `idle_ms` (0% idle CPU).
#[inline]
pub fn next_poll_timeout_ms(animating: bool, idle_ms: i32) -> i32 {
    if animating {
        if idle_ms < 0 {
            crate::motion::ACTIVE_TICK_MS
        } else {
            idle_ms.min(crate::motion::ACTIVE_TICK_MS)
        }
    } else {
        idle_ms
    }
}

pub fn read_ui_scale(conn: &RustConnection, root: Window) -> f32 {
    if let Ok(cookie) = conn.get_property(
        false,
        root,
        AtomEnum::RESOURCE_MANAGER,
        AtomEnum::STRING,
        0,
        65536,
    ) {
        if let Ok(reply) = cookie.reply() {
            let txt = String::from_utf8_lossy(&reply.value);
            for line in txt.lines() {
                if let Some(val) = line.trim().strip_prefix("Xft.dpi:") {
                    if let Ok(dpi) = val.trim().parse::<f32>() {
                        if dpi.is_finite() && dpi >= 48.0 {
                            return (dpi / 96.0).clamp(0.75, 2.5);
                        }
                    }
                }
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let cfg = format!("{}/.config/rustx-shell/settings.conf", home);
        if let Ok(content) = crate::shell_files::read_config(Path::new(&cfg)) {
            for line in content.lines() {
                if let Some(val) = line.trim().strip_prefix("SCALE=") {
                    if let Ok(sc) = val.trim().parse::<f32>() {
                        if sc.is_finite() {
                            return sc.clamp(0.75, 2.5);
                        }
                    }
                }
            }
        }
    }
    if let Ok(val) = std::env::var("RUSTX_SCALE") {
        if let Ok(sc) = val.trim().parse::<f32>() {
            if sc.is_finite() {
                return sc.clamp(0.75, 2.5);
            }
        }
    }
    1.0
}

#[inline]
pub fn effective_win_scale(base_w: u32, base_h: u32, sw: u32, sh: u32, scale: f32) -> f32 {
    fit_window_scale(base_w, base_h, sw, sh, scale, DEFAULT_VERTICAL_MARGIN)
}

fn fit_window_scale(
    base_w: u32,
    base_h: u32,
    sw: u32,
    sh: u32,
    scale: f32,
    vertical_margin: u32,
) -> f32 {
    scale
        .min((sw.saturating_sub(24) as f32) / (base_w.max(1) as f32))
        .min((sh.saturating_sub(vertical_margin) as f32) / (base_h.max(1) as f32))
        .clamp(0.75, 2.0)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AppCursor {
    Default,
    Pointer,
    Text,
    Grab,
    Grabbing,
    Wait,
    EwResize,
    NsResize,
    Crosshair,
}

pub struct KeymapCache {
    min_kc: u8,
    max_kc: u8,
    per: usize,
    syms: Vec<u32>,
}

impl KeymapCache {
    pub fn load(conn: &RustConnection) -> Self {
        let min_kc = conn.setup().min_keycode;
        let max_kc = conn.setup().max_keycode;
        let count = max_kc.saturating_sub(min_kc).saturating_add(1);
        let reply = conn
            .get_keyboard_mapping(min_kc, count)
            .ok()
            .and_then(|c| c.reply().ok());
        if let Some(r) = reply {
            Self {
                min_kc,
                max_kc,
                per: r.keysyms_per_keycode as usize,
                syms: r.keysyms,
            }
        } else {
            Self {
                min_kc,
                max_kc,
                per: 0,
                syms: Vec::new(),
            }
        }
    }

    pub fn lookup(&self, kc: u8, shift: bool) -> u32 {
        if kc < self.min_kc || kc > self.max_kc || self.per == 0 {
            return 0;
        }
        let base = (kc - self.min_kc) as usize * self.per;
        let s0 = self.syms.get(base).copied().unwrap_or(0);
        let s1 = if self.per > 1 {
            self.syms.get(base + 1).copied().unwrap_or(0)
        } else {
            0
        };
        if shift && s1 != 0 {
            s1
        } else {
            s0
        }
    }

    pub fn keycode_to_key(&self, kc: u8, shift: bool) -> (u32, Option<char>) {
        let sym = self.lookup(kc, shift);
        let ch = match sym {
            0x20..=0x7e | 0xa0..=0xff => char::from_u32(sym),
            0x01000100..=0x0110ffff => char::from_u32(sym & 0x00ffffff),
            _ => None,
        };
        (sym, ch)
    }
}

pub struct AppWindow {
    pub conn: RustConnection,
    pub screen: Screen,
    pub win: Window,
    pub gc: Gcontext,
    pub depth: u8,
    pub sw: u32,
    pub sh: u32,
    pub x11_fd: i32,
    pub wm_protocols: Atom,
    pub wm_delete: Atom,
    pub net_wm_name: Atom,
    pub utf8_string: Atom,
    pub atom_clipboard: Atom,
    pub atom_primary: Atom,
    pub atom_targets: Atom,
    pub atom_text: Atom,
    pub atom_clip_prop: Atom,
    pub atom_image_png: Atom,
    pub ui_scale: f32,
    pub win_scale: f32,
    pub base_w: u32,
    pub base_h: u32,
    pub accent: AccentPalette,
    pub keymap: KeymapCache,
    cur_default: Cursor,
    cur_pointer: Cursor,
    cur_text: Cursor,
    cur_grab: Cursor,
    cur_grabbing: Cursor,
    cur_wait: Cursor,
    cur_ew: Cursor,
    cur_ns: Cursor,
    cur_crosshair: Cursor,
    active_cursor: AppCursor,
    clipboard_text: String,
    clipboard_png: Option<Vec<u8>>,
    pending_event: Option<Event>,
    vertical_margin: u32,
}

impl AppWindow {
    pub fn new(title: &str, wm_class: &str, base_w: u32, base_h: u32) -> Result<Self, String> {
        Self::with_window_class(
            title,
            (wm_class, wm_class),
            (base_w, base_h),
            DEFAULT_VERTICAL_MARGIN,
        )
    }

    pub fn with_window_class(
        title: &str,
        (instance, class): (&str, &str),
        (base_w, base_h): (u32, u32),
        vertical_margin: u32,
    ) -> Result<Self, String> {
        let (conn, screen_num) =
            x11rb::connect(None).map_err(|e| format!("{instance}: X11 connect failed: {e}"))?;
        let screen = conn.setup().roots[screen_num].clone();
        let sw = screen.width_in_pixels as u32;
        let sh = screen.height_in_pixels as u32;
        let depth = screen.root_depth;
        let x11_fd = conn.stream().as_raw_fd();

        let ui_scale = read_ui_scale(&conn, screen.root);
        let win_scale = fit_window_scale(base_w, base_h, sw, sh, ui_scale, vertical_margin);
        let _ = conn.change_window_attributes(
            screen.root,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        );

        let phys_w = scale_u32(base_w, win_scale);
        let phys_h = scale_u32(base_h, win_scale);

        let intern = |name: &[u8]| -> Atom {
            conn.intern_atom(false, name)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| r.atom)
                .unwrap_or(0)
        };
        let wm_protocols = intern(b"WM_PROTOCOLS");
        let wm_delete = intern(b"WM_DELETE_WINDOW");
        let net_wm_name = intern(b"_NET_WM_NAME");
        let utf8_string = intern(b"UTF8_STRING");
        let atom_clipboard = intern(b"CLIPBOARD");
        let atom_primary = intern(b"PRIMARY");
        let atom_targets = intern(b"TARGETS");
        let atom_text = intern(b"TEXT");
        let atom_clip_prop = intern(b"RUSTX_CLIP_DATA");
        let atom_image_png = intern(b"image/png");

        let _ = conn.xfixes_query_version(4, 0);
        let cur_font = conn.generate_id().map_err(|e| e.to_string())?;
        let _ = conn.open_font(cur_font, b"cursor");
        let load_cur = |glyph: u16, name: &[u8]| -> Cursor {
            let c = conn.generate_id().unwrap_or(0);
            if c != 0 {
                let _ = conn.create_glyph_cursor(
                    c,
                    cur_font,
                    cur_font,
                    glyph,
                    glyph + 1,
                    65535,
                    65535,
                    65535,
                    0,
                    0,
                    0,
                );
                let _ = conn.xfixes_set_cursor_name(c, name);
            }
            c
        };
        let cur_default = load_cur(68, b"left_ptr");
        let cur_pointer = load_cur(60, b"hand2");
        let cur_text = load_cur(152, b"xterm");
        let cur_grab = load_cur(52, b"fleur");
        let cur_grabbing = load_cur(52, b"grabbing");
        let cur_wait = load_cur(150, b"watch");
        let cur_ew = load_cur(108, b"sb_h_double_arrow");
        let cur_ns = load_cur(116, b"sb_v_double_arrow");
        let cur_crosshair = load_cur(34, b"crosshair");
        let _ = conn.close_font(cur_font);

        let win = conn.generate_id().map_err(|e| e.to_string())?;
        conn.create_window(
            depth,
            win,
            screen.root,
            0,
            0,
            phys_w.try_into().map_err(|_| "Window width out of range")?,
            phys_h
                .try_into()
                .map_err(|_| "Window height out of range")?,
            0,
            WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &CreateWindowAux::new()
                .background_pixel(th::BG_BASE)
                .bit_gravity(Gravity::NORTH_WEST)
                .cursor(cur_default)
                .event_mask(
                    EventMask::EXPOSURE
                        | EventMask::KEY_PRESS
                        | EventMask::KEY_RELEASE
                        | EventMask::BUTTON_PRESS
                        | EventMask::BUTTON_RELEASE
                        | EventMask::POINTER_MOTION
                        | EventMask::LEAVE_WINDOW
                        | EventMask::STRUCTURE_NOTIFY,
                ),
        )
        .map_err(|e| e.to_string())?
        .check()
        .map_err(|e| format!("create_window failed: {e}"))?;

        let class_bytes = format!("{instance}\0{class}\0");
        let _ = conn.change_property8(
            PropMode::REPLACE,
            win,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            class_bytes.as_bytes(),
        );
        let _ = conn.change_property32(
            PropMode::REPLACE,
            win,
            wm_protocols,
            AtomEnum::ATOM,
            &[wm_delete],
        );

        let gc = conn.generate_id().map_err(|e| e.to_string())?;
        conn.create_gc(gc, win, &CreateGCAux::new())
            .map_err(|e| e.to_string())?
            .check()
            .map_err(|e| format!("create_gc failed: {e}"))?;

        let keymap = KeymapCache::load(&conn);
        let accent = load_active_theme(Some((&conn, screen.root)));
        let _ = conn.change_window_attributes(
            win,
            &ChangeWindowAttributesAux::new().background_pixel(accent.bg_base),
        );

        let me = Self {
            conn,
            screen,
            win,
            gc,
            depth,
            sw,
            sh,
            x11_fd,
            wm_protocols,
            wm_delete,
            net_wm_name,
            utf8_string,
            atom_clipboard,
            atom_primary,
            atom_targets,
            atom_text,
            atom_clip_prop,
            atom_image_png,
            ui_scale,
            win_scale,
            base_w,
            base_h,
            accent,
            keymap,
            cur_default,
            cur_pointer,
            cur_text,
            cur_grab,
            cur_grabbing,
            cur_wait,
            cur_ew,
            cur_ns,
            cur_crosshair,
            active_cursor: AppCursor::Default,
            clipboard_text: String::new(),
            clipboard_png: None,
            pending_event: None,
            vertical_margin,
        };
        me.set_title(title);
        me.conn
            .map_window(win)
            .map_err(|e| e.to_string())?
            .check()
            .map_err(|e| format!("map_window failed: {e}"))?;
        Ok(me)
    }

    pub fn init_canvas(&self) -> Canvas {
        Canvas::new(
            scale_u32(self.base_w, self.win_scale),
            scale_u32(self.base_h, self.win_scale),
        )
    }

    #[inline]
    pub fn logical_size(&self, canvas: &Canvas) -> (i32, i32) {
        let (w, h) = self.logical_canvas_size(canvas);
        (w.max(240), h.max(160))
    }

    pub fn logical_canvas_size(&self, canvas: &Canvas) -> (i32, i32) {
        (
            ((canvas.width as f32) / self.win_scale).round() as i32,
            ((canvas.height as f32) / self.win_scale).round() as i32,
        )
    }

    pub fn resize_logical(&mut self, base_w: u32, base_h: u32) {
        self.base_w = base_w;
        self.base_h = base_h;
        self.win_scale = fit_window_scale(
            base_w,
            base_h,
            self.sw,
            self.sh,
            self.ui_scale,
            self.vertical_margin,
        );
        let phys_w = scale_u32(base_w, self.win_scale);
        let phys_h = scale_u32(base_h, self.win_scale);
        let _ = self.conn.configure_window(
            self.win,
            &ConfigureWindowAux::new().width(phys_w).height(phys_h),
        );
        let _ = self.conn.flush();
    }

    #[inline]
    pub fn to_logical(&self, phys_x: i16, phys_y: i16) -> (i32, i32) {
        (
            ((phys_x as f32) / self.win_scale).floor() as i32,
            ((phys_y as f32) / self.win_scale).floor() as i32,
        )
    }

    pub fn set_title(&self, title: &str) {
        let bytes = title.as_bytes();
        let _ = self.conn.change_property8(
            PropMode::REPLACE,
            self.win,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            bytes,
        );
        if self.net_wm_name != 0 && self.utf8_string != 0 {
            let _ = self.conn.change_property8(
                PropMode::REPLACE,
                self.win,
                self.net_wm_name,
                self.utf8_string,
                bytes,
            );
        }
        let _ = self.conn.flush();
    }

    pub fn set_cursor(&mut self, cur: AppCursor) {
        if cur == self.active_cursor {
            return;
        }
        self.active_cursor = cur;
        let xcur = match cur {
            AppCursor::Default => self.cur_default,
            AppCursor::Pointer => self.cur_pointer,
            AppCursor::Text => self.cur_text,
            AppCursor::Grab => self.cur_grab,
            AppCursor::Grabbing => self.cur_grabbing,
            AppCursor::Wait => self.cur_wait,
            AppCursor::EwResize => self.cur_ew,
            AppCursor::NsResize => self.cur_ns,
            AppCursor::Crosshair => self.cur_crosshair,
        };
        if xcur != 0 {
            let _ = self
                .conn
                .change_window_attributes(self.win, &ChangeWindowAttributesAux::new().cursor(xcur));
        }
    }

    pub fn refresh_scale_and_accent(&mut self) -> bool {
        let mut changed = false;
        let new_scale = read_ui_scale(&self.conn, self.screen.root);
        if (new_scale - self.ui_scale).abs() > 0.01 {
            self.ui_scale = new_scale;
            self.win_scale = fit_window_scale(
                self.base_w,
                self.base_h,
                self.sw,
                self.sh,
                new_scale,
                self.vertical_margin,
            );
            changed = true;
        }
        let new_accent = load_active_theme(Some((&self.conn, self.screen.root)));
        if new_accent != self.accent {
            self.accent = new_accent;
            let _ = self.conn.change_window_attributes(
                self.win,
                &ChangeWindowAttributesAux::new().background_pixel(self.accent.bg_base),
            );
            changed = true;
        }
        changed
    }

    pub fn is_close_msg(&self, ev: &ClientMessageEvent) -> bool {
        ev.format == 32 && ev.type_ == self.wm_protocols && ev.data.as_data32()[0] == self.wm_delete
    }

    pub fn copy_to_clipboard(&mut self, text: String) {
        self.clipboard_png = None;
        self.clipboard_text = text;
        if self.atom_clipboard != 0 {
            let _ =
                self.conn
                    .set_selection_owner(self.win, self.atom_clipboard, x11rb::CURRENT_TIME);
        }
        if self.atom_primary != 0 {
            let _ = self
                .conn
                .set_selection_owner(self.win, self.atom_primary, x11rb::CURRENT_TIME);
        }
        let _ = self.conn.flush();
    }

    pub fn copy_png_to_clipboard(&mut self, png_bytes: Vec<u8>, fallback_text: String) {
        self.clipboard_png = Some(png_bytes);
        self.clipboard_text = fallback_text;
        if self.atom_clipboard != 0 {
            let _ =
                self.conn
                    .set_selection_owner(self.win, self.atom_clipboard, x11rb::CURRENT_TIME);
        }
        if self.atom_primary != 0 && !self.clipboard_text.is_empty() {
            let _ = self
                .conn
                .set_selection_owner(self.win, self.atom_primary, x11rb::CURRENT_TIME);
        }
        let _ = self.conn.flush();
    }

    pub fn request_clipboard(&self) {
        if self.atom_clipboard != 0 && self.atom_clip_prop != 0 {
            let target = if self.utf8_string != 0 {
                self.utf8_string
            } else {
                AtomEnum::STRING.into()
            };
            let _ = self.conn.convert_selection(
                self.win,
                self.atom_clipboard,
                target,
                self.atom_clip_prop,
                x11rb::CURRENT_TIME,
            );
            let _ = self.conn.flush();
        }
    }

    pub fn handle_selection_request(&self, req: &SelectionRequestEvent) {
        if req.owner != self.win
            || req.response_type & 0x80 != 0
            || (req.selection != self.atom_clipboard && req.selection != self.atom_primary)
        {
            return;
        }
        let prop = if req.property == 0 {
            req.target
        } else {
            req.property
        };
        let written = if req.target == self.atom_targets && self.atom_targets != 0 {
            let mut targets = vec![
                self.atom_targets,
                self.utf8_string,
                Atom::from(AtomEnum::STRING),
                self.atom_text,
            ];
            if self.clipboard_png.is_some() && self.atom_image_png != 0 {
                targets.push(self.atom_image_png);
            }
            self.conn
                .change_property32(
                    PropMode::REPLACE,
                    req.requestor,
                    prop,
                    AtomEnum::ATOM,
                    &targets,
                )
                .is_ok_and(|cookie| cookie.check().is_ok())
        } else {
            let bytes = if req.target == self.atom_image_png && self.atom_image_png != 0 {
                self.clipboard_png.as_deref()
            } else if [self.utf8_string, AtomEnum::STRING.into(), self.atom_text]
                .contains(&req.target)
            {
                Some(self.clipboard_text.as_bytes())
            } else {
                None
            };
            bytes.is_some_and(|data| {
                self.conn
                    .change_property8(PropMode::REPLACE, req.requestor, prop, req.target, data)
                    .is_ok_and(|cookie| cookie.check().is_ok())
            })
        };

        let notify = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: req.time,
            requestor: req.requestor,
            selection: req.selection,
            target: req.target,
            property: if written { prop } else { 0 },
        };
        let _ = self
            .conn
            .send_event(false, req.requestor, EventMask::NO_EVENT, notify);
        let _ = self.conn.flush();
    }

    pub fn take_selection_notify(&self, ev: &SelectionNotifyEvent) -> Option<String> {
        let target = if self.utf8_string == 0 {
            AtomEnum::STRING.into()
        } else {
            self.utf8_string
        };
        if ev.requestor != self.win
            || ev.property == 0
            || ev.property != self.atom_clip_prop
            || ev.selection != self.atom_clipboard
            || ev.target != target
        {
            return None;
        }
        let reply = self
            .conn
            .get_property(true, self.win, ev.property, AtomEnum::ANY, 0, 1024 * 1024)
            .ok()?
            .reply()
            .ok()?;
        if reply.bytes_after != 0 {
            let _ = self.conn.delete_property(self.win, ev.property);
            let _ = self.conn.flush();
            return None;
        }
        if reply.format != 8 || reply.type_ != ev.target || reply.value.is_empty() {
            return None;
        }
        Some(String::from_utf8_lossy(&reply.value).into_owned())
    }

    pub fn present(&self, canvas: &Canvas, dirty: bool, expose_rect: Option<(i32, i32, i32, i32)>) {
        if dirty {
            canvas.put_to_x11(&self.conn, self.win, self.gc, self.depth);
        } else if let Some((rx, ry, rw, rh)) = expose_rect {
            canvas.put_subrect_to_x11(&self.conn, self.win, self.gc, self.depth, rx, ry, rw, rh);
        }
    }

    pub fn poll_event(&mut self) -> Result<Option<Event>, ConnectionError> {
        if let Some(event) = self.pending_event.take() {
            return Ok(Some(event));
        }
        self.conn.poll_for_event()
    }

    /// Wait for X11, an optional worker wakeup, or a timer. Returns whether the
    /// worker pipe was drained, or `None` if the display disconnected.
    pub fn wait_for_work(&mut self, pipe: Option<&SelfPipe>, timeout_ms: i32) -> Option<bool> {
        self.conn.flush().ok()?;
        // X11 replies and rendering can queue events in x11rb even when the
        // socket is no longer readable. Keep this event for the next drain.
        if self.pending_event.is_none() {
            self.pending_event = self.conn.poll_for_event().ok()?;
        }
        let timeout = if self.pending_event.is_some() {
            0
        } else {
            timeout_ms
        };
        let (_, worker_ready, disconnected) =
            wait_x11_or_pipe(self.x11_fd, pipe.map_or(-1, SelfPipe::fd), timeout);
        if disconnected {
            return None;
        }
        if worker_ready {
            if let Some(pipe) = pipe {
                pipe.drain();
            }
        }
        Some(worker_ready)
    }
}

/// Window lifecycle outcomes that may require app-specific work.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WindowEvent {
    Unhandled,
    Handled,
    Resized,
    SettingsChanged,
    CloseRequested,
    Destroyed,
}

/// Tracks redraws and handles X11 events common to native application windows.
pub struct AppFrame {
    dirty: bool,
    exposed: Option<(i32, i32, i32, i32)>,
    minimum_size: (u32, u32),
}

impl Default for AppFrame {
    fn default() -> Self {
        Self::with_minimum_size(1, 1)
    }
}

impl AppFrame {
    pub fn with_minimum_size(width: u32, height: u32) -> Self {
        Self {
            dirty: true,
            exposed: None,
            minimum_size: (width, height),
        }
    }

    pub fn invalidate(&mut self) {
        self.dirty = true;
    }

    pub fn present(
        &mut self,
        win: &AppWindow,
        canvas: &mut Canvas,
        draw: impl FnOnce(&mut Canvas),
    ) {
        if self.dirty {
            draw(canvas);
        }
        win.present(canvas, self.dirty, self.exposed.take());
        self.dirty = false;
    }

    pub fn handle_event(
        &mut self,
        win: &mut AppWindow,
        canvas: &mut Canvas,
        event: &Event,
    ) -> WindowEvent {
        match event {
            Event::Expose(e) if e.window == win.win => {
                self.exposed = union_expose_rect(
                    self.exposed,
                    e.x.into(),
                    e.y.into(),
                    e.width.into(),
                    e.height.into(),
                );
                WindowEvent::Handled
            }
            Event::ConfigureNotify(e) if e.window == win.win => {
                let width = u32::from(e.width).max(self.minimum_size.0);
                let height = u32::from(e.height).max(self.minimum_size.1);
                if (canvas.width, canvas.height) == (width, height) {
                    return WindowEvent::Handled;
                }
                canvas.resize(width, height);
                if (canvas.width, canvas.height) != (width, height) {
                    return WindowEvent::Handled;
                }
                self.invalidate();
                WindowEvent::Resized
            }
            Event::PropertyNotify(e)
                if e.window == win.screen.root && e.atom == AtomEnum::RESOURCE_MANAGER.into() =>
            {
                if win.refresh_scale_and_accent() {
                    self.invalidate();
                    WindowEvent::SettingsChanged
                } else {
                    WindowEvent::Handled
                }
            }
            Event::ClientMessage(e) if e.window == win.win && win.is_close_msg(e) => {
                WindowEvent::CloseRequested
            }
            Event::DestroyNotify(e) if e.window == win.win => WindowEvent::Destroyed,
            Event::SelectionRequest(e) if e.owner == win.win => {
                win.handle_selection_request(e);
                WindowEvent::Handled
            }
            Event::SelectionClear(e) if e.owner == win.win => {
                // A delayed clear can arrive after we copied a new selection.
                let still_owned = [win.atom_clipboard, win.atom_primary]
                    .into_iter()
                    .any(|atom| {
                        win.conn
                            .get_selection_owner(atom)
                            .ok()
                            .and_then(|c| c.reply().ok())
                            .is_some_and(|r| r.owner == win.win)
                    });
                if !still_owned {
                    win.clipboard_text = String::new();
                    win.clipboard_png = None;
                }
                WindowEvent::Handled
            }
            Event::MappingNotify(e) if e.request == Mapping::KEYBOARD => {
                win.keymap = KeymapCache::load(&win.conn);
                WindowEvent::Handled
            }
            _ => WindowEvent::Unhandled,
        }
    }
}

pub fn fmt_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

pub fn fmt_duration(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return "0:00".to_string();
    }
    let total = secs.round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, s)
    } else {
        format!("{}:{:02}", m, s)
    }
}

// Keep existing app imports working; new code should import controls from ui.
pub use crate::ui::{
    draw_btn, draw_danger_btn, draw_input, draw_outlined_btn, draw_pill, draw_primary_btn,
    draw_slider, draw_status_bar, draw_tertiary_btn, draw_toolbar_tooltip, draw_vscrollbar,
    draw_wavy_progress, draw_wavy_slider, list_dialog_entries, ContextMenu, DialogEntry,
    DialogHover, FileDialog, FileDialogMode, FileDialogOutcome,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a private X display; run under xvfb-run"]
    fn private_display_clipboard_roundtrip() {
        let mut owner = AppWindow::new("owner", "test", 320, 200).unwrap();
        let mut reader = AppWindow::new("reader", "test", 320, 200).unwrap();
        let mut canvas = owner.init_canvas();
        let mut frame = AppFrame::default();
        owner.copy_to_clipboard("hello Ω".to_owned());
        assert_eq!(
            owner
                .conn
                .get_selection_owner(owner.atom_clipboard)
                .unwrap()
                .reply()
                .unwrap()
                .owner,
            owner.win
        );
        reader.request_clipboard();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut received = false;
        while std::time::Instant::now() < deadline {
            while let Some(event) = owner.poll_event().unwrap() {
                frame.handle_event(&mut owner, &mut canvas, &event);
            }
            while let Some(event) = reader.poll_event().unwrap() {
                if let Event::SelectionNotify(mut ev) = event {
                    let property = ev.property;
                    ev.property = AtomEnum::WM_NAME.into();
                    assert!(reader.take_selection_notify(&ev).is_none());
                    ev.property = property;
                    assert_eq!(
                        reader.take_selection_notify(&ev).as_deref(),
                        Some("hello Ω")
                    );
                    received = true;
                    reader.copy_to_clipboard("new owner".to_string());
                }
            }
            if received && owner.clipboard_text.is_empty() {
                return;
            }
            owner.wait_for_work(None, 10).unwrap();
        }
        panic!("clipboard transfer or selection cleanup timed out");
    }

    #[test]
    fn self_pipe_wake_and_drain() {
        let pipe = SelfPipe::new().unwrap();
        assert!(pipe.fd() >= 0);
        for fd in [pipe.inner.rd, pipe.inner.wr] {
            assert_ne!(
                unsafe { libc::fcntl(fd, libc::F_GETFD) } & libc::FD_CLOEXEC,
                0
            );
            assert_ne!(
                unsafe { libc::fcntl(fd, libc::F_GETFL) } & libc::O_NONBLOCK,
                0
            );
        }
        pipe.wake();
        let mut buf = [0u8; 4];
        let n = unsafe { libc::read(pipe.fd(), buf.as_mut_ptr() as *mut libc::c_void, 4) };
        assert_eq!(n, 1);
        pipe.wake();
        pipe.drain();
        let n2 = unsafe { libc::read(pipe.fd(), buf.as_mut_ptr() as *mut libc::c_void, 4) };
        assert!(n2 < 0);
    }

    #[test]
    fn keymap_accepts_latin1_and_unicode_but_not_control_keysyms() {
        let keys = KeymapCache {
            min_kc: 8,
            max_kc: 9,
            per: 2,
            syms: vec![0xe9, 0x010003a9, KEY_RETURN, 0x0100d800],
        };
        assert_eq!(keys.keycode_to_key(8, false).1, Some('é'));
        assert_eq!(keys.keycode_to_key(8, true).1, Some('Ω'));
        assert_eq!(keys.keycode_to_key(9, false).1, None);
        assert_eq!(keys.keycode_to_key(9, true).1, None);
    }

    #[test]
    fn fmt_bytes_and_duration_work() {
        assert_eq!(fmt_bytes(512), "512 B");
        assert_eq!(fmt_bytes(2048), "2.0 KB");
        assert_eq!(fmt_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(fmt_duration(0.0), "0:00");
        assert_eq!(fmt_duration(65.0), "1:05");
        assert_eq!(fmt_duration(3661.0), "1:01:01");
    }
}
