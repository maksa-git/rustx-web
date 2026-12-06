mod apps;
mod canvas;
mod settings;
mod wm;

use apps::{
    detect_browser_cmd, detect_terminal_cmd, launch_command, read_ram_usage_mb,
    scan_applications, AppEntry, IconCache,
};
use canvas::{Canvas, FontCache};
use chrono::Local;
use settings::{
    draw_settings, hit_test, load_wallpaper_preset, save_wallpaper_preset, SettingsHit,
    SettingsTab, SystemInfo, WallpaperThumbs, SETTINGS_H, SETTINGS_W,
};
use signal_hook::consts::SIGUSR1;
use std::fs;
use std::os::unix::io::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use wm::{WindowManager, WmAction};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

// Obsidian Aurora Glass palette
const TOP_BAR_TOP: u32 = 0x131722;
const TOP_BAR_BOT: u32 = 0x0D1017;
const TOP_BAR_BORDER: u32 = 0x242B3D;
const PILL_BG: u32 = 0x1A202E;
const PILL_HOVER: u32 = 0x273045;
const PILL_ACTIVE: u32 = 0x3B82F6;
const PILL_BORDER: u32 = 0x2A344B;
const SURFACE_TOP: u32 = 0x1B202E;
const SURFACE_BOT: u32 = 0x121620;
const SURFACE_BORDER: u32 = 0x35405A;
const INPUT_BG: u32 = 0x0E121A;
const TEXT_PRIMARY: u32 = 0xF1F5F9;
const TEXT_SECONDARY: u32 = 0x94A3B8;
const ACCENT_BLUE: u32 = 0x3B82F6;
const ACCENT_GREEN: u32 = 0x10B981;

const TOP_BAR_H: u32 = 34;
const DOCK_H: u32 = 64;
const DOCK_MARGIN_B: u32 = 12;
const LAUNCHER_W: u32 = 580;
const LAUNCHER_H: u32 = 464;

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

fn set_root_wallpaper(conn: &RustConnection, screen: &Screen, xrootpmap_atom: Atom, preset: usize) {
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
    if xrootpmap_atom != 0 {
        let _ = conn.change_property32(
            PropMode::REPLACE,
            screen.root,
            xrootpmap_atom,
            AtomEnum::PIXMAP,
            &[pixmap],
        );
    }
    let _ = conn.clear_area(false, screen.root, 0, 0, w as u16, h as u16);
    let _ = conn.flush();
}

fn build_dock_items() -> Vec<DockItem> {
    let mut items = vec![DockItem {
        glyph: ">_".to_string(),
        icon_name: "__rustx_terminal__".to_string(),
        color: 0x3B82F6,
        action: DockAction::Command(detect_terminal_cmd()),
    }];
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

fn draw_terminal_tile(canvas: &mut Canvas, fonts: &mut FontCache, x: i32, y: i32, size: i32) {
    let rad = if size >= 40 { 12 } else { 9 };
    canvas.fill_vgradient_rounded_rect(x, y, size, size, rad, 0x161D2E, 0x0C1018, 255);
    canvas.stroke_rounded_rect(x, y, size, size, rad, 0x334155, 220);
    canvas.draw_top_specular(x, y + 1, size, rad, 0xFFFFFF, 30);
    // Tiny top window bar dots
    let dy = y + (size / 5).max(6);
    canvas.fill_circle(x + 8, dy, 1.5, 0x475569, 255);
    canvas.fill_circle(x + 13, dy, 1.5, 0x475569, 255);
    // Prompt ">_"
    let px = if size >= 40 { 14.0 } else { 11.5 };
    let by = y + (size * 68) / 100;
    canvas.draw_text(fonts, ">", x + size / 5, by, px, ACCENT_BLUE);
    canvas.fill_rect(x + size / 2, by - 1, (size / 4).max(6), 2, TEXT_PRIMARY, 255);
}

#[allow(clippy::too_many_arguments)]
fn draw_top_bar(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    hover_zone: u8,
    launcher_open: bool,
    clock_str: &str,
    ram_str: &str,
    active_title: Option<&str>,
    minimized_count: usize,
) {
    let w = canvas.width as i32;
    let h = canvas.height as i32;
    canvas.fill_vgradient_rect(0, 0, w, h - 1, TOP_BAR_TOP, TOP_BAR_BOT, 255);
    canvas.fill_rect(0, h - 1, w, 1, TOP_BAR_BORDER, 255);

    // Left: Activities pill
    let (act_top, act_bot, act_border) = if launcher_open {
        (PILL_ACTIVE, 0x2563EB, 0x60A5FA)
    } else if hover_zone == 1 {
        (PILL_HOVER, 0x1E2536, PILL_BORDER)
    } else {
        (PILL_BG, 0x141924, PILL_BORDER)
    };
    canvas.fill_vgradient_rounded_rect(8, 5, 110, 24, 12, act_top, act_bot, 255);
    canvas.stroke_rounded_rect(8, 5, 110, 24, 12, act_border, 200);
    canvas.fill_circle(
        22,
        17,
        3.8,
        if launcher_open { TEXT_PRIMARY } else { ACCENT_BLUE },
        255,
    );
    canvas.draw_text(fonts, "Activities", 33, 22, 13.0, TEXT_PRIMARY);

    let mut left_x = 126;

    // Optional restore chip for minimized windows
    if minimized_count > 0 {
        let label = format!("Restore ({})", minimized_count);
        let bw = fonts.measure_text(&label, 12.0) + 18;
        let bg = if hover_zone == 4 { PILL_HOVER } else { PILL_BG };
        canvas.fill_rounded_rect(left_x, 5, bw, 24, 12, bg, 255);
        canvas.stroke_rounded_rect(left_x, 5, bw, 24, 12, PILL_BORDER, 200);
        canvas.draw_text(fonts, &label, left_x + 9, 21, 12.0, 0x60A5FA);
        left_x += bw + 8;
    }

    // Center: Elevated Date & Time pill
    let cw = fonts.measure_text(clock_str, 13.0);
    let clock_pill_w = cw + 26;
    let clock_pill_x = (w - clock_pill_w) / 2;
    canvas.fill_rounded_rect(clock_pill_x, 5, clock_pill_w, 24, 12, 0x171C28, 255);
    canvas.stroke_rounded_rect(clock_pill_x, 5, clock_pill_w, 24, 12, 0x262F44, 210);
    canvas.draw_text(fonts, clock_str, clock_pill_x + 13, 22, 13.0, TEXT_PRIMARY);

    // Subtle focused app pill on left if room before clock pill
    if let Some(title) = active_title {
        let avail = clock_pill_x - left_x - 16;
        if avail > 72 {
            let max_chars = ((avail - 26) / 7).max(6) as usize;
            let disp: String = if title.chars().count() > max_chars {
                let mut s: String = title.chars().take(max_chars.saturating_sub(1)).collect();
                s.push('…');
                s
            } else {
                title.to_string()
            };
            let tw = fonts.measure_text(&disp, 12.0) + 26;
            canvas.fill_rounded_rect(left_x, 5, tw.min(avail), 24, 12, 0x161B26, 255);
            canvas.stroke_rounded_rect(left_x, 5, tw.min(avail), 24, 12, 0x252D40, 180);
            canvas.fill_circle(left_x + 11, 17, 2.5, ACCENT_BLUE, 255);
            canvas.draw_text(fonts, &disp, left_x + 19, 21, 12.0, 0xCBD5E1);
        }
    }

    // Right: Apps pill + Terminal pill + RAM pill
    let mut rx = w - 8;

    let apps_w = 58;
    rx -= apps_w;
    canvas.fill_rounded_rect(
        rx,
        5,
        apps_w,
        24,
        12,
        if hover_zone == 3 { PILL_HOVER } else { PILL_BG },
        255,
    );
    canvas.stroke_rounded_rect(rx, 5, apps_w, 24, 12, PILL_BORDER, 200);
    canvas.draw_text(fonts, "Apps", rx + 13, 21, 12.5, TEXT_PRIMARY);

    rx -= 6;
    let term_w = 76;
    rx -= term_w;
    canvas.fill_rounded_rect(
        rx,
        5,
        term_w,
        24,
        12,
        if hover_zone == 2 { PILL_HOVER } else { PILL_BG },
        255,
    );
    canvas.stroke_rounded_rect(rx, 5, term_w, 24, 12, PILL_BORDER, 200);
    canvas.draw_text(fonts, ">_ Term", rx + 11, 21, 12.5, TEXT_PRIMARY);

    if !ram_str.is_empty() {
        rx -= 8;
        let rw = fonts.measure_text(ram_str, 12.0) + 26;
        rx -= rw;
        canvas.fill_rounded_rect(rx, 5, rw, 24, 12, 0x161B26, 255);
        canvas.stroke_rounded_rect(rx, 5, rw, 24, 12, 0x252D40, 180);
        canvas.fill_circle(rx + 11, 17, 3.0, ACCENT_GREEN, 255);
        canvas.draw_text(fonts, ram_str, rx + 19, 21, 12.0, TEXT_SECONDARY);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_dock(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    items: &[DockItem],
    hover_idx: Option<usize>,
    active_wp: usize,
    dock_x: i32,
    dock_y: i32,
    sw: u32,
    sh: u32,
) {
    let w = canvas.width as i32;
    let h = canvas.height as i32;
    canvas.fill_wallpaper_region(active_wp, dock_x, dock_y, sw, sh);
    canvas.fill_vgradient_rounded_rect(0, 2, w, h - 4, 20, SURFACE_TOP, SURFACE_BOT, 222);
    canvas.stroke_rounded_rect(0, 2, w, h - 4, 20, SURFACE_BORDER, 190);
    canvas.draw_top_specular(0, 3, w, 20, 0xFFFFFF, 34);

    let tile = 44i32;
    let gap = 12i32;
    let ty = 10i32;
    let mut x = 14i32;

    for (idx, item) in items.iter().enumerate() {
        let is_hover = hover_idx == Some(idx);
        if is_hover {
            canvas.fill_rounded_rect(x - 3, ty - 3, tile + 6, tile + 6, 14, 0x2D364D, 210);
            canvas.stroke_rounded_rect(x - 3, ty - 3, tile + 6, tile + 6, 14, 0x475569, 180);
        }

        if item.action == DockAction::ToggleLauncher {
            canvas.fill_vgradient_rounded_rect(x, ty, tile, tile, 12, item.color, 0x2563EB, 255);
            canvas.draw_top_specular(x, ty + 1, tile, 12, 0xFFFFFF, 40);
            for gy in 0..3 {
                for gx in 0..3 {
                    canvas.fill_circle(x + 13 + gx * 9, ty + 13 + gy * 9, 2.2, TEXT_PRIMARY, 255);
                }
            }
        } else if item.action == DockAction::OpenSettings {
            if let Some(ico) = icons.get(&item.icon_name, 36) {
                canvas.blit_rgba(x + 4, ty + 4, ico.width, ico.height, &ico.data);
            } else {
                canvas.fill_vgradient_rounded_rect(x, ty, tile, tile, 12, item.color, 0x334155, 255);
                canvas.draw_top_specular(x, ty + 1, tile, 12, 0xFFFFFF, 30);
                canvas.fill_rect(x + 10, ty + 15, 24, 2, 0xCBD5E1, 255);
                canvas.fill_circle(x + 17, ty + 16, 4.0, TEXT_PRIMARY, 255);
                canvas.fill_rect(x + 10, ty + 28, 24, 2, 0xCBD5E1, 255);
                canvas.fill_circle(x + 27, ty + 29, 4.0, ACCENT_BLUE, 255);
            }
        } else if item.icon_name == "__rustx_terminal__" {
            draw_terminal_tile(canvas, fonts, x, ty, tile);
        } else if let Some(ico) = icons.get(&item.icon_name, 36) {
            canvas.blit_rgba(x + 4, ty + 4, ico.width, ico.height, &ico.data);
        } else {
            canvas.fill_vgradient_rounded_rect(x, ty, tile, tile, 12, item.color, 0x1E293B, 255);
            let gw = fonts.measure_text(&item.glyph, 16.0);
            canvas.draw_text(fonts, &item.glyph, x + (tile - gw) / 2, ty + 28, 16.0, TEXT_PRIMARY);
        }

        if is_hover {
            canvas.fill_rounded_rect(x + tile / 2 - 7, h - 7, 14, 3, 1, ACCENT_BLUE, 255);
        }
        x += tile + gap;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_launcher(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    query: &str,
    filtered: &[&AppEntry],
    selected: usize,
    active_wp: usize,
    lx: i32,
    ly: i32,
    sw: u32,
    sh: u32,
) {
    let w = canvas.width as i32;
    let h = canvas.height as i32;
    canvas.fill_wallpaper_region(active_wp, lx, ly, sw, sh);
    canvas.fill_vgradient_rounded_rect(0, 0, w, h, 18, SURFACE_TOP, SURFACE_BOT, 236);
    canvas.stroke_rounded_rect(0, 0, w, h, 18, SURFACE_BORDER, 210);
    canvas.draw_top_specular(0, 1, w, 18, 0xFFFFFF, 32);

    // Search input box with magnifying-glass glyph
    canvas.fill_rounded_rect(20, 20, w - 40, 44, 13, INPUT_BG, 240);
    canvas.stroke_rounded_rect(20, 20, w - 40, 44, 13, ACCENT_BLUE, 210);
    canvas.fill_circle(37, 40, 5.5, 0x94A3B8, 255);
    canvas.fill_circle(37, 40, 3.6, INPUT_BG, 255);
    for d in 0i32..=4 {
        canvas.blend_pixel(41 + d, 44 + d, 0x94, 0xA3, 0xB8, 255);
        canvas.blend_pixel(42 + d, 44 + d, 0x94, 0xA3, 0xB8, 200);
    }

    if query.is_empty() {
        canvas.draw_text(fonts, "Search apps & tools...", 54, 47, 14.0, TEXT_SECONDARY);
    } else {
        let display = format!("{}|", query);
        canvas.draw_text(fonts, &display, 54, 47, 14.0, TEXT_PRIMARY);
    }

    let row_h = 48i32;
    let start_y = 78i32;
    let max_rows = 7usize;

    if filtered.is_empty() {
        canvas.draw_text(fonts, "No matching applications", 32, start_y + 28, 14.0, TEXT_SECONDARY);
    } else {
        let scroll = selected.saturating_sub(max_rows - 1);
        for (i, app) in filtered.iter().skip(scroll).take(max_rows).enumerate() {
            let abs_idx = scroll + i;
            let ry = start_y + (i as i32) * row_h;
            if abs_idx == selected {
                canvas.fill_vgradient_rounded_rect(18, ry, w - 36, row_h - 4, 12, ACCENT_BLUE, 0x2563EB, 235);
                canvas.draw_top_specular(18, ry + 1, w - 36, 12, 0xFFFFFF, 40);
            }

            if app.icon_name == "__rustx_terminal__" {
                draw_terminal_tile(canvas, fonts, 28, ry + 6, 32);
            } else if let Some(ico) = icons.get(&app.icon_name, 32) {
                canvas.blit_rgba(28, ry + 6, ico.width, ico.height, &ico.data);
            } else {
                let initial = app
                    .name
                    .chars()
                    .next()
                    .unwrap_or('A')
                    .to_uppercase()
                    .to_string();
                canvas.fill_rounded_rect(28, ry + 6, 32, 32, 10, app.color, 255);
                let iw = fonts.measure_text(&initial, 14.0);
                canvas.draw_text(fonts, &initial, 28 + (32 - iw) / 2, ry + 27, 14.0, TEXT_PRIMARY);
            }

            canvas.draw_text(fonts, &app.name, 72, ry + 21, 14.0, TEXT_PRIMARY);
            if !app.comment.is_empty() {
                let short: String = app.comment.chars().take(56).collect();
                let sub_color = if abs_idx == selected { 0xDBEAFE } else { TEXT_SECONDARY };
                canvas.draw_text(fonts, &short, 72, ry + 36, 11.0, sub_color);
            }
        }
    }

    canvas.fill_rect(20, h - 40, w - 40, 1, 0x242C3F, 255);
    canvas.draw_text(
        fonts,
        "Enter: Launch    Up/Down: Navigate    Esc: Close",
        24,
        h - 15,
        11.5,
        TEXT_SECONDARY,
    );
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

const POLLIN: i16 = 0x0001;
const POLLERR: i16 = 0x0008;
const POLLHUP: i16 = 0x0010;
const POLLNVAL: i16 = 0x0020;

extern "C" {
    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
}

fn wait_x11_or_timeout(fd: i32, timeout_ms: i32) -> bool {
    let mut pfd = PollFd {
        fd,
        events: POLLIN,
        revents: 0,
    };
    let rc = unsafe { poll(&mut pfd as *mut PollFd, 1, timeout_ms) };
    if rc > 0 && (pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) != 0 {
        return false;
    }
    true
}

fn apps_dirs_mtime() -> (Option<SystemTime>, Option<SystemTime>) {
    let sys_m = fs::metadata("/usr/share/applications")
        .and_then(|m| m.modified())
        .ok();
    let usr_m = std::env::var("HOME").ok().and_then(|home| {
        fs::metadata(format!("{}/.local/share/applications", home))
            .and_then(|m| m.modified())
            .ok()
    });
    (sys_m, usr_m)
}

fn load_all_apps() -> Vec<AppEntry> {
    let mut apps = scan_applications();
    apps.insert(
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
    apps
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

    let (conn, screen_num) = {
        let mut attempt = 0;
        loop {
            match x11rb::connect(None) {
                Ok(c) => break c,
                Err(e) => {
                    attempt += 1;
                    if attempt >= 30 {
                        eprintln!("rustx-shell: failed to connect to X11 after 30 attempts: {}", e);
                        std::process::exit(1);
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    };

    let x11_fd = conn.stream().as_raw_fd();
    let screen = conn.setup().roots[screen_num].clone();
    let sw = screen.width_in_pixels as u32;
    let sh = screen.height_in_pixels as u32;
    let depth = screen.root_depth;

    let xrootpmap_atom = conn
        .intern_atom(false, b"_XROOTPMAP_ID")
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.atom)
        .unwrap_or(0);

    let mut active_wp = load_wallpaper_preset();
    set_root_wallpaper(&conn, &screen, xrootpmap_atom, active_wp);

    let mut fonts = FontCache::new();
    let mut icons = IconCache::new();
    let mut wp_thumbs: Option<WallpaperThumbs> = None;
    let mut sys_info = SystemInfo::collect(sw, sh);
    let mut apps_mtime = apps_dirs_mtime();
    let mut all_apps = load_all_apps();
    let dock_items = build_dock_items();
    let dock_w = (dock_items.len() as u32) * 56 + 16;
    let dock_x = sw.saturating_sub(dock_w) / 2;
    let dock_y = sh.saturating_sub(DOCK_H + DOCK_MARGIN_B);

    // Initialize built-in pure Rust X11 Window Manager (rustx-wm)
    let mut wm = match WindowManager::new(&conn, &screen, TOP_BAR_H as i32, (DOCK_H + DOCK_MARGIN_B) as i32) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("rustx-shell: WM init failed: {}", e);
            std::process::exit(1);
        }
    };

    // Top Bar (override_redirect keeps it pinned at (0, 0) above windows)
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
            .background_pixel(TOP_BAR_BOT)
            .override_redirect(1)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::POINTER_MOTION
                    | EventMask::LEAVE_WINDOW,
            ),
    )
    .unwrap();
    let _ = conn.map_window(bar_win);

    // Bottom Dock (override_redirect keeps it pinned bottom-center)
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
            .background_pixel(TOP_BAR_BOT)
            .override_redirect(1)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::POINTER_MOTION
                    | EventMask::LEAVE_WINDOW,
            ),
    )
    .unwrap();
    let _ = conn.map_window(dock_win);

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
            .background_pixel(SURFACE_BOT)
            .override_redirect(1)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::POINTER_MOTION
                    | EventMask::KEY_PRESS,
            ),
    )
    .unwrap();

    // Built-in RustX Settings window (managed & framed by rustx-wm!)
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
            .background_pixel(0x161B25)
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

    wm.set_shell_windows(&[bar_win, dock_win, launch_win]);
    wm.adopt_existing_windows(&conn, &mut fonts);

    let gc = conn.generate_id().unwrap();
    let _ = conn.create_gc(gc, bar_win, &CreateGCAux::new());

    let cur_default = wm.cursors.default;
    let cur_pointer = wm.cursors.pointer;
    let cur_text = wm.cursors.text;
    set_win_cursor(&conn, bar_win, cur_default);
    set_win_cursor(&conn, dock_win, cur_default);
    set_win_cursor(&conn, launch_win, cur_default);
    set_win_cursor(&conn, settings_win, cur_default);

    let mut bar_canvas = Canvas::new(sw, TOP_BAR_H);
    let mut dock_canvas = Canvas::new(dock_w, DOCK_H);
    let mut launch_canvas: Option<Canvas> = None;
    let mut settings_canvas: Option<Canvas> = None;

    let mut bar_hover: u8 = 0;
    let mut dock_hover: Option<usize> = None;
    let mut launcher_open = false;
    let mut settings_open = false;
    let mut settings_tab = SettingsTab::Appearance;
    let mut settings_hover = SettingsHit::None;
    let mut query = String::new();
    let mut selected: usize = 0;
    let mut last_clock = String::new();
    let mut last_clock_tick = Instant::now() - Duration::from_secs(2);
    let mut ram_str = read_ram_usage_mb();
    let mut last_ram_tick = Instant::now();
    let mut last_active_title: Option<String> = None;
    let mut last_min_count: usize = 0;

    let mut bar_dirty = true;
    let mut dock_dirty = true;
    let mut launch_dirty = false;
    let mut settings_dirty = false;

    let open_launcher = |conn: &RustConnection,
                         launch_win: Window,
                         launcher_open: &mut bool,
                         all_apps: &mut Vec<AppEntry>,
                         apps_mtime: &mut (Option<SystemTime>, Option<SystemTime>),
                         query: &mut String,
                         selected: &mut usize,
                         bar_dirty: &mut bool,
                         launch_dirty: &mut bool| {
        let cur_mtime = apps_dirs_mtime();
        if cur_mtime != *apps_mtime {
            *all_apps = load_all_apps();
            *apps_mtime = cur_mtime;
        }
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
                          launch_canvas: &mut Option<Canvas>,
                          bar_dirty: &mut bool,
                          wm: &WindowManager| {
        *launcher_open = false;
        *launch_canvas = None;
        let _ = conn.unmap_window(launch_win);
        if let Some(active) = wm.active {
            let _ = conn.set_input_focus(InputFocus::POINTER_ROOT, active, x11rb::CURRENT_TIME);
        }
        let _ = conn.flush();
        *bar_dirty = true;
    };

    let _ = conn.flush();
    let mut carry_over: Option<x11rb::protocol::Event> = None;
    let mut event_batch: Vec<x11rb::protocol::Event> = Vec::with_capacity(32);

    loop {
        if toggle_signal.swap(false, Ordering::SeqCst) {
            if launcher_open {
                close_launcher(&conn, launch_win, &mut launcher_open, &mut launch_canvas, &mut bar_dirty, &wm);
            } else {
                open_launcher(
                    &conn,
                    launch_win,
                    &mut launcher_open,
                    &mut all_apps,
                    &mut apps_mtime,
                    &mut query,
                    &mut selected,
                    &mut bar_dirty,
                    &mut launch_dirty,
                );
            }
        }

        event_batch.clear();
        if let Some(ev) = carry_over.take() {
            event_batch.push(ev);
        }
        let mut x11_broken = false;
        loop {
            match conn.poll_for_event() {
                Ok(Some(ev)) => event_batch.push(ev),
                Ok(None) => break,
                Err(_) => {
                    x11_broken = true;
                    break;
                }
            }
        }
        if x11_broken {
            break;
        }

        for ev_idx in 0..event_batch.len() {
            if let x11rb::protocol::Event::MotionNotify(cur) = &event_batch[ev_idx] {
                if let Some(x11rb::protocol::Event::MotionNotify(next)) = event_batch.get(ev_idx + 1) {
                    if cur.event == next.event {
                        continue;
                    }
                }
            }
            let event = &event_batch[ev_idx];
            let (consumed, action) = wm.handle_event(&conn, &mut fonts, event);
            match action {
                WmAction::ToggleLauncher => {
                    if launcher_open {
                        close_launcher(&conn, launch_win, &mut launcher_open, &mut launch_canvas, &mut bar_dirty, &wm);
                    } else {
                        open_launcher(
                            &conn,
                            launch_win,
                            &mut launcher_open,
                            &mut all_apps,
                            &mut apps_mtime,
                            &mut query,
                            &mut selected,
                            &mut bar_dirty,
                            &mut launch_dirty,
                        );
                    }
                }
                WmAction::LaunchTerminal => {
                    launch_command(&detect_terminal_cmd(), false);
                }
                WmAction::CloseInternalSettings => {
                    settings_open = false;
                    settings_canvas = None;
                    wp_thumbs = None;
                }
                WmAction::None => {}
            }
            if consumed {
                continue;
            }

            match event {
                x11rb::protocol::Event::Expose(e) => {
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
                x11rb::protocol::Event::MotionNotify(e) => {
                    if e.event == bar_win {
                        let x = e.event_x as i32;
                        let new_hover = if x < 122 {
                            1
                        } else if wm.minimized_count() > 0 && (126..=236).contains(&x) {
                            4
                        } else if x > sw as i32 - 66 {
                            3
                        } else if x > sw as i32 - 148 {
                            2
                        } else {
                            0
                        };
                        if new_hover != bar_hover {
                            bar_hover = new_hover;
                            set_win_cursor(
                                &conn,
                                bar_win,
                                if bar_hover != 0 { cur_pointer } else { cur_default },
                            );
                            bar_dirty = true;
                        }
                    } else if e.event == dock_win {
                        let x = e.event_x as i32 - 14;
                        let new_idx = if x >= 0 {
                            let idx = (x / 56) as usize;
                            if idx < dock_items.len() { Some(idx) } else { None }
                        } else {
                            None
                        };
                        if new_idx != dock_hover {
                            dock_hover = new_idx;
                            set_win_cursor(
                                &conn,
                                dock_win,
                                if dock_hover.is_some() { cur_pointer } else { cur_default },
                            );
                            dock_dirty = true;
                        }
                    } else if e.event == launch_win && launcher_open {
                        let ey = e.event_y as i32;
                        if (20..=64).contains(&ey) {
                            set_win_cursor(&conn, launch_win, cur_text);
                        } else if ey >= 78 && ey < 78 + 7 * 48 {
                            set_win_cursor(&conn, launch_win, cur_pointer);
                        } else {
                            set_win_cursor(&conn, launch_win, cur_default);
                        }
                        let y = ey - 78;
                        if y >= 0 {
                            let row = (y / 48) as usize;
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
                x11rb::protocol::Event::LeaveNotify(e) => {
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
                x11rb::protocol::Event::ButtonPress(e) if e.detail == 1 => {
                    if e.event == bar_win {
                        let x = e.event_x as i32;
                        if x < 122 || x > sw as i32 - 66 {
                            if launcher_open {
                                close_launcher(&conn, launch_win, &mut launcher_open, &mut launch_canvas, &mut bar_dirty, &wm);
                            } else {
                                open_launcher(
                                    &conn,
                                    launch_win,
                                    &mut launcher_open,
                                    &mut all_apps,
                                    &mut apps_mtime,
                                    &mut query,
                                    &mut selected,
                                    &mut bar_dirty,
                                    &mut launch_dirty,
                                );
                            }
                        } else if wm.minimized_count() > 0 && (126..=236).contains(&x) {
                            wm.restore_last_minimized(&conn, &mut fonts);
                            bar_dirty = true;
                        } else if x > sw as i32 - 148 {
                            launch_command(&detect_terminal_cmd(), false);
                        }
                    } else if e.event == dock_win {
                        let x = e.event_x as i32 - 14;
                        if x >= 0 {
                            let idx = (x / 56) as usize;
                            if let Some(item) = dock_items.get(idx) {
                                match &item.action {
                                    DockAction::Command(cmd) => {
                                        launch_command(cmd, false);
                                        if launcher_open {
                                            close_launcher(&conn, launch_win, &mut launcher_open, &mut launch_canvas, &mut bar_dirty, &wm);
                                        }
                                    }
                                    DockAction::OpenSettings => {
                                        if launcher_open {
                                            close_launcher(&conn, launch_win, &mut launcher_open, &mut launch_canvas, &mut bar_dirty, &wm);
                                        }
                                        if settings_open {
                                            settings_open = false;
                                            settings_canvas = None;
                                            wp_thumbs = None;
                                            wm.hide_internal_window(&conn, &mut fonts, settings_win);
                                        } else {
                                            sys_info = SystemInfo::collect(sw, sh);
                                            settings_open = true;
                                            settings_dirty = true;
                                            wm.open_internal_window(&conn, &mut fonts, settings_win);
                                        }
                                    }
                                    DockAction::ToggleLauncher => {
                                        if launcher_open {
                                            close_launcher(&conn, launch_win, &mut launcher_open, &mut launch_canvas, &mut bar_dirty, &wm);
                                        } else {
                                            open_launcher(
                                                &conn,
                                                launch_win,
                                                &mut launcher_open,
                                                &mut all_apps,
                                                &mut apps_mtime,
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
                                    set_root_wallpaper(&conn, &screen, xrootpmap_atom, active_wp);
                                    dock_dirty = true;
                                    settings_dirty = true;
                                }
                            }
                            SettingsHit::None => {}
                        }
                    } else if e.event == launch_win && launcher_open {
                        let y = e.event_y as i32 - 78;
                        if y >= 0 {
                            let row = (y / 48) as usize;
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
                                        wm.open_internal_window(&conn, &mut fonts, settings_win);
                                    } else {
                                        launch_command(&app.exec, app.terminal);
                                    }
                                    close_launcher(&conn, launch_win, &mut launcher_open, &mut launch_canvas, &mut bar_dirty, &wm);
                                }
                            }
                        }
                    }
                }
                x11rb::protocol::Event::KeyPress(e) if e.event == settings_win && settings_open => {
                    let sym = conn
                        .get_keyboard_mapping(e.detail, 1)
                        .ok()
                        .and_then(|c| c.reply().ok())
                        .and_then(|r| r.keysyms.first().copied())
                        .unwrap_or(0);
                    if sym == 0xFF1B {
                        settings_open = false;
                        settings_canvas = None;
                        wp_thumbs = None;
                        wm.hide_internal_window(&conn, &mut fonts, settings_win);
                    }
                }
                x11rb::protocol::Event::KeyPress(e) if launcher_open => {
                    let sym = conn
                        .get_keyboard_mapping(e.detail, 1)
                        .ok()
                        .and_then(|c| c.reply().ok())
                        .and_then(|r| r.keysyms.first().copied())
                        .unwrap_or(0);
                    match sym {
                        0xFF1B => {
                            close_launcher(&conn, launch_win, &mut launcher_open, &mut launch_canvas, &mut bar_dirty, &wm);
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
                                    wm.open_internal_window(&conn, &mut fonts, settings_win);
                                } else {
                                    launch_command(&app.exec, app.terminal);
                                }
                            }
                            close_launcher(&conn, launch_win, &mut launcher_open, &mut launch_canvas, &mut bar_dirty, &wm);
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

        // Sync top bar title / minimized count if WM state changed
        let cur_title = wm.active_title().map(|s| s.to_string());
        let cur_min = wm.minimized_count();
        if cur_title != last_active_title || cur_min != last_min_count {
            last_active_title = cur_title;
            last_min_count = cur_min;
            bar_dirty = true;
        }

        if last_clock_tick.elapsed() >= Duration::from_secs(1) {
            let now_clock = Local::now().format("%a %b %-d  %H:%M").to_string();
            if now_clock != last_clock {
                last_clock = now_clock;
                bar_dirty = true;
            }
            last_clock_tick = Instant::now();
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
            draw_top_bar(
                &mut bar_canvas,
                &mut fonts,
                bar_hover,
                launcher_open,
                &last_clock,
                &ram_str,
                last_active_title.as_deref(),
                last_min_count,
            );
            bar_canvas.put_to_x11(&conn, bar_win, gc, depth);
            bar_dirty = false;
        }
        if dock_dirty {
            draw_dock(
                &mut dock_canvas,
                &mut fonts,
                &mut icons,
                &dock_items,
                dock_hover,
                active_wp,
                dock_x as i32,
                dock_y as i32,
                sw,
                sh,
            );
            dock_canvas.put_to_x11(&conn, dock_win, gc, depth);
            dock_dirty = false;
        }
        if launcher_open && launch_dirty {
            let q = query.to_lowercase();
            let filtered: Vec<&AppEntry> = all_apps
                .iter()
                .filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q) || a.comment.to_lowercase().contains(&q))
                .collect();
            let lc = launch_canvas.get_or_insert_with(|| Canvas::new(LAUNCHER_W, LAUNCHER_H));
            draw_launcher(
                lc,
                &mut fonts,
                &mut icons,
                &query,
                &filtered,
                selected,
                active_wp,
                lx as i32,
                ly as i32,
                sw,
                sh,
            );
            lc.put_to_x11(&conn, launch_win, gc, depth);
            launch_dirty = false;
        }
        if settings_open && settings_dirty {
            let sc = settings_canvas.get_or_insert_with(|| Canvas::new(SETTINGS_W, SETTINGS_H));
            let wt = wp_thumbs.get_or_insert_with(WallpaperThumbs::new);
            draw_settings(
                sc,
                &mut fonts,
                wt,
                settings_tab,
                active_wp,
                settings_hover,
                &sys_info,
            );
            sc.put_to_x11(&conn, settings_win, gc, depth);
            settings_dirty = false;
        }

        let _ = conn.flush();
        match conn.poll_for_event() {
            Ok(Some(ev)) => {
                carry_over = Some(ev);
                continue;
            }
            Ok(None) => {}
            Err(_) => break,
        }
        if !wait_x11_or_timeout(x11_fd, 1000) {
            break;
        }
    }
}
