mod apps;
mod canvas;
mod settings;

use apps::{
    detect_browser_cmd, detect_files_cmd, detect_terminal_cmd, launch_command, read_ram_usage_mb,
    scan_applications, AppEntry, IconCache,
};
use canvas::{Canvas, FontCache};
use settings::{
    draw_settings, hit_test, load_wallpaper_preset, save_wallpaper_preset, SettingsHit,
    SettingsTab, SystemInfo, WallpaperThumbs, SETTINGS_H, SETTINGS_W,
};
use chrono::Local;
use signal_hook::consts::SIGUSR1;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::ConnectionExt as XFixesExt;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

// GNOME Adwaita Dark color palette
const TOP_BAR_BG: u32 = 0x141414;
const TOP_BAR_BORDER: u32 = 0x2A2A2A;
const PILL_HOVER: u32 = 0x2E2E2E;
const PILL_ACTIVE: u32 = 0x3584E4;
const SURFACE_BG: u32 = 0x222222;
const SURFACE_BORDER: u32 = 0x3D3D3D;
const INPUT_BG: u32 = 0x303030;
const TEXT_PRIMARY: u32 = 0xFFFFFF;
const TEXT_SECONDARY: u32 = 0xA8A8A8;
const ACCENT_BLUE: u32 = 0x3584E4;

const TOP_BAR_H: u32 = 32;
const DOCK_H: u32 = 58;
const DOCK_MARGIN_B: u32 = 10;
const LAUNCHER_W: u32 = 540;
const LAUNCHER_H: u32 = 430;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SnapZone {
    None,
    Left,
    Right,
    Maximize,
}

#[derive(Clone, PartialEq, Eq)]
enum DockAction {
    Command(String),
    OpenSettings,
    ToggleLauncher,
}

struct DockItem {
    glyph: String,
    icon_name: String,
    color: u32,
    action: DockAction,
}

struct Atoms {
    wm_type: Atom,
    wm_type_dock: Atom,
    wm_state: Atom,
    wm_state_sticky: Atom,
    wm_state_above: Atom,
    wm_state_skip_taskbar: Atom,
    wm_state_skip_pager: Atom,
    wm_state_max_h: Atom,
    wm_state_max_v: Atom,
    wm_strut: Atom,
    wm_strut_partial: Atom,
    active_window: Atom,
    moveresize_window: Atom,
    frame_extents: Atom,
    xrootpmap_id: Atom,
    wm_protocols: Atom,
    wm_delete_window: Atom,
}

impl Atoms {
    fn intern(conn: &RustConnection) -> Self {
        let get = |name: &[u8]| -> Atom {
            conn.intern_atom(false, name)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| r.atom)
                .unwrap_or(0)
        };
        Self {
            wm_type: get(b"_NET_WM_WINDOW_TYPE"),
            wm_type_dock: get(b"_NET_WM_WINDOW_TYPE_DOCK"),
            wm_state: get(b"_NET_WM_STATE"),
            wm_state_sticky: get(b"_NET_WM_STATE_STICKY"),
            wm_state_above: get(b"_NET_WM_STATE_ABOVE"),
            wm_state_skip_taskbar: get(b"_NET_WM_STATE_SKIP_TASKBAR"),
            wm_state_skip_pager: get(b"_NET_WM_STATE_SKIP_PAGER"),
            wm_state_max_h: get(b"_NET_WM_STATE_MAXIMIZED_HORZ"),
            wm_state_max_v: get(b"_NET_WM_STATE_MAXIMIZED_VERT"),
            wm_strut: get(b"_NET_WM_STRUT"),
            wm_strut_partial: get(b"_NET_WM_STRUT_PARTIAL"),
            active_window: get(b"_NET_ACTIVE_WINDOW"),
            moveresize_window: get(b"_NET_MOVERESIZE_WINDOW"),
            frame_extents: get(b"_NET_FRAME_EXTENTS"),
            xrootpmap_id: get(b"_XROOTPMAP_ID"),
            wm_protocols: get(b"WM_PROTOCOLS"),
            wm_delete_window: get(b"WM_DELETE_WINDOW"),
        }
    }
}

fn set_dock_props(
    conn: &RustConnection,
    atoms: &Atoms,
    win: Window,
    x: u32,
    w: u32,
    top: u32,
    bottom: u32,
) {
    let _ = conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms.wm_type,
        AtomEnum::ATOM,
        &[atoms.wm_type_dock],
    );
    let _ = conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms.wm_state,
        AtomEnum::ATOM,
        &[
            atoms.wm_state_sticky,
            atoms.wm_state_above,
            atoms.wm_state_skip_taskbar,
            atoms.wm_state_skip_pager,
        ],
    );
    let _ = conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms.wm_strut,
        AtomEnum::CARDINAL,
        &[0, 0, top, bottom],
    );
    let top_start = if top > 0 { x } else { 0 };
    let top_end = if top > 0 { x + w.saturating_sub(1) } else { 0 };
    let bot_start = if bottom > 0 { x } else { 0 };
    let bot_end = if bottom > 0 { x + w.saturating_sub(1) } else { 0 };
    let _ = conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms.wm_strut_partial,
        AtomEnum::CARDINAL,
        &[0, 0, top, bottom, 0, 0, 0, 0, top_start, top_end, bot_start, bot_end],
    );
}

fn set_fixed_geometry_hints(conn: &RustConnection, win: Window, x: i32, y: i32, w: u32, h: u32) {
    let mut hints = [0u32; 18];
    hints[0] = 1 | 2 | 4 | 8 | 16 | 32;
    hints[1] = x as u32;
    hints[2] = y as u32;
    hints[3] = w;
    hints[4] = h;
    hints[5] = w;
    hints[6] = h;
    hints[7] = w;
    hints[8] = h;
    let _ = conn.change_property32(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_NORMAL_HINTS,
        AtomEnum::WM_SIZE_HINTS,
        &hints,
    );
}

fn get_active_window(conn: &RustConnection, root: Window, atoms: &Atoms) -> Option<Window> {
    let reply = conn
        .get_property(false, root, atoms.active_window, AtomEnum::WINDOW, 0, 1)
        .ok()?
        .reply()
        .ok()?;
    let win = reply.value32()?.next()?;
    if win == 0 { None } else { Some(win) }
}

fn get_window_root_pos(conn: &RustConnection, root: Window, win: Window) -> Option<(i32, i32)> {
    let reply = conn.translate_coordinates(win, root, 0, 0).ok()?.reply().ok()?;
    Some((reply.dst_x as i32, reply.dst_y as i32))
}

fn get_frame_extents(conn: &RustConnection, win: Window, atoms: &Atoms) -> (u32, u32, u32, u32) {
    if let Ok(cookie) = conn.get_property(false, win, atoms.frame_extents, AtomEnum::CARDINAL, 0, 4) {
        if let Ok(reply) = cookie.reply() {
            if let Some(mut vals) = reply.value32() {
                let l = vals.next().unwrap_or(2);
                let r = vals.next().unwrap_or(2);
                let t = vals.next().unwrap_or(28);
                let b = vals.next().unwrap_or(6);
                return (l, r, t, b);
            }
        }
    }
    (2, 2, 28, 6)
}

fn send_wm_state(conn: &RustConnection, root: Window, atoms: &Atoms, win: Window, action: u32) {
    let ev = ClientMessageEvent::new(
        32,
        win,
        atoms.wm_state,
        [action, atoms.wm_state_max_h, atoms.wm_state_max_v, 1, 0],
    );
    let _ = conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        ev,
    );
    let _ = conn.flush();
}

fn apply_snap(conn: &RustConnection, root: Window, atoms: &Atoms, win: Window, zone: SnapZone, sw: u32, sh: u32) {
    let usable_h = sh.saturating_sub(TOP_BAR_H + DOCK_H + DOCK_MARGIN_B);
    match zone {
        SnapZone::None => {}
        SnapZone::Maximize => {
            send_wm_state(conn, root, atoms, win, 1); // _NET_WM_STATE_ADD
        }
        SnapZone::Left | SnapZone::Right => {
            // Unmaximize first so Openbox accepts exact half-screen geometry
            send_wm_state(conn, root, atoms, win, 0); // _NET_WM_STATE_REMOVE
            let (fl, fr, ft, fb) = get_frame_extents(conn, win, atoms);
            let half_w = sw / 2;
            let (x, target_w) = if zone == SnapZone::Left {
                (0u32, half_w)
            } else {
                (half_w, sw - half_w)
            };
            let client_w = target_w.saturating_sub(fl + fr).max(100);
            let client_h = usable_h.saturating_sub(ft + fb).max(100);
            // Gravity = Static/NorthWest (1) | x(1<<8) | y(1<<9) | w(1<<10) | h(1<<11) | source=2 (1<<13)
            let flags: u32 = 1 | (1 << 8) | (1 << 9) | (1 << 10) | (1 << 11) | (2 << 12);
            let ev = ClientMessageEvent::new(
                32,
                win,
                atoms.moveresize_window,
                [flags, x, TOP_BAR_H, client_w, client_h],
            );
            let _ = conn.send_event(
                false,
                root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                ev,
            );
            let _ = conn.flush();
        }
    }
}

fn set_root_wallpaper(conn: &RustConnection, screen: &Screen, atoms: &Atoms, preset: usize) {
    let w = screen.width_in_pixels as u32;
    let h = screen.height_in_pixels as u32;
    let depth = screen.root_depth;

    let mut wp = Canvas::new(w, h);
    wp.draw_wallpaper_preset(preset);

    let Ok(pixmap) = conn.generate_id() else {
        return;
    };
    let Ok(gc) = conn.generate_id() else {
        return;
    };
    if conn
        .create_pixmap(depth, pixmap, screen.root, w as u16, h as u16)
        .is_err()
    {
        return;
    }
    let _ = conn.create_gc(gc, pixmap, &CreateGCAux::new());
    wp.put_to_x11(conn, pixmap, gc, depth);
    let _ = conn.free_gc(gc);

    let _ = conn.change_window_attributes(
        screen.root,
        &ChangeWindowAttributesAux::new().background_pixmap(pixmap),
    );
    let _ = conn.change_property32(
        PropMode::REPLACE,
        screen.root,
        atoms.xrootpmap_id,
        AtomEnum::PIXMAP,
        &[pixmap],
    );
    let _ = conn.clear_area(false, screen.root, 0, 0, w as u16, h as u16);
    let _ = conn.flush();
}

fn build_dock_items() -> Vec<DockItem> {
    let mut items = vec![DockItem {
        glyph: ">_".to_string(),
        icon_name: "org.xfce.terminal".to_string(),
        color: 0x3584E4,
        action: DockAction::Command(detect_terminal_cmd()),
    }];
    if let Some((files, icon)) = detect_files_cmd() {
        items.push(DockItem {
            glyph: "F".to_string(),
            icon_name: icon,
            color: 0x2EC27E,
            action: DockAction::Command(files),
        });
    }
    if let Some((browser, icon)) = detect_browser_cmd() {
        items.push(DockItem {
            glyph: "W".to_string(),
            icon_name: icon,
            color: 0xE66100,
            action: DockAction::Command(browser),
        });
    }
    items.push(DockItem {
        glyph: "S".to_string(),
        icon_name: "preferences-system".to_string(),
        color: 0x5E5C64,
        action: DockAction::OpenSettings,
    });
    items.push(DockItem {
        glyph: ":::".to_string(),
        icon_name: String::new(),
        color: 0x3D3D3D,
        action: DockAction::ToggleLauncher,
    });
    items
}

fn draw_top_bar(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    hover_zone: u8,
    launcher_open: bool,
    clock_str: &str,
    ram_str: &str,
) {
    let w = canvas.width as i32;
    let h = canvas.height as i32;
    canvas.clear(TOP_BAR_BG);
    canvas.fill_rect(0, h - 1, w, 1, TOP_BAR_BORDER, 255);

    // Left: Activities pill
    let act_bg = if launcher_open {
        PILL_ACTIVE
    } else if hover_zone == 1 {
        PILL_HOVER
    } else {
        TOP_BAR_BG
    };
    if act_bg != TOP_BAR_BG {
        canvas.fill_rounded_rect(6, 4, 108, 24, 12, act_bg, 255);
    }
    canvas.fill_circle(21, 16, 4.0, if launcher_open { TEXT_PRIMARY } else { ACCENT_BLUE }, 255);
    canvas.draw_text(fonts, "Activities", 32, 21, 13.0, TEXT_PRIMARY);

    // Center: Date & Time
    let cw = fonts.measure_text(clock_str, 13.5);
    canvas.draw_text(fonts, clock_str, (w - cw) / 2, 21, 13.5, TEXT_PRIMARY);

    // Right: RAM badge + Terminal pill + Apps pill
    let mut rx = w - 8;

    let apps_w = 54;
    rx -= apps_w;
    if hover_zone == 3 {
        canvas.fill_rounded_rect(rx, 4, apps_w, 24, 12, PILL_HOVER, 255);
    }
    canvas.draw_text(fonts, "Apps", rx + 11, 21, 12.5, TEXT_PRIMARY);

    rx -= 6;
    let term_w = 72;
    rx -= term_w;
    if hover_zone == 2 {
        canvas.fill_rounded_rect(rx, 4, term_w, 24, 12, PILL_HOVER, 255);
    }
    canvas.draw_text(fonts, ">_ Term", rx + 10, 21, 12.5, TEXT_PRIMARY);

    if !ram_str.is_empty() {
        rx -= 10;
        let rw = fonts.measure_text(ram_str, 12.0) + 16;
        rx -= rw;
        canvas.fill_rounded_rect(rx, 5, rw, 22, 11, 0x222222, 255);
        canvas.draw_text(fonts, ram_str, rx + 8, 20, 12.0, TEXT_SECONDARY);
    }
}

fn draw_dock(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    items: &[DockItem],
    hover_idx: Option<usize>,
) {
    let w = canvas.width as i32;
    let h = canvas.height as i32;
    canvas.clear(0x192334);
    canvas.fill_rounded_rect(0, 0, w, h, 18, SURFACE_BG, 255);
    canvas.stroke_rounded_rect(0, 0, w, h, 18, SURFACE_BORDER, 255);

    let tile = 42i32;
    let gap = 10i32;
    let mut x = 12i32;

    for (idx, item) in items.iter().enumerate() {
        let is_hover = hover_idx == Some(idx);
        if is_hover {
            canvas.fill_rounded_rect(x - 3, 5, tile + 6, tile + 6, 14, 0x383838, 255);
        }

        if item.action == DockAction::ToggleLauncher {
            canvas.fill_rounded_rect(x, 8, tile, tile, 11, item.color, 255);
            for gy in 0..3 {
                for gx in 0..3 {
                    canvas.fill_circle(x + 12 + gx * 9, 8 + 12 + gy * 9, 2.2, TEXT_PRIMARY, 255);
                }
            }
        } else if item.action == DockAction::OpenSettings {
            if let Some(ico) = icons.get(&item.icon_name, 36) {
                canvas.blit_rgba(x + 3, 11, ico.width, ico.height, &ico.data);
            } else {
                // Crisp GNOME-style sliders icon fallback
                canvas.fill_rounded_rect(x, 8, tile, tile, 11, item.color, 255);
                canvas.fill_rect(x + 9, 8 + 14, 24, 2, 0xCCCCCC, 255);
                canvas.fill_circle(x + 16, 8 + 15, 4.0, TEXT_PRIMARY, 255);
                canvas.fill_rect(x + 9, 8 + 27, 24, 2, 0xCCCCCC, 255);
                canvas.fill_circle(x + 26, 8 + 28, 4.0, ACCENT_BLUE, 255);
            }
        } else if let Some(ico) = icons.get(&item.icon_name, 36) {
            canvas.blit_rgba(x + 3, 11, ico.width, ico.height, &ico.data);
        } else {
            canvas.fill_rounded_rect(x, 8, tile, tile, 11, item.color, 255);
            let gw = fonts.measure_text(&item.glyph, 16.0);
            canvas.draw_text(fonts, &item.glyph, x + (tile - gw) / 2, 8 + 27, 16.0, TEXT_PRIMARY);
        }

        if is_hover {
            canvas.fill_circle(x + tile / 2, h - 4, 2.0, ACCENT_BLUE, 255);
        }
        x += tile + gap;
    }
}

fn draw_launcher(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    query: &str,
    filtered: &[&AppEntry],
    selected: usize,
) {
    let w = canvas.width as i32;
    let h = canvas.height as i32;
    canvas.clear(SURFACE_BG);
    canvas.fill_rounded_rect(0, 0, w, h, 16, SURFACE_BG, 255);
    canvas.stroke_rounded_rect(0, 0, w, h, 16, SURFACE_BORDER, 255);

    // Search bar
    canvas.fill_rounded_rect(18, 18, w - 36, 40, 12, INPUT_BG, 255);
    canvas.stroke_rounded_rect(18, 18, w - 36, 40, 12, ACCENT_BLUE, 180);
    if query.is_empty() {
        canvas.draw_text(fonts, "Type to search applications...", 32, 43, 14.0, TEXT_SECONDARY);
    } else {
        let display = format!("{}|", query);
        canvas.draw_text(fonts, &display, 32, 43, 14.0, TEXT_PRIMARY);
    }

    let row_h = 46i32;
    let start_y = 72i32;
    let max_rows = 7usize;

    if filtered.is_empty() {
        canvas.draw_text(fonts, "No matching applications", 32, start_y + 28, 14.0, TEXT_SECONDARY);
    } else {
        let scroll = selected.saturating_sub(max_rows - 1);
        for (i, app) in filtered.iter().skip(scroll).take(max_rows).enumerate() {
            let abs_idx = scroll + i;
            let ry = start_y + (i as i32) * row_h;
            if abs_idx == selected {
                canvas.fill_rounded_rect(16, ry, w - 32, row_h - 4, 10, ACCENT_BLUE, 220);
            }

            if let Some(ico) = icons.get(&app.icon_name, 30) {
                canvas.blit_rgba(26, ry + 6, ico.width, ico.height, &ico.data);
            } else {
                let initial = app
                    .name
                    .chars()
                    .next()
                    .unwrap_or('A')
                    .to_uppercase()
                    .to_string();
                canvas.fill_rounded_rect(26, ry + 6, 30, 30, 8, app.color, 255);
                let iw = fonts.measure_text(&initial, 14.0);
                canvas.draw_text(fonts, &initial, 26 + (30 - iw) / 2, ry + 26, 14.0, TEXT_PRIMARY);
            }

            canvas.draw_text(fonts, &app.name, 68, ry + 22, 14.0, TEXT_PRIMARY);
            if !app.comment.is_empty() {
                let short: String = app.comment.chars().take(52).collect();
                let sub_color = if abs_idx == selected { 0xE0EEFF } else { TEXT_SECONDARY };
                canvas.draw_text(fonts, &short, 68, ry + 37, 11.0, sub_color);
            }
        }
    }

    canvas.draw_text(
        fonts,
        "Enter: Launch   Up/Down: Select   Esc: Close",
        24,
        h - 14,
        11.5,
        TEXT_SECONDARY,
    );
}

fn create_font_cursor(conn: &RustConnection, font: Font, glyph: u16, name: &[u8]) -> Cursor {
    let cid = conn.generate_id().unwrap();
    let _ = conn.create_glyph_cursor(cid, font, font, glyph, glyph + 1, 65535, 65535, 65535, 0, 0, 0);
    let _ = conn.xfixes_set_cursor_name(cid, name);
    cid
}

fn set_win_cursor(conn: &RustConnection, win: Window, cursor: Cursor) {
    let _ = conn.change_window_attributes(win, &ChangeWindowAttributesAux::new().cursor(cursor));
    let _ = conn.flush();
}

fn keycode_to_char(conn: &RustConnection, keycode: u8, shift: bool) -> Option<char> {
    let reply = conn.get_keyboard_mapping(keycode, 1).ok()?.reply().ok()?;
    let per = reply.keysyms_per_keycode as usize;
    if per == 0 || reply.keysyms.is_empty() {
        return None;
    }
    let idx = if shift && per > 1 && reply.keysyms[1] != 0 { 1 } else { 0 };
    let sym = reply.keysyms[idx];
    if (0x20..=0x7E).contains(&sym) {
        char::from_u32(sym)
    } else {
        None
    }
}

fn main() {
    let toggle_signal = Arc::new(AtomicBool::new(false));
    let _ = signal_hook::flag::register(SIGUSR1, Arc::clone(&toggle_signal));

    let (conn, screen_num) = match x11rb::connect(None) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("rustx-shell: failed to connect to X11: {}", e);
            std::process::exit(1);
        }
    };

    let screen = conn.setup().roots[screen_num].clone();
    let sw = screen.width_in_pixels as u32;
    let sh = screen.height_in_pixels as u32;
    let depth = screen.root_depth;
    let atoms = Atoms::intern(&conn);

    let mut active_wp = load_wallpaper_preset();
    set_root_wallpaper(&conn, &screen, &atoms, active_wp);

    let mut fonts = FontCache::new();
    let mut icons = IconCache::new();
    let wp_thumbs = WallpaperThumbs::new();
    let mut sys_info = SystemInfo::collect(sw, sh);
    let mut all_apps = scan_applications();
    let dock_items = build_dock_items();
    let dock_w = (dock_items.len() as u32) * 52 + 14;
    let dock_x = sw.saturating_sub(dock_w) / 2;
    let dock_y = sh.saturating_sub(DOCK_H + DOCK_MARGIN_B);

    // Top Bar
    let bar_win = conn.generate_id().unwrap();
    conn.create_window(
        depth,
        bar_win,
        screen.root,
        0,
        0,
        sw as u16,
        TOP_BAR_H as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(TOP_BAR_BG)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::POINTER_MOTION
                    | EventMask::LEAVE_WINDOW,
            ),
    )
    .unwrap();
    set_dock_props(&conn, &atoms, bar_win, 0, sw, TOP_BAR_H, 0);
    set_fixed_geometry_hints(&conn, bar_win, 0, 0, sw, TOP_BAR_H);
    let _ = conn.map_window(bar_win);
    let _ = conn.configure_window(bar_win, &ConfigureWindowAux::new().x(0).y(0));

    // Bottom Dock
    let dock_win = conn.generate_id().unwrap();
    conn.create_window(
        depth,
        dock_win,
        screen.root,
        dock_x as i16,
        dock_y as i16,
        dock_w as u16,
        DOCK_H as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(SURFACE_BG)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::POINTER_MOTION
                    | EventMask::LEAVE_WINDOW,
            ),
    )
    .unwrap();
    set_dock_props(&conn, &atoms, dock_win, dock_x, dock_w, 0, DOCK_H + DOCK_MARGIN_B);
    set_fixed_geometry_hints(&conn, dock_win, dock_x as i32, dock_y as i32, dock_w, DOCK_H);
    let _ = conn.map_window(dock_win);
    let _ = conn.configure_window(
        dock_win,
        &ConfigureWindowAux::new().x(dock_x as i32).y(dock_y as i32),
    );

    // Activities / App Launcher overlay
    let launch_win = conn.generate_id().unwrap();
    let lx = sw.saturating_sub(LAUNCHER_W) / 2;
    let ly = sh.saturating_sub(LAUNCHER_H) / 2;
    conn.create_window(
        depth,
        launch_win,
        screen.root,
        lx as i16,
        ly as i16,
        LAUNCHER_W as u16,
        LAUNCHER_H as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(SURFACE_BG)
            .override_redirect(1)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::POINTER_MOTION
                    | EventMask::KEY_PRESS,
            ),
    )
    .unwrap();

    // Built-in RustX Settings window (managed by Openbox so user can drag/close cleanly)
    let settings_win = conn.generate_id().unwrap();
    let sx = sw.saturating_sub(SETTINGS_W) / 2;
    let sy = sh.saturating_sub(SETTINGS_H) / 2;
    conn.create_window(
        depth,
        settings_win,
        screen.root,
        sx as i16,
        sy as i16,
        SETTINGS_W as u16,
        SETTINGS_H as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(0x242424)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::POINTER_MOTION
                    | EventMask::LEAVE_WINDOW
                    | EventMask::KEY_PRESS,
            ),
    )
    .unwrap();
    let _ = conn.change_property8(
        PropMode::REPLACE,
        settings_win,
        AtomEnum::WM_NAME,
        AtomEnum::STRING,
        b"RustX Settings",
    );
    let _ = conn.change_property32(
        PropMode::REPLACE,
        settings_win,
        atoms.wm_protocols,
        AtomEnum::ATOM,
        &[atoms.wm_delete_window],
    );
    set_fixed_geometry_hints(&conn, settings_win, sx as i32, sy as i32, SETTINGS_W, SETTINGS_H);

    let gc = conn.generate_id().unwrap();
    let _ = conn.create_gc(gc, bar_win, &CreateGCAux::new());

    // Standard X11 font cursors with explicit XFixes names for live browser sync
    let _ = conn.xfixes_query_version(4, 0);
    let cursor_font = conn.generate_id().unwrap();
    let _ = conn.open_font(cursor_font, b"cursor");
    let cur_default = create_font_cursor(&conn, cursor_font, 68, b"default");
    let cur_pointer = create_font_cursor(&conn, cursor_font, 60, b"pointer");
    let cur_text = create_font_cursor(&conn, cursor_font, 152, b"text");
    set_win_cursor(&conn, screen.root, cur_default);
    set_win_cursor(&conn, bar_win, cur_default);
    set_win_cursor(&conn, dock_win, cur_default);
    set_win_cursor(&conn, launch_win, cur_default);
    set_win_cursor(&conn, settings_win, cur_default);

    let mut bar_canvas = Canvas::new(sw, TOP_BAR_H);
    let mut dock_canvas = Canvas::new(dock_w, DOCK_H);
    let mut launch_canvas = Canvas::new(LAUNCHER_W, LAUNCHER_H);
    let mut settings_canvas = Canvas::new(SETTINGS_W, SETTINGS_H);

    let mut bar_hover: u8 = 0;
    let mut dock_hover: Option<usize> = None;
    let mut launcher_open = false;
    let mut settings_open = false;
    let mut settings_tab = SettingsTab::Appearance;
    let mut settings_hover = SettingsHit::None;
    let mut query = String::new();
    let mut selected: usize = 0;
    let mut last_clock = String::new();
    let mut ram_str = read_ram_usage_mb();
    let mut last_ram_tick = Instant::now();

    let mut bar_dirty = true;
    let mut dock_dirty = true;
    let mut launch_dirty = false;
    let mut settings_dirty = false;

    // Edge-snap drag tracker
    let mut was_lmb_down = false;
    let mut drag_win: Option<Window> = None;
    let mut drag_start_pos: Option<(i32, i32)> = None;
    let mut drag_moved = false;
    let mut armed_snap = SnapZone::None;

    let open_launcher = |conn: &RustConnection,
                         launch_win: Window,
                         launcher_open: &mut bool,
                         all_apps: &mut Vec<AppEntry>,
                         query: &mut String,
                         selected: &mut usize,
                         bar_dirty: &mut bool,
                         launch_dirty: &mut bool| {
        *all_apps = scan_applications();
        all_apps.insert(
            0,
            AppEntry {
                name: "RustX Settings".to_string(),
                comment: "Change desktop wallpaper & view container system info".to_string(),
                exec: "__rustx_settings__".to_string(),
                icon_name: "preferences-system".to_string(),
                terminal: false,
                color: 0x3584E4,
            },
        );
        query.clear();
        *selected = 0;
        *launcher_open = true;
        let _ = conn.map_window(launch_win);
        let _ = conn.configure_window(
            launch_win,
            &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
        );
        let _ = conn.set_input_focus(InputFocus::POINTER_ROOT, launch_win, x11rb::CURRENT_TIME);
        let _ = conn.flush();
        *bar_dirty = true;
        *launch_dirty = true;
    };

    let close_launcher = |conn: &RustConnection,
                          launch_win: Window,
                          launcher_open: &mut bool,
                          bar_dirty: &mut bool| {
        *launcher_open = false;
        let _ = conn.unmap_window(launch_win);
        let _ = conn.flush();
        *bar_dirty = true;
    };

    let _ = conn.flush();

    loop {
        if toggle_signal.swap(false, Ordering::SeqCst) {
            if launcher_open {
                close_launcher(&conn, launch_win, &mut launcher_open, &mut bar_dirty);
            } else {
                open_launcher(
                    &conn,
                    launch_win,
                    &mut launcher_open,
                    &mut all_apps,
                    &mut query,
                    &mut selected,
                    &mut bar_dirty,
                    &mut launch_dirty,
                );
            }
        }

        // Edge-snap detection (drag window to Left, Right, or Top edge)
        if !launcher_open {
            if let Ok(cookie) = conn.query_pointer(screen.root) {
                if let Ok(ptr) = cookie.reply() {
                    let lmb_down = u16::from(ptr.mask) & u16::from(KeyButMask::BUTTON1) != 0;
                    if lmb_down && !was_lmb_down {
                        drag_win = get_active_window(&conn, screen.root, &atoms)
                            .filter(|&w| w != bar_win && w != dock_win && w != launch_win);
                        drag_start_pos = drag_win.and_then(|w| get_window_root_pos(&conn, screen.root, w));
                        drag_moved = false;
                        armed_snap = SnapZone::None;
                    } else if lmb_down && was_lmb_down {
                        if let (Some(w), Some((sx, sy))) = (drag_win, drag_start_pos) {
                            if !drag_moved {
                                if let Some((cx, cy)) = get_window_root_pos(&conn, screen.root, w) {
                                    if (cx - sx).abs() > 8 || (cy - sy).abs() > 8 {
                                        drag_moved = true;
                                    }
                                }
                            }
                            if drag_moved {
                                armed_snap = if ptr.root_y <= TOP_BAR_H as i16 + 4 {
                                    SnapZone::Maximize
                                } else if ptr.root_x <= 8 {
                                    SnapZone::Left
                                } else if ptr.root_x >= sw as i16 - 9 {
                                    SnapZone::Right
                                } else {
                                    SnapZone::None
                                };
                            }
                        }
                    } else if !lmb_down && was_lmb_down {
                        if drag_moved && armed_snap != SnapZone::None {
                            if let Some(w) = drag_win {
                                apply_snap(&conn, screen.root, &atoms, w, armed_snap, sw, sh);
                            }
                        }
                        drag_win = None;
                        drag_start_pos = None;
                        drag_moved = false;
                        armed_snap = SnapZone::None;
                    }
                    was_lmb_down = lmb_down;
                }
            }
        }

        while let Ok(Some(event)) = conn.poll_for_event() {
            match event {
                Event::ClientMessage(e) => {
                    if e.window == settings_win
                        && e.type_ == atoms.wm_protocols
                        && e.data.as_data32()[0] == atoms.wm_delete_window
                    {
                        settings_open = false;
                        let _ = conn.unmap_window(settings_win);
                        let _ = conn.flush();
                    }
                }
                Event::Expose(e) => {
                    if e.window == bar_win {
                        bar_dirty = true;
                    } else if e.window == dock_win {
                        dock_dirty = true;
                    } else if e.window == launch_win && launcher_open {
                        launch_dirty = true;
                    } else if e.window == settings_win && settings_open {
                        settings_dirty = true;
                    }
                }
                Event::MotionNotify(e) => {
                    if e.event == bar_win {
                        let x = e.event_x as i32;
                        let new_hover = if x < 120 {
                            1
                        } else if x > sw as i32 - 64 {
                            3
                        } else if x > sw as i32 - 142 {
                            2
                        } else {
                            0
                        };
                        if new_hover != bar_hover {
                            bar_hover = new_hover;
                            set_win_cursor(&conn, bar_win, if bar_hover != 0 { cur_pointer } else { cur_default });
                            bar_dirty = true;
                        }
                    } else if e.event == dock_win {
                        let x = e.event_x as i32 - 12;
                        let new_idx = if x >= 0 {
                            let idx = (x / 52) as usize;
                            if idx < dock_items.len() { Some(idx) } else { None }
                        } else {
                            None
                        };
                        if new_idx != dock_hover {
                            dock_hover = new_idx;
                            set_win_cursor(&conn, dock_win, if dock_hover.is_some() { cur_pointer } else { cur_default });
                            dock_dirty = true;
                        }
                    } else if e.event == launch_win && launcher_open {
                        let ey = e.event_y as i32;
                        if (18..=58).contains(&ey) {
                            set_win_cursor(&conn, launch_win, cur_text);
                        } else if ey >= 72 && ey < 72 + 7 * 46 {
                            set_win_cursor(&conn, launch_win, cur_pointer);
                        } else {
                            set_win_cursor(&conn, launch_win, cur_default);
                        }
                        let y = ey - 72;
                        if y >= 0 {
                            let row = (y / 46) as usize;
                            let q = query.to_lowercase();
                            let count = all_apps
                                .iter()
                                .filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q) || a.comment.to_lowercase().contains(&q))
                                .count();
                            let scroll = selected.saturating_sub(6);
                            let idx = scroll + row;
                            if row < 7 && idx < count && idx != selected {
                                selected = idx;
                                launch_dirty = true;
                            }
                        }
                    } else if e.event == settings_win && settings_open {
                        let new_hit = hit_test(settings_tab, e.event_x as i32, e.event_y as i32);
                        if new_hit != settings_hover {
                            settings_hover = new_hit;
                            set_win_cursor(
                                &conn,
                                settings_win,
                                if settings_hover != SettingsHit::None { cur_pointer } else { cur_default },
                            );
                            settings_dirty = true;
                        }
                    }
                }
                Event::LeaveNotify(e) => {
                    if e.event == bar_win && bar_hover != 0 {
                        bar_hover = 0;
                        set_win_cursor(&conn, bar_win, cur_default);
                        bar_dirty = true;
                    } else if e.event == dock_win && dock_hover.is_some() {
                        dock_hover = None;
                        set_win_cursor(&conn, dock_win, cur_default);
                        dock_dirty = true;
                    } else if e.event == settings_win && settings_hover != SettingsHit::None {
                        settings_hover = SettingsHit::None;
                        set_win_cursor(&conn, settings_win, cur_default);
                        settings_dirty = true;
                    }
                }
                Event::ButtonPress(e) if e.detail == 1 => {
                    if e.event == bar_win {
                        let x = e.event_x as i32;
                        if x < 120 || x > sw as i32 - 64 {
                            if launcher_open {
                                close_launcher(&conn, launch_win, &mut launcher_open, &mut bar_dirty);
                            } else {
                                open_launcher(
                                    &conn,
                                    launch_win,
                                    &mut launcher_open,
                                    &mut all_apps,
                                    &mut query,
                                    &mut selected,
                                    &mut bar_dirty,
                                    &mut launch_dirty,
                                );
                            }
                        } else if x > sw as i32 - 142 {
                            launch_command(&detect_terminal_cmd(), false);
                        }
                    } else if e.event == dock_win {
                        let x = e.event_x as i32 - 12;
                        if x >= 0 {
                            let idx = (x / 52) as usize;
                            if let Some(item) = dock_items.get(idx) {
                                match &item.action {
                                    DockAction::Command(cmd) => {
                                        launch_command(cmd, false);
                                        if launcher_open {
                                            close_launcher(&conn, launch_win, &mut launcher_open, &mut bar_dirty);
                                        }
                                    }
                                    DockAction::OpenSettings => {
                                        if launcher_open {
                                            close_launcher(&conn, launch_win, &mut launcher_open, &mut bar_dirty);
                                        }
                                        if settings_open {
                                            settings_open = false;
                                            let _ = conn.unmap_window(settings_win);
                                        } else {
                                            sys_info = SystemInfo::collect(sw, sh);
                                            settings_open = true;
                                            settings_dirty = true;
                                            let _ = conn.map_window(settings_win);
                                            let _ = conn.configure_window(
                                                settings_win,
                                                &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                                            );
                                        }
                                        let _ = conn.flush();
                                    }
                                    DockAction::ToggleLauncher => {
                                        if launcher_open {
                                            close_launcher(&conn, launch_win, &mut launcher_open, &mut bar_dirty);
                                        } else {
                                            open_launcher(
                                                &conn,
                                                launch_win,
                                                &mut launcher_open,
                                                &mut all_apps,
                                                &mut query,
                                                &mut selected,
                                                &mut bar_dirty,
                                                &mut launch_dirty,
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    } else if e.event == settings_win && settings_open {
                        match hit_test(settings_tab, e.event_x as i32, e.event_y as i32) {
                            SettingsHit::TabAppearance => {
                                settings_tab = SettingsTab::Appearance;
                                settings_dirty = true;
                            }
                            SettingsHit::TabAbout => {
                                sys_info = SystemInfo::collect(sw, sh);
                                settings_tab = SettingsTab::About;
                                settings_dirty = true;
                            }
                            SettingsHit::Wallpaper(idx) => {
                                if idx != active_wp {
                                    active_wp = idx;
                                    save_wallpaper_preset(active_wp);
                                    set_root_wallpaper(&conn, &screen, &atoms, active_wp);
                                    settings_dirty = true;
                                }
                            }
                            SettingsHit::None => {}
                        }
                    } else if e.event == launch_win && launcher_open {
                        let y = e.event_y as i32 - 72;
                        if y >= 0 {
                            let row = (y / 46) as usize;
                            let q = query.to_lowercase();
                            let filtered: Vec<&AppEntry> = all_apps
                                .iter()
                                .filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q) || a.comment.to_lowercase().contains(&q))
                                .collect();
                            let scroll = selected.saturating_sub(6);
                            if row < 7 {
                                if let Some(app) = filtered.get(scroll + row) {
                                    if app.exec == "__rustx_settings__" {
                                        sys_info = SystemInfo::collect(sw, sh);
                                        settings_open = true;
                                        settings_dirty = true;
                                        let _ = conn.map_window(settings_win);
                                        let _ = conn.configure_window(
                                            settings_win,
                                            &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                                        );
                                        let _ = conn.flush();
                                    } else {
                                        launch_command(&app.exec, app.terminal);
                                    }
                                    close_launcher(&conn, launch_win, &mut launcher_open, &mut bar_dirty);
                                }
                            }
                        }
                    }
                }
                Event::KeyPress(e) if e.event == settings_win && settings_open => {
                    let sym = conn
                        .get_keyboard_mapping(e.detail, 1)
                        .ok()
                        .and_then(|c| c.reply().ok())
                        .and_then(|r| r.keysyms.first().copied())
                        .unwrap_or(0);
                    if sym == 0xFF1B {
                        settings_open = false;
                        let _ = conn.unmap_window(settings_win);
                        let _ = conn.flush();
                    }
                }
                Event::KeyPress(e) if launcher_open => {
                    let sym = conn
                        .get_keyboard_mapping(e.detail, 1)
                        .ok()
                        .and_then(|c| c.reply().ok())
                        .and_then(|r| r.keysyms.first().copied())
                        .unwrap_or(0);
                    match sym {
                        0xFF1B => {
                            close_launcher(&conn, launch_win, &mut launcher_open, &mut bar_dirty);
                        }
                        0xFF0D => {
                            let q = query.to_lowercase();
                            let filtered: Vec<&AppEntry> = all_apps
                                .iter()
                                .filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q) || a.comment.to_lowercase().contains(&q))
                                .collect();
                            if let Some(app) = filtered.get(selected) {
                                if app.exec == "__rustx_settings__" {
                                    sys_info = SystemInfo::collect(sw, sh);
                                    settings_open = true;
                                    settings_dirty = true;
                                    let _ = conn.map_window(settings_win);
                                    let _ = conn.configure_window(
                                        settings_win,
                                        &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                                    );
                                    let _ = conn.flush();
                                } else {
                                    launch_command(&app.exec, app.terminal);
                                }
                            }
                            close_launcher(&conn, launch_win, &mut launcher_open, &mut bar_dirty);
                        }
                        0xFF08 => {
                            query.pop();
                            selected = 0;
                            launch_dirty = true;
                        }
                        0xFF52 => {
                            selected = selected.saturating_sub(1);
                            launch_dirty = true;
                        }
                        0xFF54 => {
                            let q = query.to_lowercase();
                            let count = all_apps
                                .iter()
                                .filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q) || a.comment.to_lowercase().contains(&q))
                                .count();
                            if selected + 1 < count {
                                selected += 1;
                                launch_dirty = true;
                            }
                        }
                        _ => {
                            let shift = u16::from(e.state) & u16::from(KeyButMask::SHIFT) != 0;
                            if let Some(ch) = keycode_to_char(&conn, e.detail, shift) {
                                query.push(ch);
                                selected = 0;
                                launch_dirty = true;
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        let now_clock = Local::now().format("%a %b %-d  %H:%M").to_string();
        if now_clock != last_clock {
            last_clock = now_clock;
            bar_dirty = true;
        }
        if last_ram_tick.elapsed() >= Duration::from_secs(10) {
            let new_ram = read_ram_usage_mb();
            let old_mb: i64 = ram_str.split_whitespace().next().and_then(|s| s.parse().ok()).unwrap_or(0);
            let new_mb: i64 = new_ram.split_whitespace().next().and_then(|s| s.parse().ok()).unwrap_or(0);
            if (new_mb - old_mb).abs() >= 5 || ram_str.is_empty() {
                ram_str = new_ram;
                bar_dirty = true;
            }
            last_ram_tick = Instant::now();
        }

        if bar_dirty {
            draw_top_bar(&mut bar_canvas, &mut fonts, bar_hover, launcher_open, &last_clock, &ram_str);
            bar_canvas.put_to_x11(&conn, bar_win, gc, depth);
            bar_dirty = false;
        }
        if dock_dirty {
            draw_dock(&mut dock_canvas, &mut fonts, &mut icons, &dock_items, dock_hover);
            dock_canvas.put_to_x11(&conn, dock_win, gc, depth);
            dock_dirty = false;
        }
        if launcher_open && launch_dirty {
            let q = query.to_lowercase();
            let filtered: Vec<&AppEntry> = all_apps
                .iter()
                .filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q) || a.comment.to_lowercase().contains(&q))
                .collect();
            draw_launcher(&mut launch_canvas, &mut fonts, &mut icons, &query, &filtered, selected);
            launch_canvas.put_to_x11(&conn, launch_win, gc, depth);
            launch_dirty = false;
        }
        if settings_open && settings_dirty {
            draw_settings(
                &mut settings_canvas,
                &mut fonts,
                &wp_thumbs,
                settings_tab,
                active_wp,
                settings_hover,
                &sys_info,
            );
            settings_canvas.put_to_x11(&conn, settings_win, gc, depth);
            settings_dirty = false;
        }

        std::thread::sleep(Duration::from_millis(30));
    }
}
