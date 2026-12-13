mod catalog;
mod icons;
mod installer;
mod ui;

use catalog::{detect_installed, installed_dpkg_meta, load_initial_catalog, Category};
use icons::IconCache;
use installer::{
    launch_app, spawn_apt_search, spawn_batch_install, spawn_catalog_refresh, spawn_check_updates,
    spawn_remove_app, spawn_upgrade_packages, PkgMgr, SelfPipe, WorkerMsg,
};
use rustx_common::gfx::{scale_i32, scale_u32, union_expose_rect, Canvas, FontCache};
use std::os::unix::io::AsRawFd;
use std::sync::mpsc;
use ui::{draw_ui, hit_test, HitZone, StoreState, BASE_H, BASE_W};
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::ConnectionExt as XFixesExt;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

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

fn wait_events(x11_fd: i32, pipe_fd: i32, timeout: i32) -> (bool, bool, bool) {
    let mut fds = [
        PollFd { fd: x11_fd, events: POLLIN, revents: 0 },
        PollFd { fd: pipe_fd, events: POLLIN, revents: 0 },
    ];
    let rc = unsafe { poll(fds.as_mut_ptr(), 2, timeout) };
    if rc <= 0 {
        return (false, false, false);
    }
    let x_err = (fds[0].revents & (POLLERR | POLLHUP | POLLNVAL)) != 0;
    let x_in = (fds[0].revents & POLLIN) != 0;
    let p_in = (fds[1].revents & POLLIN) != 0;
    (x_in, p_in, x_err)
}

fn read_ui_scale(conn: &RustConnection, root: Window) -> f32 {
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
        if let Ok(content) = std::fs::read_to_string(cfg) {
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

fn keycode_to_char(conn: &RustConnection, kc: u8, shift: bool) -> Option<(u32, Option<char>)> {
    let reply = conn.get_keyboard_mapping(kc, 1).ok()?.reply().ok()?;
    let per = reply.keysyms_per_keycode as usize;
    if per == 0 || reply.keysyms.is_empty() {
        return None;
    }
    let idx = if shift && per > 1 && reply.keysyms[1] != 0 { 1 } else { 0 };
    let sym = reply.keysyms[idx];
    let ch = if (0x0020..=0x007E).contains(&sym) {
        char::from_u32(sym)
    } else {
        None
    };
    Some((sym, ch))
}

fn effective_win_scale(sw: u32, sh: u32, scale: f32) -> f32 {
    scale
        .min((sw.saturating_sub(24) as f32) / (BASE_W as f32))
        .min((sh.saturating_sub(136) as f32) / (BASE_H as f32))
        .clamp(0.75, 2.0)
}

fn set_win_cursor(conn: &RustConnection, win: Window, cur: Cursor) {
    let _ = conn.change_window_attributes(win, &ChangeWindowAttributesAux::new().cursor(cur));
}

fn main() {
    let (conn, screen_num) = match x11rb::connect(None) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("rustx-store: failed to connect to X11: {}", e);
            std::process::exit(1);
        }
    };
    let screen = conn.setup().roots[screen_num].clone();
    let sw = screen.width_in_pixels as u32;
    let sh = screen.height_in_pixels as u32;
    let depth = screen.root_depth;
    let x11_fd = conn.stream().as_raw_fd();

    let mut ui_scale = read_ui_scale(&conn, screen.root);
    let mut win_scale = effective_win_scale(sw, sh, ui_scale);
    let init_accent = rustx_common::theme::load_active_theme(Some((&conn, screen.root)));
    let _ = conn.change_window_attributes(
        screen.root,
        &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    );

    let init_phys_w = scale_u32(BASE_W, win_scale);
    let init_phys_h = scale_u32(BASE_H, win_scale);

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

    let _ = conn.xfixes_query_version(4, 0);
    let cur_font = conn.generate_id().unwrap();
    let _ = conn.open_font(cur_font, b"cursor");
    let load_cur = |glyph: u16, name: &[u8]| -> Cursor {
        let c = conn.generate_id().unwrap();
        let _ = conn.create_glyph_cursor(c, cur_font, cur_font, glyph, glyph + 1, 65535, 65535, 65535, 0, 0, 0);
        let _ = conn.xfixes_set_cursor_name(c, name);
        c
    };
    let cur_default = load_cur(68, b"left_ptr");
    let cur_pointer = load_cur(60, b"hand2");
    let cur_text = load_cur(152, b"xterm");

    let win = conn.generate_id().unwrap();
    let _ = conn.create_window(
        depth,
        win,
        screen.root,
        0,
        0,
        init_phys_w as u16,
        init_phys_h as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(init_accent.bg_base)
            .bit_gravity(Gravity::NORTH_WEST)
            .cursor(cur_default)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::KEY_PRESS
                    | EventMask::BUTTON_PRESS
                    | EventMask::POINTER_MOTION
                    | EventMask::LEAVE_WINDOW
                    | EventMask::STRUCTURE_NOTIFY,
            ),
    );

    let title = b"RustX Store";
    let _ = conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, title);
    let _ = conn.change_property8(PropMode::REPLACE, win, net_wm_name, utf8_string, title);
    let _ = conn.change_property8(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_CLASS,
        AtomEnum::STRING,
        b"rustx-store\0RustX-Store\0",
    );
    let _ = conn.change_property32(PropMode::REPLACE, win, wm_protocols, AtomEnum::ATOM, &[wm_delete]);
    let _ = conn.map_window(win);

    let gc = conn.generate_id().unwrap();
    let _ = conn.create_gc(gc, win, &CreateGCAux::new());
    let _ = conn.flush();

    let catalog = load_initial_catalog();
    let installed = detect_installed(&catalog.apps);
    let installed_meta = installed_dpkg_meta();
    let pkg_mgr = PkgMgr::detect();

    let log_w = ((init_phys_w as f32) / win_scale).round() as i32;
    let log_h = ((init_phys_h as f32) / win_scale).round() as i32;

    let mut state = StoreState::new(catalog, installed, installed_meta, pkg_mgr, log_w, log_h);
    state.accent = init_accent;
    let mut fonts = FontCache::new();
    let mut icons = IconCache::new();
    let mut canvas = Canvas::new(init_phys_w, init_phys_h);
    let mut dirty = true;
    let mut expose_rect: Option<(i32, i32, i32, i32)> = None;

    let (tx, rx) = mpsc::channel::<WorkerMsg>();
    let pipe = SelfPipe::new().expect("self-pipe init failed");
    let mut refresh_requested = false;

    // Trigger background catalog refresh on launch if curl works
    spawn_catalog_refresh(tx.clone(), pipe.clone());

    let mut carry_over: Option<Event> = None;
    let mut cur_cursor = cur_default;
    let animation_clock = std::time::Instant::now();

    loop {
        let mut x11_broken = false;
        let mut should_exit = false;

        loop {
            let ev = if let Some(c) = carry_over.take() {
                Some(c)
            } else {
                match conn.poll_for_event() {
                    Ok(v) => v,
                    Err(_) => {
                        x11_broken = true;
                        break;
                    }
                }
            };
            let Some(event) = ev else { break };
            match event {
                Event::Expose(e) => {
                    expose_rect = union_expose_rect(
                        expose_rect,
                        e.x as i32,
                        e.y as i32,
                        e.width as i32,
                        e.height as i32,
                    );
                }
                Event::ConfigureNotify(e) => {
                    let nw = e.width as u32;
                    let nh = e.height as u32;
                    if nw != canvas.width || nh != canvas.height {
                        canvas.resize(nw, nh);
                        state.win_w = ((nw as f32) / win_scale).round() as i32;
                        state.win_h = ((nh as f32) / win_scale).round() as i32;
                        state.clamp_scroll();
                        dirty = true;
                    }
                }
                Event::PropertyNotify(e)
                    if e.window == screen.root && e.atom == Atom::from(AtomEnum::RESOURCE_MANAGER) =>
                {
                    let new_scale = read_ui_scale(&conn, screen.root);
                    if (new_scale - ui_scale).abs() > 0.01 {
                        ui_scale = new_scale;
                        win_scale = effective_win_scale(sw, sh, ui_scale);
                        state.win_w = ((canvas.width as f32) / win_scale).round() as i32;
                        state.win_h = ((canvas.height as f32) / win_scale).round() as i32;
                        state.clamp_scroll();
                        dirty = true;
                    }
                    let new_accent = rustx_common::theme::load_active_theme(Some((&conn, screen.root)));
                    if new_accent != state.accent {
                        state.accent = new_accent;
                        let _ = conn.change_window_attributes(
                            win,
                            &ChangeWindowAttributesAux::new().background_pixel(state.accent.bg_base),
                        );
                        dirty = true;
                    }
                }
                Event::ClientMessage(e) => {
                    if e.type_ == wm_protocols && e.data.as_data32()[0] == wm_delete {
                        should_exit = true;
                        break;
                    }
                }
                Event::DestroyNotify(e) if e.window == win => {
                    should_exit = true;
                    break;
                }
                Event::LeaveNotify(_) => {
                    if state.hover != HitZone::None {
                        state.hover = HitZone::None;
                        if cur_cursor != cur_default {
                            cur_cursor = cur_default;
                            set_win_cursor(&conn, win, cur_cursor);
                        }
                        dirty = true;
                    }
                }
                Event::MotionNotify(e) => {
                    let lx = ((e.event_x as f32) / win_scale).floor() as i32;
                    let ly = ((e.event_y as f32) / win_scale).floor() as i32;
                    let new_hov = hit_test(&state, lx, ly);
                    if new_hov != state.hover {
                        state.hover = new_hov;
                        let target_cur = match state.hover {
                            HitZone::SearchBox => cur_text,
                            HitZone::None => cur_default,
                            _ => cur_pointer,
                        };
                        if target_cur != cur_cursor {
                            cur_cursor = target_cur;
                            set_win_cursor(&conn, win, cur_cursor);
                        }
                        dirty = true;
                    }
                }
                Event::ButtonPress(e) => {
                    if e.detail == 4 {
                        let step = scale_i32(48, 1.0);
                        let next = (state.scroll_y - step).max(0);
                        if next != state.scroll_y {
                            state.scroll_y = next;
                            dirty = true;
                        }
                    } else if e.detail == 5 {
                        let step = scale_i32(48, 1.0);
                        let next = (state.scroll_y + step).min(state.max_scroll());
                        if next != state.scroll_y {
                            state.scroll_y = next;
                            dirty = true;
                        }
                    } else if e.detail == 1 {
                        let lx = ((e.event_x as f32) / win_scale).floor() as i32;
                        let ly = ((e.event_y as f32) / win_scale).floor() as i32;
                        let zone = hit_test(&state, lx, ly);
                        state.search_focused = matches!(zone, HitZone::SearchBox);

                        match zone {
                            HitZone::SearchBox => {
                                state.search_focused = true;
                                dirty = true;
                            }
                            HitZone::RefreshBtn => {
                                state.accent = rustx_common::theme::load_active_theme(Some((&conn, screen.root)));
                                refresh_requested = true;
                                state.status_msg = Some((true, "Refreshing catalog & updates...".to_string()));
                                spawn_catalog_refresh(tx.clone(), pipe.clone());
                                if !state.updates_checking {
                                    state.updates_checking = true;
                                    spawn_check_updates(state.pkg_mgr, tx.clone(), pipe.clone());
                                }
                                dirty = true;
                            }
                            HitZone::Category(idx) => {
                                if let Some(&cat) = Category::SIDEBAR_LIST.get(idx) {
                                    state.category = cat;
                                    state.scroll_y = 0;
                                    if cat == Category::AptSearch && !state.query.trim().is_empty() && !state.apt_searching {
                                        state.apt_searching = true;
                                        state.apt_last_query = state.query.trim().to_string();
                                        spawn_apt_search(state.query.clone(), tx.clone(), pipe.clone());
                                    } else if cat == Category::Updates && !state.updates_checked_once && !state.updates_checking {
                                        state.updates_checking = true;
                                        spawn_check_updates(state.pkg_mgr, tx.clone(), pipe.clone());
                                    }
                                    dirty = true;
                                }
                            }
                            HitZone::Bundle(b_idx) => {
                                state.toggle_bundle(b_idx);
                                state.status_msg = None;
                                dirty = true;
                            }
                            HitZone::SubActionBtn => {
                                if state.category == Category::AptSearch {
                                    if !state.query.trim().is_empty() && !state.apt_searching {
                                        state.apt_searching = true;
                                        state.apt_last_query = state.query.trim().to_string();
                                        spawn_apt_search(state.query.clone(), tx.clone(), pipe.clone());
                                        dirty = true;
                                    }
                                } else if state.category == Category::Updates {
                                    if state.updates.is_empty() {
                                        if !state.updates_checking {
                                            state.updates_checking = true;
                                            spawn_check_updates(state.pkg_mgr, tx.clone(), pipe.clone());
                                            dirty = true;
                                        }
                                    } else {
                                        let all_q = state.updates.iter().all(|u| state.updates_queued.contains(&u.pkg));
                                        for u in &state.updates {
                                            if all_q {
                                                state.updates_queued.remove(&u.pkg);
                                            } else {
                                                state.updates_queued.insert(u.pkg.clone());
                                            }
                                        }
                                        dirty = true;
                                    }
                                } else {
                                    let idxs = state.filtered_indices();
                                    let any_unqueued = idxs.iter().any(|&i| {
                                        let id = &state.catalog.apps[i].id;
                                        !state.installed.contains(id) && !state.queued.contains(id)
                                    });
                                    for i in idxs {
                                        let id = &state.catalog.apps[i].id;
                                        if state.installed.contains(id) {
                                            continue;
                                        }
                                        if any_unqueued {
                                            state.queued.insert(id.clone());
                                        } else {
                                            state.queued.remove(id);
                                        }
                                    }
                                    state.status_msg = None;
                                    dirty = true;
                                }
                            }
                            HitZone::CardToggle(app_idx) => {
                                if let Some(app) = state.catalog.apps.get(app_idx) {
                                    if !state.installed.contains(&app.id) {
                                        if !state.queued.remove(&app.id) {
                                            state.queued.insert(app.id.clone());
                                        }
                                        state.status_msg = None;
                                        dirty = true;
                                    }
                                }
                            }
                            HitZone::CardLaunch(app_idx) => {
                                if let Some(app) = state.catalog.apps.get(app_idx) {
                                    launch_app(app);
                                }
                            }
                            HitZone::CardRemove(app_idx) => {
                                if !state.busy {
                                    if let Some(app) = state.catalog.apps.get(app_idx).cloned() {
                                        state.busy = true;
                                        state.progress_done = 0;
                                        state.progress_total = 1;
                                        state.stage = format!("Removing {}...", app.name);
                                        state.status_msg = None;
                                        state.logs.clear();
                                        spawn_remove_app(app, state.pkg_mgr, tx.clone(), pipe.clone());
                                        dirty = true;
                                    }
                                }
                            }
                            HitZone::AptToggle(idx) => {
                                if let Some(hit) = state.apt_results.get(idx) {
                                    if !state.apt_queued.remove(&hit.pkg) {
                                        state.apt_queued.insert(hit.pkg.clone());
                                    }
                                    state.status_msg = None;
                                    dirty = true;
                                }
                            }
                            HitZone::UpdateToggle(idx) => {
                                if let Some(u) = state.updates.get(idx) {
                                    if !state.updates_queued.remove(&u.pkg) {
                                        state.updates_queued.insert(u.pkg.clone());
                                    }
                                    state.status_msg = None;
                                    dirty = true;
                                }
                            }
                            HitZone::FooterInstall => {
                                if !state.busy && state.total_queued() > 0 {
                                    if !state.updates_queued.is_empty() && state.queued.is_empty() && state.apt_queued.is_empty() {
                                        let pkgs: Vec<String> = state.updates_queued.iter().cloned().collect();
                                        state.busy = true;
                                        state.progress_done = 0;
                                        state.progress_total = 1;
                                        state.stage = format!("Upgrading {} package(s)...", pkgs.len());
                                        state.status_msg = None;
                                        state.logs.clear();
                                        spawn_upgrade_packages(pkgs, state.pkg_mgr, tx.clone(), pipe.clone());
                                        dirty = true;
                                    } else {
                                        let curated: Vec<_> = state
                                            .catalog
                                            .apps
                                            .iter()
                                            .filter(|a| state.queued.contains(&a.id))
                                            .cloned()
                                            .collect();
                                        let mut raw: Vec<_> = state.apt_queued.iter().cloned().collect();
                                        for u in &state.updates_queued {
                                            if !raw.contains(u) {
                                                raw.push(u.clone());
                                            }
                                        }
                                        state.busy = true;
                                        state.progress_done = 0;
                                        state.progress_total = curated.len().max(1);
                                        state.stage = "Preparing batch install...".to_string();
                                        state.status_msg = None;
                                        state.logs.clear();
                                        spawn_batch_install(curated, raw, state.pkg_mgr, tx.clone(), pipe.clone());
                                        dirty = true;
                                    }
                                }
                            }
                            HitZone::FooterClear => {
                                if !state.busy {
                                    state.queued.clear();
                                    state.apt_queued.clear();
                                    state.updates_queued.clear();
                                    state.status_msg = None;
                                    dirty = true;
                                }
                            }
                            HitZone::FooterLogs | HitZone::LogClose => {
                                state.show_logs = !state.show_logs;
                                state.clamp_scroll();
                                dirty = true;
                            }
                            HitZone::ScrollbarTrack => {
                                let (_, cy0, _, _, _) = state.grid_metrics();
                                let bot = state.content_bottom();
                                let frac = ((ly - cy0) as f32 / (bot - cy0).max(1) as f32).clamp(0.0, 1.0);
                                state.scroll_y = (frac * state.max_scroll() as f32).round() as i32;
                                dirty = true;
                            }
                            HitZone::None => {}
                        }
                    }
                }
                Event::KeyPress(e) => {
                    let shift = (u16::from(e.state) & u16::from(KeyButMask::SHIFT)) != 0;
                    if let Some((sym, opt_ch)) = keycode_to_char(&conn, e.detail, shift) {
                        if sym == 0xFF1B {
                            if !state.query.is_empty() {
                                state.query.clear();
                                state.scroll_y = 0;
                                dirty = true;
                            }
                        } else if sym == 0xFF08 {
                            if state.query.pop().is_some() {
                                state.scroll_y = 0;
                                dirty = true;
                            }
                        } else if sym == 0xFF0D || sym == 0xFF8D {
                            if state.category == Category::AptSearch
                                && !state.query.trim().is_empty()
                                && !state.apt_searching
                            {
                                state.apt_searching = true;
                                state.apt_last_query = state.query.trim().to_string();
                                spawn_apt_search(state.query.clone(), tx.clone(), pipe.clone());
                                dirty = true;
                            }
                        } else if let Some(ch) = opt_ch {
                            if state.query.len() < 48 {
                                state.query.push(ch);
                                state.scroll_y = 0;
                                dirty = true;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if x11_broken || should_exit {
            break;
        }

        // Drain worker notifications
        pipe.drain();
        while let Ok(msg) = rx.try_recv() {
            dirty = true;
            match msg {
                WorkerMsg::Log(line) => {
                    if state.logs.len() >= 250 {
                        state.logs.remove(0);
                    }
                    state.logs.push(line);
                }
                WorkerMsg::Progress { done, total, stage } => {
                    state.progress_done = done;
                    state.progress_total = total;
                    state.stage = stage;
                }
                WorkerMsg::Done { ok, summary } => {
                    state.busy = false;
                    state.installed = detect_installed(&state.catalog.apps);
                    state.installed_meta = installed_dpkg_meta();
                    if ok {
                        state.queued.retain(|id| !state.installed.contains(id));
                        state.apt_queued.clear();
                        state.updates_queued.clear();
                    }
                    state.status_msg = Some((ok, summary));
                    if state.category == Category::AptSearch && !state.apt_last_query.is_empty() {
                        spawn_apt_search(state.apt_last_query.clone(), tx.clone(), pipe.clone());
                    }
                    if state.category == Category::Updates && !state.updates_checking {
                        state.updates_checking = true;
                        spawn_check_updates(state.pkg_mgr, tx.clone(), pipe.clone());
                    }
                }
                WorkerMsg::AptResults(hits) => {
                    state.apt_searching = false;
                    state.apt_results = hits;
                    state.clamp_scroll();
                }
                WorkerMsg::UpdatesChecked(list) => {
                    state.updates_checking = false;
                    state.updates_checked_once = true;
                    state.updates = list;
                    state.updates_queued.retain(|p| state.updates.iter().any(|u| &u.pkg == p));
                    state.clamp_scroll();
                }
                WorkerMsg::CatalogRefreshed(res) => match res {
                    Ok(new_cat) => {
                        if new_cat.version >= state.catalog.version && !new_cat.apps.is_empty() {
                            state.installed = detect_installed(&new_cat.apps);
                            state.catalog = new_cat;
                            state.clamp_scroll();
                        }
                        if refresh_requested {
                            refresh_requested = false;
                            state.status_msg = Some((true, format!("Catalog synced ({} apps)", state.catalog.apps.len())));
                        }
                    }
                    Err(e) => {
                        if refresh_requested {
                            refresh_requested = false;
                            state.status_msg = Some((false, e));
                        }
                    }
                },
            }
        }

        if dirty || state.busy {
            let phase = -animation_clock.elapsed().as_secs_f32() * 7.0;
            draw_ui(&mut canvas, &mut fonts, &mut icons, &state, win_scale, phase);
            canvas.put_to_x11(&conn, win, gc, depth);
            dirty = false;
            expose_rect = None;
        } else if let Some((rx, ry, rw, rh)) = expose_rect.take() {
            canvas.put_subrect_to_x11(&conn, win, gc, depth, rx, ry, rw, rh);
        }

        match conn.poll_for_event() {
            Ok(Some(ev)) => {
                carry_over = Some(ev);
                continue;
            }
            Ok(None) => {}
            Err(_) => break,
        }

        let (_, _, x_err) = wait_events(x11_fd, pipe.rd(), if state.busy { 80 } else { -1 });
        if x_err {
            break;
        }
    }
}
