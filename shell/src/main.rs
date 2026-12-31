mod apps;
mod clipboard;
mod focus;
mod glass;
mod kiosk;
mod launcher;
mod notify;
mod panel;
mod popups;
mod settings;
mod wallpaper;
mod wm;

use apps::{
    detect_terminal_cmd, ids_match, load_pinned_apps, read_ram_usage_mb,
    save_pinned_apps, scan_applications, AppEntry, IconCache, PinnedApp,
};
use chrono::{Datelike, Local, Timelike};
use glass::{apply_rounded_shape, BackdropBlur};
use launcher::{
    draw_launcher, LauncherAnim, KEY_LAUNCHER_OPEN, KEY_LAUNCHER_SEL_Y, LAUNCHER_CARD_H,
    LAUNCHER_H, LAUNCHER_LIST_Y, LAUNCHER_MAX_ROWS, LAUNCHER_RADIUS, LAUNCHER_ROW_H, LAUNCHER_W,
    PIN_BTN_H, PIN_BTN_W, PIN_BTN_X, PIN_BTN_Y, SB_X,
};
use notify::{
    draw_toast, toast_y_key, LiveToast, NotifyServer, ToastEvent, TOAST_H, TOAST_RADIUS, TOAST_W,
};
use panel::{
    build_dock_slots, compute_dock_layout, dock_tooltip_width, draw_ctx_menu, draw_dock,
    draw_dock_tooltip, draw_top_bar, hit_dock_slot, top_bar_hit, BarHit, CtxAction, CtxMenuItem,
    CtxMenuState, DockLayout, DockSlot, DockSlotKind, CTX_HEADER_H, CTX_RADIUS, CTX_ROW_H, CTX_W,
    DOCK_H, DOCK_MARGIN_B, DOCK_RADIUS, DOCK_TILE, TOOLTIP_H, TOOLTIP_RADIUS,
    TOP_BAR_H, TOP_KBD_W,
};
use popups::{
    draw_popup, popup_logical_size, quick_settings_hit, winmenu_snap_for_row, PopupAnim, QsHit,
    TopPopup, CAL_W, KEY_POPUP_HOVER_A, KEY_POPUP_HOVER_Y, KEY_POPUP_OPEN, KBD_FOOT_H,
    KBD_HEAD_H, KBD_POPUP_W, KBD_ROW_H, POW_W, SW_FOOT_H, SW_HEAD_H, SW_ROW_H, SW_ROWS, SW_W,
    WINMENU_HEAD_H, WINMENU_ITEMS, WINMENU_ROW_H,
};
use rustx_common::app::{next_poll_timeout_ms, KeymapCache};
use rustx_common::gfx::{scale_i32, scale_u32, union_expose_rect, Canvas, FontCache, ScaledCanvas};
use rustx_common::motion::{SpringPool, PRESS, SNAPPY};
use rustx_common::notify::send_toast;
use rustx_common::theme as th;
use rustx_common::trash::{trash_count, trash_empty};
use rustx_common::ui::{FileDialog, FileDialogMode, FileDialogOutcome};
use settings::{
    add_keyboard_layout, apply_keyboard_layout, available_keyboard_additions,
    build_custom_wallpaper_list, draw_settings, hit_test, key_settings_accent_scale,
    load_shell_settings, normalize_keyboard_state, remove_keyboard_layout, save_shell_settings,
    scale_from_frac, set_primary_keyboard_layout, slider_frac, SchemePref, SettingsAnim,
    SettingsHit, SettingsTab, ShellSettings, SystemInfo, WallpaperThumbs, KBD_ADD_VISIBLE_ROWS,
    KEY_SETTINGS_SIDEBAR_Y, KEY_SETTINGS_SLIDER_KNOB, KEY_SETTINGS_SWITCH_REDUCE,
    KEY_SETTINGS_SWITCH_TRANSP, KEY_SETTINGS_TAB_FADE, SETTINGS_H, SETTINGS_W,
};
use signal_hook::consts::{SIGUSR1, SIGUSR2};
use std::fs;
use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime};
use wm::{SnapZone, WindowManager, WmAction};
use x11rb::connection::Connection;
use x11rb::protocol::randr::{ConnectionExt as RandrExt, NotifyMask};
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

const MAX_SCREENSHOT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_CMD_OUTPUT_BYTES: u64 = 1024 * 1024;
const SCREENSHOT_TIMEOUT: Duration = Duration::from_secs(15);
const UPDATE_CHECK_TIMEOUT: Duration = Duration::from_secs(60);
const UPDATE_APPLY_TIMEOUT: Duration = Duration::from_secs(300);
const WALLPAPER_RESIZE_DEBOUNCE: Duration = Duration::from_millis(120);
const RETIRED_PIXMAP_GRACE: Duration = Duration::from_secs(2);
const MAX_RETIRED_PIXMAPS: usize = 4;

fn read_bounded_output<R: std::io::Read + Send + 'static>(
    mut r: R,
    limit: u64,
) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = Vec::new();
        let _ = (&mut r).take(limit).read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    })
}

enum CmdExecError {
    Spawn(std::io::Error),
    Timeout(Duration),
    Cancelled,
    Wait(std::io::Error),
}

fn run_command_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<(std::process::ExitStatus, String, String), CmdExecError> {
    use std::process::Stdio;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(CmdExecError::Spawn)?;
    let out_h = child.stdout.take().map(|s| read_bounded_output(s, MAX_CMD_OUTPUT_BYTES));
    let err_h = child.stderr.take().map(|s| read_bounded_output(s, MAX_CMD_OUTPUT_BYTES));
    let deadline = Instant::now() + timeout;
    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CmdExecError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = out_h.and_then(|h| h.join().ok()).unwrap_or_default();
                let stderr = err_h.and_then(|h| h.join().ok()).unwrap_or_default();
                return Ok((status, stdout, stderr));
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(CmdExecError::Timeout(timeout));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(CmdExecError::Wait(e));
            }
        }
    }
}

fn resolve_rustx_shot() -> Result<std::path::PathBuf, String> {
    if let Ok(exe) = std::env::current_exe() {
        let sibling = exe.with_file_name("rustx-shot");
        if sibling.is_file() {
            return Ok(sibling);
        }
    }
    let system = std::path::PathBuf::from("/usr/local/bin/rustx-shot");
    if system.is_file() {
        return Ok(system);
    }
    Err("rustx-shot not found alongside rustx-shell or in /usr/local/bin".to_string())
}

fn capture_fullscreen(cancel: &AtomicBool) -> Result<(std::path::PathBuf, Vec<u8>), String> {
    let shot = resolve_rustx_shot()?;
    let mut cmd = Command::new(shot);
    cmd.arg("--quick-full");
    let (status, stdout, stderr) = run_command_with_timeout(&mut cmd, SCREENSHOT_TIMEOUT, Some(cancel))
        .map_err(|err| match err {
            CmdExecError::Spawn(e) => e.to_string(),
            CmdExecError::Timeout(d) => format!("rustx-shot timed out after {}s", d.as_secs()),
            CmdExecError::Cancelled => "screenshot cancelled".to_string(),
            CmdExecError::Wait(e) => e.to_string(),
        })?;
    if !status.success() {
        return Err(stderr.trim().to_owned());
    }
    let path = std::path::PathBuf::from(stdout.trim_end_matches('\n'));
    if path.as_os_str().is_empty() {
        return Err("rustx-shot returned an empty path".to_string());
    }
    let sym = fs::symlink_metadata(&path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if !sym.file_type().is_file() {
        return Err(format!("{}: not a regular file", path.display()));
    }
    let png = rustx_common::shell_files::read_regular(&path, MAX_SCREENSHOT_BYTES)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok((path, png))
}

fn publish_x11_resources(
    conn: &RustConnection,
    root: Window,
    scale: f32,
    seed: u32,
    scheme: th::ColorScheme,
) {
    let dpi = (96.0 * scale).round() as u32;
    let existing = conn
        .get_property(
            false,
            root,
            AtomEnum::RESOURCE_MANAGER,
            AtomEnum::STRING,
            0,
            65536,
        )
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| String::from_utf8_lossy(&r.value).into_owned())
        .unwrap_or_default();

    let mut out = String::new();
    for line in existing.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("Xft.dpi:")
            || trimmed.starts_with("RustX.seed:")
            || trimmed.starts_with("RustX.scheme:")
        {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    let scheme_str = match scheme {
        th::ColorScheme::Light => "light",
        th::ColorScheme::Dark => "dark",
    };
    out.push_str(&format!("Xft.dpi: {}\n", dpi));
    out.push_str(&format!("RustX.seed: #{:06X}\n", seed & 0xFFFFFF));
    out.push_str(&format!("RustX.scheme: {}\n", scheme_str));
    let _ = conn.change_property8(
        PropMode::REPLACE,
        root,
        AtomEnum::RESOURCE_MANAGER,
        AtomEnum::STRING,
        out.as_bytes(),
    );
    let _ = conn.flush();

    let scale_str = format!("{:.2}", scale);
    std::env::set_var("RUSTX_SCALE", &scale_str);
    std::env::set_var("QT_SCALE_FACTOR", &scale_str);
    std::env::set_var("RUSTX_THEME_SCHEME", scheme_str);
}

#[inline]
fn resolve_active_theme(
    active_accent: usize,
    wp_seed: u32,
    scheme: th::ColorScheme,
) -> th::AccentPalette {
    if active_accent == 0 {
        th::AccentPalette::from_seed_with_scheme(wp_seed, "Auto", scheme)
    } else {
        th::AccentPalette::adwaita(scheme, active_accent)
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_window_backgrounds(
    conn: &RustConnection,
    theme: th::AccentPalette,
    bar_win: Window,
    dock_win: Window,
    tooltip_win: Window,
    launch_win: Window,
    ctx_win: Window,
    popup_win: Window,
    settings_win: Window,
    toasts: &[LiveToast],
) {
    for win in [bar_win, dock_win, tooltip_win] {
        let _ = conn.change_window_attributes(
            win,
            &ChangeWindowAttributesAux::new().background_pixel(theme.bg_deep),
        );
    }
    for win in [launch_win, ctx_win, popup_win] {
        let _ = conn.change_window_attributes(
            win,
            &ChangeWindowAttributesAux::new().background_pixel(theme.bg_sidebar),
        );
    }
    let _ = conn.change_window_attributes(
        settings_win,
        &ChangeWindowAttributesAux::new().background_pixel(theme.bg_base),
    );
    for t in toasts {
        let _ = conn.change_window_attributes(
            t.win,
            &ChangeWindowAttributesAux::new().background_pixel(theme.bg_header),
        );
    }
}

#[inline]
fn effective_win_scale(base_w: u32, base_h: u32, sw: u32, work_h: u32, scale: f32) -> f32 {
    let reserve = scale_u32(16, scale);
    scale
        .min((sw.saturating_sub(24) as f32) / (base_w as f32))
        .min((work_h.saturating_sub(reserve) as f32) / (base_h as f32))
        .clamp(0.25, 2.0)
}

fn settings_window_scale(sw: u32, work_h: u32, scale: f32) -> f32 {
    let frame = scale_u32(wm::TITLE_H as u32, scale) + scale_u32(wm::BORDER as u32, scale);
    effective_win_scale(SETTINGS_W, SETTINGS_H, sw, work_h.saturating_sub(frame), scale)
}

#[inline]
fn to_logical_i32(phys: i16, scale: f32) -> i32 {
    ((phys as f32) / scale).floor() as i32
}

#[allow(clippy::too_many_arguments)]
fn set_root_wallpaper(
    conn: &RustConnection,
    root: Window,
    depth: u8,
    w: u32,
    h: u32,
    xrootpmap_atom: Atom,
    preset: usize,
    custom_wp: Option<&str>,
    prev_pixmap: &mut Option<Pixmap>,
    retired_pixmaps: &mut Vec<(Pixmap, Instant)>,
) -> (BackdropBlur, u32) {
    let mut wp = Canvas::new(w, h);
    let loaded_custom = custom_wp
        .and_then(|p| wallpaper::draw_custom(&mut wp, Path::new(p)).ok())
        .is_some();
    if !loaded_custom {
        wallpaper::draw_preset(&mut wp, preset);
    }
    let seed = if preset == 0 && !loaded_custom {
        th::DAWN_SEED
    } else {
        th::extract_wallpaper_seed(&wp.data, w, h)
    };
    let backdrop = BackdropBlur::from_wallpaper(&wp);

    let Ok(pixmap) = conn.generate_id() else { return (backdrop, seed) };
    let Ok(gc) = conn.generate_id() else { return (backdrop, seed) };
    if !conn.create_pixmap(depth, pixmap, root, w as u16, h as u16)
        .is_ok_and(|cookie| cookie.check().is_ok()) {
        return (backdrop, seed);
    }
    if !conn.create_gc(gc, pixmap, &CreateGCAux::new()).is_ok_and(|cookie| cookie.check().is_ok()) {
        let _ = conn.free_pixmap(pixmap);
        return (backdrop, seed);
    }
    wp.put_to_x11(conn, pixmap, gc, depth);
    let _ = conn.free_gc(gc);

    let _ = conn.change_window_attributes(
        root,
        &ChangeWindowAttributesAux::new().background_pixmap(pixmap),
    );
    if xrootpmap_atom != 0 {
        let _ = conn.change_property32(
            PropMode::REPLACE,
            root,
            xrootpmap_atom,
            AtomEnum::PIXMAP,
            &[pixmap],
        );
    }
    let _ = conn.clear_area(false, root, 0, 0, w as u16, h as u16);
    // Publish the new root background and _XROOTPMAP_ID before freeing the old pixmap
    // so external apps reading the root pixmap do not race into BadDrawable.
    let _ = conn.flush();
    if let Some(old) = prev_pixmap.replace(pixmap) {
        retired_pixmaps.push((old, Instant::now() + RETIRED_PIXMAP_GRACE));
        while retired_pixmaps.len() > MAX_RETIRED_PIXMAPS {
            let (oldest, _) = retired_pixmaps.remove(0);
            let _ = conn.free_pixmap(oldest);
        }
        let _ = conn.flush();
    }
    (backdrop, seed)
}

#[allow(clippy::too_many_arguments)]
fn sync_dock_window(
    conn: &RustConnection,
    dock_win: Window,
    layout: &DockLayout,
    dock_canvas: &mut Canvas,
    sw: u32,
    sh: u32,
    dock_h: u32,
    ui_scale: f32,
    dock_x_ref: &mut i32,
    dock_y_ref: &mut u32,
    phys_dock_w_ref: &mut u32,
    force_shape: bool,
) {
    let phys_w = scale_u32(layout.pill_w as u32, ui_scale);
    let dx = ((sw as i32 - phys_w as i32) / 2).max(8);
    let dy = sh.saturating_sub(dock_h + scale_u32(DOCK_MARGIN_B as u32, ui_scale));
    if force_shape || dx != *dock_x_ref || dy != *dock_y_ref || phys_w != *phys_dock_w_ref {
        *dock_x_ref = dx;
        *dock_y_ref = dy;
        *phys_dock_w_ref = phys_w;
        dock_canvas.resize(phys_w, dock_h);
        let _ = conn.configure_window(
            dock_win,
            &ConfigureWindowAux::new()
                .x(dx)
                .y(dy as i32)
                .width(phys_w)
                .height(dock_h),
        );
        apply_rounded_shape(
            conn,
            dock_win,
            phys_w,
            dock_h,
            scale_i32(DOCK_RADIUS, ui_scale),
        );
    }
}

fn wait_events_or_timeout(x11_fd: i32, notify: &NotifyServer, timeout_ms: i32) -> bool {
    let [wake, local] = notify.fds();
    let mut fds = [x11_fd, wake, local].map(|fd| libc::pollfd {
        fd, events: libc::POLLIN, revents: 0,
    });
    if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout_ms) } < 0 {
        return std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted;
    }
    fds.iter().all(|fd| fd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) == 0)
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

fn compute_launcher_pos(
    dock_x: i32,
    dock_y: u32,
    dock_layout: &DockLayout,
    ui_scale: f32,
    sw: u32,
    bar_h: u32,
    phys_launch_w: u32,
    phys_launch_h: u32,
) -> (u32, u32) {
    let tile_cx = if let Some(Some(ix)) = dock_layout.item_xs.first() {
        dock_x + scale_i32(*ix + DOCK_TILE / 2, ui_scale)
    } else {
        (sw as i32) / 2
    };
    let max_x = (sw as i32 - phys_launch_w as i32 - 8).max(8);
    let lx = (tile_cx - (phys_launch_w as i32) / 2).clamp(8, max_x) as u32;
    let ly = (dock_y as i32 - phys_launch_h as i32 - scale_i32(10, ui_scale))
        .max(bar_h as i32 + 6) as u32;
    (lx, ly)
}

fn launcher_scroll_from_y(ey: i32, total: usize) -> usize {
    let max_scroll = total.saturating_sub(LAUNCHER_MAX_ROWS);
    if max_scroll == 0 {
        return 0;
    }
    let track_y = LAUNCHER_LIST_Y + 2;
    let track_h = (LAUNCHER_MAX_ROWS as i32) * LAUNCHER_ROW_H - 8;
    let frac = ((ey - track_y) as f32 / track_h.max(1) as f32).clamp(0.0, 1.0);
    (frac * max_scroll as f32).round() as usize
}

fn load_all_apps() -> Vec<AppEntry> {
    let mut apps = scan_applications();
    apps.insert(
        0,
        AppEntry {
            desktop_id: "__rustx_settings__".to_string(),
            wm_class: String::new(),
            name: "RustX Settings".to_string(),
            comment: "Wallpaper, scaling, XRandR resolution, keyboard & updates".to_string(),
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

fn acquire_pointer_grab(
    conn: &RustConnection,
    grab_owner: &mut Option<Window>,
    win: Window,
    owner_events: bool,
    event_mask: EventMask,
    cursor: Cursor,
) -> bool {
    let ok = conn
        .grab_pointer(
            owner_events,
            win,
            event_mask,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
            x11rb::NONE,
            cursor,
            x11rb::CURRENT_TIME,
        )
        .ok()
        .and_then(|c| c.reply().ok())
        .is_some_and(|r| r.status == GrabStatus::SUCCESS);
    if ok {
        *grab_owner = Some(win);
    }
    ok
}

fn release_pointer_grab(conn: &RustConnection, grab_owner: &mut Option<Window>, win: Window) {
    if *grab_owner == Some(win) {
        let _ = conn.ungrab_pointer(x11rb::CURRENT_TIME);
        *grab_owner = None;
    }
}

fn release_any_pointer_grab(conn: &RustConnection, grab_owner: &mut Option<Window>) {
    if grab_owner.take().is_some() {
        let _ = conn.ungrab_pointer(x11rb::CURRENT_TIME);
    }
}

#[allow(clippy::too_many_arguments)]
fn save_current_settings(
    wp: usize,
    custom: &Option<String>,
    custom_wallpapers: &[String],
    scale: f32,
    kbd: &str,
    kbd_layouts: &[String],
    accent: usize,
    theme_seed: Option<u32>,
    transparency: bool,
    scheme: SchemePref,
    reduce_motion: bool,
) {
    save_shell_settings(&ShellSettings {
        wallpaper: wp,
        custom_wallpaper: custom.clone(),
        custom_wallpapers: custom_wallpapers.to_vec(),
        scale,
        keyboard_layout: kbd.to_string(),
        keyboard_layouts: kbd_layouts.to_vec(),
        accent,
        theme_seed,
        transparency,
        scheme,
        reduce_motion,
    });
}

fn open_rustx_trash(launches: &mut apps::Launches) {
    let cmd = if Path::new("/usr/local/bin/rustx-files").is_file() {
        "/usr/local/bin/rustx-files --trash"
    } else {
        "rustx-files --trash"
    };
    launches.launch(cmd, false);
}

#[allow(clippy::too_many_arguments)]
fn refresh_desktop_backdrop(
    conn: &RustConnection,
    gc: Gcontext,
    root: Window,
    depth: u8,
    sw: u32,
    sh: u32,
    xrootpmap_atom: Atom,
    active_wp: usize,
    custom_wp: Option<&str>,
    prev_wp_pixmap: &mut Option<Pixmap>,
    retired_wp_pixmaps: &mut Vec<(Pixmap, Instant)>,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    live_toasts: &mut [LiveToast],
    ui_scale: f32,
    active_accent: usize,
    theme_scheme: th::ColorScheme,
    wp_seed: &mut u32,
    active_theme: &mut th::AccentPalette,
    wm: &mut WindowManager,
) -> BackdropBlur {
    let (backdrop, seed) = set_root_wallpaper(
        conn,
        root,
        depth,
        sw,
        sh,
        xrootpmap_atom,
        active_wp,
        custom_wp,
        prev_wp_pixmap,
        retired_wp_pixmaps,
    );
    *wp_seed = seed;
    *active_theme = resolve_active_theme(active_accent, seed, theme_scheme);
    publish_x11_resources(conn, root, ui_scale, active_theme.seed, theme_scheme);
    wm.set_accent(conn, fonts, *active_theme);
    let all_idx: Vec<usize> = (0..live_toasts.len()).collect();
    redraw_toasts_at(
        conn,
        gc,
        depth,
        fonts,
        icons,
        &backdrop,
        live_toasts,
        &all_idx,
        *active_theme,
    );
    backdrop
}

fn toast_scale(sw: u32, work_h: u32, scale: f32) -> f32 {
    // Reserve space for the entire stack; existing toasts don't shrink as more arrive.
    scale.min(sw.saturating_sub(8) as f32 / (TOAST_W + 14) as f32)
        .min(work_h.saturating_sub(4) as f32 / (3 * TOAST_H + 32) as f32)
        .max(0.25)
}

fn layout_toasts(
    conn: &RustConnection,
    toasts: &mut [LiveToast],
    sw: u32,
    bar_h: u32,
    scale: f32,
    springs: &mut SpringPool,
) -> Vec<usize> {
    let tw = scale_u32(TOAST_W as u32, scale);
    let th = scale_u32(TOAST_H as u32, scale);
    let gap = scale_i32(10, scale);
    // GNOME Shell top-center toast placement (keep exact TOAST_W x TOAST_H geometry!)
    let x = ((sw as i32 - tw as i32) / 2).max(8);
    let mut y = bar_h as i32 + scale_i32(12, scale);
    let mut moved = Vec::new();
    for idx in (0..toasts.len()).rev() {
        if toasts[idx].exiting {
            continue;
        }
        toasts[idx].scale = scale;
        if (toasts[idx].canvas.width, toasts[idx].canvas.height) != (tw, th) {
            toasts[idx].canvas.resize(tw, th);
            apply_rounded_shape(conn, toasts[idx].win, tw, th, scale_i32(TOAST_RADIUS, scale));
        }
        let target_changed = toasts[idx].target_y != y || toasts[idx].x != x;
        toasts[idx].target_y = y;
        let key = toast_y_key(toasts[idx].id);
        springs.set_target(key, y as f32, SNAPPY);
        let next_y = springs.get_or(key, y as f32).round() as i32;
        if target_changed {
            toasts[idx].x = x;
            toasts[idx].anim_y = next_y as f32;
            toasts[idx].y = next_y;
            moved.push(idx);
        }
        let _ = conn.configure_window(
            toasts[idx].win,
            &ConfigureWindowAux::new()
                .x(x)
                .y(next_y)
                .width(tw)
                .height(th)
                .stack_mode(StackMode::ABOVE),
        );
        y += th as i32 + gap;
    }
    let _ = conn.flush();
    moved
}

#[allow(clippy::too_many_arguments)]
fn redraw_toasts_at(
    conn: &RustConnection,
    gc: Gcontext,
    depth: u8,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    backdrop: &BackdropBlur,
    toasts: &mut [LiveToast],
    indices: &[usize],
    accent: th::AccentPalette,
) {
    for &idx in indices {
        if let Some(t) = toasts.get_mut(idx) {
            draw_toast(t, fonts, icons, backdrop, accent);
            t.canvas.put_to_x11(conn, t.win, gc, depth);
        }
    }
    let _ = conn.flush();
}

#[allow(clippy::too_many_arguments)]
fn push_toast(
    conn: &RustConnection,
    gc: Gcontext,
    screen: &Screen,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    backdrop: &BackdropBlur,
    toasts: &mut Vec<LiveToast>,
    ev: ToastEvent,
    sw: u32,
    bar_h: u32,
    scale: f32,
    accent: th::AccentPalette,
    springs: &mut SpringPool,
) {
    if ev.close_only {
        if let Some(pos) = toasts.iter().position(|t| t.id == ev.id) {
            let t = toasts.remove(pos);
            let _ = conn.destroy_window(t.win);
            let moved = layout_toasts(conn, toasts, sw, bar_h, scale, springs);
            redraw_toasts_at(conn, gc, screen.root_depth, fonts, icons, backdrop, toasts, &moved, accent);
        }
        return;
    }

    if let Some(index) = toasts.iter().position(|t| t.id == ev.id) {
        let was_exiting = toasts[index].exiting;
        {
            let t = &mut toasts[index];
            t.summary = ev.summary;
            t.body = ev.body;
            t.icon_name = ev.icon_name;
            t.exiting = false;
            t.expires_at = Instant::now() + Duration::from_millis(ev.timeout_ms);
        }
        if was_exiting {
            let mut moved = layout_toasts(conn, toasts, sw, bar_h, scale, springs);
            if !moved.contains(&index) {
                moved.push(index);
            }
            redraw_toasts_at(conn, gc, screen.root_depth, fonts, icons, backdrop, toasts, &moved, accent);
        } else {
            redraw_toasts_at(conn, gc, screen.root_depth, fonts, icons, backdrop, toasts, &[index], accent);
        }
        return;
    }
    while toasts.len() >= 3 {
        let old = toasts.remove(0);
        let _ = conn.destroy_window(old.win);
    }

    let tw = scale_u32(TOAST_W as u32, scale);
    let th_px = scale_u32(TOAST_H as u32, scale);
    let start_y = bar_h as i32 - scale_i32(18, scale);
    let init_x = ((sw as i32 - tw as i32) / 2).max(8);
    let Ok(win) = conn.generate_id() else { return };
    if conn
        .create_window(
            screen.root_depth,
            win,
            screen.root,
            init_x as i16,
            start_y as i16,
            tw as u16,
            th_px as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &CreateWindowAux::new()
                .background_pixel(accent.bg_header)
                .bit_gravity(Gravity::NORTH_WEST)
                .override_redirect(1)
                .event_mask(EventMask::EXPOSURE | EventMask::BUTTON_PRESS | EventMask::POINTER_MOTION | EventMask::LEAVE_WINDOW),
        )
        .is_err()
    {
        return;
    }
    apply_rounded_shape(conn, win, tw, th_px, scale_i32(TOAST_RADIUS, scale));

    springs.snap(toast_y_key(ev.id), start_y as f32);
    let toast = LiveToast {
        id: ev.id,
        scale,
        win,
        x: init_x,
        y: start_y,
        target_y: bar_h as i32 + scale_i32(12, scale),
        anim_y: start_y as f32,
        exiting: false,
        icon_name: ev.icon_name,
        summary: ev.summary,
        body: ev.body,
        expires_at: Instant::now() + Duration::from_millis(ev.timeout_ms),
        close_hover: false,
        canvas: Canvas::new(tw, th_px),
    };
    toasts.push(toast);
    let moved = layout_toasts(conn, toasts, sw, bar_h, scale, springs);
    let mut to_draw = moved;
    let last_idx = toasts.len() - 1;
    if !to_draw.contains(&last_idx) {
        to_draw.push(last_idx);
    }
    let _ = conn.map_window(win);
    redraw_toasts_at(conn, gc, screen.root_depth, fonts, icons, backdrop, toasts, &to_draw, accent);
}

enum UpdateWorkerMsg {
    Checked(Result<(bool, String), String>),
    Applied(Result<String, String>),
}

fn spawn_update_cmd(apply: bool, tx: mpsc::Sender<UpdateWorkerMsg>) {
    std::thread::spawn(move || {
        let (arg, timeout) = if apply {
            ("--apply", UPDATE_APPLY_TIMEOUT)
        } else {
            ("--check", UPDATE_CHECK_TIMEOUT)
        };
        let mut cmd = Command::new("/usr/local/bin/rustx-update");
        cmd.arg(arg);
        match run_command_with_timeout(&mut cmd, timeout, None) {
            Ok((status, stdout, stderr)) => {
                let txt = format!("{stdout}{stderr}")
                    .lines()
                    .last()
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let code = status.code().unwrap_or(-1);
                if apply {
                    if status.success() {
                        let _ = tx.send(UpdateWorkerMsg::Applied(Ok(if txt.is_empty() {
                            "Update installed! Restarting...".to_string()
                        } else {
                            txt
                        })));
                    } else {
                        let _ = tx.send(UpdateWorkerMsg::Applied(Err(if txt.is_empty() {
                            "Update failed".to_string()
                        } else {
                            txt
                        })));
                    }
                } else if code == 10 {
                    let _ = tx.send(UpdateWorkerMsg::Checked(Ok((
                        true,
                        if txt.is_empty() { "Update available!".to_string() } else { txt },
                    ))));
                } else if status.success() {
                    let _ = tx.send(UpdateWorkerMsg::Checked(Ok((
                        false,
                        if txt.is_empty() { "rustx-web is up to date".to_string() } else { txt },
                    ))));
                } else {
                    let _ = tx.send(UpdateWorkerMsg::Checked(Err(if txt.is_empty() {
                        "Update check failed".to_string()
                    } else {
                        txt
                    })));
                }
            }
            Err(err) => {
                let msg = match err {
                    CmdExecError::Spawn(e) => format!("rustx-update unavailable: {e}"),
                    CmdExecError::Timeout(d) => format!("rustx-update timed out after {}s", d.as_secs()),
                    CmdExecError::Cancelled => "rustx-update cancelled".to_string(),
                    CmdExecError::Wait(e) => format!("rustx-update failed: {e}"),
                };
                let _ = tx.send(if apply {
                    UpdateWorkerMsg::Applied(Err(msg))
                } else {
                    UpdateWorkerMsg::Checked(Err(msg))
                });
            }
        }
    });
}

fn main() {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--kiosk") {
        let first = args.next();
        let leading_flag = first.as_deref() == Some("--keep-alive");
        let exec = if leading_flag { args.next() } else { first };
        let (command, keep_alive) = match (exec.as_deref(), args.next(), args.next()) {
            (Some("--exec"), Some(command), flag)
                if !command.trim().is_empty()
                    && matches!(flag.as_deref(), None | Some("--keep-alive"))
                    && !(leading_flag && flag.is_some())
                    && args.next().is_none() =>
            {
                (command, leading_flag || flag.is_some())
            }
            _ => {
                eprintln!("Usage: rustx-shell --kiosk --exec <command> [--keep-alive]");
                std::process::exit(2);
            }
        };
        match kiosk::run(&command, keep_alive) {
            Ok(true) => {}
            Ok(false) => std::process::exit(75),
            Err(error) => {
                eprintln!("rustx-shell kiosk: {error}");
                std::process::exit(1);
            }
        }
        return;
    }
    let toggle_signal = Arc::new(AtomicBool::new(false));
    let _ = signal_hook::flag::register(SIGUSR1, Arc::clone(&toggle_signal));
    let reload_signal = Arc::new(AtomicBool::new(false));
    let _ = signal_hook::flag::register(SIGUSR2, Arc::clone(&reload_signal));
    let stop = Arc::new(AtomicBool::new(false));
    for signal in [libc::SIGINT, libc::SIGTERM] {
        let _ = signal_hook::flag::register(signal, Arc::clone(&stop));
    }

    let (conn, screen_num) = {
        let mut attempt = 0;
        loop {
            match x11rb::connect(None) {
                Ok(c) => break c,
                Err(e) => {
                    attempt += 1;
                    if attempt >= 30 {
                        eprintln!("rustx-shell: failed to connect to X11: {}", e);
                        std::process::exit(1);
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    };

    let x11_fd = conn.stream().as_raw_fd();
    let screen = conn.setup().roots[screen_num].clone();
    let mut clipboard = match clipboard::Clipboard::new(&conn, screen.root) {
        Ok(clipboard) => Some(clipboard),
        Err(error) => {
            eprintln!("Clipboard history unavailable: {error}");
            None
        }
    };
    let (shot_tx, shot_rx) = mpsc::channel();
    let mut screenshot_running = false;
    let mut screenshot_popup = None;
    let mut sw = screen.width_in_pixels as u32;
    let mut sh = screen.height_in_pixels as u32;
    let depth = screen.root_depth;
    let _ = conn.randr_select_input(screen.root, NotifyMask::SCREEN_CHANGE);

    let xrootpmap_atom = conn
        .intern_atom(false, b"_XROOTPMAP_ID")
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.atom)
        .unwrap_or(0);

    settings::capture_startup_env_scheme();
    let shell_cfg = load_shell_settings();
    let mut transparency = shell_cfg.transparency;
    let mut scheme_pref = shell_cfg.scheme;
    let mut theme_scheme = scheme_pref.resolve();
    let mut persisted_reduce_motion = shell_cfg.reduce_motion;
    let mut reduce_motion_env_override = settings::env_reduce_motion_is_on();
    let mut reduce_motion = persisted_reduce_motion || reduce_motion_env_override;
    let mut springs = SpringPool::with_reduced_motion(reduce_motion);
    let mut active_wp = shell_cfg.wallpaper;
    let mut custom_wp = shell_cfg.custom_wallpaper;
    let mut custom_wp_saved = shell_cfg.custom_wallpapers;
    let mut ui_scale = shell_cfg.scale;
    let mut active_kbd = shell_cfg.keyboard_layout;
    let mut kbd_layouts = shell_cfg.keyboard_layouts;
    let mut active_accent = shell_cfg.accent;
    let mut custom_wps = build_custom_wallpaper_list(custom_wp.as_deref(), &custom_wp_saved);
    let mut kbd_add_open = false;
    let mut kbd_add_scroll = 0usize;
    let mut wp_dialog: Option<FileDialog> = None;
    let mut current_trash_count = trash_count();
    // Claim the display before changing the keyboard, wallpaper or X resources.
    let mut bar_scale = panel::bar_scale(sw, ui_scale);
    let mut bar_h = scale_u32(TOP_BAR_H, bar_scale);
    let mut dock_h = scale_u32(DOCK_H, ui_scale);
    let mut dock_reserve_h = dock_h + scale_u32((DOCK_MARGIN_B + 4) as u32, ui_scale);
    let mut wm = match WindowManager::new(&conn, &screen, bar_h as i32, dock_reserve_h as i32, ui_scale) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("rustx-shell: WM init failed: {}", e);
            std::process::exit(1);
        }
    };

    apply_keyboard_layout(&active_kbd);
    let mut keymap_cache = KeymapCache::load(&conn);
    let mut prev_wp_pixmap: Option<Pixmap> = None;
    let mut retired_wp_pixmaps: Vec<(Pixmap, Instant)> = Vec::new();
    let mut wp_resize_due: Option<Instant> = None;
    let (mut backdrop, mut wp_seed) = set_root_wallpaper(
        &conn,
        screen.root,
        depth,
        sw,
        sh,
        xrootpmap_atom,
        active_wp,
        custom_wp.as_deref(),
        &mut prev_wp_pixmap,
        &mut retired_wp_pixmaps,
    );
    let mut active_theme = resolve_active_theme(active_accent, wp_seed, theme_scheme);
    publish_x11_resources(&conn, screen.root, ui_scale, active_theme.seed, theme_scheme);
    if shell_cfg.theme_seed != Some(active_theme.seed) {
        save_current_settings(
            active_wp,
            &custom_wp,
            &custom_wp_saved,
            ui_scale,
            &active_kbd,
            &kbd_layouts,
            active_accent,
            Some(active_theme.seed),
            transparency,
            scheme_pref,
            persisted_reduce_motion,
        );
    }

    let mut fonts = FontCache::new();
    wm.set_accent(&conn, &mut fonts, active_theme);
    wm.set_reduce_motion(&conn, &mut fonts, reduce_motion);
    let mut icons = IconCache::new();
    let mut wp_thumbs: Option<WallpaperThumbs> = None;
    let mut sys_info = SystemInfo::collect(sw, sh, ui_scale);
    let mut apps_mtime = apps_dirs_mtime();
    let mut all_apps = load_all_apps();
    let mut pinned_apps = load_pinned_apps(&all_apps);

    let mut work_h = sh.saturating_sub(bar_h + dock_reserve_h).max(1);
    let mut launch_scale = effective_win_scale(LAUNCHER_W, LAUNCHER_H, sw, work_h, ui_scale);
    let mut phys_launch_w = scale_u32(LAUNCHER_W, launch_scale);
    let mut phys_launch_h = scale_u32(LAUNCHER_H, launch_scale);
    let mut settings_scale = settings_window_scale(sw, work_h, ui_scale);
    let mut phys_settings_w = scale_u32(SETTINGS_W, settings_scale);
    let mut phys_settings_h = scale_u32(SETTINGS_H, settings_scale);

    wm.set_accent(&conn, &mut fonts, active_theme);

    let ctx_win = conn.generate_id().unwrap();
    let popup_win = conn.generate_id().unwrap();
    let bar_win = conn.generate_id().unwrap();
    conn.create_window(
        depth,
        bar_win,
        screen.root,
        0,
        0,
        sw as u16,
        bar_h as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(active_theme.bg_deep)
            .bit_gravity(Gravity::NORTH_WEST)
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

    let launch_win = conn.generate_id().unwrap();
    let mut lx = sw.saturating_sub(phys_launch_w) / 2;
    let mut ly = sh.saturating_sub(phys_launch_h) / 2;
    conn.create_window(
        depth,
        launch_win,
        screen.root,
        lx as i16,
        ly as i16,
        phys_launch_w as u16,
        phys_launch_h as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(active_theme.bg_sidebar)
            .bit_gravity(Gravity::NORTH_WEST)
            .override_redirect(1)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::POINTER_MOTION
                    | EventMask::LEAVE_WINDOW
                    | EventMask::KEY_PRESS,
            ),
    )
    .unwrap();

    conn.create_window(
        depth,
        ctx_win,
        screen.root,
        0,
        0,
        CTX_W as u16,
        120,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(active_theme.bg_sidebar)
            .bit_gravity(Gravity::NORTH_WEST)
            .override_redirect(1)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::POINTER_MOTION
                    | EventMask::LEAVE_WINDOW
                    | EventMask::KEY_PRESS,
            ),
    )
    .unwrap();

    conn.create_window(
        depth,
        popup_win,
        screen.root,
        0,
        0,
        240,
        240,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(active_theme.bg_sidebar)
            .bit_gravity(Gravity::NORTH_WEST)
            .override_redirect(1)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::POINTER_MOTION
                    | EventMask::LEAVE_WINDOW
                    | EventMask::KEY_PRESS,
            ),
    )
    .unwrap();

    let settings_win = conn.generate_id().unwrap();
    let sx = sw.saturating_sub(phys_settings_w) / 2;
    let sy = sh.saturating_sub(phys_settings_h) / 2;
    conn.create_window(
        depth,
        settings_win,
        screen.root,
        sx as i16,
        sy as i16,
        phys_settings_w as u16,
        phys_settings_h as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(active_theme.bg_base)
            .bit_gravity(Gravity::NORTH_WEST)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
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

    let dock_win = conn.generate_id().unwrap();
    let tooltip_win = conn.generate_id().unwrap();
    wm.set_shell_windows(&[bar_win, launch_win, ctx_win, popup_win]);
    wm.adopt_existing_windows(&conn, &mut fonts);
    wm.sync_client_icons(&conn, &mut fonts, &all_apps);

    let mut dock_slots = build_dock_slots(&pinned_apps, &all_apps, &wm, current_trash_count);
    let mut dock_layout = compute_dock_layout(&dock_slots, sw, ui_scale);
    let mut phys_dock_w = scale_u32(dock_layout.pill_w as u32, ui_scale);
    let mut dock_x = ((sw as i32 - phys_dock_w as i32) / 2).max(8);
    let mut dock_y = sh.saturating_sub(dock_h + scale_u32(DOCK_MARGIN_B as u32, ui_scale));

    conn.create_window(
        depth,
        dock_win,
        screen.root,
        dock_x as i16,
        dock_y as i16,
        phys_dock_w as u16,
        dock_h as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(active_theme.bg_deep)
            .bit_gravity(Gravity::NORTH_WEST)
            .override_redirect(1)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::POINTER_MOTION
                    | EventMask::LEAVE_WINDOW,
            ),
    )
    .unwrap();
    apply_rounded_shape(&conn, dock_win, phys_dock_w, dock_h, scale_i32(DOCK_RADIUS, ui_scale));
    let _ = conn.map_window(dock_win);

    conn.create_window(
        depth,
        tooltip_win,
        screen.root,
        0,
        0,
        80,
        scale_u32(TOOLTIP_H as u32, ui_scale) as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(active_theme.bg_deep)
            .bit_gravity(Gravity::NORTH_WEST)
            .override_redirect(1)
            .event_mask(EventMask::EXPOSURE),
    )
    .unwrap();

    wm.set_shell_windows(&[bar_win, dock_win, tooltip_win, launch_win, ctx_win, popup_win]);
    if let Some(client) = wm.active {
        if wm.clients.iter().any(|c| c.client == client && c.fullscreen) {
            wm.focus_client(&conn, &mut fonts, client);
        }
    }
    let gc = conn.generate_id().unwrap();
    let _ = conn.create_gc(gc, bar_win, &CreateGCAux::new());

    let cur_default = wm.cursors.default;
    let cur_pointer = wm.cursors.pointer;
    let cur_text = wm.cursors.text;
    set_win_cursor(&conn, bar_win, cur_default);
    set_win_cursor(&conn, dock_win, cur_default);
    set_win_cursor(&conn, tooltip_win, cur_default);
    set_win_cursor(&conn, launch_win, cur_default);
    set_win_cursor(&conn, ctx_win, cur_default);
    set_win_cursor(&conn, popup_win, cur_default);
    set_win_cursor(&conn, settings_win, cur_default);

    let notify_srv = NotifyServer::start().expect("desktop event wakeup");
    let mut launches = apps::Launches::default();
    let mut live_toasts: Vec<LiveToast> = Vec::new();
    let mut notification_scale = toast_scale(sw, work_h, ui_scale);
    let (upd_tx, upd_rx) = mpsc::channel::<UpdateWorkerMsg>();

    let mut bar_canvas = Canvas::new(sw, bar_h);
    let mut dock_canvas = Canvas::new(phys_dock_w, dock_h);
    let mut tooltip_canvas: Option<Canvas> = None;
    let mut launch_canvas: Option<Canvas> = None;
    let mut ctx_canvas: Option<Canvas> = None;
    let mut popup_canvas: Option<Canvas> = None;
    let mut settings_canvas: Option<Canvas> = None;

    let mut scale_preview = ui_scale;
    let mut slider_drag = false;
    let mut scale_apply_req: Option<f32> = None;
    let mut update_status = String::new();
    let mut update_started = None::<Instant>;
    let mut update_ready = false;

    let mut bar_hover = BarHit::None;
    let mut dock_hover: Option<usize> = None;
    let mut tooltip_slot: Option<usize> = None;
    let mut tooltip_label = String::new();
    let mut tooltip_x = 0i32;
    let mut tooltip_y = 0i32;
    let mut tooltip_w = 1u32;
    let mut tooltip_h = scale_u32(TOOLTIP_H as u32, ui_scale);
    let mut launcher_open = false;
    let mut launcher_pin_hover: Option<usize> = None;
    let mut launch_scroll: usize = 0;
    let mut launch_sb_drag = false;
    let mut launch_sb_hover = false;
    let mut ctx_menu: Option<CtxMenuState> = None;
    let mut ctx_x = 0i32;
    let mut ctx_y = 0i32;
    let mut active_popup = TopPopup::None;
    let mut popup_scale = 1.0f32;
    let mut popup_x = 0i32;
    let mut popup_y = 0i32;
    let mut popup_w = 1u32;
    let mut popup_h = 1u32;

    let mut settings_open = false;
    let mut settings_tab = SettingsTab::Appearance;
    let mut settings_hover = SettingsHit::None;
    let mut was_animating = false;
    let mut was_wm_animating = false;
    let mut last_wm_spring_tick = Instant::now();
    let mut prev_launcher_open = false;
    let mut prev_popup_kind: u8 = 0;
    let mut prev_selected: usize = 0;
    let mut prev_launch_scroll: usize = 0;
    let mut prev_settings_tab = SettingsTab::Appearance;
    let mut prev_settings_hover = SettingsHit::None;
    let mut prev_slider_drag = false;
    let mut prev_popup_hover_y: Option<f32> = None;
    let mut last_bar_ws = [0.0f32; 4];
    let mut last_dock_anim: Vec<(f32, f32, f32)> = Vec::new();
    let mut last_launch_anim = (1.0f32, LAUNCHER_LIST_Y as f32);
    let mut last_popup_anim = (1.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut last_settings_anim = (0.0f32, 1.0f32, 0.0f32, 0.0f32, 6.0f32, [1.0f32; th::ACCENT_COUNT]);
    springs.snap(panel::ws_pill_key(wm.current_workspace), 1.0);
    springs.snap(KEY_LAUNCHER_OPEN, 1.0);
    springs.snap(KEY_LAUNCHER_SEL_Y, LAUNCHER_LIST_Y as f32);
    springs.snap(KEY_POPUP_OPEN, 1.0);
    springs.snap(KEY_SETTINGS_SIDEBAR_Y, settings_tab.sidebar_y());
    springs.snap(KEY_SETTINGS_TAB_FADE, 1.0);
    springs.snap(KEY_SETTINGS_SWITCH_TRANSP, if transparency { 1.0 } else { 0.0 });
    springs.snap(KEY_SETTINGS_SWITCH_REDUCE, if reduce_motion { 1.0 } else { 0.0 });
    springs.snap(KEY_SETTINGS_SLIDER_KNOB, 6.0);
    for i in 0..th::ACCENT_COUNT {
        springs.snap(key_settings_accent_scale(i), if i == active_accent { 1.06 } else { 1.0 });
    }
    let mut query = String::new();
    let mut selected: usize = 0;
    let (init_lx, init_ly) = compute_launcher_pos(
        dock_x,
        dock_y,
        &dock_layout,
        ui_scale,
        sw,
        bar_h,
        phys_launch_w,
        phys_launch_h,
    );
    lx = init_lx;
    ly = init_ly;
    let _ = conn.configure_window(
        launch_win,
        &ConfigureWindowAux::new().x(lx as i32).y(ly as i32),
    );
    let mut last_clock = Local::now().format("%a %b %-d  %H:%M").to_string();
    let mut last_clock_tick = Instant::now();
    let mut ram_str = read_ram_usage_mb();
    let mut last_ram_tick = Instant::now();
    let mut last_active_title: Option<String> = None;
    let mut last_active_icon: Option<String> = None;
    let mut last_min_count: usize = 0;
    let mut last_ws_occ = wm.workspace_occupied();
    let mut last_cur_ws = wm.current_workspace;

    let mut bar_dirty = true;
    let mut dock_dirty = true;
    let mut tooltip_dirty = false;
    let mut launch_dirty = false;
    let mut ctx_dirty = false;
    let mut popup_dirty = false;
    let mut settings_dirty = false;
    let mut bar_expose: Option<(i32, i32, i32, i32)> = None;
    let mut dock_expose: Option<(i32, i32, i32, i32)> = None;
    let mut tooltip_expose: Option<(i32, i32, i32, i32)> = None;
    let mut launch_expose: Option<(i32, i32, i32, i32)> = None;
    let mut ctx_expose: Option<(i32, i32, i32, i32)> = None;
    let mut popup_expose: Option<(i32, i32, i32, i32)> = None;
    let mut settings_expose: Option<(i32, i32, i32, i32)> = None;
    let mut force_dock_sync = false;

    let mut grab_owner: Option<Window> = None;

    let hide_tooltip = |conn: &RustConnection,
                        tooltip_win: Window,
                        tooltip_slot: &mut Option<usize>,
                        tooltip_canvas: &mut Option<Canvas>,
                        tooltip_dirty: &mut bool| {
        if tooltip_slot.take().is_some() {
            *tooltip_canvas = None;
            *tooltip_dirty = false;
            let _ = conn.unmap_window(tooltip_win);
        }
    };

    #[allow(clippy::too_many_arguments)]
    let open_launcher = |conn: &RustConnection,
                         launch_win: Window,
                         lx_ref: &mut u32,
                         ly_ref: &mut u32,
                         dock_x: i32,
                         dock_y: u32,
                         dock_layout: &DockLayout,
                         ui_scale: f32,
                         sw: u32,
                         bar_h: u32,
                         phys_launch_w: u32,
                         phys_launch_h: u32,
                         launch_scale: f32,
                         launcher_open: &mut bool,
                         launcher_pin_hover: &mut Option<usize>,
                         launch_canvas: &mut Option<Canvas>,
                         launch_scroll: &mut usize,
                         launch_sb_drag: &mut bool,
                         launch_sb_hover: &mut bool,
                         all_apps: &mut Vec<AppEntry>,
                         apps_mtime: &mut (Option<SystemTime>, Option<SystemTime>),
                         query: &mut String,
                         selected: &mut usize,
                         bar_dirty: &mut bool,
                         dock_dirty: &mut bool,
                         launch_dirty: &mut bool,
                         force_dock_sync: &mut bool,
                         grab_owner: &mut Option<Window>,
                         wm: &WindowManager,
                         cur_default: Cursor| {
        let cur_mtime = apps_dirs_mtime();
        if cur_mtime != *apps_mtime {
            *all_apps = load_all_apps();
            *apps_mtime = cur_mtime;
            *force_dock_sync = true;
        }
        let (nlx, nly) = compute_launcher_pos(
            dock_x,
            dock_y,
            dock_layout,
            ui_scale,
            sw,
            bar_h,
            phys_launch_w,
            phys_launch_h,
        );
        let _ = conn.configure_window(
            launch_win,
            &ConfigureWindowAux::new()
                .x(nlx as i32)
                .y(nly as i32)
                .stack_mode(StackMode::ABOVE),
        );
        apply_rounded_shape(
            conn,
            launch_win,
            phys_launch_w,
            phys_launch_h,
            scale_i32(LAUNCHER_RADIUS, launch_scale),
        );
        let _ = conn.map_window(launch_win);
        let _ = conn.configure_window(launch_win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
        let _ = conn.set_input_focus(InputFocus::POINTER_ROOT, launch_win, x11rb::CURRENT_TIME);
        if !acquire_pointer_grab(
            conn,
            grab_owner,
            launch_win,
            true,
            EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION,
            cur_default,
        ) {
            release_pointer_grab(conn, grab_owner, launch_win);
            let _ = conn.unmap_window(launch_win);
            wm.restore_input_focus(conn);
            *launcher_open = false;
            *launcher_pin_hover = None;
            *launch_canvas = None;
            *launch_dirty = false;
            *bar_dirty = true;
            *dock_dirty = true;
            let _ = conn.flush();
            return;
        }
        *lx_ref = nlx;
        *ly_ref = nly;
        query.clear();
        *selected = 0;
        *launch_scroll = 0;
        *launch_sb_drag = false;
        *launch_sb_hover = false;
        *launcher_pin_hover = None;
        *launcher_open = true;
        let _ = conn.flush();
        *bar_dirty = true;
        *dock_dirty = true;
        *launch_dirty = true;
    };

    let close_launcher = |conn: &RustConnection,
                          launch_win: Window,
                          launcher_open: &mut bool,
                          launcher_pin_hover: &mut Option<usize>,
                          launch_canvas: &mut Option<Canvas>,
                          bar_dirty: &mut bool,
                          dock_dirty: &mut bool,
                          grab_owner: &mut Option<Window>,
                          wm: &WindowManager| {
        if !*launcher_open {
            return;
        }
        release_pointer_grab(conn, grab_owner, launch_win);
        *launcher_open = false;
        *launcher_pin_hover = None;
        *launch_canvas = None;
        let _ = conn.unmap_window(launch_win);
        wm.restore_input_focus(conn);
        let _ = conn.flush();
        *bar_dirty = true;
        *dock_dirty = true;
    };

    let close_ctx_menu = |conn: &RustConnection,
                          ctx_win: Window,
                          ctx_menu: &mut Option<CtxMenuState>,
                          ctx_canvas: &mut Option<Canvas>,
                          ctx_dirty: &mut bool,
                          grab_owner: &mut Option<Window>,
                          wm: &WindowManager| {
        if ctx_menu.take().is_some() {
            *ctx_canvas = None;
            *ctx_dirty = false;
            release_pointer_grab(conn, grab_owner, ctx_win);
            let _ = conn.unmap_window(ctx_win);
            wm.restore_input_focus(conn);
            let _ = conn.flush();
        }
    };

    let close_popup = |conn: &RustConnection,
                       popup_win: Window,
                       active_popup: &mut TopPopup,
                       popup_canvas: &mut Option<Canvas>,
                       popup_dirty: &mut bool,
                       bar_dirty: &mut bool,
                       grab_owner: &mut Option<Window>,
                       wm: &WindowManager| {
        let previous = std::mem::replace(active_popup, TopPopup::None);
        if !matches!(previous, TopPopup::None) {
            *popup_canvas = None;
            *popup_dirty = false;
            release_pointer_grab(conn, grab_owner, popup_win);
            let _ = conn.unmap_window(popup_win);
            wm.restore_input_focus(conn);
            *bar_dirty = true;
            let _ = conn.flush();
        }
        previous
    };

    #[allow(clippy::too_many_arguments)]
    let open_popup_at = |conn: &RustConnection,
                         popup_win: Window,
                         active_popup: &mut TopPopup,
                         popup_canvas: &mut Option<Canvas>,
                         popup_scale_ref: &mut f32,
                         popup_x_ref: &mut i32,
                         popup_y_ref: &mut i32,
                         popup_w_ref: &mut u32,
                         popup_h_ref: &mut u32,
                         popup_dirty: &mut bool,
                         bar_dirty: &mut bool,
                         grab_owner: &mut Option<Window>,
                         wm: &WindowManager,
                         new_popup: TopPopup,
                         anchor_x: i32,
                         anchor_y: i32,
                         sw: u32,
                         sh: u32,
                         work_h: u32,
                         ui_scale: f32| {
        let (lw, lh) = popup_logical_size(&new_popup);
        let pscale = effective_win_scale(lw as u32, lh as u32, sw, work_h, ui_scale);
        let pw = scale_u32(lw as u32, pscale);
        let ph = scale_u32(lh as u32, pscale);
        let px = anchor_x.clamp(6, (sw as i32 - pw as i32 - 6).max(6));
        let py = anchor_y.clamp(4, (sh as i32 - ph as i32 - 6).max(4));
        let _ = conn.configure_window(
            popup_win,
            &ConfigureWindowAux::new()
                .x(px)
                .y(py)
                .width(pw)
                .height(ph)
                .stack_mode(StackMode::ABOVE),
        );
        apply_rounded_shape(
            conn,
            popup_win,
            pw,
            ph,
            scale_i32(popups::popup_radius(&new_popup), pscale),
        );
        let _ = conn.map_window(popup_win);
        let _ = conn.configure_window(popup_win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
        let _ = conn.set_input_focus(InputFocus::POINTER_ROOT, popup_win, x11rb::CURRENT_TIME);
        if !acquire_pointer_grab(
            conn,
            grab_owner,
            popup_win,
            false,
            EventMask::BUTTON_PRESS | EventMask::POINTER_MOTION,
            cur_default,
        ) {
            release_pointer_grab(conn, grab_owner, popup_win);
            let _ = conn.unmap_window(popup_win);
            wm.restore_input_focus(conn);
            *active_popup = TopPopup::None;
            *popup_canvas = None;
            *popup_dirty = false;
            *bar_dirty = true;
            let _ = conn.flush();
            return;
        }
        let _ = conn.flush();
        *active_popup = new_popup;
        *popup_scale_ref = pscale;
        *popup_x_ref = px;
        *popup_y_ref = py;
        *popup_w_ref = pw;
        *popup_h_ref = ph;
        *popup_dirty = true;
        *bar_dirty = true;
    };

    #[allow(clippy::too_many_arguments)]
    let open_ctx_menu = |conn: &RustConnection,
                         ctx_win: Window,
                         ctx_menu: &mut Option<CtxMenuState>,
                         ctx_canvas: &mut Option<Canvas>,
                         ctx_x_ref: &mut i32,
                         ctx_y_ref: &mut i32,
                         ctx_dirty: &mut bool,
                         grab_owner: &mut Option<Window>,
                         slot: &DockSlot,
                         slot_x: i32,
                         dock_x: i32,
                         dock_y: u32,
                         bar_h: u32,
                         work_h: u32,
                         ui_scale: f32,
                         sw: u32,
                         wm: &WindowManager,
                         trash_items_count: usize| {
        let mut items = Vec::new();
        if slot.kind == DockSlotKind::Trash {
            items.push(CtxMenuItem {
                label: "Open Trash".to_string(),
                action: CtxAction::OpenTrash,
                danger: false,
            });
            if trash_items_count > 0 {
                items.push(CtxMenuItem {
                    label: format!("Empty Trash ({})", trash_items_count),
                    action: CtxAction::EmptyTrash,
                    danger: true,
                });
            }
        } else {
            if !slot.windows.is_empty() {
                let top_target = wm
                    .clients
                    .iter()
                    .rev()
                    .find(|c| slot.windows.contains(&c.client) && !c.minimized)
                    .or_else(|| wm.clients.iter().rev().find(|c| slot.windows.contains(&c.client)))
                    .map(|c| c.client)
                    .unwrap_or(slot.windows[0]);
                if slot.all_minimized {
                    items.push(CtxMenuItem {
                        label: "Restore".to_string(),
                        action: CtxAction::FocusOrRestore(top_target),
                        danger: false,
                    });
                } else if !slot.has_focused {
                    items.push(CtxMenuItem {
                        label: "Focus".to_string(),
                        action: CtxAction::FocusOrRestore(top_target),
                        danger: false,
                    });
                }
                if !slot.all_minimized {
                    let min_target = wm
                        .active
                        .filter(|a| slot.windows.contains(a))
                        .unwrap_or(top_target);
                    items.push(CtxMenuItem {
                        label: "Minimize".to_string(),
                        action: CtxAction::Minimize(min_target),
                        danger: false,
                    });
                }
            }
            if slot.id != "__rustx_settings__" && slot.exec.is_some() {
                items.push(CtxMenuItem {
                    label: if slot.windows.is_empty() {
                        "Open".to_string()
                    } else {
                        "New Window".to_string()
                    },
                    action: CtxAction::NewWindow,
                    danger: false,
                });
            } else if slot.id == "__rustx_settings__" && slot.windows.is_empty() {
                items.push(CtxMenuItem {
                    label: "Open".to_string(),
                    action: CtxAction::NewWindow,
                    danger: false,
                });
            }
            if slot.pinned || slot.exec.is_some() || slot.id == "__rustx_settings__" {
                items.push(CtxMenuItem {
                    label: if slot.pinned {
                        "Unpin from Dock".to_string()
                    } else {
                        "Pin to Dock".to_string()
                    },
                    action: CtxAction::TogglePin,
                    danger: false,
                });
            }
            if !slot.windows.is_empty() {
                items.push(CtxMenuItem {
                    label: if slot.windows.len() == 1 {
                        "Close Window".to_string()
                    } else {
                        format!("Close All ({})", slot.windows.len())
                    },
                    action: CtxAction::CloseAll,
                    danger: true,
                });
            }
        }
        if items.is_empty() {
            return;
        }
        let log_h = (CTX_HEADER_H + 4 + (items.len() as i32) * CTX_ROW_H + 6) as u32;
        let ctx_scale = effective_win_scale(CTX_W as u32, log_h, sw, work_h, ui_scale);
        let ctx_w = scale_u32(CTX_W as u32, ctx_scale);
        let ctx_h = scale_u32(log_h, ctx_scale);
        let slot_center = dock_x + scale_i32(slot_x + DOCK_TILE / 2, ui_scale);
        let mx = (slot_center - (ctx_w as i32) / 2)
            .clamp(8, (sw as i32 - ctx_w as i32 - 8).max(8));
        let my = (dock_y as i32 - ctx_h as i32 - scale_i32(8, ui_scale)).max(bar_h as i32 + 4);
        let _ = conn.configure_window(
            ctx_win,
            &ConfigureWindowAux::new()
                .x(mx)
                .y(my)
                .width(ctx_w)
                .height(ctx_h)
                .stack_mode(StackMode::ABOVE),
        );
        apply_rounded_shape(
            conn,
            ctx_win,
            ctx_w,
            ctx_h,
            scale_i32(CTX_RADIUS, ctx_scale),
        );
        let _ = conn.map_window(ctx_win);
        let _ = conn.configure_window(ctx_win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
        let _ = conn.set_input_focus(InputFocus::POINTER_ROOT, ctx_win, x11rb::CURRENT_TIME);
        if !acquire_pointer_grab(
            conn,
            grab_owner,
            ctx_win,
            false,
            EventMask::BUTTON_PRESS | EventMask::POINTER_MOTION,
            cur_default,
        ) {
            release_pointer_grab(conn, grab_owner, ctx_win);
            let _ = conn.unmap_window(ctx_win);
            wm.restore_input_focus(conn);
            *ctx_menu = None;
            *ctx_canvas = None;
            *ctx_dirty = false;
            let _ = conn.flush();
            return;
        }
        let _ = conn.flush();
        *ctx_x_ref = mx;
        *ctx_y_ref = my;
        *ctx_menu = Some(CtxMenuState {
            slot: slot.clone(),
            items,
            w: ctx_w,
            h: ctx_h,
            scale: ctx_scale,
            hover: None,
        });
        *ctx_dirty = true;
    };

    let _ = conn.flush();
    macro_rules! open_settings {
        () => {{
            sys_info = SystemInfo::collect(sw, sh, ui_scale);
            scale_preview = ui_scale;
            slider_drag = false;
            custom_wps = build_custom_wallpaper_list(custom_wp.as_deref(), &custom_wp_saved);
            kbd_add_open = false;
            kbd_add_scroll = 0;
            wp_dialog = None;
            settings_open = true;
            settings_dirty = true;
            wm.open_internal_window(&conn, &mut fonts, settings_win);
        }};
    }
    let mut carry_over: Option<x11rb::protocol::Event> = None;
    let mut event_batch: Vec<x11rb::protocol::Event> = Vec::with_capacity(32);

    'main: loop {
        let (reload, notifications) = notify_srv.drain();
        if stop.load(Ordering::Relaxed) {
            break 'main;
        }
        launches.reap();
        if reload_signal.swap(false, Ordering::SeqCst) || reload {
            let new_trash = trash_count();
            if new_trash != current_trash_count {
                current_trash_count = new_trash;
                force_dock_sync = true;
            }
            let reloaded = load_shell_settings();
            if transparency != reloaded.transparency {
                transparency = reloaded.transparency;
                springs.set_target(
                    KEY_SETTINGS_SWITCH_TRANSP,
                    if transparency { 1.0 } else { 0.0 },
                    PRESS,
                );
                bar_dirty = true;
                dock_dirty = true;
                launch_dirty = true;
                popup_dirty = true;
                settings_dirty = true;
            }
            persisted_reduce_motion = reloaded.reduce_motion;
            let new_reduce_motion = persisted_reduce_motion || reduce_motion_env_override;
            if reduce_motion != new_reduce_motion {
                reduce_motion = new_reduce_motion;
                springs.set_reduced_motion(reduce_motion);
                wm.set_reduce_motion(&conn, &mut fonts, reduce_motion);
                springs.set_target(
                    KEY_SETTINGS_SWITCH_REDUCE,
                    if reduce_motion { 1.0 } else { 0.0 },
                    PRESS,
                );
                settings_dirty = true;
            }
            let mut theme_changed = false;
            if scheme_pref != reloaded.scheme {
                scheme_pref = reloaded.scheme;
                theme_scheme = scheme_pref.resolve();
                theme_changed = true;
            }
            if active_accent != reloaded.accent {
                active_accent = reloaded.accent;
                theme_changed = true;
            }
            let wp_changed = reloaded.wallpaper != active_wp
                || reloaded.custom_wallpaper != custom_wp
                || reloaded.custom_wallpapers != custom_wp_saved;
            if wp_changed {
                active_wp = reloaded.wallpaper;
                custom_wp = reloaded.custom_wallpaper;
                custom_wp_saved = reloaded.custom_wallpapers;
                custom_wps = build_custom_wallpaper_list(custom_wp.as_deref(), &custom_wp_saved);
                wp_resize_due = None;
                backdrop = refresh_desktop_backdrop(
                    &conn,
                    gc,
                    screen.root,
                    depth,
                    sw,
                    sh,
                    xrootpmap_atom,
                    active_wp,
                    custom_wp.as_deref(),
                    &mut prev_wp_pixmap,
                    &mut retired_wp_pixmaps,
                    &mut fonts,
                    &mut icons,
                    &mut live_toasts,
                    ui_scale,
                    active_accent,
                    theme_scheme,
                    &mut wp_seed,
                    &mut active_theme,
                    &mut wm,
                );
                sync_window_backgrounds(
                    &conn, active_theme, bar_win, dock_win, tooltip_win, launch_win,
                    ctx_win, popup_win, settings_win, &live_toasts,
                );
                bar_dirty = true;
                dock_dirty = true;
                if launcher_open {
                    launch_dirty = true;
                }
                if !matches!(active_popup, TopPopup::None) {
                    popup_dirty = true;
                }
                if settings_open {
                    settings_dirty = true;
                }
                theme_changed = false;
            }
            if theme_changed || (reloaded.theme_seed.is_some() && reloaded.theme_seed != Some(active_theme.seed) && !wp_changed) {
                active_theme = resolve_active_theme(active_accent, wp_seed, theme_scheme);
                publish_x11_resources(&conn, screen.root, ui_scale, active_theme.seed, theme_scheme);
                sync_window_backgrounds(
                    &conn, active_theme, bar_win, dock_win, tooltip_win, launch_win,
                    ctx_win, popup_win, settings_win, &live_toasts,
                );
                wm.set_accent(&conn, &mut fonts, active_theme);
                let all_idx: Vec<usize> = (0..live_toasts.len()).collect();
                redraw_toasts_at(
                    &conn, gc, depth, &mut fonts, &mut icons, &backdrop,
                    &mut live_toasts, &all_idx, active_theme,
                );
                bar_dirty = true;
                dock_dirty = true;
                launch_dirty = true;
                popup_dirty = true;
                settings_dirty = true;
            }
        }

        if toggle_signal.swap(false, Ordering::SeqCst) {
            hide_tooltip(&conn, tooltip_win, &mut tooltip_slot, &mut tooltip_canvas, &mut tooltip_dirty);
            close_ctx_menu(&conn, ctx_win, &mut ctx_menu, &mut ctx_canvas, &mut ctx_dirty, &mut grab_owner, &wm);
            close_popup(&conn, popup_win, &mut active_popup, &mut popup_canvas, &mut popup_dirty, &mut bar_dirty, &mut grab_owner, &wm);
            if launcher_open {
                close_launcher(
                    &conn,
                    launch_win,
                    &mut launcher_open,
                    &mut launcher_pin_hover,
                    &mut launch_canvas,
                    &mut bar_dirty,
                    &mut dock_dirty,
                    &mut grab_owner,
                    &wm,
                );
            } else {
                open_launcher(
                    &conn,
                    launch_win,
                    &mut lx,
                    &mut ly,
                    dock_x,
                    dock_y,
                    &dock_layout,
                    ui_scale,
                    sw,
                    bar_h,
                    phys_launch_w,
                    phys_launch_h,
                    launch_scale,
                    &mut launcher_open,
                    &mut launcher_pin_hover,
                    &mut launch_canvas,
                    &mut launch_scroll,
                    &mut launch_sb_drag,
                    &mut launch_sb_hover,
                    &mut all_apps,
                    &mut apps_mtime,
                    &mut query,
                    &mut selected,
                    &mut bar_dirty,
                    &mut dock_dirty,
                    &mut launch_dirty,
                    &mut force_dock_sync,
                    &mut grab_owner,
                    &wm,
                    cur_default,
                );
            }
        }

        while let Ok(msg) = upd_rx.try_recv() {
            update_started = None;
            match msg {
                UpdateWorkerMsg::Checked(Ok((ready, txt))) => {
                    update_ready = ready;
                    update_status = txt;
                    settings_dirty = true;
                }
                UpdateWorkerMsg::Checked(Err(txt)) => {
                    update_ready = false;
                    update_status = txt;
                    settings_dirty = true;
                }
                UpdateWorkerMsg::Applied(Ok(txt)) | UpdateWorkerMsg::Applied(Err(txt)) => {
                    update_ready = false;
                    update_status = txt;
                    settings_dirty = true;
                }
            }
        }

        event_batch.clear();
        if let Some(ev) = carry_over.take() {
            event_batch.push(ev);
        }
        let mut x11_broken = false;
        while event_batch.len() < 256 {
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

        let mut new_screen = None;
        for ev_idx in 0..event_batch.len() {
            if let x11rb::protocol::Event::MotionNotify(cur) = &event_batch[ev_idx] {
                if let Some(x11rb::protocol::Event::MotionNotify(next)) = event_batch.get(ev_idx + 1) {
                    if cur.event == next.event {
                        continue;
                    }
                }
            }
            let event = &event_batch[ev_idx];
            if matches!(event, x11rb::protocol::Event::MappingNotify(e) if e.request == Mapping::KEYBOARD) {
                keymap_cache = KeymapCache::load(&conn);
            }
            if matches!(event, x11rb::protocol::Event::ButtonPress(_) | x11rb::protocol::Event::KeyPress(_)) {
                screenshot_popup = None;
            }
            if let Some(clipboard) = clipboard.as_mut() {
                if clipboard.event(&conn, event) && matches!(active_popup, TopPopup::Clipboard) {
                    popup_dirty = true;
                }
            }

            if let x11rb::protocol::Event::ButtonPress(e) = event {
                if e.detail == 1 && (e.event == bar_win || e.event == popup_win
                    || e.event == launch_win || e.event == ctx_win)
                    && (0..bar_h as i32).contains(&i32::from(e.root_y))
                {
                    let width = (sw as f32 / bar_scale).round() as i32;
                    let x = to_logical_i32(e.root_x, bar_scale);
                    if let Some(hit) = panel::capture_button_hit(width, x) {
                        let was_open = matches!(active_popup, TopPopup::Clipboard);
                        let focus = if launcher_open || ctx_menu.is_some()
                            || !matches!(active_popup, TopPopup::None)
                        {
                            wm.active
                        } else {
                            conn.get_input_focus().ok().and_then(|c| c.reply().ok())
                                .map(|r| r.focus).filter(|&win| win > 1 && win != screen.root)
                                .or(wm.active)
                        };
                        close_ctx_menu(&conn, ctx_win, &mut ctx_menu, &mut ctx_canvas, &mut ctx_dirty, &mut grab_owner, &wm);
                        let previous_popup = close_popup(&conn, popup_win, &mut active_popup, &mut popup_canvas, &mut popup_dirty, &mut bar_dirty, &mut grab_owner, &wm);
                        if launcher_open {
                            close_launcher(&conn, launch_win, &mut launcher_open, &mut launcher_pin_hover, &mut launch_canvas, &mut bar_dirty, &mut dock_dirty, &mut grab_owner, &wm);
                        }
                        hide_tooltip(&conn, tooltip_win, &mut tooltip_slot, &mut tooltip_canvas, &mut tooltip_dirty);
                        if hit == BarHit::Screenshot && !screenshot_running {
                            if !matches!(previous_popup, TopPopup::None) {
                                screenshot_popup = Some((previous_popup, popup_x, popup_y));
                            }
                            // Round-trip before Shot connects so the unmaps precede GetImage.
                            let _ = conn.get_input_focus().ok().and_then(|c| c.reply().ok());
                            screenshot_running = true;
                            bar_dirty = true;
                            let tx = shot_tx.clone();
                            let cancel = Arc::clone(&stop);
                            std::thread::spawn(move || {
                                let _ = tx.send(capture_fullscreen(&cancel));
                            });
                        } else if hit == BarHit::Clipboard && !was_open {
                            if let Some(clipboard) = clipboard.as_mut() {
                                clipboard.reset_filter();
                                clipboard.focus = focus.zip(wm.active);
                                let (_, anchor) = panel::capture_buttons_x(width);
                                open_popup_at(
                                    &conn, popup_win, &mut active_popup, &mut popup_canvas, &mut popup_scale,
                                    &mut popup_x, &mut popup_y, &mut popup_w, &mut popup_h,
                                    &mut popup_dirty, &mut bar_dirty, &mut grab_owner, &wm, TopPopup::Clipboard,
                                    scale_i32(anchor + panel::TOP_CAPTURE_W, bar_scale) - scale_i32(clipboard::WIDTH, ui_scale),
                                    bar_h as i32 + 6, sw, sh, work_h, ui_scale,
                                );
                            }
                        }
                        continue;
                    }
                }
            }

            // A resize may deliver both events, plus intermediate sizes. Reflow once.
            match event {
                x11rb::protocol::Event::RandrScreenChangeNotify(e) if e.response_type & 0x80 == 0 => {
                    new_screen = Some((u32::from(e.width), u32::from(e.height)));
                    continue;
                }
                x11rb::protocol::Event::ConfigureNotify(e) if e.window == screen.root && e.response_type & 0x80 == 0 => {
                    new_screen = Some((u32::from(e.width), u32::from(e.height)));
                    continue;
                }
                _ => {}
            }

            if launcher_open {
                if let x11rb::protocol::Event::ButtonPress(e) = event {
                    let in_launcher = e.event == launch_win
                        && (0..phys_launch_w as i32).contains(&(e.event_x as i32))
                        && (0..phys_launch_h as i32).contains(&(e.event_y as i32));
                    let on_bar = e.event == bar_win || (e.root_y as i32) < bar_h as i32;
                    let on_dock_toggle = e.event == dock_win
                        && (0..phys_dock_w as i32).contains(&(e.event_x as i32))
                        && (0..dock_h as i32).contains(&(e.event_y as i32))
                        && hit_dock_slot(&dock_layout, to_logical_i32(e.event_x, ui_scale)) == Some(0);
                    if !in_launcher && !on_bar && !on_dock_toggle {
                        close_launcher(
                            &conn,
                            launch_win,
                            &mut launcher_open,
                            &mut launcher_pin_hover,
                            &mut launch_canvas,
                            &mut bar_dirty,
                            &mut dock_dirty,
                            &mut grab_owner,
                            &wm,
                        );
                        launch_sb_drag = false;
                        launch_sb_hover = false;
                    }
                }
            }

            let (consumed, action) = wm.handle_event(&conn, &mut fonts, event);
            match action {
                WmAction::CloseInternalSettings => {
                    settings_open = false;
                    settings_canvas = None;
                    wp_thumbs = None;
                }
                WmAction::OpenWindowMenu {
                    client,
                    root_x,
                    root_y,
                } => {
                    close_ctx_menu(&conn, ctx_win, &mut ctx_menu, &mut ctx_canvas, &mut ctx_dirty, &mut grab_owner, &wm);
                    hide_tooltip(&conn, tooltip_win, &mut tooltip_slot, &mut tooltip_canvas, &mut tooltip_dirty);
                    let title = wm
                        .clients
                        .iter()
                        .find(|c| c.client == client)
                        .map(|c| c.title.clone())
                        .unwrap_or_else(|| "Window".to_string());
                    open_popup_at(
                        &conn,
                        popup_win,
                        &mut active_popup,
                        &mut popup_canvas,
                        &mut popup_scale,
                        &mut popup_x,
                        &mut popup_y,
                        &mut popup_w,
                        &mut popup_h,
                        &mut popup_dirty,
                        &mut bar_dirty,
                        &mut grab_owner,
                        &wm,
                        TopPopup::WinMenu {
                            client,
                            title,
                            hover: None,
                        },
                        root_x,
                        root_y,
                        sw,
                        sh,
                        work_h,
                        ui_scale,
                    );
                }
                WmAction::None => {}
            }
            if consumed {
                continue;
            }

            match event {
                x11rb::protocol::Event::Expose(e) => {
                    let rx = e.x as i32;
                    let ry = e.y as i32;
                    let rw = e.width as i32;
                    let rh = e.height as i32;
                    if e.window == bar_win {
                        bar_expose = union_expose_rect(bar_expose, rx, ry, rw, rh);
                    } else if e.window == dock_win {
                        dock_expose = union_expose_rect(dock_expose, rx, ry, rw, rh);
                    } else if e.window == tooltip_win && tooltip_slot.is_some() {
                        tooltip_expose = union_expose_rect(tooltip_expose, rx, ry, rw, rh);
                    } else if e.window == launch_win && launcher_open {
                        launch_expose = union_expose_rect(launch_expose, rx, ry, rw, rh);
                    } else if e.window == ctx_win && ctx_menu.is_some() {
                        ctx_expose = union_expose_rect(ctx_expose, rx, ry, rw, rh);
                    } else if e.window == popup_win && !matches!(active_popup, TopPopup::None) {
                        popup_expose = union_expose_rect(popup_expose, rx, ry, rw, rh);
                    } else if e.window == settings_win && settings_open {
                        settings_expose = union_expose_rect(settings_expose, rx, ry, rw, rh);
                    } else if let Some(t) = live_toasts.iter().find(|t| t.win == e.window) {
                        t.canvas.put_subrect_to_x11(&conn, t.win, gc, depth, rx, ry, rw, rh);
                    }
                }
                x11rb::protocol::Event::MotionNotify(e) => {
                    if e.event == popup_win && !matches!(active_popup, TopPopup::None) {
                        let px = to_logical_i32(e.event_x, popup_scale);
                        let py = to_logical_i32(e.event_y, popup_scale);
                        let (lw, lh) = popup_logical_size(&active_popup);
                        let inside = (0..lw).contains(&px) && (0..lh).contains(&py);
                        let mut changed = false;
                        let mut pointer_cur = false;
                        match &mut active_popup {
                            TopPopup::Calendar {
                                hover_prev,
                                hover_next,
                                hover_today,
                                ..
                            } => {
                                let np = inside && (14..=42).contains(&px) && (10..=34).contains(&py);
                                let nn = inside && (CAL_W - 42..=CAL_W - 14).contains(&px) && (10..=34).contains(&py);
                                let nt = inside && py >= lh - 34 && py <= lh - 7;
                                if np != *hover_prev || nn != *hover_next || nt != *hover_today {
                                    *hover_prev = np;
                                    *hover_next = nn;
                                    *hover_today = nt;
                                    changed = true;
                                }
                                pointer_cur = np || nn || nt;
                            }
                            TopPopup::Switcher {
                                entries,
                                offset,
                                hover_row,
                                hover_close,
                                hover_launcher,
                            } => {
                                let row = popups::switcher_row(py, *offset, entries.len()).filter(|_| inside);
                                let hc = row.filter(|_| (SW_W - 42..=SW_W - 16).contains(&px));
                                let hl = inside && py >= lh - SW_FOOT_H + 4;
                                if row != *hover_row || hc != *hover_close || hl != *hover_launcher {
                                    *hover_row = row;
                                    *hover_close = hc;
                                    *hover_launcher = hl;
                                    changed = true;
                                }
                                pointer_cur = row.is_some() || hl
                                    || (entries.len() > SW_ROWS && popups::switcher_page_button(px, py).is_some());
                            }
                            TopPopup::Keyboard {
                                layouts,
                                hover,
                                hover_settings,
                                ..
                            } => {
                                let n_rows = layouts.len();
                                let row = if inside
                                    && py >= KBD_HEAD_H + 4
                                    && py < KBD_HEAD_H + 4 + (n_rows as i32) * KBD_ROW_H
                                {
                                    Some(((py - (KBD_HEAD_H + 4)) / KBD_ROW_H) as usize)
                                } else {
                                    None
                                };
                                let hs = inside && py >= lh - KBD_FOOT_H + 2 && py <= lh - 4;
                                if row != *hover || hs != *hover_settings {
                                    *hover = row;
                                    *hover_settings = hs;
                                    changed = true;
                                }
                                pointer_cur = row.is_some() || hs;
                            }
                            TopPopup::Power { hover, .. } => {
                                let nh = if inside { quick_settings_hit(px, py) } else { None };
                                if nh != *hover {
                                    *hover = nh;
                                    changed = true;
                                }
                                pointer_cur = nh.is_some();
                            }
                            TopPopup::WinMenu { hover, .. } => {
                                let nh = if inside && py >= WINMENU_HEAD_H + 4 && py < WINMENU_HEAD_H + 4 + (WINMENU_ITEMS.len() as i32) * WINMENU_ROW_H {
                                    Some(((py - (WINMENU_HEAD_H + 4)) / WINMENU_ROW_H) as usize)
                                } else {
                                    None
                                };
                                if nh != *hover {
                                    *hover = nh;
                                    changed = true;
                                }
                                pointer_cur = nh.is_some();
                            }
                            TopPopup::Clipboard => {
                                if let Some(cb) = clipboard.as_mut() {
                                    let nh = if inside { cb.set_hover(px, py) } else { cb.clear_hover() };
                                    if nh {
                                        changed = true;
                                        if let Some(row) = cb.hover_row() {
                                            let hy = clipboard::Clipboard::hover_row_y(row) as f32;
                                            if springs.get_or(clipboard::KEY_CLIP_HOVER_A, 0.0) < 0.05 {
                                                springs.snap(clipboard::KEY_CLIP_HOVER_Y, hy);
                                            } else {
                                                springs.set_target(
                                                    clipboard::KEY_CLIP_HOVER_Y,
                                                    hy,
                                                    PRESS,
                                                );
                                            }
                                            springs.set_target(clipboard::KEY_CLIP_HOVER_A, 1.0, PRESS);
                                        } else {
                                            springs.set_target(clipboard::KEY_CLIP_HOVER_A, 0.0, PRESS);
                                        }
                                    }
                                    pointer_cur = cb.hover_row().is_some();
                                }
                            }
                            TopPopup::None => {}
                        }
                        if changed {
                            let cur = if pointer_cur { cur_pointer } else { cur_default };
                            set_win_cursor(&conn, popup_win, cur);
                            if grab_owner == Some(popup_win) {
                                let _ = conn.change_active_pointer_grab(
                                    cur,
                                    x11rb::CURRENT_TIME,
                                    EventMask::BUTTON_PRESS | EventMask::POINTER_MOTION,
                                );
                            }
                            let _ = conn.flush();
                            popup_dirty = true;
                        }
                    } else if e.event == ctx_win {
                        if let Some(menu) = ctx_menu.as_mut() {
                            let mx = e.event_x as i32;
                            let my = e.event_y as i32;
                            let new_hover = if (0..menu.w as i32).contains(&mx) && (0..menu.h as i32).contains(&my) {
                                let lmy = to_logical_i32(e.event_y, menu.scale);
                                if lmy >= CTX_HEADER_H + 4 {
                                    let row = ((lmy - (CTX_HEADER_H + 4)) / CTX_ROW_H) as usize;
                                    if row < menu.items.len() { Some(row) } else { None }
                                } else {
                                    None
                                }
                            } else {
                                None
                            };
                            if new_hover != menu.hover {
                                menu.hover = new_hover;
                                let cur = if menu.hover.is_some() { cur_pointer } else { cur_default };
                                set_win_cursor(&conn, ctx_win, cur);
                                if grab_owner == Some(ctx_win) {
                                    let _ = conn.change_active_pointer_grab(
                                        cur,
                                        x11rb::CURRENT_TIME,
                                        EventMask::BUTTON_PRESS | EventMask::POINTER_MOTION,
                                    );
                                }
                                let _ = conn.flush();
                                ctx_dirty = true;
                            }
                        }
                    } else if e.event == bar_win {
                        let lx_bar = to_logical_i32(e.event_x, bar_scale);
                        let log_sw = ((sw as f32) / bar_scale).round() as i32;
                        let new_hover = top_bar_hit(
                            &mut fonts,
                            bar_scale,
                            log_sw,
                            &last_clock,
                            wm.minimized_count(),
                            lx_bar,
                        );
                        if new_hover != bar_hover {
                            bar_hover = new_hover;
                            set_win_cursor(
                                &conn,
                                bar_win,
                                if bar_hover != BarHit::None { cur_pointer } else { cur_default },
                            );
                            bar_dirty = true;
                        }
                    } else if e.event == dock_win {
                        let mx = to_logical_i32(e.event_x, ui_scale);
                        let new_idx = hit_dock_slot(&dock_layout, mx);
                        if new_idx != dock_hover {
                            if let Some(prev) = dock_hover {
                                springs.set_target(panel::dock_hover_key(prev), 0.0, PRESS);
                            }
                            if let Some(idx) = new_idx {
                                springs.set_target(panel::dock_hover_key(idx), 1.0, PRESS);
                            }
                            dock_hover = new_idx;
                            set_win_cursor(
                                &conn,
                                dock_win,
                                if dock_hover.is_some() { cur_pointer } else { cur_default },
                            );
                            dock_dirty = true;
                            if let Some(idx) = dock_hover {
                                if let (Some(slot), Some(slot_x)) = (
                                    dock_slots.get(idx),
                                    dock_layout.item_xs.get(idx).copied().flatten(),
                                ) {
                                    let lw = dock_tooltip_width(&mut fonts, &slot.name, ui_scale);
                                    let pw = scale_u32(lw as u32, ui_scale);
                                    let ph = scale_u32(TOOLTIP_H as u32, ui_scale);
                                    let center_x = dock_x + scale_i32(slot_x + DOCK_TILE / 2, ui_scale);
                                    let tx = (center_x - (pw as i32) / 2)
                                        .clamp(8, (sw as i32 - pw as i32 - 8).max(8));
                                    let ty = (dock_y as i32 - ph as i32 - scale_i32(8, ui_scale))
                                        .max(bar_h as i32 + 4);
                                    let _ = conn.configure_window(
                                        tooltip_win,
                                        &ConfigureWindowAux::new()
                                            .x(tx)
                                            .y(ty)
                                            .width(pw)
                                            .height(ph)
                                            .stack_mode(StackMode::ABOVE),
                                    );
                                    apply_rounded_shape(
                                        &conn,
                                        tooltip_win,
                                        pw,
                                        ph,
                                        scale_i32(TOOLTIP_RADIUS, ui_scale),
                                    );
                                    let _ = conn.map_window(tooltip_win);
                                    tooltip_slot = Some(idx);
                                    tooltip_label = slot.name.clone();
                                    tooltip_x = tx;
                                    tooltip_y = ty;
                                    tooltip_w = pw;
                                    tooltip_h = ph;
                                    tooltip_dirty = true;
                                }
                            } else {
                                hide_tooltip(&conn, tooltip_win, &mut tooltip_slot, &mut tooltip_canvas, &mut tooltip_dirty);
                            }
                        }
                    } else if e.event == launch_win && launcher_open {
                        let ex = to_logical_i32(e.event_x, launch_scale);
                        let ey = to_logical_i32(e.event_y, launch_scale);
                        let q = query.to_lowercase();
                        let count = all_apps
                            .iter()
                            .filter(|a| {
                                q.is_empty()
                                    || a.name.to_lowercase().contains(&q)
                                    || a.comment.to_lowercase().contains(&q)
                            })
                            .count();

                        if launch_sb_drag {
                            let next_s = launcher_scroll_from_y(ey, count);
                            if next_s != launch_scroll {
                                launch_scroll = next_s;
                                launcher_pin_hover = None;
                                launch_dirty = true;
                            }
                            continue;
                        }

                        let list_bot = LAUNCHER_LIST_Y + (LAUNCHER_MAX_ROWS as i32) * LAUNCHER_ROW_H;
                        let on_sb = count > LAUNCHER_MAX_ROWS
                            && ex >= SB_X - 8
                            && ey >= LAUNCHER_LIST_Y
                            && ey < list_bot;
                        if on_sb != launch_sb_hover {
                            launch_sb_hover = on_sb;
                            launch_dirty = true;
                        }

                        if (20..=64).contains(&ey) {
                            set_win_cursor(&conn, launch_win, cur_text);
                        } else if on_sb || (ey >= LAUNCHER_LIST_Y && ey < list_bot) {
                            set_win_cursor(&conn, launch_win, cur_pointer);
                        } else {
                            set_win_cursor(&conn, launch_win, cur_default);
                        }

                        let y = ey - LAUNCHER_LIST_Y;
                        let mut new_pin_hover = None;
                        if y >= 0 && !on_sb {
                            let row = (y / LAUNCHER_ROW_H) as usize;
                            let max_scroll = count.saturating_sub(LAUNCHER_MAX_ROWS);
                            let eff_scroll = launch_scroll.min(max_scroll);
                            let idx = eff_scroll + row;
                            if row < LAUNCHER_MAX_ROWS && idx < count {
                                if idx != selected {
                                    selected = idx;
                                    let target_y = LAUNCHER_LIST_Y + (row as i32) * LAUNCHER_ROW_H;
                                    springs.snap(KEY_LAUNCHER_SEL_Y, target_y as f32);
                                    prev_selected = selected;
                                    prev_launch_scroll = launch_scroll;
                                    launch_dirty = true;
                                }
                                let row_y_in = y - (row as i32) * LAUNCHER_ROW_H;
                                if (PIN_BTN_X..=PIN_BTN_X + PIN_BTN_W).contains(&ex)
                                    && (PIN_BTN_Y..PIN_BTN_Y + PIN_BTN_H).contains(&row_y_in)
                                {
                                    new_pin_hover = Some(row);
                                }
                            }
                        }
                        if new_pin_hover != launcher_pin_hover {
                            launcher_pin_hover = new_pin_hover;
                            launch_dirty = true;
                        }
                    } else if e.event == settings_win && settings_open && slider_drag {
                        let f = slider_frac(e.event_x as i32, settings_scale);
                        scale_preview = scale_from_frac(f);
                        settings_dirty = true;
                    } else if e.event == settings_win && settings_open && wp_dialog.is_some() {
                        if let Some(ref mut dlg) = wp_dialog {
                            let lx = to_logical_i32(e.event_x, settings_scale);
                            let ly = to_logical_i32(e.event_y, settings_scale);
                            if dlg.handle_motion(lx, ly, SETTINGS_W as i32, SETTINGS_H as i32) {
                                settings_dirty = true;
                            }
                            set_win_cursor(
                                &conn,
                                settings_win,
                                if dlg.hover != rustx_common::ui::DialogHover::None {
                                    cur_pointer
                                } else {
                                    cur_default
                                },
                            );
                        }
                    } else if e.event == settings_win && settings_open {
                        let new_hit = hit_test(
                            settings_tab,
                            e.event_x as i32,
                            e.event_y as i32,
                            settings_scale,
                            &custom_wps,
                            &kbd_layouts,
                            kbd_add_open,
                            kbd_add_scroll,
                        );
                        if new_hit != settings_hover {
                            settings_hover = new_hit;
                            set_win_cursor(
                                &conn,
                                settings_win,
                                if settings_hover != SettingsHit::None { cur_pointer } else { cur_default },
                            );
                            settings_dirty = true;
                        }
                    } else if let Some(t) = live_toasts.iter_mut().find(|t| t.win == e.event) {
                        let tx = to_logical_i32(e.event_x, t.scale);
                        let ty = to_logical_i32(e.event_y, t.scale);
                        let nh = tx >= TOAST_W - 34 && ty <= 34;
                        if nh != t.close_hover {
                            t.close_hover = nh;
                            draw_toast(t, &mut fonts, &mut icons, &backdrop, active_theme);
                            t.canvas.put_to_x11(&conn, t.win, gc, depth);
                            let _ = conn.flush();
                        }
                    }
                }
                x11rb::protocol::Event::LeaveNotify(e) => {
                    if e.event == bar_win && bar_hover != BarHit::None {
                        bar_hover = BarHit::None;
                        set_win_cursor(&conn, bar_win, cur_default);
                        bar_dirty = true;
                    } else if e.event == dock_win && (dock_hover.is_some() || tooltip_slot.is_some()) {
                        if let Some(prev) = dock_hover {
                            springs.set_target(panel::dock_hover_key(prev), 0.0, PRESS);
                        }
                        dock_hover = None;
                        set_win_cursor(&conn, dock_win, cur_default);
                        hide_tooltip(&conn, tooltip_win, &mut tooltip_slot, &mut tooltip_canvas, &mut tooltip_dirty);
                        dock_dirty = true;
                    } else if e.event == launch_win && (launcher_pin_hover.is_some() || launch_sb_hover) {
                        launcher_pin_hover = None;
                        launch_sb_hover = false;
                        set_win_cursor(&conn, launch_win, cur_default);
                        launch_dirty = true;
                    } else if e.event == settings_win && settings_hover != SettingsHit::None {
                        settings_hover = SettingsHit::None;
                        set_win_cursor(&conn, settings_win, cur_default);
                        settings_dirty = true;
                    } else if e.event == popup_win && matches!(active_popup, TopPopup::Clipboard) {
                        if let Some(cb) = clipboard.as_mut() {
                            if cb.clear_hover() {
                                springs.set_target(clipboard::KEY_CLIP_HOVER_A, 0.0, PRESS);
                                popup_dirty = true;
                            }
                        }
                    } else if let Some(t) = live_toasts.iter_mut().find(|t| t.win == e.event && t.close_hover) {
                        t.close_hover = false;
                        draw_toast(t, &mut fonts, &mut icons, &backdrop, active_theme);
                        t.canvas.put_to_x11(&conn, t.win, gc, depth);
                        let _ = conn.flush();
                    }
                }
                x11rb::protocol::Event::ButtonPress(e) if e.event == popup_win => {
                    let px = to_logical_i32(e.event_x, popup_scale);
                    let py = to_logical_i32(e.event_y, popup_scale);
                    let (lw, lh) = popup_logical_size(&active_popup);
                    let inside = (0..lw).contains(&px) && (0..lh).contains(&py);
                    if let TopPopup::Switcher { entries, offset, hover_row, hover_close, .. } = &mut active_popup {
                        let page = match e.detail {
                            4 => Some(false),
                            5 => Some(true),
                            1 => popups::switcher_page_button(px, py),
                            _ => None,
                        };
                        if let Some(next) = page.filter(|_| inside && entries.len() > SW_ROWS) {
                            let step = if e.detail == 1 { SW_ROWS } else { 1 };
                            *offset = if next {
                                (*offset + step).min(entries.len() - SW_ROWS)
                            } else {
                                offset.saturating_sub(step)
                            };
                            *hover_row = None;
                            *hover_close = None;
                            popup_dirty = true;
                            continue;
                        }
                    }
                    if !inside {
                        close_popup(&conn, popup_win, &mut active_popup, &mut popup_canvas, &mut popup_dirty, &mut bar_dirty, &mut grab_owner, &wm);
                    } else if matches!(active_popup, TopPopup::Clipboard) {
                        if let Some(clipboard) = clipboard.as_mut() {
                            if matches!(clipboard.click(&conn, px, py, e.detail, e.time), clipboard::Click::Paste) {
                                close_popup(&conn, popup_win, &mut active_popup, &mut popup_canvas, &mut popup_dirty, &mut bar_dirty, &mut grab_owner, &wm);
                                if let Some((focus, client)) = clipboard.focus.take().filter(|&(_, w)| wm.active == Some(w)) {
                                    clipboard::paste(&conn, &keymap_cache, screen.root, focus, client);
                                }
                            } else {
                                popup_dirty = true;
                            }
                        }
                    } else if e.detail == 1 {
                        enum PopExec {
                            None,
                            CloseOnly,
                            FocusWin(Window),
                            CloseWin(Window),
                            OpenLauncher,
                            SwitchKeyboard(String),
                            OpenKbdSettings,
                            PowerAction(QsHit),
                            WinSnap(Window, SnapZone),
                            WinMax(Window),
                            WinMin(Window),
                            WinMoveWs(Window, u8),
                            WinClose(Window),
                        }
                        let mut act = PopExec::None;
                        match &mut active_popup {
                            TopPopup::Calendar {
                                year,
                                month,
                                ..
                            } => {
                                if (14..=42).contains(&px) && (10..=34).contains(&py) {
                                    if *month == 1 {
                                        *year -= 1;
                                        *month = 12;
                                    } else {
                                        *month -= 1;
                                    }
                                    popup_dirty = true;
                                } else if (CAL_W - 42..=CAL_W - 14).contains(&px) && (10..=34).contains(&py) {
                                    if *month == 12 {
                                        *year += 1;
                                        *month = 1;
                                    } else {
                                        *month += 1;
                                    }
                                    popup_dirty = true;
                                } else if py >= lh - 34 && py <= lh - 7 {
                                    let now = Local::now().date_naive();
                                    *year = now.year();
                                    *month = now.month();
                                    popup_dirty = true;
                                }
                            }
                            TopPopup::Switcher { entries, offset, .. } => {
                                if py >= lh - SW_FOOT_H + 4 {
                                    act = PopExec::OpenLauncher;
                                } else if let Some(row) = popups::switcher_row(py, *offset, entries.len()) {
                                    let ent = &entries[row];
                                    if (SW_W - 42..=SW_W - 16).contains(&px) {
                                        act = PopExec::CloseWin(ent.client);
                                    } else {
                                        act = PopExec::FocusWin(ent.client);
                                    }
                                }
                            }
                            TopPopup::Keyboard { layouts, .. } => {
                                if py >= lh - KBD_FOOT_H + 2 && py <= lh - 4 {
                                    act = PopExec::OpenKbdSettings;
                                } else if py >= KBD_HEAD_H + 4 {
                                    let row = ((py - (KBD_HEAD_H + 4)) / KBD_ROW_H) as usize;
                                    if let Some(code) = layouts.get(row) {
                                        act = PopExec::SwitchKeyboard(code.clone());
                                    } else {
                                        act = PopExec::CloseOnly;
                                    }
                                }
                            }
                            TopPopup::Power { .. } => {
                                if let Some(hit) = quick_settings_hit(px, py) {
                                    act = PopExec::PowerAction(hit);
                                }
                            }
                            TopPopup::WinMenu { client, .. } => {
                                if py >= WINMENU_HEAD_H + 4 {
                                    let row = ((py - (WINMENU_HEAD_H + 4)) / WINMENU_ROW_H) as usize;
                                    let c = *client;
                                    if let Some(zone) = winmenu_snap_for_row(row) {
                                        act = PopExec::WinSnap(c, zone);
                                    } else if row == 6 {
                                        act = PopExec::WinMax(c);
                                    } else if row == 7 {
                                        act = PopExec::WinMin(c);
                                    } else if (8..=11).contains(&row) {
                                        act = PopExec::WinMoveWs(c, (row - 8) as u8);
                                    } else if row == 12 {
                                        act = PopExec::WinClose(c);
                                    }
                                }
                            }
                            TopPopup::None | TopPopup::Clipboard => {}
                        }
                        let keep_open = matches!(
                            act,
                            PopExec::PowerAction(
                                QsHit::ToggleTransparency | QsHit::ToggleMotion | QsHit::ToggleDark
                            )
                        );
                        if !matches!(act, PopExec::None) && !keep_open {
                            close_popup(&conn, popup_win, &mut active_popup, &mut popup_canvas, &mut popup_dirty, &mut bar_dirty, &mut grab_owner, &wm);
                        }
                        match act {
                            PopExec::None | PopExec::CloseOnly => {}
                            PopExec::FocusWin(w) => {
                                wm.unminimize_and_focus(&conn, &mut fonts, w);
                                if w == settings_win {
                                    settings_dirty = true;
                                }
                            }
                            PopExec::CloseWin(w) | PopExec::WinClose(w) => {
                                if wm.close_client_by_win(&conn, &mut fonts, w) == WmAction::CloseInternalSettings {
                                    settings_open = false;
                                    settings_canvas = None;
                                    wp_thumbs = None;
                                }
                            }
                            PopExec::OpenLauncher => {
                                hide_tooltip(&conn, tooltip_win, &mut tooltip_slot, &mut tooltip_canvas, &mut tooltip_dirty);
                                open_launcher(
                                    &conn,
                                    launch_win,
                                    &mut lx,
                                    &mut ly,
                                    dock_x,
                                    dock_y,
                                    &dock_layout,
                                    ui_scale,
                                    sw,
                                    bar_h,
                                    phys_launch_w,
                                    phys_launch_h,
                                    launch_scale,
                                    &mut launcher_open,
                                    &mut launcher_pin_hover,
                                    &mut launch_canvas,
                                    &mut launch_scroll,
                                    &mut launch_sb_drag,
                                    &mut launch_sb_hover,
                                    &mut all_apps,
                                    &mut apps_mtime,
                                    &mut query,
                                    &mut selected,
                                    &mut bar_dirty,
                                    &mut dock_dirty,
                                    &mut launch_dirty,
                                    &mut force_dock_sync,
                                    &mut grab_owner,
                                    &wm,
                                    cur_default,
                                );
                            }
                            PopExec::SwitchKeyboard(code) => {
                                active_kbd = code;
                                normalize_keyboard_state(&mut kbd_layouts, &mut active_kbd);
                                apply_keyboard_layout(&active_kbd);
                                save_current_settings(
                                    active_wp,
                                    &custom_wp,
                                    &custom_wp_saved,
                                    ui_scale,
                                    &active_kbd,
                                    &kbd_layouts,
                                    active_accent,
                                    Some(active_theme.seed),
                                    transparency,
                                    scheme_pref,
                                    persisted_reduce_motion,
                                );
                                bar_dirty = true;
                                if settings_open {
                                    settings_dirty = true;
                                }
                            }
                            PopExec::OpenKbdSettings => {
                                settings_tab = SettingsTab::Keyboard;
                                open_settings!();
                            }
                            PopExec::PowerAction(hit) => match hit {
                                QsHit::Screenshot => {
                                    if !screenshot_running {
                                        let _ = conn.get_input_focus().ok().and_then(|c| c.reply().ok());
                                        screenshot_running = true;
                                        bar_dirty = true;
                                        let tx = shot_tx.clone();
                                        let cancel = Arc::clone(&stop);
                                        std::thread::spawn(move || {
                                            let _ = tx.send(capture_fullscreen(&cancel));
                                        });
                                    }
                                }
                                QsHit::Settings => open_settings!(),
                                QsHit::ScaleSettings => {
                                    settings_tab = SettingsTab::Display;
                                    open_settings!();
                                }
                                QsHit::Store => launches.launch("/usr/local/bin/rustx-store", false),
                                QsHit::ToggleTransparency => {
                                    transparency = !transparency;
                                    springs.set_target(
                                        KEY_SETTINGS_SWITCH_TRANSP,
                                        if transparency { 1.0 } else { 0.0 },
                                        PRESS,
                                    );
                                    save_current_settings(
                                        active_wp,
                                        &custom_wp,
                                        &custom_wp_saved,
                                        ui_scale,
                                        &active_kbd,
                                        &kbd_layouts,
                                        active_accent,
                                        Some(active_theme.seed),
                                        transparency,
                                        scheme_pref,
                                        persisted_reduce_motion,
                                    );
                                    bar_dirty = true;
                                    dock_dirty = true;
                                    launch_dirty = true;
                                    settings_dirty = true;
                                    if let TopPopup::Power { transparency: t, .. } = &mut active_popup {
                                        *t = transparency;
                                    }
                                    popup_dirty = true;
                                }
                                QsHit::ToggleMotion => {
                                    let next = !reduce_motion;
                                    persisted_reduce_motion = next;
                                    reduce_motion_env_override = false;
                                    reduce_motion = next;
                                    springs.set_reduced_motion(reduce_motion);
                                    wm.set_reduce_motion(&conn, &mut fonts, reduce_motion);
                                    springs.set_target(
                                        KEY_SETTINGS_SWITCH_REDUCE,
                                        if reduce_motion { 1.0 } else { 0.0 },
                                        PRESS,
                                    );
                                    save_current_settings(
                                        active_wp,
                                        &custom_wp,
                                        &custom_wp_saved,
                                        ui_scale,
                                        &active_kbd,
                                        &kbd_layouts,
                                        active_accent,
                                        Some(active_theme.seed),
                                        transparency,
                                        scheme_pref,
                                        persisted_reduce_motion,
                                    );
                                    settings_dirty = true;
                                    if let TopPopup::Power { smooth_motion, .. } = &mut active_popup {
                                        *smooth_motion = !reduce_motion;
                                    }
                                    popup_dirty = true;
                                }
                                QsHit::ToggleDark => {
                                    scheme_pref = if theme_scheme == th::ColorScheme::Dark {
                                        SchemePref::Light
                                    } else {
                                        SchemePref::Dark
                                    };
                                    theme_scheme = scheme_pref.resolve();
                                    active_theme = resolve_active_theme(active_accent, wp_seed, theme_scheme);
                                    publish_x11_resources(&conn, screen.root, ui_scale, active_theme.seed, theme_scheme);
                                    save_current_settings(
                                        active_wp,
                                        &custom_wp,
                                        &custom_wp_saved,
                                        ui_scale,
                                        &active_kbd,
                                        &kbd_layouts,
                                        active_accent,
                                        Some(active_theme.seed),
                                        transparency,
                                        scheme_pref,
                                        persisted_reduce_motion,
                                    );
                                    sync_window_backgrounds(
                                        &conn,
                                        active_theme,
                                        bar_win,
                                        dock_win,
                                        tooltip_win,
                                        launch_win,
                                        ctx_win,
                                        popup_win,
                                        settings_win,
                                        &live_toasts,
                                    );
                                    wm.set_accent(&conn, &mut fonts, active_theme);
                                    let all_idx: Vec<usize> = (0..live_toasts.len()).collect();
                                    redraw_toasts_at(
                                        &conn, gc, depth, &mut fonts, &mut icons, &backdrop,
                                        &mut live_toasts, &all_idx, active_theme,
                                    );
                                    bar_dirty = true;
                                    dock_dirty = true;
                                    launch_dirty = true;
                                    settings_dirty = true;
                                    if ctx_menu.is_some() {
                                        ctx_dirty = true;
                                    }
                                    if tooltip_slot.is_some() {
                                        tooltip_dirty = true;
                                    }
                                    if let TopPopup::Power { is_dark, .. } = &mut active_popup {
                                        *is_dark = theme_scheme == th::ColorScheme::Dark;
                                    }
                                    popup_dirty = true;
                                }
                                QsHit::Restart => {
                                    stop.store(true, Ordering::Relaxed);
                                    break 'main;
                                }
                                QsHit::Reboot => {
                                    launches.spawn_shell("sudo -n /usr/bin/systemctl reboot || sudo -n /sbin/reboot || sudo -n /usr/sbin/reboot || reboot");
                                }
                            },
                            PopExec::WinSnap(c, zone) => {
                                wm.apply_snap_by_win(&conn, &mut fonts, c, zone);
                            }
                            PopExec::WinMax(c) => {
                                let is_max = wm.clients.iter().find(|cl| cl.client == c).map(|cl| cl.maximized).unwrap_or(false);
                                wm.apply_snap_by_win(
                                    &conn,
                                    &mut fonts,
                                    c,
                                    if is_max { SnapZone::None } else { SnapZone::Maximize },
                                );
                            }
                            PopExec::WinMin(c) => {
                                wm.minimize_client_by_win(&conn, &mut fonts, c);
                            }
                            PopExec::WinMoveWs(c, ws) => {
                                wm.move_client_to_workspace(&conn, &mut fonts, c, ws);
                                force_dock_sync = true;
                                bar_dirty = true;
                            }
                        }
                    }
                }
                x11rb::protocol::Event::ButtonPress(e) if e.event == ctx_win => {
                    let mx = e.event_x as i32;
                    let my = e.event_y as i32;
                    let inside = if let Some(menu) = &ctx_menu {
                        (0..menu.w as i32).contains(&mx) && (0..menu.h as i32).contains(&my)
                    } else {
                        false
                    };
                    if !inside {
                        close_ctx_menu(&conn, ctx_win, &mut ctx_menu, &mut ctx_canvas, &mut ctx_dirty, &mut grab_owner, &wm);
                        if e.detail == 3 {
                            let rx = e.root_x as i32;
                            let ry = e.root_y as i32;
                            if (dock_x..dock_x + phys_dock_w as i32).contains(&rx)
                                && (dock_y as i32..(dock_y + dock_h) as i32).contains(&ry)
                            {
                                let dmx = ((rx - dock_x) as f32 / ui_scale).floor() as i32;
                                if let Some(idx) = hit_dock_slot(&dock_layout, dmx) {
                                    if let Some(slot) = dock_slots.get(idx) {
                                        if slot.kind == DockSlotKind::App || slot.kind == DockSlotKind::Trash {
                                            if let Some(slot_x) = dock_layout.item_xs.get(idx).copied().flatten() {
                                                open_ctx_menu(
                                                    &conn,
                                                    ctx_win,
                                                    &mut ctx_menu,
                                                    &mut ctx_canvas,
                                                    &mut ctx_x,
                                                    &mut ctx_y,
                                                    &mut ctx_dirty,
                                                    &mut grab_owner,
                                                    slot,
                                                    slot_x,
                                                    dock_x,
                                                    dock_y,
                                                    bar_h,
                                                    work_h,
                                                    ui_scale,
                                                    sw,
                                                    &wm,
                                                    current_trash_count,
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    } else if e.detail == 1 {
                        let picked = ctx_menu.as_ref().and_then(|menu| {
                            let lmy = to_logical_i32(e.event_y, menu.scale);
                            if lmy >= CTX_HEADER_H + 4 {
                                let row = ((lmy - (CTX_HEADER_H + 4)) / CTX_ROW_H) as usize;
                                menu.items.get(row).map(|it| (menu.slot.clone(), it.action.clone()))
                            } else {
                                None
                            }
                        });
                        close_ctx_menu(&conn, ctx_win, &mut ctx_menu, &mut ctx_canvas, &mut ctx_dirty, &mut grab_owner, &wm);
                        if let Some((slot, act)) = picked {
                            match act {
                                CtxAction::FocusOrRestore(w) => {
                                    wm.unminimize_and_focus(&conn, &mut fonts, w);
                                    if w == settings_win {
                                        settings_dirty = true;
                                    }
                                }
                                CtxAction::Minimize(w) => {
                                    wm.minimize_client_by_win(&conn, &mut fonts, w);
                                }
                                CtxAction::NewWindow => {
                                    if slot.id == "__rustx_settings__" {
                                        open_settings!();
                                    } else if let Some(cmd) = &slot.exec {
                                        launches.launch(cmd, slot.terminal);
                                    }
                                }
                                CtxAction::TogglePin => {
                                    if let Some(pos) = pinned_apps.iter().position(|p| ids_match(&p.id, &slot.id)) {
                                        pinned_apps.remove(pos);
                                        save_pinned_apps(&pinned_apps);
                                    } else if let Some(app) = all_apps.iter().find(|a| ids_match(&a.app_id(), &slot.id)) {
                                        pinned_apps.push(app.to_pinned());
                                        save_pinned_apps(&pinned_apps);
                                    } else if let Some(exec) = &slot.exec {
                                        pinned_apps.push(PinnedApp {
                                            id: slot.id.clone(),
                                            name: slot.name.clone(),
                                            exec: exec.clone(),
                                            icon_name: slot.icon_name.clone(),
                                            terminal: slot.terminal,
                                            color: slot.color,
                                        });
                                        save_pinned_apps(&pinned_apps);
                                    }
                                    force_dock_sync = true;
                                    if launcher_open {
                                        launch_dirty = true;
                                    }
                                }
                                CtxAction::CloseAll => {
                                    for w in slot.windows {
                                        if wm.close_client_by_win(&conn, &mut fonts, w) == WmAction::CloseInternalSettings {
                                            settings_open = false;
                                            settings_canvas = None;
                                            wp_thumbs = None;
                                            wp_dialog = None;
                                            kbd_add_open = false;
                                        }
                                    }
                                }
                                CtxAction::OpenTrash => open_rustx_trash(&mut launches),
                                CtxAction::EmptyTrash => {
                                    if let Ok(n) = trash_empty() {
                                        current_trash_count = 0;
                                        force_dock_sync = true;
                                        send_toast(
                                            "RustX Trash",
                                            "rustx-trash",
                                            "Trash Emptied",
                                            &format!("Permanently removed {} item{}", n, if n == 1 { "" } else { "s" }),
                                            2400,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
                x11rb::protocol::Event::ButtonPress(e) if e.detail == 3 && e.event == dock_win => {
                    hide_tooltip(&conn, tooltip_win, &mut tooltip_slot, &mut tooltip_canvas, &mut tooltip_dirty);
                    close_ctx_menu(&conn, ctx_win, &mut ctx_menu, &mut ctx_canvas, &mut ctx_dirty, &mut grab_owner, &wm);
                    close_popup(&conn, popup_win, &mut active_popup, &mut popup_canvas, &mut popup_dirty, &mut bar_dirty, &mut grab_owner, &wm);
                    let mx = to_logical_i32(e.event_x, ui_scale);
                    if let Some(idx) = hit_dock_slot(&dock_layout, mx) {
                        if let Some(slot) = dock_slots.get(idx) {
                            if slot.kind == DockSlotKind::App || slot.kind == DockSlotKind::Trash {
                                if launcher_open {
                                    close_launcher(&conn, launch_win, &mut launcher_open, &mut launcher_pin_hover, &mut launch_canvas, &mut bar_dirty, &mut dock_dirty, &mut grab_owner, &wm);
                                }
                                if let Some(slot_x) = dock_layout.item_xs.get(idx).copied().flatten() {
                                    open_ctx_menu(
                                        &conn,
                                        ctx_win,
                                        &mut ctx_menu,
                                        &mut ctx_canvas,
                                        &mut ctx_x,
                                        &mut ctx_y,
                                        &mut ctx_dirty,
                                        &mut grab_owner,
                                        slot,
                                        slot_x,
                                        dock_x,
                                        dock_y,
                                        bar_h,
                                        work_h,
                                        ui_scale,
                                        sw,
                                        &wm,
                                        current_trash_count,
                                    );
                                }
                            }
                        }
                    }
                }
                x11rb::protocol::Event::ButtonRelease(e) if e.detail == 1 && slider_drag => {
                    slider_drag = false;
                    let f = slider_frac(e.event_x as i32, settings_scale);
                    scale_preview = scale_from_frac(f);
                    scale_apply_req = Some(scale_preview);
                    settings_dirty = true;
                }
                x11rb::protocol::Event::ButtonRelease(e) if e.detail == 1 && launch_sb_drag => {
                    launch_sb_drag = false;
                    launch_dirty = true;
                }
                x11rb::protocol::Event::ButtonPress(e) if e.event == launch_win && launcher_open && (e.detail == 4 || e.detail == 5) => {
                    let q = query.to_lowercase();
                    let count = all_apps
                        .iter()
                        .filter(|a| {
                            q.is_empty()
                                || a.name.to_lowercase().contains(&q)
                                || a.comment.to_lowercase().contains(&q)
                        })
                        .count();
                    let max_s = count.saturating_sub(LAUNCHER_MAX_ROWS);
                    let next_s = if e.detail == 4 {
                        launch_scroll.saturating_sub(2)
                    } else {
                        (launch_scroll + 2).min(max_s)
                    };
                    if next_s != launch_scroll {
                        launch_scroll = next_s;
                        launcher_pin_hover = None;
                        launch_dirty = true;
                    }
                }
                x11rb::protocol::Event::ButtonPress(e) if e.event == settings_win && settings_open && (e.detail == 4 || e.detail == 5) => {
                    if let Some(ref mut dlg) = wp_dialog {
                        let d = if e.detail == 4 { -3 } else { 3 };
                        if dlg.handle_wheel(d, SETTINGS_H as i32) {
                            settings_dirty = true;
                        }
                    } else if settings_tab == SettingsTab::Keyboard && kbd_add_open {
                        let avail = available_keyboard_additions(&kbd_layouts);
                        let max_s = avail.len().saturating_sub(KBD_ADD_VISIBLE_ROWS);
                        let next_s = if e.detail == 4 {
                            kbd_add_scroll.saturating_sub(2)
                        } else {
                            (kbd_add_scroll + 2).min(max_s)
                        };
                        if next_s != kbd_add_scroll {
                            kbd_add_scroll = next_s;
                            settings_dirty = true;
                        }
                    }
                }
                x11rb::protocol::Event::ButtonPress(e) if e.detail == 1 => {
                    close_ctx_menu(&conn, ctx_win, &mut ctx_menu, &mut ctx_canvas, &mut ctx_dirty, &mut grab_owner, &wm);
                    close_popup(&conn, popup_win, &mut active_popup, &mut popup_canvas, &mut popup_dirty, &mut bar_dirty, &mut grab_owner, &wm);

                    if let Some(pos) = live_toasts.iter().position(|t| t.win == e.event) {
                        if reduce_motion {
                            let t = live_toasts.remove(pos);
                            let _ = conn.destroy_window(t.win);
                            let moved = layout_toasts(&conn, &mut live_toasts, sw, bar_h, notification_scale, &mut springs);
                            redraw_toasts_at(
                                &conn,
                                gc,
                                depth,
                                &mut fonts,
                                &mut icons,
                                &backdrop,
                                &mut live_toasts,
                                &moved,
                                active_theme,
                            );
                        } else if !live_toasts[pos].exiting {
                            let exit_y = bar_h as i32 - scale_i32(18, live_toasts[pos].scale);
                            let id = live_toasts[pos].id;
                            let cur_y = springs.get_or(toast_y_key(id), live_toasts[pos].y as f32);
                            if (cur_y - exit_y as f32).abs() < 0.5 && !springs.any_active() {
                                let t = live_toasts.remove(pos);
                                let _ = conn.destroy_window(t.win);
                                let moved = layout_toasts(&conn, &mut live_toasts, sw, bar_h, notification_scale, &mut springs);
                                redraw_toasts_at(
                                    &conn, gc, depth, &mut fonts, &mut icons, &backdrop,
                                    &mut live_toasts, &moved, active_theme,
                                );
                            } else {
                                let t = &mut live_toasts[pos];
                                t.exiting = true;
                                t.target_y = exit_y;
                                springs.set_target(toast_y_key(id), exit_y as f32, PRESS);
                                let moved = layout_toasts(&conn, &mut live_toasts, sw, bar_h, notification_scale, &mut springs);
                                redraw_toasts_at(
                                    &conn, gc, depth, &mut fonts, &mut icons, &backdrop,
                                    &mut live_toasts, &moved, active_theme,
                                );
                            }
                        }
                        continue;
                    }

                    if e.event == bar_win {
                        let lx_bar = to_logical_i32(e.event_x, bar_scale);
                        let log_sw = ((sw as f32) / bar_scale).round() as i32;
                        let hit = top_bar_hit(
                            &mut fonts,
                            bar_scale,
                            log_sw,
                            &last_clock,
                            wm.minimized_count(),
                            lx_bar,
                        );
                        match hit {
                            BarHit::Activities => {
                                hide_tooltip(&conn, tooltip_win, &mut tooltip_slot, &mut tooltip_canvas, &mut tooltip_dirty);
                                if launcher_open {
                                    close_launcher(&conn, launch_win, &mut launcher_open, &mut launcher_pin_hover, &mut launch_canvas, &mut bar_dirty, &mut dock_dirty, &mut grab_owner, &wm);
                                }
                                open_popup_at(
                                    &conn,
                                    popup_win,
                                    &mut active_popup,
                                    &mut popup_canvas,
                                    &mut popup_scale,
                                    &mut popup_x,
                                    &mut popup_y,
                                    &mut popup_w,
                                    &mut popup_h,
                                    &mut popup_dirty,
                                    &mut bar_dirty,
                                    &mut grab_owner,
                                    &wm,
                                    TopPopup::Switcher {
                                        entries: wm.switcher_entries(),
                                        offset: 0,
                                        hover_row: None,
                                        hover_close: None,
                                        hover_launcher: false,
                                    },
                                    scale_i32(8, ui_scale),
                                    bar_h as i32 + 6,
                                    sw,
                                    sh,
                                    work_h,
                                    ui_scale,
                                );
                            }
                            BarHit::Workspace(ws) => {
                                wm.switch_workspace(&conn, &mut fonts, ws);
                                for i in 0..4u8 {
                                    springs.set_target(
                                        panel::ws_pill_key(i),
                                        if i == ws { 1.0 } else { 0.0 },
                                        SNAPPY,
                                    );
                                }
                                force_dock_sync = true;
                                bar_dirty = true;
                                dock_dirty = true;
                            }
                            BarHit::Restore => {
                                wm.restore_last_minimized(&conn, &mut fonts);
                                bar_dirty = true;
                            }
                            BarHit::Clock => {
                                hide_tooltip(&conn, tooltip_win, &mut tooltip_slot, &mut tooltip_canvas, &mut tooltip_dirty);
                                let now = Local::now().date_naive();
                                let px = (sw as i32 - scale_i32(CAL_W, ui_scale)) / 2;
                                open_popup_at(
                                    &conn,
                                    popup_win,
                                    &mut active_popup,
                                    &mut popup_canvas,
                                    &mut popup_scale,
                                    &mut popup_x,
                                    &mut popup_y,
                                    &mut popup_w,
                                    &mut popup_h,
                                    &mut popup_dirty,
                                    &mut bar_dirty,
                                    &mut grab_owner,
                                    &wm,
                                    TopPopup::Calendar {
                                        year: now.year(),
                                        month: now.month(),
                                        hover_prev: false,
                                        hover_next: false,
                                        hover_today: false,
                                    },
                                    px,
                                    bar_h as i32 + 6,
                                    sw,
                                    sh,
                                    work_h,
                                    ui_scale,
                                );
                            }
                            BarHit::Term => {
                                launches.launch(&detect_terminal_cmd(), false);
                            }
                            BarHit::Keyboard => {
                                hide_tooltip(&conn, tooltip_win, &mut tooltip_slot, &mut tooltip_canvas, &mut tooltip_dirty);
                                if launcher_open {
                                    close_launcher(&conn, launch_win, &mut launcher_open, &mut launcher_pin_hover, &mut launch_canvas, &mut bar_dirty, &mut dock_dirty, &mut grab_owner, &wm);
                                }
                                let kbd_x = panel::kbd_button_x(log_sw);
                                let px = scale_i32(kbd_x + TOP_KBD_W, bar_scale) - scale_i32(KBD_POPUP_W, ui_scale);
                                open_popup_at(
                                    &conn,
                                    popup_win,
                                    &mut active_popup,
                                    &mut popup_canvas,
                                    &mut popup_scale,
                                    &mut popup_x,
                                    &mut popup_y,
                                    &mut popup_w,
                                    &mut popup_h,
                                    &mut popup_dirty,
                                    &mut bar_dirty,
                                    &mut grab_owner,
                                    &wm,
                                    TopPopup::Keyboard {
                                        layouts: kbd_layouts.clone(),
                                        active: active_kbd.clone(),
                                        hover: None,
                                        hover_settings: false,
                                    },
                                    px,
                                    bar_h as i32 + 6,
                                    sw,
                                    sh,
                                    work_h,
                                    ui_scale,
                                );
                            }
                            BarHit::Apps => {
                                hide_tooltip(&conn, tooltip_win, &mut tooltip_slot, &mut tooltip_canvas, &mut tooltip_dirty);
                                if launcher_open {
                                    close_launcher(&conn, launch_win, &mut launcher_open, &mut launcher_pin_hover, &mut launch_canvas, &mut bar_dirty, &mut dock_dirty, &mut grab_owner, &wm);
                                } else {
                                    open_launcher(
                                        &conn,
                                        launch_win,
                                        &mut lx,
                                        &mut ly,
                                        dock_x,
                                        dock_y,
                                        &dock_layout,
                                        ui_scale,
                                        sw,
                                        bar_h,
                                        phys_launch_w,
                                        phys_launch_h,
                                        launch_scale,
                                        &mut launcher_open,
                                        &mut launcher_pin_hover,
                                        &mut launch_canvas,
                                        &mut launch_scroll,
                                        &mut launch_sb_drag,
                                        &mut launch_sb_hover,
                                        &mut all_apps,
                                        &mut apps_mtime,
                                        &mut query,
                                        &mut selected,
                                        &mut bar_dirty,
                                        &mut dock_dirty,
                                        &mut launch_dirty,
                                        &mut force_dock_sync,
                                        &mut grab_owner,
                                        &wm,
                                        cur_default,
                                    );
                                }
                            }
                            BarHit::Power => {
                                hide_tooltip(&conn, tooltip_win, &mut tooltip_slot, &mut tooltip_canvas, &mut tooltip_dirty);
                                let px = sw as i32 - scale_i32(POW_W + 8, ui_scale);
                                open_popup_at(
                                    &conn,
                                    popup_win,
                                    &mut active_popup,
                                    &mut popup_canvas,
                                    &mut popup_scale,
                                    &mut popup_x,
                                    &mut popup_y,
                                    &mut popup_w,
                                    &mut popup_h,
                                    &mut popup_dirty,
                                    &mut bar_dirty,
                                    &mut grab_owner,
                                    &wm,
                                    TopPopup::Power {
                                        hover: None,
                                        transparency,
                                        smooth_motion: !reduce_motion,
                                        is_dark: theme_scheme == th::ColorScheme::Dark,
                                        scale_frac: ((ui_scale - settings::SCALE_MIN)
                                            / (settings::SCALE_MAX - settings::SCALE_MIN))
                                            .clamp(0.0, 1.0),
                                    },
                                    px,
                                    bar_h as i32 + 6,
                                    sw,
                                    sh,
                                    work_h,
                                    ui_scale,
                                );
                            }
                            BarHit::None | BarHit::Screenshot | BarHit::Clipboard => {}
                        }
                    } else if e.event == dock_win {
                        hide_tooltip(&conn, tooltip_win, &mut tooltip_slot, &mut tooltip_canvas, &mut tooltip_dirty);
                        let mx = to_logical_i32(e.event_x, ui_scale);
                        if let Some(idx) = hit_dock_slot(&dock_layout, mx) {
                            springs.snap(panel::dock_press_key(idx), 1.0);
                            springs.set_target(panel::dock_press_key(idx), 0.0, PRESS);
                            dock_dirty = true;
                            if let Some(slot) = dock_slots.get(idx).cloned() {
                                match slot.kind {
                                    DockSlotKind::Launcher => {
                                        if launcher_open {
                                            close_launcher(&conn, launch_win, &mut launcher_open, &mut launcher_pin_hover, &mut launch_canvas, &mut bar_dirty, &mut dock_dirty, &mut grab_owner, &wm);
                                        } else {
                                            open_launcher(
                                                &conn,
                                                launch_win,
                                                &mut lx,
                                                &mut ly,
                                                dock_x,
                                                dock_y,
                                                &dock_layout,
                                                ui_scale,
                                                sw,
                                                bar_h,
                                                phys_launch_w,
                                                phys_launch_h,
                                                launch_scale,
                                                &mut launcher_open,
                                                &mut launcher_pin_hover,
                                                &mut launch_canvas,
                                                &mut launch_scroll,
                                                &mut launch_sb_drag,
                                                &mut launch_sb_hover,
                                                &mut all_apps,
                                                &mut apps_mtime,
                                                &mut query,
                                                &mut selected,
                                                &mut bar_dirty,
                                                &mut dock_dirty,
                                                &mut launch_dirty,
                                                &mut force_dock_sync,
                                                &mut grab_owner,
                                                &wm,
                                                cur_default,
                                            );
                                        }
                                    }
                                    DockSlotKind::Trash => {
                                        if launcher_open {
                                            close_launcher(&conn, launch_win, &mut launcher_open, &mut launcher_pin_hover, &mut launch_canvas, &mut bar_dirty, &mut dock_dirty, &mut grab_owner, &wm);
                                        }
                                        open_rustx_trash(&mut launches);
                                    }
                                    DockSlotKind::App => {
                                        if launcher_open {
                                            close_launcher(&conn, launch_win, &mut launcher_open, &mut launcher_pin_hover, &mut launch_canvas, &mut bar_dirty, &mut dock_dirty, &mut grab_owner, &wm);
                                        }
                                        if slot.windows.is_empty() {
                                            if slot.id == "__rustx_settings__" {
                                                open_settings!();
                                            } else if let Some(cmd) = &slot.exec {
                                                launches.launch(cmd, slot.terminal);
                                            }
                                        } else if slot.windows.len() == 1 {
                                            let w = slot.windows[0];
                                            let is_min = wm
                                                .clients
                                                .iter()
                                                .find(|c| c.client == w)
                                                .map(|c| c.minimized)
                                                .unwrap_or(false);
                                            if is_min {
                                                wm.unminimize_and_focus(&conn, &mut fonts, w);
                                                if w == settings_win {
                                                    settings_dirty = true;
                                                }
                                            } else if wm.active == Some(w) {
                                                wm.minimize_client_by_win(&conn, &mut fonts, w);
                                            } else {
                                                wm.focus_client(&conn, &mut fonts, w);
                                            }
                                        } else {
                                            let target = if let Some(active_pos) = wm.active.and_then(|a| slot.windows.iter().position(|&w| w == a)) {
                                                slot.windows[(active_pos + 1) % slot.windows.len()]
                                            } else {
                                                wm.clients
                                                    .iter()
                                                    .rev()
                                                    .find(|c| slot.windows.contains(&c.client) && !c.minimized)
                                                    .or_else(|| wm.clients.iter().rev().find(|c| slot.windows.contains(&c.client)))
                                                    .map(|c| c.client)
                                                    .unwrap_or(slot.windows[0])
                                            };
                                            wm.unminimize_and_focus(&conn, &mut fonts, target);
                                        }
                                    }
                                }
                            }
                        }
                    } else if e.event == settings_win && settings_open && wp_dialog.is_some() {
                        let lx = to_logical_i32(e.event_x, settings_scale);
                        let ly = to_logical_i32(e.event_y, settings_scale);
                        let outcome = wp_dialog
                            .as_mut()
                            .map(|d| d.handle_click(lx, ly, SETTINGS_W as i32, SETTINGS_H as i32))
                            .unwrap_or(FileDialogOutcome::None);
                        match outcome {
                            FileDialogOutcome::Confirmed(path) => {
                                if path.is_file() {
                                    let path_str = path.to_string_lossy().into_owned();
                                    custom_wp = Some(path_str.clone());
                                    custom_wp_saved.retain(|p| p != &path_str);
                                    custom_wp_saved.insert(0, path_str);
                                    custom_wp_saved.truncate(6);
                                    custom_wps = build_custom_wallpaper_list(custom_wp.as_deref(), &custom_wp_saved);
                                    wp_resize_due = None;
                                    backdrop = refresh_desktop_backdrop(
                                        &conn,
                                        gc,
                                        screen.root,
                                        depth,
                                        sw,
                                        sh,
                                        xrootpmap_atom,
                                        active_wp,
                                        custom_wp.as_deref(),
                                        &mut prev_wp_pixmap,
                                        &mut retired_wp_pixmaps,
                                        &mut fonts,
                                        &mut icons,
                                        &mut live_toasts,
                                        ui_scale,
                                        active_accent,
                                        theme_scheme,
                                        &mut wp_seed,
                                        &mut active_theme,
                                        &mut wm,
                                    );
                                    save_current_settings(
                                        active_wp,
                                        &custom_wp,
                                        &custom_wp_saved,
                                        ui_scale,
                                        &active_kbd,
                                        &kbd_layouts,
                                        active_accent,
                                        Some(active_theme.seed),
                                        transparency,
                                        scheme_pref,
                                        persisted_reduce_motion,
                                    );
                                    bar_dirty = true;
                                    dock_dirty = true;
                                }
                                wp_dialog = None;
                                settings_dirty = true;
                            }
                            FileDialogOutcome::Cancelled => {
                                wp_dialog = None;
                                settings_dirty = true;
                            }
                            FileDialogOutcome::None => {
                                settings_dirty = true;
                            }
                        }
                    } else if e.event == settings_win && settings_open {
                        let hit = hit_test(
                            settings_tab,
                            e.event_x as i32,
                            e.event_y as i32,
                            settings_scale,
                            &custom_wps,
                            &kbd_layouts,
                            kbd_add_open,
                            kbd_add_scroll,
                        );
                        if kbd_add_open && !matches!(hit, SettingsHit::AddKeyboardBtn | SettingsHit::AddKeyboardOption(_)) {
                            kbd_add_open = false;
                            settings_dirty = true;
                        }
                        match hit {
                            SettingsHit::TabAppearance => {
                                if settings_tab != SettingsTab::Appearance {
                                    custom_wps = build_custom_wallpaper_list(custom_wp.as_deref(), &custom_wp_saved);
                                }
                                settings_tab = SettingsTab::Appearance;
                                kbd_add_open = false;
                                settings_dirty = true;
                            }
                            SettingsHit::TabDisplay => {
                                settings_tab = SettingsTab::Display;
                                kbd_add_open = false;
                                settings_dirty = true;
                            }
                            SettingsHit::TabKeyboard => {
                                settings_tab = SettingsTab::Keyboard;
                                kbd_add_open = false;
                                kbd_add_scroll = 0;
                                settings_dirty = true;
                            }
                            SettingsHit::TabAbout => {
                                sys_info = SystemInfo::collect(sw, sh, ui_scale);
                                settings_tab = SettingsTab::About;
                                kbd_add_open = false;
                                settings_dirty = true;
                            }
                            SettingsHit::Transparency => {
                                transparency = !transparency;
                                springs.set_target(
                                    KEY_SETTINGS_SWITCH_TRANSP,
                                    if transparency { 1.0 } else { 0.0 },
                                    PRESS,
                                );
                                save_current_settings(
                                    active_wp,
                                    &custom_wp,
                                    &custom_wp_saved,
                                    ui_scale,
                                    &active_kbd,
                                    &kbd_layouts,
                                    active_accent,
                                    Some(active_theme.seed),
                                    transparency,
                                    scheme_pref,
                                    persisted_reduce_motion,
                                );
                                bar_dirty = true;
                                dock_dirty = true;
                                launch_dirty = true;
                                popup_dirty = true;
                                settings_dirty = true;
                            }
                            SettingsHit::ReduceMotion => {
                                let next = !reduce_motion;
                                persisted_reduce_motion = next;
                                reduce_motion_env_override = false;
                                reduce_motion = next;
                                springs.set_reduced_motion(reduce_motion);
                                wm.set_reduce_motion(&conn, &mut fonts, reduce_motion);
                                springs.set_target(
                                    KEY_SETTINGS_SWITCH_REDUCE,
                                    if reduce_motion { 1.0 } else { 0.0 },
                                    PRESS,
                                );
                                save_current_settings(
                                    active_wp,
                                    &custom_wp,
                                    &custom_wp_saved,
                                    ui_scale,
                                    &active_kbd,
                                    &kbd_layouts,
                                    active_accent,
                                    Some(active_theme.seed),
                                    transparency,
                                    scheme_pref,
                                    persisted_reduce_motion,
                                );
                                settings_dirty = true;
                            }
                            SettingsHit::Scheme(pref) => {
                                if pref != scheme_pref {
                                    scheme_pref = pref;
                                    theme_scheme = scheme_pref.resolve();
                                    active_theme = resolve_active_theme(active_accent, wp_seed, theme_scheme);
                                    publish_x11_resources(&conn, screen.root, ui_scale, active_theme.seed, theme_scheme);
                                    save_current_settings(
                                        active_wp,
                                        &custom_wp,
                                        &custom_wp_saved,
                                        ui_scale,
                                        &active_kbd,
                                        &kbd_layouts,
                                        active_accent,
                                        Some(active_theme.seed),
                                        transparency,
                                        scheme_pref,
                                        persisted_reduce_motion,
                                    );
                                    sync_window_backgrounds(
                                        &conn, active_theme, bar_win, dock_win, tooltip_win, launch_win,
                                        ctx_win, popup_win, settings_win, &live_toasts,
                                    );
                                    wm.set_accent(&conn, &mut fonts, active_theme);
                                    for t in &mut live_toasts {
                                        draw_toast(t, &mut fonts, &mut icons, &backdrop, active_theme);
                                        t.canvas.put_to_x11(&conn, t.win, gc, depth);
                                    }
                                    bar_dirty = true;
                                    dock_dirty = true;
                                    settings_dirty = true;
                                    if launcher_open {
                                        launch_dirty = true;
                                    }
                                    if !matches!(active_popup, TopPopup::None) {
                                        popup_dirty = true;
                                    }
                                }
                            }
                            SettingsHit::Accent(idx) => {
                                if idx < th::ACCENT_COUNT && idx != active_accent {
                                    let prev_acc = active_accent;
                                    active_accent = idx;
                                    springs.set_target(key_settings_accent_scale(prev_acc), 1.0, PRESS);
                                    springs.set_target(key_settings_accent_scale(idx), 1.06, PRESS);
                                    active_theme = resolve_active_theme(active_accent, wp_seed, theme_scheme);
                                    publish_x11_resources(&conn, screen.root, ui_scale, active_theme.seed, theme_scheme);
                                    save_current_settings(
                                        active_wp,
                                        &custom_wp,
                                        &custom_wp_saved,
                                        ui_scale,
                                        &active_kbd,
                                        &kbd_layouts,
                                        active_accent,
                                        Some(active_theme.seed),
                                        transparency,
                                        scheme_pref,
                                        persisted_reduce_motion,
                                    );
                                    sync_window_backgrounds(
                                        &conn, active_theme, bar_win, dock_win, tooltip_win, launch_win,
                                        ctx_win, popup_win, settings_win, &live_toasts,
                                    );
                                    wm.set_accent(&conn, &mut fonts, active_theme);
                                    for t in &mut live_toasts {
                                        draw_toast(t, &mut fonts, &mut icons, &backdrop, active_theme);
                                        t.canvas.put_to_x11(&conn, t.win, gc, depth);
                                    }
                                    bar_dirty = true;
                                    dock_dirty = true;
                                    settings_dirty = true;
                                    if launcher_open {
                                        launch_dirty = true;
                                    }
                                    if !matches!(active_popup, TopPopup::None) {
                                        popup_dirty = true;
                                    }
                                }
                            }
                            SettingsHit::Wallpaper(idx) => {
                                if custom_wp.is_some() || idx != active_wp {
                                    custom_wp = None;
                                    active_wp = idx;
                                    wp_resize_due = None;
                                    backdrop = refresh_desktop_backdrop(
                                        &conn,
                                        gc,
                                        screen.root,
                                        depth,
                                        sw,
                                        sh,
                                        xrootpmap_atom,
                                        active_wp,
                                        None,
                                        &mut prev_wp_pixmap,
                                        &mut retired_wp_pixmaps,
                                        &mut fonts,
                                        &mut icons,
                                        &mut live_toasts,
                                        ui_scale,
                                        active_accent,
                                        theme_scheme,
                                        &mut wp_seed,
                                        &mut active_theme,
                                        &mut wm,
                                    );
                                    save_current_settings(
                                        active_wp,
                                        &custom_wp,
                                        &custom_wp_saved,
                                        ui_scale,
                                        &active_kbd,
                                        &kbd_layouts,
                                        active_accent,
                                        Some(active_theme.seed),
                                        transparency,
                                        scheme_pref,
                                        persisted_reduce_motion,
                                    );
                                    bar_dirty = true;
                                    dock_dirty = true;
                                    settings_dirty = true;
                                }
                            }
                            SettingsHit::UseAurora => {
                                if custom_wp.take().is_some() {
                                    wp_resize_due = None;
                                    backdrop = refresh_desktop_backdrop(
                                        &conn,
                                        gc,
                                        screen.root,
                                        depth,
                                        sw,
                                        sh,
                                        xrootpmap_atom,
                                        active_wp,
                                        None,
                                        &mut prev_wp_pixmap,
                                        &mut retired_wp_pixmaps,
                                        &mut fonts,
                                        &mut icons,
                                        &mut live_toasts,
                                        ui_scale,
                                        active_accent,
                                        theme_scheme,
                                        &mut wp_seed,
                                        &mut active_theme,
                                        &mut wm,
                                    );
                                    save_current_settings(
                                        active_wp,
                                        &custom_wp,
                                        &custom_wp_saved,
                                        ui_scale,
                                        &active_kbd,
                                        &kbd_layouts,
                                        active_accent,
                                        Some(active_theme.seed),
                                        transparency,
                                        scheme_pref,
                                        persisted_reduce_motion,
                                    );
                                    bar_dirty = true;
                                    dock_dirty = true;
                                    settings_dirty = true;
                                }
                            }
                            SettingsHit::ChooseCustomWallpaper => {
                                let home = std::env::var("HOME").unwrap_or_else(|_| "/home/desk".to_string());
                                let pics = Path::new(&home).join("Pictures");
                                let start_dir = if pics.is_dir() {
                                    pics
                                } else {
                                    Path::new(&home).to_path_buf()
                                };
                                wp_dialog = Some(FileDialog::open(
                                    FileDialogMode::OpenFile,
                                    "Choose Wallpaper Image",
                                    &start_dir,
                                    "",
                                    &["png", "jpg", "jpeg", "webp", "bmp", "gif"],
                                ));
                                settings_dirty = true;
                            }
                            SettingsHit::CustomWallpaper(idx) => {
                                if let Some((_, path, _)) = custom_wps.get(idx).cloned() {
                                    custom_wp = Some(path);
                                    wp_resize_due = None;
                                    backdrop = refresh_desktop_backdrop(
                                        &conn,
                                        gc,
                                        screen.root,
                                        depth,
                                        sw,
                                        sh,
                                        xrootpmap_atom,
                                        active_wp,
                                        custom_wp.as_deref(),
                                        &mut prev_wp_pixmap,
                                        &mut retired_wp_pixmaps,
                                        &mut fonts,
                                        &mut icons,
                                        &mut live_toasts,
                                        ui_scale,
                                        active_accent,
                                        theme_scheme,
                                        &mut wp_seed,
                                        &mut active_theme,
                                        &mut wm,
                                    );
                                    save_current_settings(
                                        active_wp,
                                        &custom_wp,
                                        &custom_wp_saved,
                                        ui_scale,
                                        &active_kbd,
                                        &kbd_layouts,
                                        active_accent,
                                        Some(active_theme.seed),
                                        transparency,
                                        scheme_pref,
                                        persisted_reduce_motion,
                                    );
                                    bar_dirty = true;
                                    dock_dirty = true;
                                    settings_dirty = true;
                                }
                            }
                            SettingsHit::RemoveCustomWallpaper(idx) => {
                                if let Some((_, path, true)) = custom_wps.get(idx).cloned() {
                                    custom_wp_saved.retain(|p| p != &path);
                                    let was_active = custom_wp.as_deref() == Some(path.as_str());
                                    if was_active {
                                        custom_wp = None;
                                    }
                                    custom_wps = build_custom_wallpaper_list(custom_wp.as_deref(), &custom_wp_saved);
                                    if was_active {
                                        wp_resize_due = None;
                                        backdrop = refresh_desktop_backdrop(
                                            &conn,
                                            gc,
                                            screen.root,
                                            depth,
                                            sw,
                                            sh,
                                            xrootpmap_atom,
                                            active_wp,
                                            None,
                                            &mut prev_wp_pixmap,
                                            &mut retired_wp_pixmaps,
                                            &mut fonts,
                                            &mut icons,
                                            &mut live_toasts,
                                            ui_scale,
                                            active_accent,
                                            theme_scheme,
                                            &mut wp_seed,
                                            &mut active_theme,
                                            &mut wm,
                                        );
                                        bar_dirty = true;
                                        dock_dirty = true;
                                    }
                                    save_current_settings(
                                        active_wp,
                                        &custom_wp,
                                        &custom_wp_saved,
                                        ui_scale,
                                        &active_kbd,
                                        &kbd_layouts,
                                        active_accent,
                                        Some(active_theme.seed),
                                        transparency,
                                        scheme_pref,
                                        persisted_reduce_motion,
                                    );
                                    settings_dirty = true;
                                }
                            }
                            SettingsHit::AddKeyboardBtn => {
                                kbd_add_open = !kbd_add_open;
                                kbd_add_scroll = 0;
                                settings_dirty = true;
                            }
                            SettingsHit::AddKeyboardOption(idx) => {
                                let avail = available_keyboard_additions(&kbd_layouts);
                                if let Some(&(code, _)) = avail.get(idx) {
                                    if add_keyboard_layout(&mut kbd_layouts, &mut active_kbd, code) {
                                        apply_keyboard_layout(&active_kbd);
                                        save_current_settings(
                                            active_wp,
                                            &custom_wp,
                                            &custom_wp_saved,
                                            ui_scale,
                                            &active_kbd,
                                            &kbd_layouts,
                                            active_accent,
                                            Some(active_theme.seed),
                                            transparency,
                                            scheme_pref,
                                            persisted_reduce_motion,
                                        );
                                        bar_dirty = true;
                                    }
                                }
                                kbd_add_open = false;
                                kbd_add_scroll = 0;
                                settings_dirty = true;
                            }
                            SettingsHit::SelectKeyboard(idx) => {
                                if let Some(code) = kbd_layouts.get(idx).cloned() {
                                    active_kbd = code;
                                    apply_keyboard_layout(&active_kbd);
                                    save_current_settings(
                                        active_wp,
                                        &custom_wp,
                                        &custom_wp_saved,
                                        ui_scale,
                                        &active_kbd,
                                        &kbd_layouts,
                                        active_accent,
                                        Some(active_theme.seed),
                                        transparency,
                                        scheme_pref,
                                        persisted_reduce_motion,
                                    );
                                    bar_dirty = true;
                                    settings_dirty = true;
                                }
                            }
                            SettingsHit::SetPrimaryKeyboard(idx) => {
                                if let Some(new_act) = set_primary_keyboard_layout(&mut kbd_layouts, &mut active_kbd, idx) {
                                    apply_keyboard_layout(&new_act);
                                    save_current_settings(
                                        active_wp,
                                        &custom_wp,
                                        &custom_wp_saved,
                                        ui_scale,
                                        &active_kbd,
                                        &kbd_layouts,
                                        active_accent,
                                        Some(active_theme.seed),
                                        transparency,
                                        scheme_pref,
                                        persisted_reduce_motion,
                                    );
                                    bar_dirty = true;
                                    settings_dirty = true;
                                }
                            }
                            SettingsHit::RemoveKeyboard(idx) => {
                                if let Some(changed) = remove_keyboard_layout(&mut kbd_layouts, &mut active_kbd, idx) {
                                    if !changed.is_empty() {
                                        apply_keyboard_layout(&changed);
                                    }
                                    save_current_settings(
                                        active_wp,
                                        &custom_wp,
                                        &custom_wp_saved,
                                        ui_scale,
                                        &active_kbd,
                                        &kbd_layouts,
                                        active_accent,
                                        Some(active_theme.seed),
                                        transparency,
                                        scheme_pref,
                                        persisted_reduce_motion,
                                    );
                                    bar_dirty = true;
                                    settings_dirty = true;
                                }
                            }
                            SettingsHit::AboutUpdateBtn => {
                                if update_started.is_some() {
                                    continue;
                                }
                                update_started = Some(Instant::now());
                                update_status = if update_ready {
                                    "Installing rustx-web update...".to_string()
                                } else {
                                    "Checking GitHub releases...".to_string()
                                };
                                spawn_update_cmd(update_ready, upd_tx.clone());
                                settings_dirty = true;
                            }
                            SettingsHit::ScaleSlider => {
                                slider_drag = true;
                                scale_preview = scale_from_frac(slider_frac(e.event_x as i32, settings_scale));
                                settings_dirty = true;
                            }
                            SettingsHit::None => {}
                        }
                    } else if e.event == launch_win && launcher_open {
                        let ex = to_logical_i32(e.event_x, launch_scale);
                        let ey = to_logical_i32(e.event_y, launch_scale);
                        let q = query.to_lowercase();
                        let filtered: Vec<&AppEntry> = all_apps
                            .iter()
                            .filter(|a| {
                                q.is_empty()
                                    || a.name.to_lowercase().contains(&q)
                                    || a.comment.to_lowercase().contains(&q)
                            })
                            .collect();
                        let list_bot = LAUNCHER_LIST_Y + (LAUNCHER_MAX_ROWS as i32) * LAUNCHER_ROW_H;
                        if filtered.len() > LAUNCHER_MAX_ROWS
                            && ex >= SB_X - 8
                            && ey >= LAUNCHER_LIST_Y
                            && ey < list_bot
                        {
                            launch_sb_drag = true;
                            launch_scroll = launcher_scroll_from_y(ey, filtered.len());
                            launcher_pin_hover = None;
                            launch_dirty = true;
                            continue;
                        }
                        let y = ey - LAUNCHER_LIST_Y;
                        if y >= 0 && y % LAUNCHER_ROW_H < LAUNCHER_CARD_H {
                            let row = (y / LAUNCHER_ROW_H) as usize;
                            let row_y_in = y - (row as i32) * LAUNCHER_ROW_H;
                            let max_scroll = filtered.len().saturating_sub(LAUNCHER_MAX_ROWS);
                            let eff_scroll = launch_scroll.min(max_scroll);
                            if row < LAUNCHER_MAX_ROWS {
                                if let Some(app) = filtered.get(eff_scroll + row) {
                                    let clicked_pin = (PIN_BTN_X..=PIN_BTN_X + PIN_BTN_W).contains(&ex)
                                        && (PIN_BTN_Y..PIN_BTN_Y + PIN_BTN_H).contains(&row_y_in);
                                    if clicked_pin {
                                        let id = app.app_id();
                                        if let Some(pos) = pinned_apps.iter().position(|p| ids_match(&p.id, &id)) {
                                            pinned_apps.remove(pos);
                                        } else {
                                            pinned_apps.push(app.to_pinned());
                                        }
                                        save_pinned_apps(&pinned_apps);
                                        force_dock_sync = true;
                                        launch_dirty = true;
                                    } else {
                                        if app.exec == "__rustx_settings__" {
                                            open_settings!();
                                        } else {
                                            launches.launch(&app.exec, app.terminal);
                                        }
                                        close_launcher(&conn, launch_win, &mut launcher_open, &mut launcher_pin_hover, &mut launch_canvas, &mut bar_dirty, &mut dock_dirty, &mut grab_owner, &wm);
                                    }
                                }
                            }
                        }
                    }
                }
                x11rb::protocol::Event::KeyPress(e) if !matches!(active_popup, TopPopup::None) && e.event == popup_win => {
                    let shift = u16::from(e.state) & u16::from(KeyButMask::SHIFT) != 0;
                    let (sym, ch) = keymap_cache.keycode_to_key(e.detail, shift);
                    if sym == 0xFF1B {
                        close_popup(&conn, popup_win, &mut active_popup, &mut popup_canvas, &mut popup_dirty, &mut bar_dirty, &mut grab_owner, &wm);
                    } else if matches!(active_popup, TopPopup::Clipboard) {
                        if let Some(clipboard) = clipboard.as_mut() {
                            clipboard.key(sym, ch);
                            popup_dirty = true;
                        }
                    }
                }
                x11rb::protocol::Event::KeyPress(e) if ctx_menu.is_some() && e.event == ctx_win => {
                    if keymap_cache.lookup(e.detail, false) == 0xFF1B {
                        close_ctx_menu(&conn, ctx_win, &mut ctx_menu, &mut ctx_canvas, &mut ctx_dirty, &mut grab_owner, &wm);
                    }
                }
                x11rb::protocol::Event::KeyPress(e) if e.event == settings_win && settings_open => {
                    if wp_dialog.is_some() {
                        let shift = u16::from(e.state) & u16::from(KeyButMask::SHIFT) != 0;
                        let (sym, ch) = keymap_cache.keycode_to_key(e.detail, shift);
                        let outcome = wp_dialog
                            .as_mut()
                            .map(|d| d.handle_key(sym, ch))
                            .unwrap_or(FileDialogOutcome::None);
                        match outcome {
                            FileDialogOutcome::Confirmed(path) => {
                                if path.is_file() {
                                    let path_str = path.to_string_lossy().into_owned();
                                    custom_wp = Some(path_str.clone());
                                    custom_wp_saved.retain(|p| p != &path_str);
                                    custom_wp_saved.insert(0, path_str);
                                    custom_wp_saved.truncate(6);
                                    custom_wps = build_custom_wallpaper_list(custom_wp.as_deref(), &custom_wp_saved);
                                    wp_resize_due = None;
                                    backdrop = refresh_desktop_backdrop(
                                        &conn,
                                        gc,
                                        screen.root,
                                        depth,
                                        sw,
                                        sh,
                                        xrootpmap_atom,
                                        active_wp,
                                        custom_wp.as_deref(),
                                        &mut prev_wp_pixmap,
                                        &mut retired_wp_pixmaps,
                                        &mut fonts,
                                        &mut icons,
                                        &mut live_toasts,
                                        ui_scale,
                                        active_accent,
                                        theme_scheme,
                                        &mut wp_seed,
                                        &mut active_theme,
                                        &mut wm,
                                    );
                                    save_current_settings(
                                        active_wp,
                                        &custom_wp,
                                        &custom_wp_saved,
                                        ui_scale,
                                        &active_kbd,
                                        &kbd_layouts,
                                        active_accent,
                                        Some(active_theme.seed),
                                        transparency,
                                        scheme_pref,
                                        persisted_reduce_motion,
                                    );
                                    bar_dirty = true;
                                    dock_dirty = true;
                                }
                                wp_dialog = None;
                                settings_dirty = true;
                            }
                            FileDialogOutcome::Cancelled => {
                                wp_dialog = None;
                                settings_dirty = true;
                            }
                            FileDialogOutcome::None => {
                                settings_dirty = true;
                            }
                        }
                    } else if keymap_cache.lookup(e.detail, false) == 0xFF1B {
                        if kbd_add_open {
                            kbd_add_open = false;
                            settings_dirty = true;
                        } else {
                            settings_open = false;
                            settings_canvas = None;
                            wp_thumbs = None;
                            wm.hide_internal_window(&conn, &mut fonts, settings_win);
                        }
                    }
                }
                x11rb::protocol::Event::KeyPress(e) if launcher_open && e.event == launch_win => {
                    let sym = keymap_cache.lookup(e.detail, false);
                    match sym {
                        0xFF1B => close_launcher(&conn, launch_win, &mut launcher_open, &mut launcher_pin_hover, &mut launch_canvas, &mut bar_dirty, &mut dock_dirty, &mut grab_owner, &wm),
                        0xFF0D => {
                            let q = query.to_lowercase();
                            let filtered: Vec<&AppEntry> = all_apps
                                .iter()
                                .filter(|a| {
                                    q.is_empty()
                                        || a.name.to_lowercase().contains(&q)
                                        || a.comment.to_lowercase().contains(&q)
                                })
                                .collect();
                            if let Some(app) = filtered.get(selected) {
                                if app.exec == "__rustx_settings__" {
                                    open_settings!();
                                } else {
                                    launches.launch(&app.exec, app.terminal);
                                }
                            }
                            close_launcher(&conn, launch_win, &mut launcher_open, &mut launcher_pin_hover, &mut launch_canvas, &mut bar_dirty, &mut dock_dirty, &mut grab_owner, &wm);
                        }
                        0xFF08 => {
                            query.pop();
                            selected = 0;
                            launch_scroll = 0;
                            launcher_pin_hover = None;
                            launch_dirty = true;
                        }
                        0xFF52 => {
                            selected = selected.saturating_sub(1);
                            if selected < launch_scroll {
                                launch_scroll = selected;
                            }
                            launcher_pin_hover = None;
                            launch_dirty = true;
                        }
                        0xFF54 => {
                            let q = query.to_lowercase();
                            let count = all_apps
                                .iter()
                                .filter(|a| {
                                    q.is_empty()
                                        || a.name.to_lowercase().contains(&q)
                                        || a.comment.to_lowercase().contains(&q)
                                })
                                .count();
                            if selected + 1 < count {
                                selected += 1;
                                if selected >= launch_scroll + LAUNCHER_MAX_ROWS {
                                    launch_scroll = selected + 1 - LAUNCHER_MAX_ROWS;
                                }
                                launcher_pin_hover = None;
                                launch_dirty = true;
                            }
                        }
                        0xFF55 => {
                            selected = selected.saturating_sub(LAUNCHER_MAX_ROWS);
                            if selected < launch_scroll {
                                launch_scroll = selected;
                            }
                            launcher_pin_hover = None;
                            launch_dirty = true;
                        }
                        0xFF56 => {
                            let q = query.to_lowercase();
                            let count = all_apps
                                .iter()
                                .filter(|a| {
                                    q.is_empty()
                                        || a.name.to_lowercase().contains(&q)
                                        || a.comment.to_lowercase().contains(&q)
                                })
                                .count();
                            if count > 0 {
                                selected = (selected + LAUNCHER_MAX_ROWS).min(count - 1);
                                if selected >= launch_scroll + LAUNCHER_MAX_ROWS {
                                    launch_scroll = selected + 1 - LAUNCHER_MAX_ROWS;
                                }
                                launcher_pin_hover = None;
                                launch_dirty = true;
                            }
                        }
                        0xFF50 => {
                            selected = 0;
                            launch_scroll = 0;
                            launcher_pin_hover = None;
                            launch_dirty = true;
                        }
                        0xFF57 => {
                            let q = query.to_lowercase();
                            let count = all_apps
                                .iter()
                                .filter(|a| {
                                    q.is_empty()
                                        || a.name.to_lowercase().contains(&q)
                                        || a.comment.to_lowercase().contains(&q)
                                })
                                .count();
                            if count > 0 {
                                selected = count - 1;
                                launch_scroll = count.saturating_sub(LAUNCHER_MAX_ROWS);
                                launcher_pin_hover = None;
                                launch_dirty = true;
                            }
                        }
                        _ => {
                            let shift = u16::from(e.state) & u16::from(KeyButMask::SHIFT) != 0;
                            if let Some(ch) = keymap_cache.keycode_to_key(e.detail, shift).1.filter(|_| query.len() < 128) {
                                query.push(ch);
                                selected = 0;
                                launch_scroll = 0;
                                launcher_pin_hover = None;
                                launch_dirty = true;
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        // Coalesce display resize and scale changes before painting overlays.
        let resized = new_screen.filter(|&(w, h)| w != 0 && h != 0 && (w, h) != (sw, sh));
        let scale_change = scale_apply_req.take().filter(|s| (*s - ui_scale).abs() > 0.001);
        if resized.is_some() || scale_change.is_some() {
            if let Some(size) = resized {
                (sw, sh) = size;
                // Debounce full wallpaper re-renders during viewport drags while reflowing chrome immediately.
                wp_resize_due = Some(Instant::now() + WALLPAPER_RESIZE_DEBOUNCE);
            }
            if let Some(new_scale) = scale_change {
                ui_scale = new_scale;
                scale_preview = ui_scale;
                save_current_settings(
                    active_wp, &custom_wp, &custom_wp_saved, ui_scale, &active_kbd,
                    &kbd_layouts, active_accent, Some(active_theme.seed), transparency,
                    scheme_pref, persisted_reduce_motion,
                );
            }
            publish_x11_resources(&conn, screen.root, ui_scale, active_theme.seed, theme_scheme);
            close_ctx_menu(&conn, ctx_win, &mut ctx_menu, &mut ctx_canvas, &mut ctx_dirty, &mut grab_owner, &wm);
            close_popup(&conn, popup_win, &mut active_popup, &mut popup_canvas, &mut popup_dirty, &mut bar_dirty, &mut grab_owner, &wm);
            hide_tooltip(&conn, tooltip_win, &mut tooltip_slot, &mut tooltip_canvas, &mut tooltip_dirty);
            screenshot_popup = None;

            bar_scale = panel::bar_scale(sw, ui_scale);
            bar_h = scale_u32(TOP_BAR_H, bar_scale);
            dock_h = scale_u32(DOCK_H, ui_scale);
            dock_reserve_h = dock_h + scale_u32((DOCK_MARGIN_B + 4) as u32, ui_scale);
            work_h = sh.saturating_sub(bar_h + dock_reserve_h).max(1);
            let _ = conn.configure_window(bar_win, &ConfigureWindowAux::new().width(sw).height(bar_h));
            bar_canvas.resize(sw, bar_h);
            bar_dirty = true;
            dock_layout = compute_dock_layout(&dock_slots, sw, ui_scale);
            sync_dock_window(
                &conn, dock_win, &dock_layout, &mut dock_canvas, sw, sh, dock_h,
                ui_scale, &mut dock_x, &mut dock_y, &mut phys_dock_w, true,
            );
            dock_dirty = true;
            launch_scale = effective_win_scale(LAUNCHER_W, LAUNCHER_H, sw, work_h, ui_scale);
            phys_launch_w = scale_u32(LAUNCHER_W, launch_scale);
            phys_launch_h = scale_u32(LAUNCHER_H, launch_scale);
            (lx, ly) = compute_launcher_pos(
                dock_x, dock_y, &dock_layout, ui_scale, sw, bar_h, phys_launch_w, phys_launch_h,
            );
            let _ = conn.configure_window(
                launch_win,
                &ConfigureWindowAux::new().x(lx as i32).y(ly as i32).width(phys_launch_w).height(phys_launch_h),
            );
            apply_rounded_shape(&conn, launch_win, phys_launch_w, phys_launch_h, scale_i32(LAUNCHER_RADIUS, launch_scale));
            launch_canvas = None;
            launch_dirty = launcher_open;

            settings_scale = settings_window_scale(sw, work_h, ui_scale);
            phys_settings_w = scale_u32(SETTINGS_W, settings_scale);
            phys_settings_h = scale_u32(SETTINGS_H, settings_scale);
            wp_thumbs = None;
            settings_canvas = None;
            settings_dirty = settings_open;
            wm.update_screen_size(
                &conn, &mut fonts, sw as i32, sh as i32, ui_scale, bar_h as i32,
                dock_reserve_h as i32, settings_win, phys_settings_w as i32, phys_settings_h as i32,
            );
            notification_scale = toast_scale(sw, work_h, ui_scale);
            layout_toasts(&conn, &mut live_toasts, sw, bar_h, notification_scale, &mut springs);
            let all_idx: Vec<usize> = (0..live_toasts.len()).collect();
            redraw_toasts_at(
                &conn, gc, depth, &mut fonts, &mut icons, &backdrop, &mut live_toasts,
                &all_idx, active_theme,
            );
            sys_info = SystemInfo::collect(sw, sh, ui_scale);
        }

        if wp_resize_due.is_some_and(|due| Instant::now() >= due) {
            wp_resize_due = None;
            backdrop = refresh_desktop_backdrop(
                &conn, gc, screen.root, depth, sw, sh, xrootpmap_atom, active_wp,
                custom_wp.as_deref(), &mut prev_wp_pixmap, &mut retired_wp_pixmaps,
                &mut fonts, &mut icons, &mut live_toasts, ui_scale, active_accent,
                theme_scheme, &mut wp_seed, &mut active_theme, &mut wm,
            );
            bar_dirty = true;
            dock_dirty = true;
            launch_dirty |= launcher_open;
            popup_dirty |= !matches!(active_popup, TopPopup::None);
            settings_dirty |= settings_open;
        }

        if !retired_wp_pixmaps.is_empty() {
            let now_pm = Instant::now();
            retired_wp_pixmaps.retain(|&(pm, free_at)| {
                if free_at <= now_pm {
                    let _ = conn.free_pixmap(pm);
                    false
                } else {
                    true
                }
            });
        }

        // Process incoming desktop notifications
        if let Some(clipboard) = clipboard.as_mut() {
            clipboard.expire(&conn);
        }
        if let Ok(result) = shot_rx.try_recv() {
            screenshot_running = false;
            bar_dirty = true;
            if let Some((popup, x, y)) = screenshot_popup.take() {
                open_popup_at(
                    &conn, popup_win, &mut active_popup, &mut popup_canvas, &mut popup_scale,
                    &mut popup_x, &mut popup_y, &mut popup_w, &mut popup_h,
                    &mut popup_dirty, &mut bar_dirty, &mut grab_owner, &wm, popup, x, y, sw, sh, work_h, ui_scale,
                );
            }
            match result {
                Ok((path, png)) => {
                    let copied = clipboard.as_mut().is_some_and(|clipboard| clipboard.copy_png(&conn, png));
                    popup_dirty |= copied && matches!(active_popup, TopPopup::Clipboard);
                    let message = if copied {
                        format!("Copied to clipboard · {}", path.display())
                    } else {
                        format!("Saved to {} · Clipboard unavailable", path.display())
                    };
                    send_toast("RustX Shot", "rustx-shot", "Screenshot Captured", &message, 3000);
                }
                Err(error) => send_toast("RustX Shot", "rustx-shot", "Screenshot failed", &error, 3500),
            }
        }
        for ev in notifications {
            push_toast(
                &conn,
                gc,
                &screen,
                &mut fonts,
                &mut icons,
                &backdrop,
                &mut live_toasts,
                ev,
                sw,
                bar_h,
                notification_scale,
                active_theme,
                &mut springs,
            );
        }

        // Expire old toasts (spring slide-out when motion is enabled)
        let now_inst = Instant::now();
        let had_expired = live_toasts.iter().any(|t| !t.exiting && t.expires_at <= now_inst);
        if had_expired {
            if reduce_motion {
                let mut kept = Vec::with_capacity(live_toasts.len());
                for t in live_toasts {
                    if t.expires_at <= now_inst {
                        let _ = conn.destroy_window(t.win);
                    } else {
                        kept.push(t);
                    }
                }
                live_toasts = kept;
            } else {
                for t in &mut live_toasts {
                    if !t.exiting && t.expires_at <= now_inst {
                        let exit_y = bar_h as i32 - scale_i32(18, t.scale);
                        t.exiting = true;
                        t.target_y = exit_y;
                        springs.set_target(toast_y_key(t.id), exit_y as f32, PRESS);
                    }
                }
            }
            let moved = layout_toasts(&conn, &mut live_toasts, sw, bar_h, notification_scale, &mut springs);
            redraw_toasts_at(
                &conn,
                gc,
                depth,
                &mut fonts,
                &mut icons,
                &backdrop,
                &mut live_toasts,
                &moved,
                active_theme,
            );
        }

        if wm.take_meta_dirty() || force_dock_sync {
            wm.sync_client_icons(&conn, &mut fonts, &all_apps);
            let cur_title = wm.active_title().map(|s| s.to_string());
            let cur_icon = wm.active_icon().map(|s| s.to_string());
            let cur_min = wm.minimized_count();
            let cur_ws_occ = wm.workspace_occupied();
            let cur_ws_id = wm.current_workspace;
            if cur_title != last_active_title
                || cur_icon != last_active_icon
                || cur_min != last_min_count
                || cur_ws_occ != last_ws_occ
                || cur_ws_id != last_cur_ws
            {
                if cur_ws_id != last_cur_ws {
                    for i in 0..4u8 {
                        springs.set_target(
                            panel::ws_pill_key(i),
                            if i == cur_ws_id { 1.0 } else { 0.0 },
                            SNAPPY,
                        );
                    }
                }
                last_active_title = cur_title;
                last_active_icon = cur_icon;
                last_min_count = cur_min;
                last_ws_occ = cur_ws_occ;
                last_cur_ws = cur_ws_id;
                bar_dirty = true;
            }

            let new_slots = build_dock_slots(&pinned_apps, &all_apps, &wm, current_trash_count);
            if force_dock_sync || new_slots != dock_slots {
                force_dock_sync = false;
                dock_slots = new_slots;
                for (i, slot) in dock_slots.iter().enumerate() {
                    let target = if slot.has_focused {
                        1.0
                    } else if !slot.windows.is_empty() && !slot.all_minimized {
                        0.6
                    } else if !slot.windows.is_empty() {
                        0.3
                    } else {
                        0.0
                    };
                    springs.set_target(panel::dock_dot_key(i), target, SNAPPY);
                }
                dock_layout = compute_dock_layout(&dock_slots, sw, ui_scale);
                sync_dock_window(
                    &conn,
                    dock_win,
                    &dock_layout,
                    &mut dock_canvas,
                    sw,
                    sh,
                    dock_h,
                    ui_scale,
                    &mut dock_x,
                    &mut dock_y,
                    &mut phys_dock_w,
                    false,
                );
                if let Some(i) = dock_hover {
                    if i >= dock_slots.len() {
                        springs.set_target(panel::dock_hover_key(i), 0.0, PRESS);
                        dock_hover = None;
                        hide_tooltip(&conn, tooltip_win, &mut tooltip_slot, &mut tooltip_canvas, &mut tooltip_dirty);
                    }
                }
                dock_dirty = true;
            }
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
            let nt = trash_count();
            if nt != current_trash_count {
                current_trash_count = nt;
                dock_slots = build_dock_slots(&pinned_apps, &all_apps, &wm, current_trash_count);
                dock_layout = compute_dock_layout(&dock_slots, sw, ui_scale);
                sync_dock_window(
                    &conn,
                    dock_win,
                    &dock_layout,
                    &mut dock_canvas,
                    sw,
                    sh,
                    dock_h,
                    ui_scale,
                    &mut dock_x,
                    &mut dock_y,
                    &mut phys_dock_w,
                    false,
                );
                dock_dirty = true;
            }
            last_ram_tick = Instant::now();
        }

        // Trigger declarative transition springs from state deltas
        if launcher_open && !prev_launcher_open {
            springs.snap(KEY_LAUNCHER_OPEN, 0.0);
            springs.set_target(KEY_LAUNCHER_OPEN, 1.0, SNAPPY);
            let target_y = LAUNCHER_LIST_Y + selected.saturating_sub(launch_scroll).min(LAUNCHER_MAX_ROWS - 1) as i32 * LAUNCHER_ROW_H;
            springs.snap(KEY_LAUNCHER_SEL_Y, target_y as f32);
            prev_selected = selected;
            prev_launch_scroll = launch_scroll;
            launch_dirty = true;
        }
        prev_launcher_open = launcher_open;
        if launcher_open && (selected != prev_selected || launch_scroll != prev_launch_scroll) {
            let vis_row = selected.saturating_sub(launch_scroll).min(LAUNCHER_MAX_ROWS - 1) as i32;
            let target_y = LAUNCHER_LIST_Y + vis_row * LAUNCHER_ROW_H;
            if launch_scroll != prev_launch_scroll {
                springs.snap(KEY_LAUNCHER_SEL_Y, target_y as f32);
            } else {
                springs.set_target(KEY_LAUNCHER_SEL_Y, target_y as f32, PRESS);
            }
            prev_selected = selected;
            prev_launch_scroll = launch_scroll;
        }

        let popup_kind: u8 = match active_popup {
            TopPopup::None => 0,
            TopPopup::Calendar { .. } => 1,
            TopPopup::Switcher { .. } => 2,
            TopPopup::Keyboard { .. } => 3,
            TopPopup::Power { .. } => 4,
            TopPopup::WinMenu { .. } => 5,
            TopPopup::Clipboard => 6,
        };
        let popup_is_open = popup_kind != 0;
        if popup_kind != 0 && popup_kind != prev_popup_kind {
            springs.snap(KEY_POPUP_OPEN, 0.0);
            springs.set_target(KEY_POPUP_OPEN, 1.0, SNAPPY);
            springs.snap(KEY_POPUP_HOVER_A, 0.0);
            springs.snap(clipboard::KEY_CLIP_HOVER_A, 0.0);
            prev_popup_hover_y = None;
            popup_dirty = true;
        }
        prev_popup_kind = popup_kind;
        let desired_popup_hy = match &active_popup {
            TopPopup::Switcher { offset, hover_row: Some(r), .. } if *r >= *offset => {
                Some((SW_HEAD_H + 4 + (*r - *offset) as i32 * SW_ROW_H + 2) as f32)
            }
            TopPopup::Keyboard { hover: Some(r), .. } => {
                Some((KBD_HEAD_H + 4 + *r as i32 * KBD_ROW_H + 1) as f32)
            }
            TopPopup::WinMenu { hover: Some(r), .. } => {
                Some((WINMENU_HEAD_H + 4 + *r as i32 * WINMENU_ROW_H + 1) as f32)
            }
            _ => None,
        };
        if desired_popup_hy != prev_popup_hover_y {
            if let Some(hy) = desired_popup_hy {
                if prev_popup_hover_y.is_none() {
                    springs.snap(KEY_POPUP_HOVER_Y, hy);
                } else {
                    springs.set_target(KEY_POPUP_HOVER_Y, hy, SNAPPY);
                }
                springs.set_target(KEY_POPUP_HOVER_A, 1.0, PRESS);
            } else {
                springs.set_target(KEY_POPUP_HOVER_A, 0.0, PRESS);
            }
            prev_popup_hover_y = desired_popup_hy;
        }

        if settings_tab != prev_settings_tab {
            springs.set_target(KEY_SETTINGS_SIDEBAR_Y, settings_tab.sidebar_y(), SNAPPY);
            springs.snap(KEY_SETTINGS_TAB_FADE, 0.0);
            springs.set_target(KEY_SETTINGS_TAB_FADE, 1.0, SNAPPY);
            prev_settings_tab = settings_tab;
        }
        if settings_hover != prev_settings_hover {
            if let SettingsHit::Accent(prev_i) = prev_settings_hover {
                springs.set_target(
                    key_settings_accent_scale(prev_i),
                    if prev_i == active_accent { 1.06 } else { 1.0 },
                    PRESS,
                );
            }
            if let SettingsHit::Accent(next_i) = settings_hover {
                springs.set_target(key_settings_accent_scale(next_i), 1.10, PRESS);
            }
            prev_settings_hover = settings_hover;
        }
        let slider_hot = slider_drag || settings_hover == SettingsHit::ScaleSlider;
        if slider_hot != prev_slider_drag {
            springs.set_target(KEY_SETTINGS_SLIDER_KNOB, if slider_hot { 7.2 } else { 6.0 }, PRESS);
            prev_slider_drag = slider_hot;
        }

        if wm.has_active_animations() {
            let now = Instant::now();
            let wm_dt = if was_wm_animating {
                now.duration_since(last_wm_spring_tick).as_secs_f32()
            } else {
                0.016
            };
            last_wm_spring_tick = now;
            was_wm_animating = wm.step_animations(&conn, &mut fonts, wm_dt);
        } else {
            was_wm_animating = false;
        }

        let any_active_before = springs.any_active();
        let still_animating = springs.tick();
        let stepped_this_frame = any_active_before || was_animating;
        was_animating = still_animating;
        if stepped_this_frame {
            for ws in 0..4u8 {
                let v = springs.get_or(panel::ws_pill_key(ws), if wm.current_workspace == ws { 1.0 } else { 0.0 });
                if (v - last_bar_ws[ws as usize]).abs() > 0.001 {
                    last_bar_ws[ws as usize] = v;
                    bar_dirty = true;
                }
            }
            if last_dock_anim.len() != dock_slots.len() {
                last_dock_anim.resize(dock_slots.len(), (0.0, 0.0, 0.0));
                dock_dirty = true;
            }
            for idx in 0..dock_slots.len() {
                let cur = (
                    springs.get_or(panel::dock_hover_key(idx), 0.0),
                    springs.get_or(panel::dock_press_key(idx), 0.0),
                    springs.get_or(panel::dock_dot_key(idx), 0.0),
                );
                let prev = last_dock_anim[idx];
                if (cur.0 - prev.0).abs() > 0.001 || (cur.1 - prev.1).abs() > 0.001 || (cur.2 - prev.2).abs() > 0.001 {
                    last_dock_anim[idx] = cur;
                    dock_dirty = true;
                }
            }
            if launcher_open {
                let cur_l = (
                    springs.get_or(KEY_LAUNCHER_OPEN, 1.0),
                    springs.get_or(KEY_LAUNCHER_SEL_Y, LAUNCHER_LIST_Y as f32),
                );
                if (cur_l.0 - last_launch_anim.0).abs() > 0.001 || (cur_l.1 - last_launch_anim.1).abs() > 0.05 {
                    last_launch_anim = cur_l;
                    launch_dirty = true;
                }
            }
            if popup_is_open {
                let cur_p = (
                    springs.get_or(KEY_POPUP_OPEN, 1.0),
                    springs.get_or(KEY_POPUP_HOVER_Y, 0.0),
                    springs.get_or(KEY_POPUP_HOVER_A, 0.0),
                    springs.get_or(clipboard::KEY_CLIP_HOVER_Y, 0.0),
                    springs.get_or(clipboard::KEY_CLIP_HOVER_A, 0.0),
                );
                if (cur_p.0 - last_popup_anim.0).abs() > 0.001
                    || (cur_p.1 - last_popup_anim.1).abs() > 0.05
                    || (cur_p.2 - last_popup_anim.2).abs() > 0.001
                    || (cur_p.3 - last_popup_anim.3).abs() > 0.05
                    || (cur_p.4 - last_popup_anim.4).abs() > 0.001
                {
                    last_popup_anim = cur_p;
                    popup_dirty = true;
                }
            }
            if settings_open {
                let mut cur_acc = [1.0f32; th::ACCENT_COUNT];
                let mut acc_changed = false;
                for (i, slot) in cur_acc.iter_mut().enumerate() {
                    *slot = springs.get_or(key_settings_accent_scale(i), if i == active_accent { 1.06 } else { 1.0 });
                    if (*slot - last_settings_anim.5[i]).abs() > 0.001 {
                        acc_changed = true;
                    }
                }
                let cur_s = (
                    springs.get_or(KEY_SETTINGS_SIDEBAR_Y, settings_tab.sidebar_y()),
                    springs.get_or(KEY_SETTINGS_TAB_FADE, 1.0),
                    springs.get_or(KEY_SETTINGS_SWITCH_TRANSP, if transparency { 1.0 } else { 0.0 }),
                    springs.get_or(KEY_SETTINGS_SWITCH_REDUCE, if reduce_motion { 1.0 } else { 0.0 }),
                    springs.get_or(KEY_SETTINGS_SLIDER_KNOB, 6.0),
                );
                if acc_changed
                    || (cur_s.0 - last_settings_anim.0).abs() > 0.05
                    || (cur_s.1 - last_settings_anim.1).abs() > 0.001
                    || (cur_s.2 - last_settings_anim.2).abs() > 0.001
                    || (cur_s.3 - last_settings_anim.3).abs() > 0.001
                    || (cur_s.4 - last_settings_anim.4).abs() > 0.01
                {
                    last_settings_anim = (cur_s.0, cur_s.1, cur_s.2, cur_s.3, cur_s.4, cur_acc);
                    settings_dirty = true;
                }
            }
            if !live_toasts.is_empty() {
                let mut finished_exit = false;
                let mut kept = Vec::with_capacity(live_toasts.len());
                for mut t in live_toasts.drain(..) {
                    let key = toast_y_key(t.id);
                    let ny = springs.get_or(key, t.target_y as f32);
                    let ny_i = ny.round() as i32;
                    if ny_i != t.y {
                        t.anim_y = ny;
                        t.y = ny_i;
                        let _ = conn.configure_window(
                            t.win,
                            &ConfigureWindowAux::new().y(ny_i),
                        );
                    }
                    if t.exiting && (!still_animating || (ny - t.target_y as f32).abs() < 1.0) {
                        let _ = conn.destroy_window(t.win);
                        finished_exit = true;
                    } else {
                        kept.push(t);
                    }
                }
                live_toasts = kept;
                if finished_exit {
                    let moved = layout_toasts(&conn, &mut live_toasts, sw, bar_h, notification_scale, &mut springs);
                    redraw_toasts_at(
                        &conn, gc, depth, &mut fonts, &mut icons, &backdrop,
                        &mut live_toasts, &moved, active_theme,
                    );
                }
            }
        }

        let accent = active_theme;
        if bar_dirty {
            draw_top_bar(
                &mut bar_canvas,
                &mut fonts,
                &mut icons,
                &backdrop,
                transparency,
                bar_scale,
                bar_hover,
                launcher_open,
                matches!(active_popup, TopPopup::Switcher { .. }),
                matches!(active_popup, TopPopup::Calendar { .. }),
                matches!(active_popup, TopPopup::Keyboard { .. }),
                matches!(active_popup, TopPopup::Power { .. }),
                matches!(active_popup, TopPopup::Clipboard),
                screenshot_running,
                wm.current_workspace,
                last_ws_occ,
                &last_clock,
                &ram_str,
                &active_kbd,
                last_active_title.as_deref(),
                last_active_icon.as_deref(),
                last_min_count,
                accent,
                &springs,
            );
            bar_canvas.put_to_x11(&conn, bar_win, gc, depth);
            bar_dirty = false;
            bar_expose = None;
        } else if let Some((rx, ry, rw, rh)) = bar_expose.take() {
            bar_canvas.put_subrect_to_x11(&conn, bar_win, gc, depth, rx, ry, rw, rh);
        }

        if dock_dirty {
            draw_dock(
                &mut dock_canvas,
                &mut fonts,
                &mut icons,
                &backdrop,
                transparency,
                dock_x,
                dock_y as i32,
                &dock_slots,
                &dock_layout,
                ui_scale,
                dock_hover,
                launcher_open,
                current_trash_count,
                accent,
                &springs,
            );
            dock_canvas.put_to_x11(&conn, dock_win, gc, depth);
            dock_dirty = false;
            dock_expose = None;
        } else if let Some((rx, ry, rw, rh)) = dock_expose.take() {
            dock_canvas.put_subrect_to_x11(&conn, dock_win, gc, depth, rx, ry, rw, rh);
        }

        if tooltip_slot.is_some() {
            if tooltip_dirty || (tooltip_expose.is_some() && tooltip_canvas.is_none()) {
                let tc = tooltip_canvas.get_or_insert_with(|| Canvas::new(tooltip_w, tooltip_h));
                tc.resize(tooltip_w, tooltip_h);
                draw_dock_tooltip(
                    tc,
                    &mut fonts,
                    &backdrop,
                    tooltip_x,
                    tooltip_y,
                    &tooltip_label,
                    ui_scale,
                    accent,
                );
                tc.put_to_x11(&conn, tooltip_win, gc, depth);
                tooltip_dirty = false;
                tooltip_expose = None;
            } else if let Some((rx, ry, rw, rh)) = tooltip_expose.take() {
                if let Some(ref tc) = tooltip_canvas {
                    tc.put_subrect_to_x11(&conn, tooltip_win, gc, depth, rx, ry, rw, rh);
                }
            }
        }

        if launcher_open {
            if launch_dirty || (launch_expose.is_some() && launch_canvas.is_none()) {
                let q = query.to_lowercase();
                let filtered: Vec<&AppEntry> = all_apps
                    .iter()
                    .filter(|a| {
                        q.is_empty()
                            || a.name.to_lowercase().contains(&q)
                            || a.comment.to_lowercase().contains(&q)
                    })
                    .collect();
                let lc = launch_canvas.get_or_insert_with(|| Canvas::new(phys_launch_w, phys_launch_h));
                lc.resize(phys_launch_w, phys_launch_h);
                let launch_anim = LauncherAnim {
                    sel_y: springs.get_or(KEY_LAUNCHER_SEL_Y, LAUNCHER_LIST_Y as f32),
                    open_t: springs.get_or(KEY_LAUNCHER_OPEN, 1.0),
                };
                draw_launcher(
                    lc,
                    &mut fonts,
                    &mut icons,
                    &backdrop,
                    transparency,
                    lx as i32,
                    ly as i32,
                    launch_scale,
                    &query,
                    &filtered,
                    selected,
                    launch_scroll,
                    launch_sb_drag || launch_sb_hover,
                    &pinned_apps,
                    launcher_pin_hover,
                    accent,
                    launch_anim,
                );
                lc.put_to_x11(&conn, launch_win, gc, depth);
                launch_dirty = false;
                launch_expose = None;
            } else if let Some((rx, ry, rw, rh)) = launch_expose.take() {
                if let Some(ref lc) = launch_canvas {
                    lc.put_subrect_to_x11(&conn, launch_win, gc, depth, rx, ry, rw, rh);
                }
            }
        }

        if ctx_menu.is_some() {
            if ctx_dirty || (ctx_expose.is_some() && ctx_canvas.is_none()) {
                if let Some(menu) = &ctx_menu {
                    let cc = ctx_canvas.get_or_insert_with(|| Canvas::new(menu.w, menu.h));
                    cc.resize(menu.w, menu.h);
                    draw_ctx_menu(cc, &mut fonts, &backdrop, ctx_x, ctx_y, menu, accent);
                    cc.put_to_x11(&conn, ctx_win, gc, depth);
                }
                ctx_dirty = false;
                ctx_expose = None;
            } else if let Some((rx, ry, rw, rh)) = ctx_expose.take() {
                if let Some(ref cc) = ctx_canvas {
                    cc.put_subrect_to_x11(&conn, ctx_win, gc, depth, rx, ry, rw, rh);
                }
            }
        } else {
            ctx_dirty = false;
        }

        if !matches!(active_popup, TopPopup::None) {
            if popup_dirty || (popup_expose.is_some() && popup_canvas.is_none()) {
                let pc = popup_canvas.get_or_insert_with(|| Canvas::new(popup_w, popup_h));
                pc.resize(popup_w, popup_h);
                let pop_anim = PopupAnim {
                    open_t: springs.get_or(KEY_POPUP_OPEN, 1.0),
                    hover_y: springs.get_or(KEY_POPUP_HOVER_Y, 0.0),
                    hover_alpha: springs.get_or(KEY_POPUP_HOVER_A, 0.0),
                };
                draw_popup(pc, &mut fonts, &mut icons, &backdrop, transparency, popup_x, popup_y, &active_popup, popup_scale, accent, pop_anim);
                if matches!(active_popup, TopPopup::Clipboard) {
                    if let Some(clipboard) = &clipboard {
                        let ch_y = springs.get_or(clipboard::KEY_CLIP_HOVER_Y, 0.0);
                        let ch_a = springs.get_or(clipboard::KEY_CLIP_HOVER_A, 0.0);
                        clipboard.draw(pc, &mut fonts, popup_scale, accent, ch_y, ch_a);
                    }
                }
                pc.put_to_x11(&conn, popup_win, gc, depth);
                popup_dirty = false;
                popup_expose = None;
            } else if let Some((rx, ry, rw, rh)) = popup_expose.take() {
                if let Some(ref pc) = popup_canvas {
                    pc.put_subrect_to_x11(&conn, popup_win, gc, depth, rx, ry, rw, rh);
                }
            }
        }

        if settings_open {
            if settings_dirty || (settings_tab == SettingsTab::About && update_started.is_some())
                || (settings_expose.is_some() && settings_canvas.is_none())
            {
                let sc = settings_canvas.get_or_insert_with(|| Canvas::new(phys_settings_w, phys_settings_h));
                sc.resize(phys_settings_w, phys_settings_h);
                let wt = wp_thumbs.get_or_insert_with(|| WallpaperThumbs::new(settings_scale));
                let mut accent_scales = [1.0f32; th::ACCENT_COUNT];
                for (i, slot) in accent_scales.iter_mut().enumerate() {
                    let def = if i == active_accent { 1.06 } else { 1.0 };
                    *slot = springs.get_or(key_settings_accent_scale(i), def);
                }
                let set_anim = SettingsAnim {
                    sidebar_y: springs.get_or(KEY_SETTINGS_SIDEBAR_Y, settings_tab.sidebar_y()),
                    tab_fade: springs.get_or(KEY_SETTINGS_TAB_FADE, 1.0),
                    switch_transparency: springs.get_or(KEY_SETTINGS_SWITCH_TRANSP, if transparency { 1.0 } else { 0.0 }),
                    switch_reduce_motion: springs.get_or(KEY_SETTINGS_SWITCH_REDUCE, if reduce_motion { 1.0 } else { 0.0 }),
                    slider_knob_r: springs.get_or(KEY_SETTINGS_SLIDER_KNOB, 6.0),
                    accent_scales,
                };
                draw_settings(
                    sc,
                    &mut fonts,
                    &mut icons,
                    wt,
                    settings_tab,
                    active_wp,
                    active_accent,
                    active_theme,
                    scheme_pref,
                    transparency,
                    reduce_motion,
                    custom_wp.as_deref(),
                    &custom_wps,
                    settings_scale,
                    ui_scale,
                    scale_preview,
                    (sw, sh),
                    &active_kbd,
                    &kbd_layouts,
                    kbd_add_open,
                    kbd_add_scroll,
                    &update_status,
                    update_ready,
                    update_started.map(|started| started.elapsed().as_secs_f32()),
                    settings_hover,
                    &sys_info,
                    set_anim,
                );
                if let Some(ref dlg) = wp_dialog {
                    let mut sc_dlg = ScaledCanvas::new(sc, settings_scale);
                    dlg.draw(
                        &mut sc_dlg,
                        &mut fonts,
                        SETTINGS_W as i32,
                        SETTINGS_H as i32,
                        active_theme,
                    );
                }
                sc.put_to_x11(&conn, settings_win, gc, depth);
                settings_dirty = false;
                settings_expose = None;
            } else if let Some((rx, ry, rw, rh)) = settings_expose.take() {
                if let Some(ref sc) = settings_canvas {
                    sc.put_subrect_to_x11(&conn, settings_win, gc, depth, rx, ry, rw, rh);
                }
            }
        }

        if tooltip_slot.is_none() {
            tooltip_canvas = None;
            tooltip_expose = None;
        }
        if !launcher_open {
            launch_canvas = None;
            launch_expose = None;
        }
        if ctx_menu.is_none() {
            ctx_canvas = None;
            ctx_expose = None;
        }
        if matches!(active_popup, TopPopup::None) {
            popup_canvas = None;
            popup_expose = None;
        }
        if !settings_open {
            settings_canvas = None;
            wp_thumbs = None;
            wp_dialog = None;
            kbd_add_open = false;
            settings_expose = None;
        }

        wm.flush_pending_drag(&conn, &mut fonts);
        let _ = conn.flush();
        match conn.poll_for_event() {
            Ok(Some(ev)) => {
                carry_over = Some(ev);
                continue;
            }
            Ok(None) => {}
            Err(_) => break,
        }

        let sec = Local::now().second();
        let next_min_ms = ((60 - sec.min(59)) * 1000).max(500) as i32;
        let next_ram_ms = Duration::from_secs(10)
            .saturating_sub(last_ram_tick.elapsed())
            .as_millis()
            .max(250) as i32;
        let mut timeout_ms = next_min_ms.min(next_ram_ms).clamp(250, 10_000);
        if wm.has_pending_drag() {
            timeout_ms = timeout_ms.min(16);
        }
        if update_started.is_some() || screenshot_running {
            timeout_ms = timeout_ms.min(80);
        }
        if let Some(min_exp) = live_toasts.iter().filter(|t| !t.exiting).map(|t| t.expires_at).min() {
            let rem = min_exp.saturating_duration_since(Instant::now()).as_millis() as i32;
            timeout_ms = timeout_ms.min(rem.max(20));
        }
        if let Some(due) = wp_resize_due {
            let rem = due.saturating_duration_since(Instant::now()).as_millis() as i32;
            timeout_ms = timeout_ms.min(rem.max(10));
        }
        if let Some(min_free) = retired_wp_pixmaps.iter().map(|&(_, t)| t).min() {
            let rem = min_free.saturating_duration_since(Instant::now()).as_millis() as i32;
            timeout_ms = timeout_ms.min(rem.max(50));
        }
        if let Some(deadline) = clipboard.as_ref().and_then(clipboard::Clipboard::next_deadline) {
            timeout_ms = timeout_ms.min((deadline.saturating_duration_since(Instant::now()).as_millis() + 1) as i32);
        }
        let timeout_ms = next_poll_timeout_ms(springs.any_active() || wm.has_active_animations(), timeout_ms);
        if !wait_events_or_timeout(x11_fd, &notify_srv, timeout_ms) {
            break;
        }
    }
    // Release any active shell pointer grab, free retired root pixmaps, and reap
    // already-exited launched children. Running GUI apps in `Launches` are
    // intentionally left detached on clean exit/restart so user sessions survive
    // shell restarts (adopted by PID 1 / subreaper).
    release_any_pointer_grab(&conn, &mut grab_owner);
    for (pm, _) in retired_wp_pixmaps.drain(..) {
        let _ = conn.free_pixmap(pm);
    }
    let _ = conn.flush();
    launches.reap();

    // An unexpected disconnect is a failed session; let the supervisor retry it.
    if !stop.load(Ordering::Relaxed) {
        drop(notify_srv);
        eprintln!("rustx-shell: lost desktop event connection");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_and_launcher_fit_a_small_desktop_at_high_dpi() {
        for scale in [1.0, 1.5, 2.0] {
            let bar = scale_u32(TOP_BAR_H, panel::bar_scale(640, scale));
            let work = 480 - bar - scale_u32(DOCK_H, scale) - scale_u32((DOCK_MARGIN_B + 4) as u32, scale);
            let s = settings_window_scale(640, work, scale);
            let frame = scale_u32(wm::TITLE_H as u32, scale) + scale_u32(wm::BORDER as u32, scale);
            assert!(scale_u32(SETTINGS_H, s) + frame <= work);
            assert!(scale_u32(SETTINGS_W, s) + 2 * scale_u32(wm::BORDER as u32, scale) <= 640);
            let l = effective_win_scale(LAUNCHER_W, LAUNCHER_H, 640, work, scale);
            assert!(scale_u32(LAUNCHER_H, l) <= work);
            let t = toast_scale(640, work, scale);
            assert!(scale_i32(12, t) + 3 * scale_i32(TOAST_H, t) + 2 * scale_i32(10, t) <= work as i32);
            assert!(scale_i32(TOAST_W, t) + scale_i32(14, t) <= 640);
        }
    }

    #[test]
    fn command_timeout_kills_hung_child_and_captures_output() {
        let mut ok_cmd = Command::new("sh");
        ok_cmd.args(["-c", "printf 'hello\\n'"]);
        let (status, stdout, _) =
            run_command_with_timeout(&mut ok_cmd, Duration::from_secs(5), None).ok().unwrap();
        assert!(status.success());
        assert_eq!(stdout, "hello\n");

        let mut slow_cmd = Command::new("sh");
        slow_cmd.args(["-c", "sleep 5"]);
        let res = run_command_with_timeout(&mut slow_cmd, Duration::from_millis(120), None);
        assert!(matches!(res, Err(CmdExecError::Timeout(_))));

        let cancel = AtomicBool::new(true);
        let mut cancel_cmd = Command::new("sh");
        cancel_cmd.args(["-c", "sleep 5"]);
        let res = run_command_with_timeout(&mut cancel_cmd, Duration::from_secs(5), Some(&cancel));
        assert!(matches!(res, Err(CmdExecError::Cancelled)));
    }
}
