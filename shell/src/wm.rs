use crate::apps::{AppEntry, IconCache};
use rustx_common::gfx::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
use rustx_common::icons::{draw_symbol, Symbol};
use rustx_common::motion::{Spring, MAX_DT_SECS, PRESS, SNAPPY};
use rustx_common::theme::{self as th, AccentPalette};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::res::{ClientIdMask, ClientIdSpec, ConnectionExt as _};
use x11rb::protocol::xfixes::ConnectionExt as XFixesExt;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

mod layout;
use layout::WorkArea;
const WORKSPACES: u8 = 4;
const MAX_SAVED_SIZES: usize = 512;

pub const TITLE_H: i32 = 40;
pub const BORDER: i32 = 1;
pub const CSD_BORDER: i32 = 1;
pub const WIN_RADIUS: i32 = 12;
pub const CORNER_GRAB: i32 = 14;
pub const MIN_WIN_W: i32 = 220;
pub const MIN_WIN_H: i32 = 120;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SnapZone {
    None,
    Left,
    Right,
    Maximize,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ResizeEdge {
    Top,
    Bottom,
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameHit {
    Titlebar,
    BtnMin,
    BtnMax,
    BtnClose,
    Resize(ResizeEdge),
    ClientArea,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DragKind {
    Move,
    Resize(ResizeEdge),
}

struct ActiveDrag {
    client: Window,
    kind: DragKind,
    start_rx: i32,
    start_ry: i32,
    orig_x: i32,
    orig_y: i32,
    orig_w: i32,
    orig_h: i32,
    armed_snap: SnapZone,
    snap_drag_started: bool,
    unmaxed_on_drag: bool,
    last_move_at: Instant,
    pending_pos: Option<(i32, i32)>,
    pending_geom: Option<(i32, i32, i32, i32)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WmAction {
    None,
    CloseInternalSettings,
    OpenWindowMenu {
        client: Window,
        root_x: i32,
        root_y: i32,
    },
}

pub struct WmCursors {
    pub default: Cursor,
    pub pointer: Cursor,
    pub text: Cursor,
    pub ew: Cursor,
    pub ns: Cursor,
    pub nwse: Cursor,
    pub nesw: Cursor,
    pub move_cur: Cursor,
}

impl WmCursors {
    pub fn load(conn: &RustConnection) -> Result<Self, String> {
        let _ = conn.xfixes_query_version(4, 0);
        let font = conn.generate_id().map_err(|e| e.to_string())?;
        let _ = conn.open_font(font, b"cursor");
        let make = |glyph: u16, name: &[u8]| -> Result<Cursor, String> {
            let cid = conn.generate_id().map_err(|e| e.to_string())?;
            let _ = conn.create_glyph_cursor(
                cid,
                font,
                font,
                glyph,
                glyph + 1,
                65535,
                65535,
                65535,
                0,
                0,
                0,
            );
            let _ = conn.xfixes_set_cursor_name(cid, name);
            Ok(cid)
        };
        let cursors = (|| -> Result<Self, String> {
            Ok(Self {
                default: make(68, b"default")?,
                pointer: make(60, b"pointer")?,
                text: make(152, b"text")?,
                ew: make(108, b"ew-resize")?,
                ns: make(116, b"ns-resize")?,
                nwse: make(134, b"nwse-resize")?,
                nesw: make(136, b"nesw-resize")?,
                move_cur: make(52, b"move")?,
            })
        })();
        let _ = conn.close_font(font);
        cursors
    }
}

pub struct WmAtoms {
    pub net_supported: Atom,
    pub net_supporting_wm_check: Atom,
    pub net_wm_name: Atom,
    pub net_wm_pid: Atom,
    pub utf8_string: Atom,
    pub net_client_list: Atom,
    pub net_active_window: Atom,
    pub net_workarea: Atom,
    pub net_number_of_desktops: Atom,
    pub net_current_desktop: Atom,
    pub net_wm_desktop: Atom,
    pub net_wm_window_type: Atom,
    pub net_wm_window_type_dock: Atom,
    pub net_wm_window_type_desktop: Atom,
    pub net_wm_window_type_splash: Atom,
    pub net_wm_window_type_dialog: Atom,
    pub net_wm_window_type_popup_menu: Atom,
    pub net_wm_window_type_dropdown_menu: Atom,
    pub net_wm_window_type_tooltip: Atom,
    pub net_wm_window_type_notification: Atom,
    pub net_wm_state: Atom,
    pub net_wm_state_max_h: Atom,
    pub net_wm_state_max_v: Atom,
    pub net_wm_state_fullscreen: Atom,
    pub net_wm_state_hidden: Atom,
    pub net_close_window: Atom,
    pub net_wm_moveresize: Atom,
    pub net_moveresize_window: Atom,
    pub net_frame_extents: Atom,
    pub net_request_frame_extents: Atom,
    pub motif_wm_hints: Atom,
    pub wm_protocols: Atom,
    wm_take_focus: Atom,
    focus_time: Atom,
    pub wm_delete_window: Atom,
    pub wm_state: Atom,
    pub wm_change_state: Atom,
}

impl WmAtoms {
    pub fn intern(conn: &RustConnection) -> Self {
        let get = |name: &[u8]| -> Atom {
            conn.intern_atom(false, name)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| r.atom)
                .unwrap_or(0)
        };
        Self {
            net_supported: get(b"_NET_SUPPORTED"),
            net_supporting_wm_check: get(b"_NET_SUPPORTING_WM_CHECK"),
            net_wm_name: get(b"_NET_WM_NAME"),
            net_wm_pid: get(b"_NET_WM_PID"),
            utf8_string: get(b"UTF8_STRING"),
            net_client_list: get(b"_NET_CLIENT_LIST"),
            net_active_window: get(b"_NET_ACTIVE_WINDOW"),
            net_workarea: get(b"_NET_WORKAREA"),
            net_number_of_desktops: get(b"_NET_NUMBER_OF_DESKTOPS"),
            net_current_desktop: get(b"_NET_CURRENT_DESKTOP"),
            net_wm_desktop: get(b"_NET_WM_DESKTOP"),
            net_wm_window_type: get(b"_NET_WM_WINDOW_TYPE"),
            net_wm_window_type_dock: get(b"_NET_WM_WINDOW_TYPE_DOCK"),
            net_wm_window_type_desktop: get(b"_NET_WM_WINDOW_TYPE_DESKTOP"),
            net_wm_window_type_splash: get(b"_NET_WM_WINDOW_TYPE_SPLASH"),
            net_wm_window_type_dialog: get(b"_NET_WM_WINDOW_TYPE_DIALOG"),
            net_wm_window_type_popup_menu: get(b"_NET_WM_WINDOW_TYPE_POPUP_MENU"),
            net_wm_window_type_dropdown_menu: get(b"_NET_WM_WINDOW_TYPE_DROPDOWN_MENU"),
            net_wm_window_type_tooltip: get(b"_NET_WM_WINDOW_TYPE_TOOLTIP"),
            net_wm_window_type_notification: get(b"_NET_WM_WINDOW_TYPE_NOTIFICATION"),
            net_wm_state: get(b"_NET_WM_STATE"),
            net_wm_state_max_h: get(b"_NET_WM_STATE_MAXIMIZED_HORZ"),
            net_wm_state_max_v: get(b"_NET_WM_STATE_MAXIMIZED_VERT"),
            net_wm_state_fullscreen: get(b"_NET_WM_STATE_FULLSCREEN"),
            net_wm_state_hidden: get(b"_NET_WM_STATE_HIDDEN"),
            net_close_window: get(b"_NET_CLOSE_WINDOW"),
            net_wm_moveresize: get(b"_NET_WM_MOVERESIZE"),
            net_moveresize_window: get(b"_NET_MOVERESIZE_WINDOW"),
            net_frame_extents: get(b"_NET_FRAME_EXTENTS"),
            net_request_frame_extents: get(b"_NET_REQUEST_FRAME_EXTENTS"),
            motif_wm_hints: get(b"_MOTIF_WM_HINTS"),
            wm_protocols: get(b"WM_PROTOCOLS"),
            wm_take_focus: get(b"WM_TAKE_FOCUS"),
            focus_time: get(b"_RUSTX_FOCUS_TIME"),
            wm_delete_window: get(b"WM_DELETE_WINDOW"),
            wm_state: get(b"WM_STATE"),
            wm_change_state: get(b"WM_CHANGE_STATE"),
        }
    }
}

pub struct ManagedClient {
    pub client: Window,
    pub frame: Window,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub saved_geom: Option<(i32, i32, i32, i32)>,
    pub decorated: bool,
    pub title: String,
    pub maximized: bool,
    pub snapped: SnapZone,
    pub fullscreen: bool,
    pub minimized: bool,
    pub hidden: bool,
    pub hover_btn: u8,
    pub btn_hover_t: [f32; 3],
    pub btn_press_t: [f32; 3],
    btn_hover_spring: [Spring; 3],
    btn_press_spring: [Spring; 3],
    pub ignore_unmap: u32,
    pub is_internal_settings: bool,
    pub app_id: Option<String>,
    local_pid: Option<u32>,
    pub wm_class: Option<String>,
    pub wm_instance: Option<String>,
    pub icon_name: String,
    pub workspace: u8,
    pub last_cursor: Cursor,
    pub expose_flags: u8,
}

pub struct SwitcherEntry {
    pub client: Window,
    pub title: String,
    pub icon_name: String,
    pub workspace: u8,
    pub minimized: bool,
    pub active: bool,
}

pub struct WindowManager {
    pub root: Window,
    pub depth: u8,
    pub visual: Visualid,
    pub sw: i32,
    pub sh: i32,
    pub top_bar_h: i32,
    pub dock_reserve_h: i32,
    pub scale: f32,
    pub title_h: i32,
    pub border_w: i32,
    pub csd_border: i32,
    pub atoms: WmAtoms,
    pub cursors: WmCursors,
    gc: Gcontext,
    wm_check_win: Window,
    input: crate::focus::Focus,
    has_client_ids: bool,
    pub clients: Vec<ManagedClient>,
    // EWMH _NET_CLIENT_LIST uses initial mapping order; clients follows stacking order.
    mapping_order: Vec<Window>,
    pub active: Option<Window>,
    shell_wins: Vec<Window>,
    snap_bars: [Window; 4],
    snap_visible: bool,
    snap_t_spring: Spring,
    snap_from: (f32, f32, f32, f32),
    snap_to: (f32, f32, f32, f32),
    reduce_motion: bool,
    drag: Option<ActiveDrag>,
    last_title_click: Option<(Window, Instant)>,
    saved_sizes: HashMap<String, (i32, i32)>,
    tb_canvas: Canvas,
    bot_canvas: Canvas,
    last_btn1_time: Option<(Window, u32)>,
    pub icons: IconCache,
    pub accent: AccentPalette,
    pub current_workspace: u8,
    meta_dirty: bool,
}

impl WindowManager {
    pub fn new(
        conn: &RustConnection,
        screen: &Screen,
        top_bar_h: i32,
        dock_reserve_h: i32,
        scale: f32,
    ) -> Result<Self, String> {
        let root = screen.root;
        let depth = screen.root_depth;
        let visual = screen.root_visual;
        let sw = screen.width_in_pixels as i32;
        let sh = screen.height_in_pixels as i32;
        let title_h = scale_i32(TITLE_H, scale);
        let border_w = scale_i32(BORDER, scale).max(1);
        let csd_border = scale_i32(CSD_BORDER, scale).max(1);

        // Become the exclusive X11 window manager
        conn.change_window_attributes(
            root,
            &ChangeWindowAttributesAux::new().event_mask(
                EventMask::SUBSTRUCTURE_REDIRECT
                    | EventMask::SUBSTRUCTURE_NOTIFY
                    | EventMask::STRUCTURE_NOTIFY
                    | EventMask::BUTTON_PRESS
                    | EventMask::PROPERTY_CHANGE,
            ),
        )
        .map_err(|e| format!("Failed to send root event mask: {}", e))?
        .check()
        .map_err(|_| "Another window manager is already running on this X11 display".to_string())?;

        let atoms = WmAtoms::intern(conn);
        let cursors = WmCursors::load(conn)?;
        let _ = conn.change_window_attributes(
            root,
            &ChangeWindowAttributesAux::new().cursor(cursors.default),
        );

        let gc = conn.generate_id().map_err(|e| e.to_string())?;
        let _ = conn.create_gc(gc, root, &CreateGCAux::new());

        // Hidden EWMH supporting WM check window
        let wm_check_win = conn.generate_id().map_err(|e| e.to_string())?;
        let _ = conn.create_window(
            depth,
            wm_check_win,
            root,
            -10,
            -10,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            visual,
            &CreateWindowAux::new().override_redirect(1).event_mask(EventMask::PROPERTY_CHANGE),
        );
        let _ = conn.change_property32(
            PropMode::REPLACE,
            wm_check_win,
            atoms.net_supporting_wm_check,
            AtomEnum::WINDOW,
            &[wm_check_win],
        );
        let _ = conn.change_property8(
            PropMode::REPLACE,
            wm_check_win,
            atoms.net_wm_name,
            atoms.utf8_string,
            b"rustx-wm",
        );
        let _ = conn.change_property32(
            PropMode::REPLACE,
            root,
            atoms.net_supporting_wm_check,
            AtomEnum::WINDOW,
            &[wm_check_win],
        );
        let _ = conn.change_property8(
            PropMode::REPLACE,
            root,
            atoms.net_wm_name,
            atoms.utf8_string,
            b"rustx-wm",
        );

        let supported = [
            atoms.net_supported,
            atoms.net_supporting_wm_check,
            atoms.net_wm_name,
            atoms.net_client_list,
            atoms.net_active_window,
            atoms.net_workarea,
            atoms.net_number_of_desktops,
            atoms.net_current_desktop,
            atoms.net_wm_desktop,
            atoms.net_wm_window_type,
            atoms.net_wm_window_type_dock,
            atoms.net_wm_window_type_dialog,
            atoms.net_wm_state,
            atoms.net_wm_state_max_h,
            atoms.net_wm_state_max_v,
            atoms.net_wm_state_fullscreen,
            atoms.net_wm_state_hidden,
            atoms.net_close_window,
            atoms.net_wm_moveresize,
            atoms.net_moveresize_window,
            atoms.net_frame_extents,
            atoms.net_request_frame_extents,
        ];
        let _ = conn.change_property32(
            PropMode::REPLACE,
            root,
            atoms.net_supported,
            AtomEnum::ATOM,
            &supported,
        );

        let _ = conn.change_property32(
            PropMode::REPLACE,
            root,
            atoms.net_number_of_desktops,
            AtomEnum::CARDINAL,
            &[u32::from(WORKSPACES)],
        );
        let _ = conn.change_property32(
            PropMode::REPLACE,
            root,
            atoms.net_current_desktop,
            AtomEnum::CARDINAL,
            &[0],
        );

        // 4 override_redirect bars forming the live snap-zone preview outline
        let init_accent = th::AccentPalette::adwaita(th::ColorScheme::Dark, 0);
        let mut snap_bars = [0u32; 4];
        for slot in &mut snap_bars {
            let wid = conn.generate_id().map_err(|e| e.to_string())?;
            let _ = conn.create_window(
                depth,
                wid,
                root,
                0,
                0,
                4,
                4,
                0,
                WindowClass::INPUT_OUTPUT,
                visual,
                &CreateWindowAux::new()
                    .background_pixel(init_accent.primary)
                    .override_redirect(1),
            );
            *slot = wid;
        }

        let wm = Self {
            root,
            depth,
            visual,
            sw,
            sh,
            top_bar_h,
            dock_reserve_h,
            scale,
            title_h,
            border_w,
            csd_border,
            input: crate::focus::Focus::new(wm_check_win, atoms.wm_protocols, atoms.wm_take_focus, atoms.focus_time),
            has_client_ids: conn.res_query_version(1, 2).ok().and_then(|c| c.reply().ok())
                .is_some_and(|v| (v.server_major, v.server_minor) >= (1, 2)),
            atoms,
            cursors,
            gc,
            wm_check_win,
            clients: Vec::new(),
            mapping_order: Vec::new(),
            active: None,
            shell_wins: Vec::new(),
            snap_bars,
            snap_visible: false,
            snap_t_spring: Spring::with_preset(1.0, SNAPPY),
            snap_from: (0.0, 0.0, 40.0, 40.0),
            snap_to: (0.0, 0.0, 40.0, 40.0),
            reduce_motion: false,
            drag: None,
            last_title_click: None,
            saved_sizes: load_saved_sizes(),
            tb_canvas: Canvas::new(1, title_h as u32),
            bot_canvas: Canvas::new(1, 1),
            last_btn1_time: None,
            icons: IconCache::new(),
            accent: init_accent,
            current_workspace: 0,
            meta_dirty: true,
        };
        wm.publish_workarea(conn);
        wm.update_client_list(conn);
        let _ = conn.change_property32(PropMode::REPLACE, root, wm.atoms.net_active_window, AtomEnum::WINDOW, &[0]);
        let _ = conn.flush();
        Ok(wm)
    }

    fn workarea(&self) -> WorkArea {
        WorkArea::new(self.sw, self.sh, self.top_bar_h, self.dock_reserve_h)
    }

    fn publish_workarea(&self, conn: &RustConnection) {
        let area = self.workarea();
        let rect = [0, area.top as u32, area.width as u32, area.height as u32];
        let _ = conn.change_property32(PropMode::REPLACE, self.root, self.atoms.net_workarea,
            AtomEnum::CARDINAL, &rect.repeat(WORKSPACES as usize));
    }

    fn publish_workspace(&self, conn: &RustConnection, idx: usize) {
        let c = &self.clients[idx];
        let _ = conn.change_property32(PropMode::REPLACE, c.client, self.atoms.net_wm_desktop,
            AtomEnum::CARDINAL, &[u32::from(c.workspace)]);
    }

    fn publish_extents(&self, conn: &RustConnection, win: Window, border: i32, top: i32) {
        let b = border as u32;
        let _ = conn.change_property32(PropMode::REPLACE, win, self.atoms.net_frame_extents,
            AtomEnum::CARDINAL, &[b, b, top as u32, b]);
    }

    fn client_border(&self, c: &ManagedClient) -> i32 {
        if c.fullscreen {
            0
        } else if c.decorated {
            self.border_w
        } else {
            self.csd_border
        }
    }

    fn client_top_pad(&self, c: &ManagedClient) -> i32 {
        if c.fullscreen {
            0
        } else if c.decorated {
            self.title_h
        } else {
            self.csd_border
        }
    }

    fn client_rect(&self, c: &ManagedClient) -> (i32, i32, i32, i32) {
        let b = self.client_border(c);
        let tp = self.client_top_pad(c);
        let cw = (c.w - b * 2).max(1);
        let ch = (c.h - tp - b).max(1);
        (b, tp, cw, ch)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_screen_size(
        &mut self,
        conn: &RustConnection,
        fonts: &mut FontCache,
        new_sw: i32,
        new_sh: i32,
        scale: f32,
        top_bar_h: i32,
        dock_reserve_h: i32,
        settings_win: Window,
        settings_cw: i32,
        settings_ch: i32,
    ) {
        self.sw = new_sw;
        self.sh = new_sh;
        if !self.clients.iter().any(|c| c.client == settings_win) {
            // The Settings window exists before its first map and has no frame yet.
            let _ = conn.configure_window(settings_win, &ConfigureWindowAux::new()
                .width(settings_cw as u32).height(settings_ch as u32));
        }
        let old_inners: Vec<(i32, i32)> = self
            .clients
            .iter()
            .map(|c| {
                let (_, _, cw, ch) = self.client_rect(c);
                (cw, ch)
            })
            .collect();

        self.scale = scale;
        self.title_h = scale_i32(TITLE_H, scale);
        self.border_w = scale_i32(BORDER, scale).max(1);
        self.csd_border = scale_i32(CSD_BORDER, scale).max(1);
        self.top_bar_h = top_bar_h;
        self.dock_reserve_h = dock_reserve_h;

        let cur_tb_w = self.tb_canvas.width.max(1);
        self.tb_canvas.resize(cur_tb_w, self.title_h as u32);

        self.cancel_drag(conn);
        let work_h = self.workarea().height;
        self.publish_workarea(conn);

        for idx in 0..self.clients.len() {
            let b = self.client_border(&self.clients[idx]);
            let tp = self.client_top_pad(&self.clients[idx]);
            let client = self.clients[idx].client;
            self.publish_extents(conn, client, b, tp);

            if self.clients[idx].fullscreen {
                self.set_geometry(conn, fonts, idx, 0, 0, self.sw, self.sh);
            } else if self.clients[idx].is_internal_settings || client == settings_win {
                let fw = settings_cw + b * 2;
                let fh = settings_ch + tp + b;
                let fx = ((self.sw - fw) / 2).max(0);
                let fy = (self.top_bar_h + (work_h - fh) / 2).max(self.top_bar_h);
                self.set_geometry(conn, fonts, idx, fx, fy, fw, fh);
            } else if self.clients[idx].maximized || self.clients[idx].snapped != SnapZone::None {
                let zone = if self.clients[idx].maximized {
                    SnapZone::Maximize
                } else {
                    self.clients[idx].snapped
                };
                self.apply_snap(conn, fonts, idx, zone);
            } else {
                let (old_cw, old_ch) = old_inners.get(idx).copied().unwrap_or((800, 560));
                let c = &self.clients[idx];
                let (nx, ny, fw, fh) = self.workarea().fit((c.x, c.y, old_cw + b * 2, old_ch + tp + b));
                self.set_geometry(conn, fonts, idx, nx, ny, fw, fh);
            }
        }
        self.raise_shell_overlays(conn);
        let _ = conn.flush();
    }

    fn apply_client_shape(&self, conn: &RustConnection, idx: usize) {
        let Some(c) = self.clients.get(idx) else {
            return;
        };
        let rounded = c.decorated && !c.maximized && !c.fullscreen && c.snapped == SnapZone::None;
        let r = if rounded {
            scale_i32(WIN_RADIUS, self.scale)
        } else {
            0
        };
        crate::glass::apply_rounded_shape(conn, c.frame, c.w.max(1) as u32, c.h.max(1) as u32, r);
    }

    pub fn set_accent(&mut self, conn: &RustConnection, fonts: &mut FontCache, accent: AccentPalette) {
        self.accent = accent;
        for &wid in &self.snap_bars {
            let _ = conn.change_window_attributes(
                wid,
                &ChangeWindowAttributesAux::new().background_pixel(accent.primary),
            );
        }
        for idx in 0..self.clients.len() {
            let frame = self.clients[idx].frame;
            let _ = conn.change_window_attributes(
                frame,
                &ChangeWindowAttributesAux::new().background_pixel(accent.bg_header),
            );
            self.draw_frame(conn, fonts, idx);
        }
        let _ = conn.flush();
    }

    pub fn set_reduce_motion(
        &mut self,
        conn: &RustConnection,
        fonts: &mut FontCache,
        reduced: bool,
    ) {
        self.reduce_motion = reduced;
        if reduced {
            self.snap_all_animations(conn, fonts);
        }
    }

    pub fn snap_all_animations(&mut self, conn: &RustConnection, fonts: &mut FontCache) {
        let mut flushed = false;
        if self.snap_t_spring.is_active() {
            self.snap_t_spring.snap(1.0);
            if self.snap_visible {
                let (x, y, w, h) = lerp_snap_rect(self.snap_from, self.snap_to, 1.0);
                self.configure_snap_bars(conn, x, y, w, h, false);
                flushed = true;
            }
        }
        for idx in 0..self.clients.len() {
            let mut changed = false;
            {
                let c = &mut self.clients[idx];
                for b in 0..3 {
                    let target_h = if c.hover_btn == (b + 1) as u8 { 1.0 } else { 0.0 };
                    if c.btn_hover_spring[b].is_active() || (c.btn_hover_t[b] - target_h).abs() > 0.001 {
                        c.btn_hover_spring[b].snap(target_h);
                        c.btn_hover_t[b] = target_h;
                        changed = true;
                    }
                    if c.btn_press_spring[b].is_active() || c.btn_press_t[b].abs() > 0.001 {
                        c.btn_press_spring[b].snap(0.0);
                        c.btn_press_t[b] = 0.0;
                        changed = true;
                    }
                }
            }
            if changed {
                self.draw_frame_region(conn, fonts, idx, true, false);
                flushed = true;
            }
        }
        if flushed {
            let _ = conn.flush();
        }
    }

    pub fn take_meta_dirty(&mut self) -> bool {
        let d = self.meta_dirty;
        self.meta_dirty = false;
        d
    }

    pub fn has_pending_drag(&self) -> bool {
        self.drag
            .as_ref()
            .is_some_and(|d| d.pending_pos.is_some() || d.pending_geom.is_some())
    }

    pub fn flush_pending_drag(&mut self, conn: &RustConnection, fonts: &mut FontCache) {
        let Some(mut d) = self.drag.take() else {
            return;
        };
        if d.last_move_at.elapsed() >= Duration::from_millis(16) {
            if let Some(idx) = self.clients.iter().position(|c| c.client == d.client) {
                if let Some((nx, ny)) = d.pending_pos.take() {
                    self.clients[idx].x = nx;
                    self.clients[idx].y = ny;
                    let frame = self.clients[idx].frame;
                    let _ = conn.configure_window(
                        frame,
                        &ConfigureWindowAux::new().x(nx).y(ny),
                    );
                    let _ = conn.flush();
                    d.last_move_at = Instant::now();
                } else if let Some((nx, ny, nw, nh)) = d.pending_geom.take() {
                    self.set_geometry(conn, fonts, idx, nx, ny, nw, nh);
                    d.last_move_at = Instant::now();
                }
            }
        }
        self.drag = Some(d);
    }

    pub fn set_shell_windows(&mut self, wins: &[Window]) {
        self.shell_wins = wins.to_vec();
    }

    pub fn adopt_existing_windows(&mut self, conn: &RustConnection, fonts: &mut FontCache) {
        if let Ok(cookie) = conn.query_tree(self.root) {
            if let Ok(reply) = cookie.reply() {
                for win in reply.children {
                    if self.should_ignore_window(conn, win) {
                        continue;
                    }
                    if let Ok(attr_c) = conn.get_window_attributes(win) {
                        if let Ok(attr) = attr_c.reply() {
                            if attr.map_state == MapState::VIEWABLE && !attr.override_redirect {
                                self.frame_window(conn, fonts, win, false);
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn active_title(&self) -> Option<&str> {
        let active_id = self.active?;
        self.clients
            .iter()
            .find(|c| c.client == active_id && !c.minimized && !c.hidden)
            .map(|c| c.title.as_str())
    }

    pub fn active_icon(&self) -> Option<&str> {
        let active_id = self.active?;
        self.clients
            .iter()
            .find(|c| c.client == active_id && !c.minimized && !c.hidden)
            .map(|c| c.icon_name.as_str())
            .filter(|s| !s.is_empty())
    }

    pub fn sync_client_icons(
        &mut self,
        conn: &RustConnection,
        fonts: &mut FontCache,
        all_apps: &[AppEntry],
    ) {
        for idx in 0..self.clients.len() {
            let resolved = if self.clients[idx].is_internal_settings {
                "__rustx_settings__".to_string()
            } else if let Some(app) = all_apps.iter().find(|a| {
                a.matches_window(
                    self.clients[idx].wm_class.as_deref(),
                    self.clients[idx].wm_instance.as_deref(),
                    &self.clients[idx].title,
                )
            }) {
                app.icon_name.clone()
            } else {
                self.clients[idx]
                    .wm_class
                    .clone()
                    .or_else(|| self.clients[idx].wm_instance.clone())
                    .unwrap_or_default()
            };
            if resolved != self.clients[idx].icon_name {
                self.clients[idx].icon_name = resolved;
                self.draw_frame(conn, fonts, idx);
            }
        }
    }

    pub fn minimized_count(&self) -> usize {
        self.clients
            .iter()
            .filter(|c| c.workspace == self.current_workspace && c.minimized && !c.hidden)
            .count()
    }

    pub fn restore_last_minimized(&mut self, conn: &RustConnection, fonts: &mut FontCache) {
        if let Some(pos) = self
            .clients
            .iter()
            .rposition(|c| c.workspace == self.current_workspace && c.minimized && !c.hidden)
        {
            let client = self.clients[pos].client;
            self.unminimize_and_focus(conn, fonts, client);
        }
    }

    pub fn unminimize_and_focus(&mut self, conn: &RustConnection, fonts: &mut FontCache, client: Window) {
        let Some(idx) = self.clients.iter().position(|c| c.client == client) else {
            return;
        };
        let target_ws = self.clients[idx].workspace;
        if self.clients[idx].hidden {
            return;
        }
        if target_ws != self.current_workspace {
            self.switch_workspace(conn, fonts, target_ws);
        }
        let Some(idx) = self.clients.iter().position(|c| c.client == client) else {
            return;
        };
        if self.clients[idx].minimized {
            self.clients[idx].minimized = false;
            self.set_client_wm_state(conn, client, 1);
            self.sync_net_wm_state(conn, idx);
            let frame = self.clients[idx].frame;
            let _ = conn.map_window(frame);
            let _ = conn.map_window(client);
            self.meta_dirty = true;
        }
        self.focus_client(conn, fonts, client);
    }

    pub fn switch_workspace(&mut self, conn: &RustConnection, fonts: &mut FontCache, ws: u8) {
        if ws >= WORKSPACES || ws == self.current_workspace {
            return;
        }
        self.cancel_drag(conn);
        let old_ws = self.current_workspace;
        self.current_workspace = ws;
        self.meta_dirty = true;
        let _ = conn.change_property32(
            PropMode::REPLACE,
            self.root,
            self.atoms.net_current_desktop,
            AtomEnum::CARDINAL,
            &[ws as u32],
        );

        let mut reclaim_pids = Vec::new();
        for c in &self.clients {
            if c.hidden {
                continue;
            }
            if c.workspace == old_ws {
                let _ = conn.unmap_window(c.frame);
                if let Some(pid) = c.local_pid {
                    reclaim_pids.push(pid);
                }
            } else if c.workspace == ws && !c.minimized {
                let _ = conn.map_window(c.frame);
                let _ = conn.map_window(c.client);
            }
        }
        self.reclaim_background(reclaim_pids);
        self.focus_top_remaining(conn, fonts);
        self.raise_shell_overlays(conn);
        let _ = conn.flush();
    }

    pub fn move_client_to_workspace(
        &mut self,
        conn: &RustConnection,
        fonts: &mut FontCache,
        client: Window,
        ws: u8,
    ) {
        if ws >= WORKSPACES {
            return;
        }
        let Some(idx) = self.clients.iter().position(|c| c.client == client) else {
            return;
        };
        if self.clients[idx].workspace == ws {
            return;
        }
        self.clients[idx].workspace = ws;
        self.publish_workspace(conn, idx);
        self.cancel_client_drag(conn, client);
        self.meta_dirty = true;
        let frame = self.clients[idx].frame;
        if ws != self.current_workspace {
            let _ = conn.unmap_window(frame);
            if let Some(pid) = self.clients[idx].local_pid {
                self.reclaim_background(vec![pid]);
            }
            if self.active == Some(client) {
                self.focus_top_remaining(conn, fonts);
            }
        } else if !self.clients[idx].minimized && !self.clients[idx].hidden {
            let _ = conn.map_window(frame);
            let _ = conn.map_window(client);
            self.focus_client(conn, fonts, client);
        }
        let _ = conn.flush();
    }

    pub fn workspace_occupied(&self) -> [bool; 4] {
        let mut occ = [false; 4];
        for c in &self.clients {
            if !c.hidden && (c.workspace as usize) < 4 {
                occ[c.workspace as usize] = true;
            }
        }
        occ
    }

    pub fn switcher_entries(&self) -> Vec<SwitcherEntry> {
        self.clients
            .iter()
            .rev()
            .filter(|c| !c.hidden)
            .map(|c| SwitcherEntry {
                client: c.client,
                title: c.title.clone(),
                icon_name: c.icon_name.clone(),
                workspace: c.workspace,
                minimized: c.minimized,
                active: self.active == Some(c.client) && c.workspace == self.current_workspace,
            })
            .collect()
    }

    pub fn minimize_client_by_win(&mut self, conn: &RustConnection, fonts: &mut FontCache, client: Window) {
        if let Some(idx) = self.clients.iter().position(|c| c.client == client) {
            if !self.clients[idx].minimized && !self.clients[idx].hidden {
                self.minimize_client(conn, fonts, idx);
            }
        }
    }

    pub fn close_client_by_win(&mut self, conn: &RustConnection, fonts: &mut FontCache, client: Window) -> WmAction {
        if let Some(idx) = self.clients.iter().position(|c| c.client == client) {
            return self.close_client(conn, fonts, idx);
        }
        WmAction::None
    }

    pub fn open_internal_window(&mut self, conn: &RustConnection, fonts: &mut FontCache, win: Window) {
        if let Some(idx) = self.clients.iter().position(|c| c.client == win) {
            let was_hidden = self.clients[idx].hidden;
            let was_minimized = self.clients[idx].minimized;
            self.clients[idx].minimized = false;
            self.clients[idx].hidden = false;
            self.clients[idx].workspace = self.current_workspace;
            self.publish_workspace(conn, idx);
            self.meta_dirty = true;
            if was_hidden || was_minimized {
                self.set_client_wm_state(conn, win, 1);
                self.sync_net_wm_state(conn, idx);
            }
            if was_hidden {
                let work_h = self.workarea().height;
                let fw = self.clients[idx].w;
                let fh = self.clients[idx].h;
                let fx = ((self.sw - fw) / 2).max(0);
                let fy = (self.top_bar_h + (work_h - fh) / 2).max(self.top_bar_h);
                self.clients[idx].x = fx;
                self.clients[idx].y = fy;
                let frame = self.clients[idx].frame;
                let _ = conn.configure_window(
                    frame,
                    &ConfigureWindowAux::new().x(fx).y(fy),
                );
                self.send_configure_notify(conn, idx);
            }
            let _ = conn.map_window(self.clients[idx].frame);
            let _ = conn.map_window(win);
            self.focus_client(conn, fonts, win);
        } else {
            self.frame_window(conn, fonts, win, true);
        }
    }

    pub fn hide_internal_window(&mut self, conn: &RustConnection, fonts: &mut FontCache, win: Window) {
        if let Some(idx) = self.clients.iter().position(|c| c.client == win) {
            if self.clients[idx].hidden {
                return;
            }
            self.cancel_client_drag(conn, win);
            if !self.clients[idx].minimized {
                self.clients[idx].ignore_unmap += 1;
            }
            self.clients[idx].hidden = true;
            self.clients[idx].minimized = false;
            self.sync_net_wm_state(conn, idx);
            self.set_client_wm_state(conn, win, 0);
            self.meta_dirty = true;
            let _ = conn.unmap_window(self.clients[idx].frame);
            let _ = conn.unmap_window(win);
            if self.active == Some(win) {
                self.focus_top_remaining(conn, fonts);
            }
            let _ = conn.flush();
        }
    }

    fn should_ignore_window(&self, conn: &RustConnection, win: Window) -> bool {
        if win == self.root || win == self.wm_check_win {
            return true;
        }
        if self.shell_wins.contains(&win) || self.snap_bars.contains(&win) {
            return true;
        }
        if self.clients.iter().any(|c| c.client == win || c.frame == win) {
            return true;
        }
        !conn.get_window_attributes(win).ok().and_then(|c| c.reply().ok())
            .is_some_and(|a| !a.override_redirect && a.class == WindowClass::INPUT_OUTPUT)
    }

    fn is_unmanaged_window_type(&self, conn: &RustConnection, win: Window) -> bool {
        if let Ok(cookie) = conn.get_property(false, win, self.atoms.net_wm_window_type, AtomEnum::ATOM, 0, 8) {
            if let Ok(reply) = cookie.reply() {
                if let Some(vals) = reply.value32() {
                    for atom in vals {
                        if atom == self.atoms.net_wm_window_type_dock
                            || atom == self.atoms.net_wm_window_type_desktop
                            || atom == self.atoms.net_wm_window_type_splash
                            || atom == self.atoms.net_wm_window_type_popup_menu
                            || atom == self.atoms.net_wm_window_type_dropdown_menu
                            || atom == self.atoms.net_wm_window_type_tooltip
                            || atom == self.atoms.net_wm_window_type_notification
                        {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    fn is_dialog_window(&self, conn: &RustConnection, win: Window) -> bool {
        if let Ok(cookie) = conn.get_property(false, win, self.atoms.net_wm_window_type, AtomEnum::ATOM, 0, 8) {
            if let Ok(reply) = cookie.reply() {
                if let Some(mut vals) = reply.value32() {
                    if vals.any(|a| a == self.atoms.net_wm_window_type_dialog) {
                        return true;
                    }
                }
            }
        }
        if let Ok(cookie) = conn.get_property(false, win, AtomEnum::WM_TRANSIENT_FOR, AtomEnum::WINDOW, 0, 1) {
            if let Ok(reply) = cookie.reply() {
                if reply.value_len > 0 {
                    return true;
                }
            }
        }
        false
    }

    fn wants_decorations(&self, conn: &RustConnection, win: Window) -> bool {
        if let Ok(cookie) = conn.get_property(false, win, self.atoms.motif_wm_hints, AtomEnum::ANY, 0, 5) {
            if let Ok(reply) = cookie.reply() {
                if let Some(vals) = reply.value32() {
                    let v: Vec<u32> = vals.collect();
                    // MotifHints: [flags, functions, decorations, input_mode, status]
                    if v.len() >= 3 && (v[0] & 2) != 0 && v[2] == 0 {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn read_window_title(&self, conn: &RustConnection, win: Window) -> String {
        if let Ok(cookie) = conn.get_property(false, win, self.atoms.net_wm_name, self.atoms.utf8_string, 0, 256) {
            if let Ok(reply) = cookie.reply() {
                if !reply.value.is_empty() {
                    let bytes = if reply.bytes_after > 0 {
                        trim_incomplete_utf8_tail(&reply.value)
                    } else {
                        &reply.value
                    };
                    let s = String::from_utf8_lossy(bytes).trim().to_string();
                    if !s.is_empty() {
                        return s;
                    }
                }
            }
        }
        if let Ok(cookie) = conn.get_property(false, win, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 256) {
            if let Ok(reply) = cookie.reply() {
                if !reply.value.is_empty() {
                    let bytes = if reply.bytes_after > 0 {
                        trim_incomplete_utf8_tail(&reply.value)
                    } else {
                        &reply.value
                    };
                    let s = String::from_utf8_lossy(bytes).trim().to_string();
                    if !s.is_empty() {
                        return s;
                    }
                }
            }
        }
        "Application".to_string()
    }

    fn read_window_class_pair(&self, conn: &RustConnection, win: Window) -> (Option<String>, Option<String>) {
        let Some(reply) = conn
            .get_property(false, win, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 128)
            .ok()
            .and_then(|c| c.reply().ok())
        else {
            return (None, None);
        };
        if reply.value.is_empty() {
            return (None, None);
        }
        let parts: Vec<&[u8]> = reply.value.split(|&b| b == 0).filter(|s| !s.is_empty()).collect();
        let inst = parts
            .first()
            .and_then(|raw| sanitize_app_id(&String::from_utf8_lossy(raw)));
        let cls = parts
            .get(1)
            .and_then(|raw| sanitize_app_id(&String::from_utf8_lossy(raw)));
        (cls, inst)
    }

    fn remember_app_size(&mut self, app_id: String, cw: i32, ch: i32) {
        if cw < MIN_WIN_W || ch < MIN_WIN_H {
            return;
        }
        if self.saved_sizes.len() >= MAX_SAVED_SIZES && !self.saved_sizes.contains_key(&app_id) {
            return;
        }
        if self.saved_sizes.get(&app_id).copied() != Some((cw, ch)) {
            self.saved_sizes.insert(app_id, (cw, ch));
            save_window_sizes(&self.saved_sizes);
        }
    }

    pub fn frame_window(
        &mut self,
        conn: &RustConnection,
        fonts: &mut FontCache,
        client: Window,
        is_internal_settings: bool,
    ) {
        if !is_internal_settings && self.should_ignore_window(conn, client) {
            return;
        }
        if self.clients.iter().any(|c| c.client == client) {
            return;
        }
        if !is_internal_settings && self.is_unmanaged_window_type(conn, client) {
            let _ = conn.map_window(client);
            let _ = conn.flush();
            return;
        }

        let decorated = if is_internal_settings {
            true
        } else {
            self.wants_decorations(conn, client)
        };
        let border = if decorated { self.border_w } else { self.csd_border };
        let top_pad = if decorated { self.title_h } else { self.csd_border };

        let title = if is_internal_settings {
            "RustX Settings".to_string()
        } else {
            self.read_window_title(conn, client)
        };
        let (wm_class, wm_instance) = if !is_internal_settings {
            self.read_window_class_pair(conn, client)
        } else {
            (None, None)
        };
        let is_dialog = is_internal_settings || self.is_dialog_window(conn, client);
        let app_id = if !is_internal_settings && !is_dialog {
            // Titles can include private document names and change on every launch.
            wm_class.clone().or_else(|| wm_instance.clone())
        } else {
            None
        };

        let Some(geom) = conn.get_geometry(client).ok().and_then(|c| c.reply().ok()) else {
            return;
        };
        let states = conn.get_property(false, client, self.atoms.net_wm_state, AtomEnum::ATOM, 0, 64)
            .ok().and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|v| v.collect::<Vec<_>>())).unwrap_or_default();
        let workspace = if is_internal_settings {
            self.current_workspace
        } else {
            conn.get_property(false, client, self.atoms.net_wm_desktop, AtomEnum::CARDINAL, 0, 1)
                .ok().and_then(|c| c.reply().ok())
                .and_then(|r| r.value32()?.next())
                .filter(|&ws| ws < u32::from(WORKSPACES))
                .map_or(self.current_workspace, |ws| ws as u8)
        };
        let (mut cw, mut ch) = if let Some((sw_saved, sh_saved)) =
            app_id.as_ref().and_then(|id| self.saved_sizes.get(id).copied())
        {
            (sw_saved, sh_saved)
        } else {
            (geom.width as i32, geom.height as i32)
        };

        let work_h = self.workarea().height;
        let max_cw = (self.sw - border * 2).max(1);
        let max_ch = (work_h - top_pad - border).max(1);
        if cw < 64 {
            cw = 800;
        }
        if ch < 64 {
            ch = 560;
        }
        cw = cw.min(max_cw);
        ch = ch.min(max_ch);

        let fw = cw + border * 2;
        let fh = ch + top_pad + border;

        let mut fx = ((self.sw - fw) / 2).max(0);
        let mut fy = (self.top_bar_h + (work_h - fh) / 2).max(self.top_bar_h);
        // Keep near-aligned windows from leaving a sliver of the previous titlebar icon.
        if decorated && !is_dialog {
            if let Some(behind) = self.clients.iter().find(|c| Some(c.client) == self.active && c.decorated) {
                let ix = behind.x + scale_i32(14, self.scale);
                let title_bottom = behind.y + self.title_h;
                if (ix..ix + scale_i32(18, self.scale)).contains(&fx)
                    && fy < title_bottom
                    && fy + fh > behind.y
                {
                    if title_bottom + fh <= self.sh - self.dock_reserve_h {
                        fy = title_bottom;
                    } else {
                        fx = behind.x.clamp(0, (self.sw - fw).max(0));
                        fy = fy.min(behind.y.max(self.top_bar_h));
                    }
                }
            }
        }

        let frame = match conn.generate_id() {
            Ok(id) => id,
            Err(_) => return,
        };
        if conn
            .create_window(
                self.depth,
                frame,
                self.root,
                fx as i16,
                fy as i16,
                fw as u16,
                fh as u16,
                0,
                WindowClass::INPUT_OUTPUT,
                self.visual,
                &CreateWindowAux::new()
                    .background_pixel(self.accent.bg_header)
                    .bit_gravity(Gravity::NORTH_WEST)
                    .event_mask(
                        EventMask::SUBSTRUCTURE_REDIRECT
                            | EventMask::SUBSTRUCTURE_NOTIFY
                            | EventMask::EXPOSURE
                            | EventMask::BUTTON_PRESS
                            | EventMask::BUTTON_RELEASE
                            | EventMask::POINTER_MOTION
                            | EventMask::LEAVE_WINDOW
                            | EventMask::ENTER_WINDOW,
                    ),
            )
            .is_err()
        {
            return;
        }

        if !is_internal_settings {
            let _ = conn.change_save_set(SetMode::INSERT, client);
            let _ = conn.change_window_attributes(
                client,
                &ChangeWindowAttributesAux::new()
                    .event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY),
            );
        }

        // Check if already mapped (e.g., adopted or reparenting emits synthetic UnmapNotify)
        let was_mapped = conn
                .get_window_attributes(client)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|a| a.map_state != MapState::UNMAPPED)
                .unwrap_or(false);
        let ignore_unmap = if was_mapped { 1 } else { 0 };

        if !conn.reparent_window(client, frame, border as i16, top_pad as i16)
            .is_ok_and(|cookie| cookie.check().is_ok())
        {
            // A short-lived splash or dialog can disappear during the property queries.
            if !is_internal_settings {
                self.release_client(conn, client);
            }
            let _ = conn.destroy_window(frame);
            return;
        }
        let _ = conn.configure_window(
            client,
            &ConfigureWindowAux::new()
                .x(border)
                .y(top_pad)
                .width(cw as u32)
                .height(ch as u32)
                .border_width(0),
        );

        self.publish_extents(conn, client, border, top_pad);
        self.set_client_wm_state(conn, client, 1);

        let icon_name = if is_internal_settings {
            "__rustx_settings__".to_string()
        } else {
            wm_class
                .clone()
                .or_else(|| wm_instance.clone())
                .unwrap_or_default()
        };

        let managed = ManagedClient {
            client,
            frame,
            x: fx,
            y: fy,
            w: fw,
            h: fh,
            saved_geom: None,
            decorated,
            title,
            maximized: false,
            snapped: SnapZone::None,
            fullscreen: false,
            minimized: false,
            hidden: false,
            hover_btn: 0,
            btn_hover_t: [0.0; 3],
            btn_press_t: [0.0; 3],
            btn_hover_spring: [Spring::with_preset(0.0, PRESS); 3],
            btn_press_spring: [Spring::with_preset(0.0, PRESS); 3],
            ignore_unmap,
            is_internal_settings,
            app_id,
            local_pid: self.query_client_pid(conn, client),
            wm_class,
            wm_instance,
            icon_name,
            workspace,
            last_cursor: self.cursors.default,
            expose_flags: 0,
        };
        self.clients.push(managed);
        self.meta_dirty = true;
        let new_idx = self.clients.len() - 1;
        self.apply_client_shape(conn, new_idx);
        self.publish_workspace(conn, new_idx);
        if !is_internal_settings {
            self.mapping_order.push(client);
            if states.contains(&self.atoms.net_wm_state_max_h) || states.contains(&self.atoms.net_wm_state_max_v) {
                self.apply_snap(conn, fonts, new_idx, SnapZone::Maximize);
            }
            if states.contains(&self.atoms.net_wm_state_fullscreen) {
                self.set_fullscreen(conn, fonts, new_idx, true);
            }
        }
        self.sync_net_wm_state(conn, new_idx);

        if workspace == self.current_workspace {
            let _ = conn.map_window(frame);
        } else {
            self.update_grab_for_client(conn, client, true);
        }
        let _ = conn.map_window(client);
        self.focus_client(conn, fonts, client);
        self.send_configure_notify(conn, self.clients.len() - 1);
        self.update_client_list(conn);
        let _ = conn.flush();
    }

    fn update_grab_for_client(&self, conn: &RustConnection, client: Window, grab_click: bool) {
        if grab_click {
            let _ = conn.grab_button(
                true,
                client,
                EventMask::BUTTON_PRESS,
                GrabMode::SYNC,
                GrabMode::ASYNC,
                x11rb::NONE,
                x11rb::NONE,
                ButtonIndex::M1,
                ModMask::ANY,
            );
        } else {
            let _ = conn.ungrab_button(ButtonIndex::M1, client, ModMask::ANY);
        }
    }

    fn set_client_wm_state(&self, conn: &RustConnection, client: Window, state: u32) {
        let _ = conn.change_property32(
            PropMode::REPLACE,
            client,
            self.atoms.wm_state,
            self.atoms.wm_state,
            &[state, 0],
        );
    }

    fn sync_net_wm_state(&self, conn: &RustConnection, idx: usize) {
        let c = &self.clients[idx];
        let mut states = Vec::new();
        if c.maximized {
            states.push(self.atoms.net_wm_state_max_h);
            states.push(self.atoms.net_wm_state_max_v);
        }
        if c.fullscreen {
            states.push(self.atoms.net_wm_state_fullscreen);
        }
        if c.minimized {
            states.push(self.atoms.net_wm_state_hidden);
        }
        let _ = conn.change_property32(
            PropMode::REPLACE,
            c.client,
            self.atoms.net_wm_state,
            AtomEnum::ATOM,
            &states,
        );
    }

    fn send_configure_notify(&self, conn: &RustConnection, idx: usize) {
        let c = &self.clients[idx];
        let (bx, by, cw, ch) = self.client_rect(c);
        let ev = ConfigureNotifyEvent {
            response_type: CONFIGURE_NOTIFY_EVENT,
            sequence: 0,
            event: c.client,
            window: c.client,
            above_sibling: x11rb::NONE,
            x: (c.x + bx).clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            y: (c.y + by).clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            width: cw.clamp(0, u16::MAX as i32) as u16,
            height: ch.clamp(0, u16::MAX as i32) as u16,
            border_width: 0,
            override_redirect: false,
        };
        let _ = conn.send_event(false, c.client, EventMask::STRUCTURE_NOTIFY, ev);
    }

    fn update_client_list(&self, conn: &RustConnection) {
        let _ = conn.change_property32(
            PropMode::REPLACE,
            self.root,
            self.atoms.net_client_list,
            AtomEnum::WINDOW,
            &self.mapping_order,
        );
    }

    pub fn restore_input_focus(&self, conn: &RustConnection) {
        if let Some(client) = self.active {
            let _ = self.input.request(conn, client, x11rb::CURRENT_TIME);
        }
    }

    pub fn focus_client(&mut self, conn: &RustConnection, fonts: &mut FontCache, client: Window) {
        let Some(pos) = self.clients.iter().position(|c| c.client == client) else {
            return;
        };
        let target = &self.clients[pos];
        if target.hidden || target.minimized || target.workspace != self.current_workspace {
            return;
        }

        // Re-enable click-to-focus grab on previously active window
        if let Some(prev) = self.active {
            if prev != client {
                self.update_grab_for_client(conn, prev, true);
            }
        }
        self.update_grab_for_client(conn, client, false);

        // Move client to top of stacking order
        let moved = self.clients.remove(pos);
        self.clients.push(moved);
        let new_idx = self.clients.len() - 1;
        let frame = self.clients[new_idx].frame;
        let is_fs = self.clients[new_idx].fullscreen;

        let prev_active = self.active;
        self.active = Some(client);
        self.meta_dirty = true;

        let _ = conn.configure_window(frame, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
        if !is_fs {
            self.raise_shell_overlays(conn);
        }

        self.restore_input_focus(conn);
        let _ = conn.change_property32(
            PropMode::REPLACE,
            self.root,
            self.atoms.net_active_window,
            AtomEnum::WINDOW,
            &[client],
        );

        // Redraw previously active frame (now inactive) and newly active frame
        if let Some(prev) = prev_active {
            if prev != client {
                if let Some(pidx) = self.clients.iter().position(|c| c.client == prev) {
                    self.draw_frame(conn, fonts, pidx);
                }
            }
        }
        self.draw_frame(conn, fonts, new_idx);
        let _ = conn.flush();
    }

    fn raise_shell_overlays(&self, conn: &RustConnection) {
        if self.clients.iter().any(|c| Some(c.client) == self.active && c.fullscreen) {
            return;
        }
        for &w in &self.shell_wins {
            let _ = conn.configure_window(w, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
        }
    }

    fn focus_top_remaining(&mut self, conn: &RustConnection, fonts: &mut FontCache) {
        if let Some(pos) = self
            .clients
            .iter()
            .rposition(|c| c.workspace == self.current_workspace && !c.minimized && !c.hidden)
        {
            let client = self.clients[pos].client;
            self.focus_client(conn, fonts, client);
        } else {
            if let Some(prev) = self.active {
                self.update_grab_for_client(conn, prev, true);
            }
            self.active = None;
            self.meta_dirty = true;
            let _ = conn.set_input_focus(InputFocus::POINTER_ROOT, self.root, x11rb::CURRENT_TIME);
            let _ = conn.change_property32(
                PropMode::REPLACE,
                self.root,
                self.atoms.net_active_window,
                AtomEnum::WINDOW,
                &[0],
            );
        }
    }

    pub fn draw_frame(&mut self, conn: &RustConnection, fonts: &mut FontCache, idx: usize) {
        self.draw_frame_region(conn, fonts, idx, true, true);
    }

    fn draw_frame_region(
        &mut self,
        conn: &RustConnection,
        fonts: &mut FontCache,
        idx: usize,
        draw_title: bool,
        draw_bottom: bool,
    ) {
        let s = |v: i32| scale_i32(v, self.scale);
        let (frame, client, cw, ch, decorated, maximized, snapped, border_i32, _hover_btn, btn_hover_t, btn_press_t, is_internal_settings, title_disp, icon_name) = {
            let c = &self.clients[idx];
            if c.fullscreen || c.w <= 0 || c.h <= 0 {
                return;
            }
            let b = self.client_border(c);
            let is_active = self.active == Some(c.client);
            let max_title_w = (c.w - s(134)).max(0);
            let title_disp = truncate_text_w(fonts, &c.title, 13.0 * self.scale, max_title_w, is_active);
            (
                c.frame,
                c.client,
                c.w,
                c.h,
                c.decorated,
                c.maximized,
                c.snapped,
                b,
                c.hover_btn,
                c.btn_hover_t,
                c.btn_press_t,
                c.is_internal_settings,
                title_disp,
                c.icon_name.clone(),
            )
        };
        let is_active = self.active == Some(client);
        let rounded = decorated && !maximized && snapped == SnapZone::None;
        let win_r = if rounded {
            scale_i32(WIN_RADIUS, self.scale).clamp(2, (ch / 3).max(2))
        } else {
            0
        };
        let is_light = self.accent.is_light();
        let border_col = if is_light {
            th::state_layer(self.accent.bg_base, 0x000000, 14)
        } else {
            th::state_layer(self.accent.bg_base, 0xFFFFFF, 9)
        };
        let title_bg = match (is_active, is_light) {
            (true, false) => if is_internal_settings { 0x222226 } else { 0x242428 },
            (false, false) => 0x1E1E22,
            (true, true) => th::adwaita::light::HEADERBAR_BG_COLOR,
            (false, true) => th::adwaita::light::HEADERBAR_BACKDROP_COLOR,
        };
        let bg_col = if is_active {
            if is_light { self.accent.bg_base } else { 0x222226 }
        } else {
            title_bg
        };
        let title_hairline = if is_light {
            th::state_layer(title_bg, 0x000000, 10)
        } else {
            th::state_layer(title_bg, 0xFFFFFF, 7)
        };

        // Clean 1px Libadwaita hairline border around sides, bottom, and top (cavity fill if HiDPI b >= 2).
        let b = border_i32 as u16;
        let w = cw as u16;
        let th = self.title_h;
        let side_top = if decorated && !draw_title { th.min(ch) } else { 0 };
        let side_bot = if decorated && rounded && win_r > 0 && !draw_bottom {
            (ch - win_r).max(side_top)
        } else {
            ch
        };
        let side_h = (side_bot - side_top).max(0) as u16;
        let draw_bot_edge = !decorated || !(rounded && win_r > 0) || draw_bottom;
        let draw_top_edge = !decorated || draw_title;

        if border_i32 >= 2 {
            let _ = conn.change_gc(self.gc, &ChangeGCAux::new().foreground(bg_col));
            let mut cavity = Vec::with_capacity(3);
            if side_h > 0 {
                cavity.push(Rectangle { x: 0, y: side_top as i16, width: b, height: side_h });
                cavity.push(Rectangle { x: (cw - border_i32) as i16, y: side_top as i16, width: b, height: side_h });
            }
            if draw_bot_edge {
                cavity.push(Rectangle { x: 0, y: (ch - border_i32) as i16, width: w, height: b });
            }
            if !cavity.is_empty() {
                let _ = conn.poly_fill_rectangle(frame, self.gc, &cavity);
            }
        }

        let _ = conn.change_gc(self.gc, &ChangeGCAux::new().foreground(border_col));
        let mut outer = Vec::with_capacity(4);
        if side_h > 0 {
            outer.push(Rectangle { x: 0, y: side_top as i16, width: 1, height: side_h });
            outer.push(Rectangle { x: (cw - 1).max(0) as i16, y: side_top as i16, width: 1, height: side_h });
        }
        if draw_bot_edge {
            outer.push(Rectangle { x: 0, y: (ch - 1).max(0) as i16, width: w, height: 1 });
        }
        if draw_top_edge {
            outer.push(Rectangle { x: 0, y: 0, width: w, height: 1 });
        }
        if !outer.is_empty() {
            let _ = conn.poly_fill_rectangle(frame, self.gc, &outer);
        }

        if !decorated {
            let _ = conn.flush();
            return;
        }

        // Reuse persistent titlebar buffer with optional rounded top mask & 1px hairline border
        let gc = self.gc;
        let depth = self.depth;
        if draw_bottom && rounded && win_r > 0 && ch > th + win_r && cw > 6 {
            let bot = &mut self.bot_canvas;
            bot.resize(cw as u32, win_r as u32);
            bot.clear(bg_col);
            bot.stroke_rounded_rect(0, -win_r, cw, win_r * 2, win_r, border_col, 255);
            bot.put_to_x11_at(conn, frame, gc, depth, 0, (ch - win_r) as i16);
        }

        if !draw_title {
            let _ = conn.flush();
            return;
        }

        let tw = fonts.measure_text_w(&title_disp, 13.0 * self.scale, is_active);
        let accent_text = self.accent.text_primary;
        let accent_muted = self.accent.text_muted;
        let accent_sub = self.accent.text_secondary;
        let sidebar_hdr_w = scale_i32(crate::settings::SIDEBAR_W, self.scale).min(cw);
        let sidebar_hdr_bg = if is_light {
            self.accent.bg_sidebar
        } else if is_active {
            0x2E2E32
        } else {
            0x26262A
        };
        let seam_col = if is_light {
            th::state_layer(sidebar_hdr_bg, 0x000000, 12)
        } else {
            0x18181B
        };
        let tb = &mut self.tb_canvas;
        tb.resize(cw as u32, th as u32);
        if rounded && win_r > 0 && cw > 6 {
            tb.clear(border_col);
            tb.fill_rounded_rect(
                1,
                1,
                cw - 2,
                th + win_r + 2,
                (win_r - 1).max(1),
                title_bg,
                255,
            );
            if is_internal_settings && sidebar_hdr_w > 4 {
                tb.fill_rounded_rect(
                    1,
                    1,
                    sidebar_hdr_w - 1,
                    th + win_r + 2,
                    (win_r - 1).max(1),
                    sidebar_hdr_bg,
                    255,
                );
                // Square off the right edge of the sidebar header slice where it meets the content pane
                tb.fill_rect((sidebar_hdr_w - win_r).max(1), 1, win_r.min(sidebar_hdr_w), th - 1, sidebar_hdr_bg, 255);
                tb.fill_rect(sidebar_hdr_w - 1, 1, 1, th - 1, seam_col, 255);
            }
            tb.stroke_rounded_rect(0, 0, cw, th + win_r + 4, win_r, border_col, 255);
            if !is_internal_settings {
                tb.fill_rect(1, th - 1, (cw - 2).max(0), 1, title_hairline, 255);
            }
        } else {
            // Use fill_rect (never fill_rounded_rect with radius 0, which gfx.rs clamps to >= 1).
            tb.fill_rect(0, 0, cw, th, title_bg, 255);
            if is_internal_settings && sidebar_hdr_w > 4 {
                tb.fill_rect(0, 0, sidebar_hdr_w, th, sidebar_hdr_bg, 255);
                tb.fill_rect(sidebar_hdr_w - 1, 0, 1, th, seam_col, 255);
            }
            tb.fill_rect(0, 0, cw, 1, border_col, 255);
            tb.fill_rect(0, 0, 1, th, border_col, 255);
            tb.fill_rect((cw - 1).max(0), 0, 1, th, border_col, 255);
            if !is_internal_settings {
                tb.fill_rect(1, th - 1, (cw - 2).max(0), 1, title_hairline, 255);
            }
        }

        let cy = th / 2;
        if is_internal_settings && sidebar_hdr_w > s(120) {
            // Ref 1 & 2 integrated sidebar headerbar: Search icon left, bold "Settings" center, Menu icon right
            let hdr_fg = if is_active { accent_text } else { accent_muted };
            let lbl = "Settings";
            let lw = fonts.measure_text_w(lbl, 13.5 * self.scale, true);
            let lx = (sidebar_hdr_w - lw) / 2;
            tb.draw_text_w(fonts, lbl, lx, s(25), 13.5 * self.scale, hdr_fg, true);
            let mut sc = ScaledCanvas::new(tb, self.scale);
            let log_sb = (sidebar_hdr_w as f32 / self.scale).round() as i32;
            let log_cy = (cy as f32 / self.scale).round() as i32;
            draw_symbol(&mut sc, Symbol::Search, 20, log_cy, 15, hdr_fg);
            draw_symbol(&mut sc, Symbol::Menu, log_sb - 20, log_cy, 15, hdr_fg);
        } else {
            let ico_px = scale_u32(18, self.scale);
            let ico_key = if icon_name.is_empty() {
                "application-x-executable"
            } else {
                icon_name.as_str()
            };
            if let Some(ico) = self.icons.get(ico_key, ico_px) {
                let ix = s(14);
                let iy = (th - ico.height as i32) / 2;
                self.tb_canvas.blit_rgba(ix, iy, ico.width, ico.height, &ico.data);
            } else {
                self.tb_canvas.fill_circle(
                    s(18),
                    cy,
                    3.0 * self.scale,
                    if is_active { accent_sub } else { self.accent.border_strong },
                    255,
                );
            }

            let tb = &mut self.tb_canvas;
            if !title_disp.is_empty() && cw > s(134) {
                let max_right = (cw - s(96) - tw).max(s(38));
                let tx = ((cw - tw) / 2).clamp(s(38), max_right);
                let title_col = if is_active { accent_text } else { accent_muted };
                tb.draw_text_w(fonts, &title_disp, tx, s(24), 13.0 * self.scale, title_col, is_active);
            }
        }

        let tb = &mut self.tb_canvas;
        // GNOME 47/48 flat circular #343438 24px window controls: Minimize (1), Maximize/Restore (2), Close (3)
        // Always visible monochrome circles — NO colored close button (Refs 1, 2, 3, 4).
        let t = self.scale.round().max(1.0) as i32;
        let r_btn = 12.0 * self.scale;
        let close_cx = cw - s(22);
        let max_cx = cw - s(52);
        let min_cx = cw - s(82);

        let h_min = btn_hover_t[0].clamp(0.0, 1.25);
        let h_max = btn_hover_t[1].clamp(0.0, 1.25);
        let h_close = btn_hover_t[2].clamp(0.0, 1.25);
        let p_min = btn_press_t[0].clamp(0.0, 1.25);
        let p_max = btn_press_t[1].clamp(0.0, 1.25);
        let p_close = btn_press_t[2].clamp(0.0, 1.25);

        let btn_rest = if is_light {
            th::state_layer(title_bg, 0x000000, 7)
        } else if is_active {
            0x343438
        } else {
            0x2B2B2F
        };
        let btn_hov_col = if is_light {
            th::state_layer(title_bg, 0x000000, 14)
        } else {
            0x444448
        };
        let idle_fg = if is_active { accent_text } else { accent_muted };
        let min_fg = idle_fg;
        let max_fg = if is_internal_settings {
            if is_light { th::state_layer(title_bg, 0x000000, 22) } else { 0x626266 }
        } else {
            idle_fg
        };
        let close_fg = idle_fg;

        // Minimize button
        {
            let bg = if h_min > 0.01 {
                th::state_layer(btn_rest, btn_hov_col, (h_min * 100.0).round().clamp(0.0, 100.0) as u32)
            } else {
                btn_rest
            };
            let r = (r_btn * (1.0 - 0.07 * p_min)).max(2.0);
            tb.fill_circle(min_cx, cy, r, bg, 255);
            let mut sc = ScaledCanvas::new(tb, self.scale);
            draw_symbol(&mut sc, Symbol::Minus, (min_cx as f32 / self.scale).round() as i32, (cy as f32 / self.scale).round() as i32, 11, min_fg);
        }

        // Maximize / Restore button (disabled muted glyph for fixed-size Settings)
        {
            let bg = if h_max > 0.01 && !is_internal_settings {
                th::state_layer(btn_rest, btn_hov_col, (h_max * 100.0).round().clamp(0.0, 100.0) as u32)
            } else {
                btn_rest
            };
            let r = if is_internal_settings {
                r_btn
            } else {
                (r_btn * (1.0 - 0.07 * p_max)).max(2.0)
            };
            tb.fill_circle(max_cx, cy, r, bg, 255);
        }
        if maximized {
            let o = s(2).max(2);
            let bx_s = s(7).max(5);
            let total = bx_s + o;
            let left = max_cx - total / 2;
            let top = cy - total / 2;
            tb.fill_rect(left + o, top, bx_s, t, max_fg, 255);
            tb.fill_rect(left + o + bx_s - t, top, t, bx_s, max_fg, 255);
            tb.fill_rect(left, top + o, bx_s, t, max_fg, 255);
            tb.fill_rect(left, top + o + bx_s - t, bx_s, t, max_fg, 255);
            tb.fill_rect(left, top + o, t, bx_s, max_fg, 255);
            tb.fill_rect(left + bx_s - t, top + o, t, bx_s, max_fg, 255);
        } else {
            let full = s(8).max(6);
            let x0 = max_cx - full / 2;
            let y0 = cy - full / 2;
            tb.fill_rect(x0, y0, full, t, max_fg, 255);
            tb.fill_rect(x0, y0 + full - t, full, t, max_fg, 255);
            tb.fill_rect(x0, y0, t, full, max_fg, 255);
            tb.fill_rect(x0 + full - t, y0, t, full, max_fg, 255);
        }

        // Close button (monochrome #343438 circle, NO red fill/tint per Refs 1–4)
        {
            let bg = if h_close > 0.01 {
                th::state_layer(btn_rest, btn_hov_col, (h_close * 100.0).round().clamp(0.0, 100.0) as u32)
            } else {
                btn_rest
            };
            let r = (r_btn * (1.0 - 0.07 * p_close)).max(2.0);
            tb.fill_circle(close_cx, cy, r, bg, 255);
            let mut sc = ScaledCanvas::new(tb, self.scale);
            draw_symbol(&mut sc, Symbol::Close, (close_cx as f32 / self.scale).round() as i32, (cy as f32 / self.scale).round() as i32, 11, close_fg);
        }

        tb.put_to_x11(conn, frame, gc, depth);
    }

    fn frame_hit(&self, c: &ManagedClient, fx: i32, fy: i32) -> FrameHit {
        if c.fullscreen {
            return FrameHit::ClientArea;
        }
        let w = c.w;
        let h = c.h;
        let b = self.client_border(c);
        let cg = scale_i32(CORNER_GRAB, self.scale).max(b + 4);

        if !c.is_internal_settings {
            let left_c = fx < cg;
            let right_c = fx >= w - cg;
            let top_c = fy < cg;
            let bot_c = fy >= h - cg;

            if fx < b && top_c || fy < b && left_c {
                return FrameHit::Resize(ResizeEdge::TopLeft);
            }
            if fx >= w - b && top_c || fy < b && right_c {
                return FrameHit::Resize(ResizeEdge::TopRight);
            }
            if fx < b && bot_c || fy >= h - b && left_c {
                return FrameHit::Resize(ResizeEdge::BottomLeft);
            }
            if fx >= w - b && bot_c || fy >= h - b && right_c {
                return FrameHit::Resize(ResizeEdge::BottomRight);
            }
            if fx < b {
                return FrameHit::Resize(ResizeEdge::Left);
            }
            if fx >= w - b {
                return FrameHit::Resize(ResizeEdge::Right);
            }
            if fy < b {
                return FrameHit::Resize(ResizeEdge::Top);
            }
            if fy >= h - b {
                return FrameHit::Resize(ResizeEdge::Bottom);
            }
        }

        if c.decorated && fy < self.title_h {
            let half = scale_i32(13, self.scale);
            let close_cx = w - scale_i32(22, self.scale);
            if (close_cx - half..=close_cx + half).contains(&fx) {
                return FrameHit::BtnClose;
            }
            if !c.is_internal_settings {
                let max_cx = w - scale_i32(52, self.scale);
                if (max_cx - half..=max_cx + half).contains(&fx) {
                    return FrameHit::BtnMax;
                }
            }
            let min_cx = w - scale_i32(82, self.scale);
            if (min_cx - half..=min_cx + half).contains(&fx) {
                return FrameHit::BtnMin;
            }
            return FrameHit::Titlebar;
        }

        FrameHit::ClientArea
    }

    fn cursor_for_hit(&self, hit: FrameHit) -> Cursor {
        match hit {
            FrameHit::BtnMin | FrameHit::BtnMax | FrameHit::BtnClose => self.cursors.pointer,
            FrameHit::Resize(ResizeEdge::Left | ResizeEdge::Right) => self.cursors.ew,
            FrameHit::Resize(ResizeEdge::Top | ResizeEdge::Bottom) => self.cursors.ns,
            FrameHit::Resize(ResizeEdge::TopLeft | ResizeEdge::BottomRight) => self.cursors.nwse,
            FrameHit::Resize(ResizeEdge::TopRight | ResizeEdge::BottomLeft) => self.cursors.nesw,
            FrameHit::Titlebar | FrameHit::ClientArea => self.cursors.default,
        }
    }

    fn set_geometry(&mut self, conn: &RustConnection, fonts: &mut FontCache, idx: usize, x: i32, y: i32, w: i32, h: i32) {
        let w = w.clamp(1, self.sw.max(1));
        let h = h.clamp(1, self.sh.max(1));
        {
            let c = &mut self.clients[idx];
            c.x = x;
            c.y = y;
            c.w = w;
            c.h = h;
        }
        let frame = self.clients[idx].frame;
        let client = self.clients[idx].client;
        let (bx, by, cw, ch) = self.client_rect(&self.clients[idx]);

        let _ = conn.configure_window(
            frame,
            &ConfigureWindowAux::new().x(x).y(y).width(w as u32).height(h as u32),
        );
        self.apply_client_shape(conn, idx);
        let _ = conn.configure_window(
            client,
            &ConfigureWindowAux::new().x(bx).y(by).width(cw as u32).height(ch as u32),
        );
        self.send_configure_notify(conn, idx);
        self.draw_frame(conn, fonts, idx);
        let _ = conn.flush();
    }

    fn snap_bounds(&self, zone: SnapZone) -> Option<(i32, i32, i32, i32)> {
        self.workarea().snap(zone)
    }

    pub fn apply_snap(&mut self, conn: &RustConnection, fonts: &mut FontCache, idx: usize, zone: SnapZone) {
        let Some((nx, ny, nw, nh)) = self.snap_bounds(zone) else {
            return;
        };
        if self.clients[idx].saved_geom.is_none() {
            let c = &self.clients[idx];
            self.clients[idx].saved_geom = Some((c.x, c.y, c.w, c.h));
        }
        self.clients[idx].maximized = zone == SnapZone::Maximize;
        self.clients[idx].snapped = zone;
        self.sync_net_wm_state(conn, idx);
        if !self.clients[idx].fullscreen {
            self.set_geometry(conn, fonts, idx, nx, ny, nw, nh);
        }
    }

    pub fn apply_snap_by_win(&mut self, conn: &RustConnection, fonts: &mut FontCache, client: Window, zone: SnapZone) {
        if let Some(idx) = self.clients.iter().position(|c| c.client == client) {
            if zone == SnapZone::None {
                self.unmaximize(conn, fonts, idx);
            } else {
                self.apply_snap(conn, fonts, idx, zone);
            }
        }
    }

    fn toggle_maximize(&mut self, conn: &RustConnection, fonts: &mut FontCache, idx: usize) {
        if self.clients[idx].maximized {
            self.unmaximize(conn, fonts, idx);
        } else {
            self.apply_snap(conn, fonts, idx, SnapZone::Maximize);
        }
    }

    fn unmaximize(&mut self, conn: &RustConnection, fonts: &mut FontCache, idx: usize) {
        self.clients[idx].maximized = false;
        self.clients[idx].snapped = SnapZone::None;
        self.sync_net_wm_state(conn, idx);
        if self.clients[idx].fullscreen {
            return;
        }
        if let Some(saved) = self.clients[idx].saved_geom.take() {
            let (x, y, w, h) = self.workarea().fit(saved);
            self.set_geometry(conn, fonts, idx, x, y, w, h);
        }
    }

    fn query_client_pid(&self, conn: &RustConnection, client: Window) -> Option<u32> {
        if !self.has_client_ids || self.atoms.net_wm_pid == 0 {
            return None;
        }
        // _NET_WM_PID is supplied by the client. Only reclaim memory when the
        // local X server independently confirms the owner of this resource.
        let prop = conn
            .get_property(false, client, self.atoms.net_wm_pid, AtomEnum::CARDINAL, 0, 1)
            .ok()?
            .reply()
            .ok()?;
        let pid = prop.value32()?.next()?;
        if pid <= 1 || pid > i32::MAX as u32 || pid == std::process::id() {
            return None;
        }
        let mask = ClientIdMask::LOCAL_CLIENT_PID;
        let reply = conn.res_query_client_ids(&[ClientIdSpec { client, mask }]).ok()?.reply().ok()?;
        reply.ids.iter().any(|id| id.spec.mask == mask && id.value == [pid]).then_some(pid)
    }

    fn reclaim_background(&self, mut pids: Vec<u32>) {
        pids.sort_unstable();
        pids.dedup();
        pids.retain(|pid| !self.clients.iter().any(|c| {
            c.local_pid == Some(*pid) && c.workspace == self.current_workspace && !c.hidden && !c.minimized
        }));
        rustx_common::cram::spawn_reclaim_pids(pids);
    }

    fn minimize_client(&mut self, conn: &RustConnection, fonts: &mut FontCache, idx: usize) {
        if self.clients[idx].minimized || self.clients[idx].hidden {
            return;
        }
        self.cancel_client_drag(conn, self.clients[idx].client);
        let c = &mut self.clients[idx];
        c.minimized = true;
        c.ignore_unmap += 1;
        self.meta_dirty = true;
        let frame = c.frame;
        let client = c.client;
        let _ = conn.unmap_window(frame);
        let _ = conn.unmap_window(client);
        self.set_client_wm_state(conn, client, 3); // IconicState
        self.sync_net_wm_state(conn, idx);
        if self.active == Some(client) {
            self.focus_top_remaining(conn, fonts);
        }
        let _ = conn.flush();
        if let Some(pid) = self.clients[idx].local_pid {
            self.reclaim_background(vec![pid]);
        }
    }

    fn set_fullscreen(&mut self, conn: &RustConnection, fonts: &mut FontCache, idx: usize, fs: bool) {
        if self.clients[idx].fullscreen == fs {
            return;
        }
        self.cancel_client_drag(conn, self.clients[idx].client);
        self.clients[idx].fullscreen = fs;
        let c = &self.clients[idx];
        self.publish_extents(conn, c.client, self.client_border(c), self.client_top_pad(c));
        self.sync_net_wm_state(conn, idx);
        if fs {
            if self.clients[idx].saved_geom.is_none() {
                let c = &self.clients[idx];
                self.clients[idx].saved_geom = Some((c.x, c.y, c.w, c.h));
            }
            let sw = self.sw;
            let sh = self.sh;
            self.set_geometry(conn, fonts, idx, 0, 0, sw, sh);
            let frame = self.clients[idx].frame;
            if self.active == Some(self.clients[idx].client) {
                let _ = conn.configure_window(frame, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
            }
        } else {
            // Fullscreen overlays a snap. Keep the normal restore rectangle until unsnap.
            if let Some((x, y, w, h)) = self.snap_bounds(self.clients[idx].snapped) {
                self.set_geometry(conn, fonts, idx, x, y, w, h);
            } else {
                self.unmaximize(conn, fonts, idx);
            }
            self.raise_shell_overlays(conn);
        }
        let _ = conn.flush();
    }

    fn close_client(&mut self, conn: &RustConnection, fonts: &mut FontCache, idx: usize) -> WmAction {
        if self.clients[idx].is_internal_settings {
            let win = self.clients[idx].client;
            self.hide_internal_window(conn, fonts, win);
            return WmAction::CloseInternalSettings;
        }

        let client = self.clients[idx].client;
        let supports_delete = conn
            .get_property(false, client, self.atoms.wm_protocols, AtomEnum::ATOM, 0, 16)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|mut v| v.any(|a| a == self.atoms.wm_delete_window)))
            .unwrap_or(false);

        if supports_delete {
            let ev = ClientMessageEvent::new(
                32,
                client,
                self.atoms.wm_protocols,
                [self.atoms.wm_delete_window, x11rb::CURRENT_TIME, 0, 0, 0],
            );
            let _ = conn.send_event(false, client, EventMask::NO_EVENT, ev);
        } else {
            let _ = conn.kill_client(client);
        }
        let _ = conn.flush();
        WmAction::None
    }

    fn release_client(&self, conn: &RustConnection, client: Window) {
        let _ = conn.change_window_attributes(client,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT));
        let _ = conn.change_save_set(SetMode::DELETE, client);
    }

    fn unframe_client(&mut self, conn: &RustConnection, fonts: &mut FontCache, client: Window, destroyed: bool) {
        let Some(pos) = self.clients.iter().position(|c| c.client == client) else {
            return;
        };
        let c = self.clients.remove(pos);
        self.meta_dirty = true;
        self.cancel_client_drag(conn, client);
        if !destroyed {
            self.update_grab_for_client(conn, c.client, false);
            let _ = conn.delete_property(client, self.atoms.wm_state);
            let _ = conn.delete_property(client, self.atoms.net_frame_extents);
            let _ = conn.delete_property(client, self.atoms.net_wm_desktop);
            let _ = conn.delete_property(client, self.atoms.net_wm_state);
            self.release_client(conn, client);
            let _ = conn.reparent_window(c.client, self.root, c.x as i16, c.y as i16);
        }
        let _ = conn.destroy_window(c.frame);
        self.mapping_order.retain(|&w| w != client);
        self.update_client_list(conn);
        if self.active == Some(client) {
            self.active = None;
            self.focus_top_remaining(conn, fonts);
        }
        let _ = conn.flush();
    }

    fn snap_zone_at(&self, x: i32, y: i32) -> SnapZone {
        let corner = scale_i32(48, self.scale);
        let top = y <= self.top_bar_h + corner;
        let bottom = y >= self.sh - self.dock_reserve_h - corner;
        if x <= corner && top {
            SnapZone::TopLeft
        } else if x >= self.sw - corner && top {
            SnapZone::TopRight
        } else if x <= corner && bottom {
            SnapZone::BottomLeft
        } else if x >= self.sw - corner && bottom {
            SnapZone::BottomRight
        } else if y <= self.top_bar_h + 6 {
            SnapZone::Maximize
        } else if x <= 10 {
            SnapZone::Left
        } else if x >= self.sw - 11 {
            SnapZone::Right
        } else {
            SnapZone::None
        }
    }

    fn configure_snap_bars(&self, conn: &RustConnection, x: i32, y: i32, w: i32, h: i32, map: bool) {
        let t = scale_i32(2, self.scale).max(2);
        let w = w.max(40);
        let h = h.max(40);
        let coords = [
            (x, y, w, t),                // Top
            (x, y + h - t, w, t),        // Bottom
            (x, y, t, h),                // Left
            (x + w - t, y, t, h),        // Right
        ];
        for (i, &(bx, by, bw, bh)) in coords.iter().enumerate() {
            let bar = self.snap_bars[i];
            let _ = conn.configure_window(
                bar,
                &ConfigureWindowAux::new()
                    .x(bx)
                    .y(by)
                    .width(bw.max(1) as u32)
                    .height(bh.max(1) as u32)
                    .stack_mode(StackMode::ABOVE),
            );
            if map {
                let _ = conn.map_window(bar);
            }
        }
    }

    fn show_snap_preview(
        &mut self,
        conn: &RustConnection,
        zone: SnapZone,
        origin: (i32, i32, i32, i32),
    ) {
        let Some((bx, by, bw, bh)) = self.snap_bounds(zone) else {
            self.hide_snap_preview(conn);
            return;
        };
        let (tx, ty, tw, th) = (bx + 6, by + 6, (bw - 12).max(40), (bh - 12).max(40));
        if !self.snap_visible {
            self.snap_from = (
                origin.0 as f32,
                origin.1 as f32,
                origin.2.max(40) as f32,
                origin.3.max(40) as f32,
            );
        } else {
            let (cx, cy, cw, ch) = lerp_snap_rect(self.snap_from, self.snap_to, self.snap_t_spring.value());
            self.snap_from = (cx as f32, cy as f32, cw as f32, ch as f32);
        }
        self.snap_to = (tx as f32, ty as f32, tw as f32, th as f32);
        if self.reduce_motion {
            self.snap_t_spring.snap(1.0);
        } else {
            self.snap_t_spring.snap(0.0);
            self.snap_t_spring.set_target(1.0);
        }
        let (cur_x, cur_y, cur_w, cur_h) = lerp_snap_rect(self.snap_from, self.snap_to, self.snap_t_spring.value());
        self.configure_snap_bars(conn, cur_x, cur_y, cur_w, cur_h, !self.snap_visible);
        self.snap_visible = true;
        self.raise_shell_overlays(conn);
        let _ = conn.flush();
    }

    fn hide_snap_preview(&mut self, conn: &RustConnection) {
        self.snap_t_spring.snap(1.0);
        if self.snap_visible {
            for &bar in &self.snap_bars {
                let _ = conn.unmap_window(bar);
            }
            self.snap_visible = false;
            let _ = conn.flush();
        }
    }

    pub fn has_active_animations(&self) -> bool {
        (self.snap_visible && self.snap_t_spring.is_active())
            || self.clients.iter().any(|c| {
                !c.minimized
                    && !c.hidden
                    && (c.btn_hover_spring.iter().any(|s| s.is_active())
                        || c.btn_press_spring.iter().any(|s| s.is_active()))
            })
    }

    pub fn step_animations(
        &mut self,
        conn: &RustConnection,
        fonts: &mut FontCache,
        dt: f32,
    ) -> bool {
        let dt = if dt.is_finite() { dt.clamp(0.0, MAX_DT_SECS) } else { 0.0 };
        let mut flushed = false;
        let mut any_active = false;
        if self.snap_visible && self.snap_t_spring.is_active() {
            let still = self.snap_t_spring.step_with_motion(dt, self.reduce_motion);
            let (x, y, w, h) = lerp_snap_rect(self.snap_from, self.snap_to, self.snap_t_spring.value());
            self.configure_snap_bars(conn, x, y, w, h, false);
            flushed = true;
            any_active |= still;
        }
        for idx in 0..self.clients.len() {
            if self.clients[idx].minimized || self.clients[idx].hidden {
                let c = &mut self.clients[idx];
                for b in 0..3 {
                    let target_h = if c.hover_btn == (b + 1) as u8 { 1.0 } else { 0.0 };
                    c.btn_hover_spring[b].snap(target_h);
                    c.btn_hover_t[b] = target_h;
                    c.btn_press_spring[b].snap(0.0);
                    c.btn_press_t[b] = 0.0;
                }
                continue;
            }
            let mut changed = false;
            let mut client_active = false;
            {
                let c = &mut self.clients[idx];
                for b in 0..3 {
                    if c.btn_hover_spring[b].is_active() {
                        let still = c.btn_hover_spring[b].step_with_motion(dt, self.reduce_motion);
                        let nh = c.btn_hover_spring[b].value();
                        if (nh - c.btn_hover_t[b]).abs() > 0.001 || !still {
                            c.btn_hover_t[b] = nh;
                            changed = true;
                        }
                        client_active |= still;
                    }
                    if c.btn_press_spring[b].is_active() {
                        let still = c.btn_press_spring[b].step_with_motion(dt, self.reduce_motion);
                        let np = c.btn_press_spring[b].value();
                        if (np - c.btn_press_t[b]).abs() > 0.001 || !still {
                            c.btn_press_t[b] = np;
                            changed = true;
                        }
                        client_active |= still;
                    }
                }
            }
            if changed {
                self.draw_frame_region(conn, fonts, idx, true, false);
                flushed = true;
            }
            any_active |= client_active;
        }
        if flushed {
            let _ = conn.flush();
        }
        any_active
    }

    fn cancel_client_drag(&mut self, conn: &RustConnection, client: Window) {
        if self.drag.as_ref().is_some_and(|d| d.client == client) {
            self.cancel_drag(conn);
        }
    }

    fn cancel_drag(&mut self, conn: &RustConnection) {
        if self.drag.take().is_some() {
            self.last_title_click = None;
            self.hide_snap_preview(conn);
            let _ = conn.ungrab_pointer(x11rb::CURRENT_TIME);
        }
    }

    fn start_drag(
        &mut self,
        conn: &RustConnection,
        idx: usize,
        kind: DragKind,
        rx: i32,
        ry: i32,
        time: u32,
    ) {
        let c = &self.clients[idx];
        if self.drag.is_some() || c.fullscreen || c.hidden || c.minimized || c.workspace != self.current_workspace {
            return;
        }
        let cursor = match kind {
            DragKind::Move => self.cursors.move_cur,
            DragKind::Resize(edge) => self.cursor_for_hit(FrameHit::Resize(edge)),
        };
        if !conn.grab_pointer(
            false,
            c.frame,
            EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
            x11rb::NONE,
            cursor,
            time,
        ).ok().and_then(|cookie| cookie.reply().ok()).is_some_and(|r| r.status == GrabStatus::SUCCESS) {
            return;
        }
        self.drag = Some(ActiveDrag {
            client: c.client,
            kind,
            start_rx: rx,
            start_ry: ry,
            orig_x: c.x,
            orig_y: c.y,
            orig_w: c.w,
            orig_h: c.h,
            armed_snap: SnapZone::None,
            snap_drag_started: false,
            unmaxed_on_drag: false,
            last_move_at: Instant::now() - Duration::from_millis(20),
            pending_pos: None,
            pending_geom: None,
        });
    }

    /// Process an X11 event for managed windows / WM grabs.
    /// Returns `(consumed_by_wm, action_for_shell)`.
    pub fn handle_event(
        &mut self,
        conn: &RustConnection,
        fonts: &mut FontCache,
        ev: &Event,
    ) -> (bool, WmAction) {
        match ev {
            Event::MapRequest(e) => {
                if self.clients.iter().any(|c| c.client == e.window && c.minimized) {
                    self.unminimize_and_focus(conn, fonts, e.window);
                } else {
                    self.frame_window(conn, fonts, e.window, false);
                }
                (true, WmAction::None)
            }
            Event::ConfigureRequest(e) => {
                if let Some(idx) = self.clients.iter().position(|c| c.client == e.window) {
                    let can_cfg = {
                        let c = &self.clients[idx];
                        !c.maximized && !c.fullscreen && c.snapped == SnapZone::None
                    };
                    if can_cfg {
                        let b = self.client_border(&self.clients[idx]);
                        let tp = self.client_top_pad(&self.clients[idx]);
                        let c = &self.clients[idx];
                        let mask = u16::from(e.value_mask);
                        let mut nx = c.x;
                        let mut ny = c.y;
                        let mut nw = c.w;
                        let mut nh = c.h;
                        if mask & u16::from(ConfigWindow::X) != 0 {
                            nx = e.x as i32;
                        }
                        if mask & u16::from(ConfigWindow::Y) != 0 {
                            ny = e.y as i32;
                        }
                        if mask & u16::from(ConfigWindow::WIDTH) != 0 {
                            nw = (e.width as i32 + b * 2).max(MIN_WIN_W);
                        }
                        if mask & u16::from(ConfigWindow::HEIGHT) != 0 {
                            nh = (e.height as i32 + tp + b).max(MIN_WIN_H);
                        }
                        let (nx, ny, nw, nh) = self.workarea().fit((nx, ny, nw, nh));
                        self.set_geometry(conn, fonts, idx, nx, ny, nw, nh);
                    } else {
                        self.send_configure_notify(conn, idx);
                    }
                } else {
                    let _ = conn.configure_window(e.window, &ConfigureWindowAux::from_configure_request(e));
                }
                let _ = conn.flush();
                (true, WmAction::None)
            }
            Event::UnmapNotify(e) => {
                if let Some(pos) = self.clients.iter().position(|c| c.client == e.window) {
                    if e.event != self.clients[pos].frame && e.event != self.root {
                        return (true, WmAction::None);
                    }
                    if self.clients[pos].ignore_unmap > 0 {
                        self.clients[pos].ignore_unmap -= 1;
                    } else if !self.clients[pos].is_internal_settings {
                        self.unframe_client(conn, fonts, e.window, false);
                    }
                    return (true, WmAction::None);
                }
                (false, WmAction::None)
            }
            Event::DestroyNotify(e) => {
                if self.clients.iter().any(|c| c.client == e.window) {
                    self.unframe_client(conn, fonts, e.window, true);
                    return (true, WmAction::None);
                }
                (false, WmAction::None)
            }
            Event::Expose(e) => {
                if let Some(idx) = self.clients.iter().position(|c| c.frame == e.window) {
                    let win_r = scale_i32(WIN_RADIUS, self.scale).max(self.border_w);
                    let ey0 = e.y as i32;
                    let ey1 = ey0 + e.height as i32;
                    let ch = self.clients[idx].h;
                    let mut flags = self.clients[idx].expose_flags | 1;
                    if ey0 < self.title_h {
                        flags |= 2;
                    }
                    if ey1 > ch - win_r {
                        flags |= 4;
                    }
                    self.clients[idx].expose_flags = flags;
                    if e.count == 0 {
                        self.clients[idx].expose_flags = 0;
                        self.draw_frame_region(conn, fonts, idx, (flags & 2) != 0, (flags & 4) != 0);
                    }
                    return (true, WmAction::None);
                }
                (false, WmAction::None)
            }
            Event::PropertyNotify(e) => {
                if e.window == self.wm_check_win {
                    let _ = self.input.property_changed(conn, e, self.active);
                    return (true, WmAction::None);
                }
                if let Some(idx) = self.clients.iter().position(|c| c.client == e.window) {
                    if e.atom == self.atoms.net_wm_name || e.atom == u32::from(AtomEnum::WM_NAME) {
                        self.clients[idx].title = self.read_window_title(conn, e.window);
                        self.meta_dirty = true;
                        self.draw_frame(conn, fonts, idx);
                        let _ = conn.flush();
                    } else if e.atom == u32::from(AtomEnum::WM_CLASS) && !self.clients[idx].is_internal_settings {
                        let (cls, inst) = self.read_window_class_pair(conn, e.window);
                        self.clients[idx].wm_class = cls.clone();
                        self.clients[idx].wm_instance = inst.clone();
                        self.meta_dirty = true;
                        if self.clients[idx].icon_name.is_empty() {
                            if let Some(ic) = cls.or(inst) {
                                self.clients[idx].icon_name = ic;
                                self.draw_frame(conn, fonts, idx);
                                let _ = conn.flush();
                            }
                        }
                    } else if e.atom == self.atoms.net_wm_pid {
                        self.clients[idx].local_pid = self.query_client_pid(conn, e.window);
                    }
                    return (true, WmAction::None);
                }
                (false, WmAction::None)
            }
            Event::ClientMessage(e) if e.format == 32 => {
                if e.type_ == self.atoms.net_current_desktop && e.window == self.root {
                    if let Ok(ws) = u8::try_from(e.data.as_data32()[0]) {
                        self.switch_workspace(conn, fonts, ws);
                    }
                    return (true, WmAction::None);
                }
                if e.type_ == self.atoms.net_request_frame_extents {
                    let (border, top) = if let Some(c) = self.clients.iter().find(|c| c.client == e.window) {
                        (self.client_border(c), self.client_top_pad(c))
                    } else if self.is_unmanaged_window_type(conn, e.window) {
                        (0, 0)
                    } else if self.wants_decorations(conn, e.window) {
                        (self.border_w, self.title_h)
                    } else {
                        (self.csd_border, self.csd_border)
                    };
                    self.publish_extents(conn, e.window, border, top);
                    return (true, WmAction::None);
                }
                if let Some(idx) = self.clients.iter().position(|c| c.client == e.window) {
                    if e.type_ == self.atoms.net_active_window {
                        self.unminimize_and_focus(conn, fonts, e.window);
                        return (true, WmAction::None);
                    } else if e.type_ == self.atoms.net_wm_desktop {
                        if let Ok(ws) = u8::try_from(e.data.as_data32()[0]) {
                            self.move_client_to_workspace(conn, fonts, e.window, ws);
                        }
                        return (true, WmAction::None);
                    } else if e.type_ == self.atoms.net_close_window {
                        let act = self.close_client(conn, fonts, idx);
                        return (true, act);
                    } else if e.type_ == self.atoms.net_wm_state {
                        let d = e.data.as_data32();
                        let action = d[0]; // 0=remove, 1=add, 2=toggle
                        if action > 2 || self.clients[idx].is_internal_settings {
                            return (true, WmAction::None);
                        }
                        let a1 = d[1];
                        let a2 = d[2];
                        let is_max = a1 == self.atoms.net_wm_state_max_h
                            || a1 == self.atoms.net_wm_state_max_v
                            || a2 == self.atoms.net_wm_state_max_h
                            || a2 == self.atoms.net_wm_state_max_v;
                        let is_fs = a1 == self.atoms.net_wm_state_fullscreen || a2 == self.atoms.net_wm_state_fullscreen;
                        if is_fs {
                            let target = match action {
                                0 => false,
                                1 => true,
                                _ => !self.clients[idx].fullscreen,
                            };
                            self.set_fullscreen(conn, fonts, idx, target);
                        }
                        if is_max {
                            match action {
                                0 => self.unmaximize(conn, fonts, idx),
                                1 => self.apply_snap(conn, fonts, idx, SnapZone::Maximize),
                                _ => self.toggle_maximize(conn, fonts, idx),
                            }
                        }
                        return (true, WmAction::None);
                    } else if e.type_ == self.atoms.net_wm_moveresize {
                        let d = e.data.as_data32();
                        let rx = (d[0] as i32).clamp(0, self.sw);
                        let ry = (d[1] as i32).clamp(0, self.sh);
                        let dir = d[2];
                        if dir == 11 {
                            // _NET_WM_MOVERESIZE_CANCEL
                            self.cancel_client_drag(conn, e.window);
                            return (true, WmAction::None);
                        }
                        let kind = match dir {
                            0 => Some(DragKind::Resize(ResizeEdge::TopLeft)),
                            1 => Some(DragKind::Resize(ResizeEdge::Top)),
                            2 => Some(DragKind::Resize(ResizeEdge::TopRight)),
                            3 => Some(DragKind::Resize(ResizeEdge::Right)),
                            4 => Some(DragKind::Resize(ResizeEdge::BottomRight)),
                            5 => Some(DragKind::Resize(ResizeEdge::Bottom)),
                            6 => Some(DragKind::Resize(ResizeEdge::BottomLeft)),
                            7 => Some(DragKind::Resize(ResizeEdge::Left)),
                            8 => Some(DragKind::Move),
                            _ => None,
                        };
                        if let Some(kind) = kind {
                            let client = self.clients[idx].client;
                            self.focus_client(conn, fonts, client);
                            if let Some(fidx) = self.clients.iter().position(|c| c.client == client) {
                                self.start_drag(conn, fidx, kind, rx, ry, x11rb::CURRENT_TIME);
                                let _ = conn.flush();
                            }
                        }
                        return (true, WmAction::None);
                    } else if e.type_ == self.atoms.wm_change_state {
                        let d = e.data.as_data32();
                        if d[0] == 3 {
                            // IconicState (minimize from CSD button)
                            self.minimize_client(conn, fonts, idx);
                        }
                        return (true, WmAction::None);
                    } else if e.type_ == self.atoms.net_moveresize_window {
                        let c = &self.clients[idx];
                        if c.fullscreen || c.snapped != SnapZone::None || c.is_internal_settings {
                            self.send_configure_notify(conn, idx);
                            return (true, WmAction::None);
                        }
                        let d = e.data.as_data32();
                        let flags = d[0];
                        let b = self.client_border(c);
                        let tp = self.client_top_pad(c);
                        let (nx, ny, nw, nh) = self.workarea().fit((
                            if flags & (1 << 8) != 0 { d[1] as i32 } else { c.x },
                            if flags & (1 << 9) != 0 { d[2] as i32 } else { c.y },
                            if flags & (1 << 10) != 0 { d[3].min(self.sw as u32) as i32 + b * 2 } else { c.w },
                            if flags & (1 << 11) != 0 { d[4].min(self.sh as u32) as i32 + tp + b } else { c.h },
                        ));
                        self.set_geometry(conn, fonts, idx, nx, ny, nw, nh);
                        return (true, WmAction::None);
                    }
                    return (true, WmAction::None);
                }
                (false, WmAction::None)
            }
            Event::ButtonPress(e) => {
                // Click on one of our managed frames
                if let Some(idx) = self.clients.iter().position(|c| c.frame == e.event) {
                    let client = self.clients[idx].client;
                    self.focus_client(conn, fonts, client);
                    let Some(idx) = self.clients.iter().position(|c| c.client == client) else {
                        return (true, WmAction::None);
                    };
                    let hit = self.frame_hit(&self.clients[idx], e.event_x as i32, e.event_y as i32);

                    if e.detail == 3 && hit == FrameHit::Titlebar && !self.clients[idx].is_internal_settings {
                        return (
                            true,
                            WmAction::OpenWindowMenu {
                                client,
                                root_x: e.root_x as i32,
                                root_y: e.root_y as i32,
                            },
                        );
                    }
                    if e.detail == 1 {
                        match hit {
                            FrameHit::BtnClose => {
                                if !self.reduce_motion {
                                    let c = &mut self.clients[idx];
                                    c.btn_press_spring[2].snap(1.0);
                                    c.btn_press_spring[2].set_target(0.0);
                                    c.btn_press_t[2] = 1.0;
                                }
                                let act = self.close_client(conn, fonts, idx);
                                return (true, act);
                            }
                            FrameHit::BtnMax => {
                                if !self.reduce_motion {
                                    let c = &mut self.clients[idx];
                                    c.btn_press_spring[1].snap(1.0);
                                    c.btn_press_spring[1].set_target(0.0);
                                    c.btn_press_t[1] = 1.0;
                                }
                                self.toggle_maximize(conn, fonts, idx);
                                return (true, WmAction::None);
                            }
                            FrameHit::BtnMin => {
                                if !self.reduce_motion {
                                    let c = &mut self.clients[idx];
                                    c.btn_press_spring[0].snap(1.0);
                                    c.btn_press_spring[0].set_target(0.0);
                                    c.btn_press_t[0] = 1.0;
                                }
                                self.minimize_client(conn, fonts, idx);
                                return (true, WmAction::None);
                            }
                            FrameHit::Titlebar => {
                                let is_internal = self.clients[idx].is_internal_settings;
                                let is_double = !is_internal
                                    && self
                                        .last_title_click
                                        .map(|(w, t)| w == client && t.elapsed() < Duration::from_millis(350))
                                        .unwrap_or(false);
                                if is_double {
                                    self.last_title_click = None;
                                    self.toggle_maximize(conn, fonts, idx);
                                } else {
                                    self.last_title_click = Some((client, Instant::now()));
                                    self.start_drag(
                                        conn,
                                        idx,
                                        DragKind::Move,
                                        e.root_x as i32,
                                        e.root_y as i32,
                                        e.time,
                                    );
                                }
                                return (true, WmAction::None);
                            }
                            FrameHit::Resize(edge) => {
                                self.start_drag(
                                    conn,
                                    idx,
                                    DragKind::Resize(edge),
                                    e.root_x as i32,
                                    e.root_y as i32,
                                    e.time,
                                );
                                return (true, WmAction::None);
                            }
                            FrameHit::ClientArea => {}
                        }
                    }
                    return (true, WmAction::None);
                }

                // Click on a managed client window (click-to-focus passthrough)
                if let Some(idx) = self.clients.iter().position(|c| c.client == e.event) {
                    let client = self.clients[idx].client;
                    let is_internal = self.clients[idx].is_internal_settings;
                    if is_internal && e.detail == 1 && self.last_btn1_time == Some((client, e.time)) {
                        return (true, WmAction::None);
                    }
                    let was_focused = self.active == Some(client);
                    self.focus_client(conn, fonts, client);

                    // Normal click-to-focus replay so app receives the click
                    if e.detail == 1 && !was_focused {
                        let _ = conn.allow_events(Allow::REPLAY_POINTER, e.time);
                        let _ = conn.flush();
                        if is_internal {
                            self.last_btn1_time = Some((client, e.time));
                        }
                    }
                    return (!is_internal, WmAction::None);
                }

                (false, WmAction::None)
            }
            Event::MotionNotify(e) => {
                if let Some(mut d) = self.drag.take() {
                    let rx = e.root_x as i32;
                    let ry = e.root_y as i32;
                    let dx = rx - d.start_rx;
                    let dy = ry - d.start_ry;

                    if let Some(idx) = self.clients.iter().position(|c| c.client == d.client) {
                        match d.kind {
                            DragKind::Move => {
                                d.snap_drag_started |= dx.abs() > 6 || dy.abs() > 6;
                                if !d.snap_drag_started && self.clients[idx].snapped != SnapZone::None {
                                    self.drag = Some(d);
                                    return (true, WmAction::None);
                                }
                                let area = self.workarea();
                                let grab_w = scale_i32(64, self.scale).max(1);
                                let grab_h = self.title_h.max(1);
                                // Smoothly unmaximize when dragging a maximized/snapped window
                                if !d.unmaxed_on_drag
                                    && (dx.abs() > 6 || dy.abs() > 6)
                                    && (self.clients[idx].maximized || self.clients[idx].snapped != SnapZone::None)
                                {
                                    let saved = self.clients[idx]
                                        .saved_geom
                                        .unwrap_or((d.orig_x, d.orig_y, (self.sw * 2) / 3, (self.sh * 2) / 3));
                                    let (_, _, sw_saved, sh_saved) = area.fit(saved);
                                    let ratio = ((rx - d.orig_x) as f32 / d.orig_w.max(1) as f32).clamp(0.1, 0.9);
                                    let (nx, ny) = clamp_drag_pos(
                                        (rx as f32 - sw_saved as f32 * ratio) as i32,
                                        ry - 16,
                                        sw_saved,
                                        area.width,
                                        area.top,
                                        area.height,
                                        grab_w,
                                        grab_h,
                                    );
                                    self.clients[idx].maximized = false;
                                    self.clients[idx].snapped = SnapZone::None;
                                    self.clients[idx].saved_geom = None;
                                    self.sync_net_wm_state(conn, idx);
                                    self.set_geometry(conn, fonts, idx, nx, ny, sw_saved, sh_saved);
                                    d.orig_x = nx;
                                    d.orig_y = ny;
                                    d.orig_w = sw_saved;
                                    d.orig_h = sh_saved;
                                    d.start_rx = rx;
                                    d.start_ry = ry;
                                    d.unmaxed_on_drag = true;
                                    d.pending_pos = None;
                                } else {
                                    let (nx, ny) = clamp_drag_pos(
                                        d.orig_x + dx,
                                        d.orig_y + dy,
                                        d.orig_w,
                                        area.width,
                                        area.top,
                                        area.height,
                                        grab_w,
                                        grab_h,
                                    );
                                    if (nx, ny) != (self.clients[idx].x, self.clients[idx].y) {
                                        if d.last_move_at.elapsed() >= Duration::from_millis(16) {
                                            self.clients[idx].x = nx;
                                            self.clients[idx].y = ny;
                                            let frame = self.clients[idx].frame;
                                            let _ = conn.configure_window(
                                                frame,
                                                &ConfigureWindowAux::new().x(nx).y(ny),
                                            );
                                            let _ = conn.flush();
                                            d.last_move_at = Instant::now();
                                            d.pending_pos = None;
                                        } else {
                                            d.pending_pos = Some((nx, ny));
                                        }
                                    } else {
                                        d.pending_pos = None;
                                    }
                                }

                                let new_snap = if d.snap_drag_started && !self.clients[idx].is_internal_settings {
                                    self.snap_zone_at(rx, ry)
                                } else {
                                    SnapZone::None
                                };
                                if new_snap != d.armed_snap {
                                    d.armed_snap = new_snap;
                                    let origin = (
                                        self.clients[idx].x,
                                        self.clients[idx].y,
                                        self.clients[idx].w,
                                        self.clients[idx].h,
                                    );
                                    self.show_snap_preview(conn, new_snap, origin);
                                }
                            }
                            DragKind::Resize(edge) => {
                                let mut nx = d.orig_x;
                                let mut ny = d.orig_y;
                                let mut nw = d.orig_w;
                                let mut nh = d.orig_h;

                                match edge {
                                    ResizeEdge::Right | ResizeEdge::TopRight | ResizeEdge::BottomRight => {
                                        nw = (d.orig_w + dx).max(MIN_WIN_W);
                                    }
                                    ResizeEdge::Left | ResizeEdge::TopLeft | ResizeEdge::BottomLeft => {
                                        let new_w = (d.orig_w - dx).max(MIN_WIN_W);
                                        nx = d.orig_x + (d.orig_w - new_w);
                                        nw = new_w;
                                    }
                                    _ => {}
                                }
                                match edge {
                                    ResizeEdge::Bottom | ResizeEdge::BottomLeft | ResizeEdge::BottomRight => {
                                        nh = (d.orig_h + dy).max(MIN_WIN_H);
                                    }
                                    ResizeEdge::Top | ResizeEdge::TopLeft | ResizeEdge::TopRight => {
                                        let max_y = d.orig_y + d.orig_h - MIN_WIN_H;
                                        ny = (d.orig_y + dy).clamp(self.top_bar_h, max_y.max(self.top_bar_h));
                                        nh = d.orig_y + d.orig_h - ny;
                                    }
                                    _ => {}
                                }

                                if self.clients[idx].snapped != SnapZone::None {
                                    self.clients[idx].maximized = false;
                                    self.clients[idx].snapped = SnapZone::None;
                                    self.clients[idx].saved_geom = None;
                                    self.sync_net_wm_state(conn, idx);
                                }
                                let (nx, ny, nw, nh) = self.workarea().fit((nx, ny, nw, nh));
                                if d.last_move_at.elapsed() >= Duration::from_millis(16) {
                                    self.set_geometry(conn, fonts, idx, nx, ny, nw, nh);
                                    d.last_move_at = Instant::now();
                                    d.pending_geom = None;
                                } else {
                                    d.pending_geom = Some((nx, ny, nw, nh));
                                }
                            }
                        }
                        self.drag = Some(d);
                    } else {
                        let _ = conn.ungrab_pointer(x11rb::CURRENT_TIME);
                        self.hide_snap_preview(conn);
                        let _ = conn.flush();
                    }
                    return (true, WmAction::None);
                }

                // Hover cursor & titlebar button feedback when over a managed frame
                if let Some(idx) = self.clients.iter().position(|c| c.frame == e.event) {
                    let hit = self.frame_hit(&self.clients[idx], e.event_x as i32, e.event_y as i32);
                    let cur = self.cursor_for_hit(hit);
                    let new_btn = match hit {
                        FrameHit::BtnMin => 1,
                        FrameHit::BtnMax => 2,
                        FrameHit::BtnClose => 3,
                        _ => 0,
                    };
                    let mut flushed = false;
                    if cur != self.clients[idx].last_cursor {
                        self.clients[idx].last_cursor = cur;
                        let frame = self.clients[idx].frame;
                        let _ = conn.change_window_attributes(
                            frame,
                            &ChangeWindowAttributesAux::new().cursor(cur),
                        );
                        flushed = true;
                    }
                    if self.clients[idx].hover_btn != new_btn {
                        let reduce = self.reduce_motion;
                        {
                            let c = &mut self.clients[idx];
                            c.hover_btn = new_btn;
                            for b in 0..3 {
                                let target = if new_btn == (b + 1) as u8 { 1.0 } else { 0.0 };
                                if reduce {
                                    c.btn_hover_spring[b].snap(target);
                                } else {
                                    c.btn_hover_spring[b].set_target(target);
                                }
                                c.btn_hover_t[b] = c.btn_hover_spring[b].value();
                            }
                        }
                        self.draw_frame_region(conn, fonts, idx, true, false);
                        flushed = true;
                    }
                    if flushed {
                        let _ = conn.flush();
                    }
                    return (true, WmAction::None);
                }

                (false, WmAction::None)
            }
            Event::LeaveNotify(e) => {
                if let Some(idx) = self.clients.iter().position(|c| c.frame == e.event) {
                    let mut flushed = false;
                    if self.clients[idx].last_cursor != self.cursors.default {
                        self.clients[idx].last_cursor = self.cursors.default;
                        let frame = self.clients[idx].frame;
                        let _ = conn.change_window_attributes(
                            frame,
                            &ChangeWindowAttributesAux::new().cursor(self.cursors.default),
                        );
                        flushed = true;
                    }
                    if self.clients[idx].hover_btn != 0 {
                        let reduce = self.reduce_motion;
                        {
                            let c = &mut self.clients[idx];
                            c.hover_btn = 0;
                            for b in 0..3 {
                                if reduce {
                                    c.btn_hover_spring[b].snap(0.0);
                                } else {
                                    c.btn_hover_spring[b].set_target(0.0);
                                }
                                c.btn_hover_t[b] = c.btn_hover_spring[b].value();
                            }
                        }
                        self.draw_frame_region(conn, fonts, idx, true, false);
                        flushed = true;
                    }
                    if flushed {
                        let _ = conn.flush();
                    }
                    return (true, WmAction::None);
                }
                (false, WmAction::None)
            }
            Event::ButtonRelease(e) => {
                if let Some(d) = self.drag.take() {
                    let _ = conn.ungrab_pointer(x11rb::CURRENT_TIME);
                    self.hide_snap_preview(conn);
                    if d.kind == DragKind::Move && d.snap_drag_started {
                        // A completed drag must not turn the next titlebar press into a double-click.
                        self.last_title_click = None;
                    }
                    if let Some(idx) = self.clients.iter().position(|c| c.client == d.client) {
                        let zone = if d.kind == DragKind::Move && d.snap_drag_started
                            && !self.clients[idx].is_internal_settings
                        {
                            self.snap_zone_at(e.root_x as i32, e.root_y as i32)
                        } else {
                            SnapZone::None
                        };
                        if zone != SnapZone::None {
                            self.apply_snap(conn, fonts, idx, zone);
                        } else {
                            if let Some((nx, ny)) = d.pending_pos {
                                self.clients[idx].x = nx;
                                self.clients[idx].y = ny;
                                let frame = self.clients[idx].frame;
                                let _ = conn.configure_window(
                                    frame,
                                    &ConfigureWindowAux::new().x(nx).y(ny),
                                );
                            }
                            if let Some((nx, ny, nw, nh)) = d.pending_geom {
                                self.set_geometry(conn, fonts, idx, nx, ny, nw, nh);
                            }
                            self.send_configure_notify(conn, idx);
                            if matches!(d.kind, DragKind::Resize(_)) {
                                if let Some(app_id) = self.clients[idx].app_id.clone() {
                                    let (_, _, cw, ch) = self.client_rect(&self.clients[idx]);
                                    self.remember_app_size(app_id, cw, ch);
                                }
                            }
                        }
                    }
                    let _ = conn.flush();
                    return (true, WmAction::None);
                }
                (false, WmAction::None)
            }
            _ => (false, WmAction::None),
        }
    }
}

fn sanitize_app_id(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '.')
        .take(256)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn window_sizes_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home).join(".config/rustx-shell/window-sizes.conf")
}

fn load_saved_sizes() -> HashMap<String, (i32, i32)> {
    let mut map = HashMap::new();
    if let Ok(content) = rustx_common::shell_files::read_config(&window_sizes_path()) {
        for line in content.lines() {
            if map.len() >= MAX_SAVED_SIZES {
                break;
            }
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((key, dims)) = line.split_once('=') {
                if let Some((ws, hs)) = dims.trim().split_once('x') {
                    if let (Ok(w), Ok(h)) = (ws.parse::<i32>(), hs.parse::<i32>()) {
                        if w >= MIN_WIN_W && h >= MIN_WIN_H {
                            if let Some(id) = sanitize_app_id(key) {
                                map.insert(id, (w, h));
                            }
                        }
                    }
                }
            }
        }
    }
    map
}

fn save_window_sizes(sizes: &HashMap<String, (i32, i32)>) {
    let path = window_sizes_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut entries: Vec<(&String, &(i32, i32))> = sizes.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    let mut out = String::new();
    for (k, (w, h)) in entries {
        out.push_str(&format!("{}={}x{}\n", k, w, h));
    }
    if let Err(e) = rustx_common::shell_files::write_config(&path, &out) {
        eprintln!("Failed to save window sizes: {e}");
    }
}

fn trim_incomplete_utf8_tail(bytes: &[u8]) -> &[u8] {
    let mut i = bytes.len();
    let mut cont = 0usize;
    while i > 0 && cont < 3 && (bytes[i - 1] & 0xC0) == 0x80 {
        i -= 1;
        cont += 1;
    }
    if i > 0 {
        let lead = bytes[i - 1];
        let expected = if (lead & 0xE0) == 0xC0 {
            2
        } else if (lead & 0xF0) == 0xE0 {
            3
        } else if (lead & 0xF8) == 0xF0 {
            4
        } else {
            0
        };
        if expected > 0 && cont + 1 < expected {
            return &bytes[..i - 1];
        }
    }
    bytes
}

#[allow(clippy::too_many_arguments)]
fn clamp_drag_pos(
    nx: i32,
    ny: i32,
    w: i32,
    area_w: i32,
    area_top: i32,
    area_h: i32,
    grab_w: i32,
    grab_h: i32,
) -> (i32, i32) {
    let min_vis_w = grab_w.max(1).min(w.max(1)).min(area_w.max(1));
    let min_x = min_vis_w - w.max(min_vis_w);
    let max_x = area_w - min_vis_w;
    let min_vis_h = grab_h.max(1).min(area_h.max(1));
    let max_y = area_top + (area_h - min_vis_h).max(0);
    (nx.clamp(min_x, max_x.max(min_x)), ny.clamp(area_top, max_y))
}

fn lerp_snap_rect(
    from: (f32, f32, f32, f32),
    to: (f32, f32, f32, f32),
    t: f32,
) -> (i32, i32, i32, i32) {
    let x = (from.0 + (to.0 - from.0) * t).round() as i32;
    let y = (from.1 + (to.1 - from.1) * t).round() as i32;
    let w = (from.2 + (to.2 - from.2) * t).round().max(40.0) as i32;
    let h = (from.3 + (to.3 - from.3) * t).round().max(40.0) as i32;
    (x, y, w, h)
}

fn truncate_text_w(fonts: &mut FontCache, text: &str, size: f32, max_w: i32, bold: bool) -> String {
    if max_w <= 0 || text.is_empty() {
        return String::new();
    }
    if fonts.measure_text_w(text, size, bold) <= max_w {
        return text.to_string();
    }
    let ell_w = fonts.measure_text_w("…", size, bold);
    if ell_w >= max_w {
        return String::new();
    }
    let mut out = String::new();
    for ch in text.chars() {
        let mut next = out.clone();
        next.push(ch);
        if fonts.measure_text_w(&next, size, bold) + ell_w > max_w {
            break;
        }
        out = next;
    }
    if out.is_empty() {
        String::new()
    } else {
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_drag_pos_keeps_grab_margin_inside_workarea() {
        // Workarea 1280x680 starting at y=40, window width 500, grab margin 64x42
        let (x, y) = clamp_drag_pos(-900, -10, 500, 1280, 40, 680, 64, 42);
        assert_eq!((x, y), (-436, 40)); // 64px of right edge remains visible

        let (x, y) = clamp_drag_pos(2000, 2000, 500, 1280, 40, 680, 64, 42);
        assert_eq!((x, y), (1216, 678)); // 64px wide and 42px titlebar remain inside workarea

        let (x, y) = clamp_drag_pos(100, 200, 500, 1280, 40, 680, 64, 42);
        assert_eq!((x, y), (100, 200));
    }

    #[test]
    fn trim_incomplete_utf8_tail_drops_only_split_final_codepoint() {
        let s = "Hello 😀";
        let bytes = s.as_bytes();
        // Complete string untouched
        assert_eq!(trim_incomplete_utf8_tail(bytes), bytes);
        // Truncate 4-byte emoji by 1, 2, or 3 bytes
        for drop in 1..=3 {
            let cut = &bytes[..bytes.len() - drop];
            assert_eq!(std::str::from_utf8(trim_incomplete_utf8_tail(cut)).unwrap(), "Hello ");
        }
    }

    #[test]
    fn normalized_snap_spring_settles_at_qhd_4k_5k() {
        for (res_w, res_h) in [(2560, 1440), (3840, 2160), (5120, 2880)] {
            let from = (100.0, 120.0, 800.0, 600.0);
            let to = (6.0, 38.0, (res_w - 12) as f32, (res_h - 96) as f32);
            let mut s = Spring::with_preset(0.0, SNAPPY);
            s.set_target(1.0);
            let mut settled_at = None;
            for tick in 1..=200 {
                if !s.step(0.016) {
                    settled_at = Some(tick);
                    break;
                }
            }
            assert!(
                settled_at.is_some(),
                "normalized snap spring failed to settle at {res_w}x{res_h} (pos={}, vel={})",
                s.pos,
                s.vel
            );
            assert_eq!(s.value(), 1.0);
            assert_eq!(
                lerp_snap_rect(from, to, s.value()),
                (6, 38, res_w - 12, res_h - 96)
            );
        }
    }

    #[test]
    fn titlebar_truncation_fits_min_win_width_for_wide_glyphs() {
        let mut fonts = FontCache::new();
        let max_w = MIN_WIN_W - 134;
        let wide = "WWWWWWWWWMMMMMMMMM";
        let truncated = truncate_text_w(&mut fonts, wide, 13.0, max_w, true);
        let measured = fonts.measure_text_w(&truncated, 13.0, true);
        assert!(
            measured <= max_w,
            "truncated title '{truncated}' measured {measured}px > {max_w}px"
        );
    }
}
