use crate::gfx::{scale_u32, Canvas, FontCache, ScaledCanvas};
use crate::theme::{self as th, load_active_theme, AccentPalette};
use std::fs;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::ConnectionExt as XFixesExt;
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperExt;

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
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err("Failed to create notification pipe".to_string());
        }
        unsafe {
            for fd in fds {
                let flags = libc::fcntl(fd, libc::F_GETFL);
                libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK | libc::O_CLOEXEC);
            }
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
        unsafe {
            libc::write(self.inner.wr, b.as_ptr() as *const libc::c_void, 1);
        }
    }

    pub fn drain(&self) {
        let mut buf = [0u8; 64];
        loop {
            let n = unsafe {
                libc::read(self.inner.rd, buf.as_mut_ptr() as *mut libc::c_void, buf.len())
            };
            if n <= 0 {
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
        if let Ok(content) = fs::read_to_string(cfg) {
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
    scale
        .min((sw.saturating_sub(24) as f32) / (base_w.max(1) as f32))
        .min((sh.saturating_sub(96) as f32) / (base_h.max(1) as f32))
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
        let ch = if (0x0020..=0x007E).contains(&sym) {
            char::from_u32(sym)
        } else {
            None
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
}

impl AppWindow {
    pub fn new(title: &str, wm_class: &str, base_w: u32, base_h: u32) -> Result<Self, String> {
        let (conn, screen_num) =
            x11rb::connect(None).map_err(|e| format!("{}: X11 connect failed: {}", wm_class, e))?;
        let screen = conn.setup().roots[screen_num].clone();
        let sw = screen.width_in_pixels as u32;
        let sh = screen.height_in_pixels as u32;
        let depth = screen.root_depth;
        let x11_fd = conn.stream().as_raw_fd();

        let ui_scale = read_ui_scale(&conn, screen.root);
        let win_scale = effective_win_scale(base_w, base_h, sw, sh, ui_scale);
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

        let win = conn.generate_id().map_err(|e| e.to_string())?;
        conn.create_window(
            depth,
            win,
            screen.root,
            0,
            0,
            phys_w as u16,
            phys_h as u16,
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
        .map_err(|e| format!("create_window failed: {}", e))?;

        let class_bytes = format!("{}\0{}\0", wm_class, wm_class);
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
        let _ = conn.create_gc(gc, win, &CreateGCAux::new());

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
        };
        me.set_title(title);
        let _ = me.conn.map_window(win);
        let _ = me.conn.flush();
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
        (
            ((canvas.width as f32) / self.win_scale).round().max(240.0) as i32,
            ((canvas.height as f32) / self.win_scale).round().max(160.0) as i32,
        )
    }

    pub fn resize_logical(&mut self, base_w: u32, base_h: u32) {
        self.base_w = base_w;
        self.base_h = base_h;
        self.win_scale = effective_win_scale(base_w, base_h, self.sw, self.sh, self.ui_scale);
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
            self.win_scale = effective_win_scale(self.base_w, self.base_h, self.sw, self.sh, new_scale);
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
        ev.type_ == self.wm_protocols && ev.data.as_data32()[0] == self.wm_delete
    }

    pub fn copy_to_clipboard(&mut self, text: String) {
        self.clipboard_png = None;
        self.clipboard_text = text;
        if self.atom_clipboard != 0 {
            let _ = self
                .conn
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
            let _ = self
                .conn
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
        let prop = if req.property == 0 {
            req.target
        } else {
            req.property
        };
        let mut out_prop = 0u32;
        if req.target == self.atom_targets && self.atom_targets != 0 {
            let mut targets = vec![
                self.atom_targets,
                self.utf8_string,
                Atom::from(AtomEnum::STRING),
                self.atom_text,
            ];
            if self.clipboard_png.is_some() && self.atom_image_png != 0 {
                targets.push(self.atom_image_png);
            }
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                req.requestor,
                prop,
                AtomEnum::ATOM,
                &targets,
            );
            out_prop = prop;
        } else if req.target == self.atom_image_png && self.atom_image_png != 0 {
            if let Some(ref png) = self.clipboard_png {
                let _ = self.conn.change_property8(
                    PropMode::REPLACE,
                    req.requestor,
                    prop,
                    self.atom_image_png,
                    png,
                );
                out_prop = prop;
            }
        } else if req.target == self.utf8_string
            || req.target == Atom::from(AtomEnum::STRING)
            || req.target == self.atom_text
        {
            let _ = self.conn.change_property8(
                PropMode::REPLACE,
                req.requestor,
                prop,
                req.target,
                self.clipboard_text.as_bytes(),
            );
            out_prop = prop;
        }

        let notify = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: req.time,
            requestor: req.requestor,
            selection: req.selection,
            target: req.target,
            property: out_prop,
        };
        let _ = self
            .conn
            .send_event(false, req.requestor, EventMask::NO_EVENT, notify);
        let _ = self.conn.flush();
    }

    pub fn take_selection_notify(&self, ev: &SelectionNotifyEvent) -> Option<String> {
        if ev.property == 0 {
            return None;
        }
        let reply = self
            .conn
            .get_property(true, self.win, ev.property, AtomEnum::ANY, 0, 1024 * 1024)
            .ok()?
            .reply()
            .ok()?;
        if reply.value.is_empty() {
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

#[allow(clippy::too_many_arguments)]
pub fn draw_btn(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    label: &str,
    hover: bool,
    active: bool,
    accent: AccentPalette,
) {
    let (fill, fg, rad) = if active {
        (accent.primary, accent.on_primary, (h / 2).min(th::m3e::SHAPE_MEDIUM))
    } else {
        (accent.secondary_bg, accent.secondary_fg, h / 2)
    };
    let bg = if hover { th::state_layer(fill, fg, 8) } else { fill };
    sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    let tw = sc.measure_text_bold(fonts, label, 11.5);
    let ty = y + (h + 9) / 2;
    sc.draw_text_bold(fonts, label, x + (w - tw) / 2, ty, 11.5, fg);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_primary_btn(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    label: &str,
    hover: bool,
    accent: AccentPalette,
) {
    let bg = if hover { accent.hover } else { accent.primary };
    let rad = h / 2;
    sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    let tw = sc.measure_text_bold(fonts, label, 11.5);
    let ty = y + (h + 9) / 2;
    sc.draw_text_bold(fonts, label, x + (w - tw) / 2, ty, 11.5, accent.on_primary);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_outlined_btn(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    label: &str,
    hover: bool,
    accent: AccentPalette,
) {
    let rad = h / 2;
    let bg = if hover { accent.surface_elevated } else { accent.bg_base };
    sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    sc.stroke_rounded_rect(x, y, w, h, rad, accent.border_strong, 225);
    let tw = sc.measure_text_w(fonts, label, 11.5, true);
    let ty = y + (h + 9) / 2;
    sc.draw_text_w(fonts, label, x + (w - tw) / 2, ty, 11.5, accent.soft_fg, true);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_tertiary_btn(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    label: &str,
    hover: bool,
    accent: AccentPalette,
) {
    let bg = if hover { accent.tertiary_fg } else { accent.tertiary };
    let rad = (h / 2).min(14);
    sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    let tw = sc.measure_text_bold(fonts, label, 11.5);
    let ty = y + (h + 9) / 2;
    sc.draw_text_bold(fonts, label, x + (w - tw) / 2, ty, 11.5, accent.on_tertiary);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_danger_btn(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    label: &str,
    hover: bool,
) {
    let (bg, brd, fg) = if hover {
        (th::state_layer(th::DANGER_BG, th::DANGER_TEXT, 8), th::DANGER_SOFT, th::DANGER_TEXT)
    } else {
        (th::DANGER_BG, th::DANGER_BORDER, th::DANGER_TEXT)
    };
    let rad = h / 2;
    sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    if !hover {
        sc.stroke_rounded_rect(x, y, w, h, rad, brd, 190);
    }
    let tw = sc.measure_text_bold(fonts, label, 11.5);
    let ty = y + (h + 9) / 2;
    sc.draw_text_bold(fonts, label, x + (w - tw) / 2, ty, 11.5, fg);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_pill(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    label: &str,
    active: bool,
    hover: bool,
    accent: AccentPalette,
) {
    let rad = h / 2;
    if active {
        let bg = if hover { accent.hover } else { accent.primary };
        sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
        let tw = sc.measure_text_bold(fonts, label, 11.0);
        sc.draw_text_bold(fonts, label, x + (w - tw) / 2, y + (h + 8) / 2, 11.0, accent.on_primary);
    } else {
        let (bg, brd, fg) = if hover {
            (accent.surface_active, accent.border_strong, accent.text_primary)
        } else {
            (accent.surface_elevated, accent.border_hairline, accent.text_secondary)
        };
        sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
        sc.stroke_rounded_rect(x, y, w, h, rad, brd, 160);
        let tw = sc.measure_text_w(fonts, label, 11.0, false);
        sc.draw_text_w(fonts, label, x + (w - tw) / 2, y + (h + 8) / 2, 11.0, fg, false);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_input(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    text: &str,
    placeholder: &str,
    focused: bool,
    accent: AccentPalette,
) {
    let rad = h / 2;
    sc.fill_rounded_rect(x, y, w, h, rad, accent.input_bg, 255);
    sc.stroke_rounded_rect(
        x,
        y,
        w,
        h,
        rad,
        if focused { accent.primary } else { accent.border_subtle },
        255,
    );
    let max_tw = (w - 26).max(20);
    let shown = if text.is_empty() {
        sc.truncate_text(fonts, placeholder, 11.5, max_tw)
    } else {
        let mut s = sc.truncate_text(fonts, text, 11.5, max_tw);
        if focused && text.chars().count() < 120 {
            s.push('|');
        }
        s
    };
    let fg = if text.is_empty() { accent.text_muted } else { accent.text_primary };
    sc.draw_text(fonts, &shown, x + 13, y + (h + 9) / 2, 11.5, fg);
}

pub fn draw_slider(
    sc: &mut ScaledCanvas,
    x: i32,
    cy: i32,
    w: i32,
    frac: f32,
    hot: bool,
    accent: AccentPalette,
) {
    let frac = frac.clamp(0.0, 1.0);
    let track_h = 16;
    let ty = cy - track_h / 2;
    let outer_r = track_h / 2;
    let inner_r = 2;
    let gap = 8;
    let kx = x + ((w - 4) as f32 * frac).round() as i32 + 2;

    let left_w = kx - gap - x;
    if left_w > 2 {
        sc.fill_rounded_rect_corners(x, ty, left_w, track_h, outer_r, inner_r, inner_r, outer_r, accent.primary, 255);
    }
    let rx = kx + gap;
    let right_w = x + w - rx;
    if right_w > 2 {
        sc.fill_rounded_rect_corners(rx, ty, right_w, track_h, inner_r, outer_r, outer_r, inner_r, accent.secondary_bg, 255);
        if right_w >= 10 {
            sc.fill_circle(x + w - 6, cy, 2.0, accent.primary, 255);
        }
    }
    let handle_col = if hot { accent.hover } else { accent.primary };
    sc.fill_rounded_rect(kx - 2, cy - 22, 4, 44, 2, handle_col, 255);
}

pub fn draw_wavy_progress(
    sc: &mut ScaledCanvas,
    x: i32,
    y: i32,
    width: i32,
    fraction: f32,
    phase: f32,
    accent: AccentPalette,
) {
    let end = x + (width as f32 * fraction.clamp(0.0, 1.0)).round() as i32;
    if end > x {
        sc.draw_wavy_segment(x, end, y, 3.0, 28.0, phase, 2.0, accent.primary, 255);
    }
    let track = end + 4;
    if track < x + width {
        sc.fill_rounded_rect(track, y - 2, x + width - track, 4, 2, accent.secondary_bg, 255);
        sc.fill_circle(x + width - 2, y, 2.0, accent.primary, 255);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_wavy_slider(
    sc: &mut ScaledCanvas,
    x: i32,
    cy: i32,
    w: i32,
    frac: f32,
    hot: bool,
    phase: f32,
    accent: AccentPalette,
) {
    let frac = frac.clamp(0.0, 1.0);
    let gap = 5;
    let kx = x + ((w - 4) as f32 * frac).round() as i32 + 2;
    if kx - gap > x + 4 {
        sc.draw_wavy_segment(x, kx - gap, cy, 3.0, 22.0, phase, 3.0, accent.primary, 255);
    }
    let rx = kx + gap;
    let right_w = x + w - rx;
    if right_w > 2 {
        sc.fill_rounded_rect(rx, cy - 2, right_w, 4, 2, accent.surface_active, 255);
    }
    let handle_col = if hot { accent.hover } else { accent.primary };
    sc.fill_rounded_rect(kx - 2, cy - 9, 4, 18, 2, handle_col, 255);
}

pub fn draw_vscrollbar(
    sc: &mut ScaledCanvas,
    x: i32,
    y: i32,
    h: i32,
    total_h: i32,
    view_h: i32,
    scroll_y: i32,
    accent: AccentPalette,
) {
    if total_h <= view_h || h <= 16 {
        return;
    }
    sc.fill_rounded_rect(x, y, 6, h, 3, accent.bg_sidebar, 190);
    let thumb_h = (((view_h as f32 / total_h as f32) * h as f32).round() as i32).clamp(24, h);
    let max_scroll = (total_h - view_h).max(1) as f32;
    let frac = (scroll_y as f32 / max_scroll).clamp(0.0, 1.0);
    let ty = y + ((h - thumb_h) as f32 * frac).round() as i32;
    sc.fill_rounded_rect(x + 1, ty, 4, thumb_h, 2, accent.primary, 225);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_toolbar_tooltip(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    window_w: i32,
    label: &str,
    accent: AccentPalette,
) {
    let w = sc.measure_text(fonts, label, 11.5) + 20;
    let x = x.clamp(4, (window_w - w - 4).max(4));
    sc.fill_rounded_rect(x, y, w, 24, 8, accent.input_bg, 255);
    sc.stroke_rounded_rect(x, y, w, 24, 8, accent.border_subtle, 200);
    sc.draw_text(fonts, label, x + 10, y + 16, 11.5, accent.text_primary);
}

pub fn draw_status_bar(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    win_w: i32,
    win_h: i32,
    h: i32,
    left: &str,
    right: &str,
    accent: AccentPalette,
) {
    let y = win_h - h;
    sc.fill_rect(0, y, win_w, h, accent.bg_sidebar, 255);
    sc.fill_rect(0, y, win_w, 1, accent.border_hairline, 255);
    sc.fill_circle(14, y + h / 2, 3.2, accent.primary, 255);
    let rw = if right.is_empty() {
        0
    } else {
        sc.measure_text(fonts, right, 10.5) + 20
    };
    let max_lw = (win_w - 34 - rw).max(60);
    let ltxt = sc.truncate_text(fonts, left, 10.5, max_lw);
    sc.draw_text(fonts, &ltxt, 24, y + h / 2 + 4, 10.5, accent.text_secondary);
    if !right.is_empty() {
        let rt_w = sc.measure_text(fonts, right, 10.5);
        sc.draw_text(fonts, right, win_w - rt_w - 14, y + h / 2 + 4, 10.5, accent.text_muted);
    }
}

pub struct ContextMenu {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub row_h: i32,
    pub pad: i32,
    pub items: Vec<(String, usize, bool)>,
    pub hover: Option<usize>,
}

impl ContextMenu {
    pub fn open(
        items: Vec<(String, usize, bool)>,
        rx: i32,
        ry: i32,
        win_w: i32,
        win_h: i32,
    ) -> Self {
        let row_h = 28;
        let pad = 6;
        let max_len = items.iter().map(|(l, _, _)| l.len()).max().unwrap_or(10) as i32;
        let w = (max_len * 7 + 36).clamp(160, 260);
        let h = (items.len() as i32) * row_h + pad * 2;
        let x = rx.min((win_w - w - 8).max(4)).max(4);
        let y = ry.min((win_h - h - 8).max(4)).max(4);
        Self {
            x,
            y,
            w,
            h,
            row_h,
            pad,
            items,
            hover: None,
        }
    }

    pub fn contains(&self, lx: i32, ly: i32) -> bool {
        lx >= self.x && lx < self.x + self.w && ly >= self.y && ly < self.y + self.h
    }

    pub fn hit(&self, lx: i32, ly: i32) -> Option<usize> {
        if lx < self.x || lx >= self.x + self.w || ly < self.y + self.pad || ly >= self.y + self.h - self.pad {
            return None;
        }
        let idx = ((ly - (self.y + self.pad)) / self.row_h) as usize;
        self.items.get(idx).and_then(|(_, act, en)| if *en { Some(*act) } else { None })
    }

    pub fn set_hover(&mut self, lx: i32, ly: i32) -> bool {
        let next = if lx >= self.x && lx < self.x + self.w && ly >= self.y + self.pad && ly < self.y + self.h - self.pad {
            let idx = ((ly - (self.y + self.pad)) / self.row_h) as usize;
            if idx < self.items.len() && self.items[idx].2 {
                Some(idx)
            } else {
                None
            }
        } else {
            None
        };
        if next != self.hover {
            self.hover = next;
            true
        } else {
            false
        }
    }

    pub fn draw(&self, sc: &mut ScaledCanvas, fonts: &mut FontCache, accent: AccentPalette) {
        let radius = th::m3e::SHAPE_LARGE;
        sc.fill_rounded_rect(self.x + 2, self.y + 4, self.w, self.h, radius, accent.input_bg, 130);
        sc.fill_rounded_rect(self.x, self.y, self.w, self.h, radius, accent.surface, 255);
        sc.stroke_rounded_rect(self.x, self.y, self.w, self.h, radius, accent.border_subtle, 220);
        for (i, (label, _, enabled)) in self.items.iter().enumerate() {
            let ry = self.y + self.pad + (i as i32) * self.row_h;
            let hov = self.hover == Some(i);
            if hov && *enabled {
                sc.fill_rounded_rect(
                    self.x + 6,
                    ry + 1,
                    self.w - 12,
                    self.row_h - 2,
                    (self.row_h - 2) / 2,
                    accent.soft_bg,
                    255,
                );
            }
            let fg = if !*enabled {
                accent.text_muted
            } else if hov {
                accent.soft_fg
            } else {
                accent.text_primary
            };
            sc.draw_text_w(fonts, label, self.x + 14, ry + 19, 11.5, fg, hov && *enabled);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FileDialogMode {
    OpenFile,
    SaveFile,
    PickDir,
}

#[derive(Clone)]
pub struct DialogEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
}

pub enum FileDialogOutcome {
    None,
    Cancelled,
    Confirmed(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DialogHover {
    None,
    Place(usize),
    UpBtn,
    Row(usize),
    Input,
    Confirm,
    Cancel,
}

pub struct FileDialog {
    pub mode: FileDialogMode,
    pub title: String,
    pub dir: PathBuf,
    pub filename: String,
    pub ext_filter: Vec<String>,
    pub entries: Vec<DialogEntry>,
    pub places: Vec<(String, PathBuf)>,
    pub selected: Option<usize>,
    pub scroll: usize,
    pub input_focused: bool,
    pub hover: DialogHover,
    pub last_click: Option<(usize, std::time::Instant)>,
}

impl FileDialog {
    pub fn open(
        mode: FileDialogMode,
        title: &str,
        start_dir: &Path,
        default_name: &str,
        ext_filter: &[&str],
    ) -> Self {
        let home = std::env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/tmp"));
        let candidates = [
            ("Home", home.clone()),
            ("Desktop", home.join("Desktop")),
            ("Documents", home.join("Documents")),
            ("Downloads", home.join("Downloads")),
            ("Pictures", home.join("Pictures")),
            ("Music", home.join("Music")),
            ("Videos", home.join("Videos")),
            ("Root /", PathBuf::from("/")),
        ];
        let places: Vec<(String, PathBuf)> = candidates
            .into_iter()
            .filter(|(_, p)| p.is_dir())
            .map(|(s, p)| (s.to_string(), p))
            .collect();

        let dir = if start_dir.is_dir() {
            start_dir.to_path_buf()
        } else {
            home
        };
        let mut dlg = Self {
            mode,
            title: title.to_string(),
            dir,
            filename: default_name.to_string(),
            ext_filter: ext_filter.iter().map(|s| s.to_ascii_lowercase()).collect(),
            entries: Vec::new(),
            places,
            selected: None,
            scroll: 0,
            input_focused: mode == FileDialogMode::SaveFile,
            hover: DialogHover::None,
            last_click: None,
        };
        dlg.reload();
        dlg
    }

    pub fn reload(&mut self) {
        self.entries = list_dialog_entries(&self.dir, &self.ext_filter, self.mode == FileDialogMode::PickDir);
        self.selected = None;
        self.scroll = 0;
    }

    fn box_rect(win_w: i32, win_h: i32) -> (i32, i32, i32, i32) {
        let bw = (win_w - 64).clamp(440, 660);
        let bh = (win_h - 60).clamp(340, 460);
        ((win_w - bw) / 2, (win_h - bh) / 2, bw, bh)
    }

    fn visible_rows(bh: i32) -> usize {
        ((bh - 148) / 26).max(4) as usize
    }

    pub fn hit_test(&self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> DialogHover {
        let (bx, by, bw, bh) = Self::box_rect(win_w, win_h);
        if lx < bx || lx >= bx + bw || ly < by || ly >= by + bh {
            return DialogHover::None;
        }
        let sb_w = 136;
        if lx >= bx + 12 && lx <= bx + sb_w - 8 && ly >= by + 54 {
            let idx = ((ly - (by + 54)) / 30) as usize;
            if idx < self.places.len() {
                return DialogHover::Place(idx);
            }
        }
        let up_x = bx + sb_w + 8;
        let up_y = by + 48;
        if lx >= up_x && lx <= up_x + 48 && ly >= up_y && ly <= up_y + 26 {
            return DialogHover::UpBtn;
        }
        let list_x = bx + sb_w + 8;
        let list_y = by + 82;
        let list_w = bw - sb_w - 22;
        let vis = Self::visible_rows(bh);
        let list_h = (vis as i32) * 26;
        if lx >= list_x && lx <= list_x + list_w && ly >= list_y && ly < list_y + list_h {
            let row = ((ly - list_y) / 26) as usize;
            if self.scroll + row < self.entries.len() {
                return DialogHover::Row(self.scroll + row);
            }
        }
        let foot_y = by + bh - 46;
        if self.mode == FileDialogMode::SaveFile {
            let in_x = bx + 14;
            let in_w = bw - 210;
            if lx >= in_x && lx <= in_x + in_w && ly >= foot_y + 4 && ly <= foot_y + 34 {
                return DialogHover::Input;
            }
        }
        let ok_x = bx + bw - 96;
        let can_x = ok_x - 86;
        if ly >= foot_y + 4 && ly <= foot_y + 34 {
            if lx >= ok_x && lx <= ok_x + 82 {
                return DialogHover::Confirm;
            }
            if lx >= can_x && lx <= can_x + 78 {
                return DialogHover::Cancel;
            }
        }
        DialogHover::None
    }

    pub fn handle_motion(&mut self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> bool {
        let h = self.hit_test(lx, ly, win_w, win_h);
        if h != self.hover {
            self.hover = h;
            true
        } else {
            false
        }
    }

    pub fn handle_wheel(&mut self, delta: i32, win_h: i32) -> bool {
        let (_, _, _, bh) = Self::box_rect(660, win_h);
        let vis = Self::visible_rows(bh);
        let max_s = self.entries.len().saturating_sub(vis);
        let next = if delta < 0 {
            self.scroll.saturating_sub(2)
        } else {
            (self.scroll + 2).min(max_s)
        };
        if next != self.scroll {
            self.scroll = next;
            true
        } else {
            false
        }
    }

    pub fn handle_click(&mut self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> FileDialogOutcome {
        let hit = self.hit_test(lx, ly, win_w, win_h);
        self.input_focused = hit == DialogHover::Input;
        match hit {
            DialogHover::Place(idx) => {
                if let Some((_, p)) = self.places.get(idx) {
                    self.dir = p.clone();
                    self.reload();
                }
            }
            DialogHover::UpBtn => {
                if let Some(parent) = self.dir.parent() {
                    self.dir = parent.to_path_buf();
                    self.reload();
                }
            }
            DialogHover::Row(idx) => {
                let now = std::time::Instant::now();
                let dbl = self
                    .last_click
                    .map(|(prev, t)| prev == idx && now.duration_since(t).as_millis() < 420)
                    .unwrap_or(false);
                self.last_click = Some((idx, now));
                if let Some(entry) = self.entries.get(idx).cloned() {
                    if entry.is_dir {
                        if dbl {
                            self.dir = entry.path;
                            self.reload();
                        } else {
                            self.selected = Some(idx);
                            if self.mode == FileDialogMode::PickDir {
                                self.filename = entry.name;
                            }
                        }
                    } else {
                        self.selected = Some(idx);
                        self.filename = entry.name.clone();
                        if dbl && self.mode == FileDialogMode::OpenFile {
                            return FileDialogOutcome::Confirmed(entry.path);
                        }
                    }
                }
            }
            DialogHover::Cancel => return FileDialogOutcome::Cancelled,
            DialogHover::Confirm => return self.try_confirm(),
            DialogHover::Input | DialogHover::None => {}
        }
        FileDialogOutcome::None
    }

    fn try_confirm(&mut self) -> FileDialogOutcome {
        match self.mode {
            FileDialogMode::PickDir => {
                if let Some(idx) = self.selected {
                    if let Some(e) = self.entries.get(idx) {
                        if e.is_dir {
                            return FileDialogOutcome::Confirmed(e.path.clone());
                        }
                    }
                }
                FileDialogOutcome::Confirmed(self.dir.clone())
            }
            FileDialogMode::OpenFile => {
                if let Some(idx) = self.selected {
                    if let Some(e) = self.entries.get(idx).cloned() {
                        if e.is_dir {
                            self.dir = e.path;
                            self.reload();
                            return FileDialogOutcome::None;
                        }
                        return FileDialogOutcome::Confirmed(e.path);
                    }
                }
                FileDialogOutcome::None
            }
            FileDialogMode::SaveFile => {
                let name = self.filename.trim();
                if name.is_empty() {
                    return FileDialogOutcome::None;
                }
                FileDialogOutcome::Confirmed(self.dir.join(name))
            }
        }
    }

    pub fn handle_key(&mut self, sym: u32, ch: Option<char>) -> FileDialogOutcome {
        if sym == KEY_ESCAPE {
            return FileDialogOutcome::Cancelled;
        }
        if sym == KEY_RETURN || sym == KEY_KP_ENTER {
            return self.try_confirm();
        }
        if self.mode == FileDialogMode::SaveFile && self.input_focused {
            if sym == KEY_BACKSPACE {
                self.filename.pop();
            } else if let Some(c) = ch {
                if !c.is_control() && c != '/' {
                    self.filename.push(c);
                }
            }
        }
        FileDialogOutcome::None
    }

    pub fn draw(&self, sc: &mut ScaledCanvas, fonts: &mut FontCache, win_w: i32, win_h: i32, accent: AccentPalette) {
        sc.fill_rect(0, 0, win_w, win_h, accent.bg_deep, 140);
        let (bx, by, bw, bh) = Self::box_rect(win_w, win_h);
        let radius = th::m3e::SHAPE_EXTRA_LARGE;
        sc.fill_rounded_rect(bx, by, bw, bh, radius, accent.surface_elevated, 255);
        sc.stroke_rounded_rect(bx, by, bw, bh, radius, accent.border_subtle, 255);

        sc.draw_text_bold(fonts, &self.title, bx + 20, by + 28, 15.0, accent.text_primary);
        sc.fill_rect(bx + 14, by + 40, bw - 28, 1, accent.border_hairline, 255);

        let sb_w = 136;
        sc.fill_rounded_rect(bx + 8, by + 46, sb_w - 12, bh - 104, 16, accent.bg_sidebar, 255);
        for (i, (label, path)) in self.places.iter().enumerate() {
            let py = by + 54 + (i as i32) * 30;
            let act = self.dir == *path;
            let hov = self.hover == DialogHover::Place(i);
            if act {
                sc.fill_rounded_rect(bx + 12, py, sb_w - 20, 26, 13, accent.soft_bg, 255);
            } else if hov {
                sc.fill_rounded_rect(bx + 12, py, sb_w - 20, 26, 13, accent.surface_active, 255);
            }
            sc.draw_text_w(
                fonts,
                label,
                bx + 22,
                py + 17,
                11.5,
                if act { accent.soft_fg } else { accent.text_primary },
                act,
            );
        }

        let up_x = bx + sb_w + 8;
        let up_y = by + 48;
        draw_btn(sc, fonts, up_x, up_y, 48, 26, "Up", self.hover == DialogHover::UpBtn, false, accent);
        let dir_str = self.dir.to_string_lossy();
        let path_disp = sc.truncate_text(fonts, &dir_str, 11.5, bw - sb_w - 84);
        sc.fill_rounded_rect(up_x + 56, up_y, bw - sb_w - 78, 26, 13, accent.input_bg, 255);
        sc.draw_text(fonts, &path_disp, up_x + 68, up_y + 17, 11.5, accent.text_secondary);

        let list_x = bx + sb_w + 8;
        let list_y = by + 82;
        let list_w = bw - sb_w - 22;
        let vis = Self::visible_rows(bh);
        let list_h = (vis as i32) * 26;
        sc.fill_rounded_rect(list_x, list_y, list_w, list_h, 16, accent.input_bg, 255);
        sc.stroke_rounded_rect(list_x, list_y, list_w, list_h, 16, accent.border_hairline, 255);

        for row in 0..vis {
            let idx = self.scroll + row;
            let Some(e) = self.entries.get(idx) else { break };
            let ry = list_y + (row as i32) * 26;
            let sel = self.selected == Some(idx);
            let hov = self.hover == DialogHover::Row(idx);
            if sel {
                sc.fill_rounded_rect(list_x + 4, ry + 1, list_w - 14, 24, 12, accent.soft_bg, 255);
            } else if hov {
                sc.fill_rounded_rect(list_x + 4, ry + 1, list_w - 14, 24, 12, accent.surface_active, 255);
            }
            let tag_col = if e.is_dir { accent.primary } else { accent.text_muted };
            sc.fill_rounded_rect(list_x + 12, ry + 7, 12, 12, 6, tag_col, 235);
            let name_disp = sc.truncate_text(fonts, &e.name, 11.5, list_w - 96);
            sc.draw_text_w(
                fonts,
                &name_disp,
                list_x + 30,
                ry + 17,
                11.5,
                if sel { accent.soft_fg } else { accent.text_primary },
                e.is_dir || sel,
            );
            if !e.is_dir {
                let sz = fmt_bytes(e.size);
                let sw = sc.measure_text(fonts, &sz, 10.5);
                sc.draw_text(fonts, &sz, list_x + list_w - sw - 16, ry + 17, 10.5, accent.text_muted);
            }
        }
        draw_vscrollbar(
            sc,
            list_x + list_w - 7,
            list_y + 6,
            list_h - 12,
            self.entries.len() as i32,
            vis as i32,
            self.scroll as i32,
            accent,
        );

        let foot_y = by + bh - 46;
        sc.fill_rect(bx + 14, foot_y - 6, bw - 28, 1, accent.border_hairline, 255);
        if self.mode == FileDialogMode::SaveFile {
            draw_input(
                sc,
                fonts,
                bx + 14,
                foot_y + 4,
                bw - 210,
                30,
                &self.filename,
                "Enter file name...",
                self.input_focused,
                accent,
            );
        }
        let ok_lbl = match self.mode {
            FileDialogMode::OpenFile => "Open",
            FileDialogMode::SaveFile => "Save",
            FileDialogMode::PickDir => "Select",
        };
        let ok_x = bx + bw - 96;
        let can_x = ok_x - 86;
        draw_outlined_btn(sc, fonts, can_x, foot_y + 4, 78, 30, "Cancel", self.hover == DialogHover::Cancel, accent);
        draw_primary_btn(sc, fonts, ok_x, foot_y + 4, 82, 30, ok_lbl, self.hover == DialogHover::Confirm, accent);
    }
}

pub fn list_dialog_entries(dir: &Path, ext_filter: &[String], dirs_only: bool) -> Vec<DialogEntry> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return out;
    };
    for item in rd.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = item.path();
        let Ok(meta) = item.metadata() else { continue };
        let is_dir = meta.is_dir();
        if dirs_only && !is_dir {
            continue;
        }
        if !is_dir && !ext_filter.is_empty() {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if !ext_filter.iter().any(|f| f == &ext) {
                continue;
            }
        }
        out.push(DialogEntry {
            name,
            path,
            is_dir,
            size: meta.len(),
        });
    }
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_pipe_wake_and_drain() {
        let pipe = SelfPipe::new().unwrap();
        assert!(pipe.fd() >= 0);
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
    fn fmt_bytes_and_duration_work() {
        assert_eq!(fmt_bytes(512), "512 B");
        assert_eq!(fmt_bytes(2048), "2.0 KB");
        assert_eq!(fmt_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(fmt_duration(0.0), "0:00");
        assert_eq!(fmt_duration(65.0), "1:05");
        assert_eq!(fmt_duration(3661.0), "1:01:01");
    }

    #[test]
    fn file_dialog_lists_and_filters_entries() {
        let dir = PathBuf::from(format!("/tmp/rustx-dlg-test-{}", std::process::id()));
        let _ = fs::create_dir_all(dir.join("sub"));
        fs::write(dir.join("notes.txt"), b"hello").unwrap();
        fs::write(dir.join("photo.png"), b"png").unwrap();

        let all = list_dialog_entries(&dir, &[], false);
        assert_eq!(all[0].name, "sub");
        assert!(all[0].is_dir);
        assert_eq!(all.len(), 3);

        let txt_only = list_dialog_entries(&dir, &["txt".to_string()], false);
        assert_eq!(txt_only.len(), 2);
        assert_eq!(txt_only[1].name, "notes.txt");

        let dirs_only = list_dialog_entries(&dir, &[], true);
        assert_eq!(dirs_only.len(), 1);
        assert_eq!(dirs_only[0].name, "sub");

        let _ = fs::remove_dir_all(&dir);
    }
}
