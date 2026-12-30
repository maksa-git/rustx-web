mod catalog;
mod icons;
mod installer;
mod ui;

use catalog::{load_initial_catalog, Category};
use icons::IconCache;
use installer::{
    launch_app, spawn_apt_search, spawn_batch_install, spawn_catalog_refresh, spawn_check_updates,
    spawn_remove_app, PkgMgr, WorkerMsg,
};
use rustx_common::app::{
    next_poll_timeout_ms, AppCursor, AppFrame, AppWindow, SelfPipe, WindowEvent, KEY_BACKSPACE,
    KEY_ESCAPE, KEY_KP_ENTER, KEY_RETURN,
};
use rustx_common::gfx::FontCache;
use rustx_common::motion::{load_reduced_motion, PRESS, SNAPPY};
use std::io::Read;
use std::sync::mpsc;
use ui::{
    cat_row_rect, draw_ui, hit_test, HitZone, StoreState, BASE_H, BASE_W, SP_BTN_PRESS,
    SP_CAT_IND_Y, SP_LOG_DRAWER_T, SP_MODAL_POP,
};
use x11rb::protocol::xproto::KeyButMask;
use x11rb::protocol::Event;

fn bundle_id(bundle: &catalog::Bundle) -> String {
    format!("bundle:{}", bundle.name.replace('%', "%25").replace(',', "%2C"))
}

fn cli_catalog(catalog: catalog::Catalog, mgr: PkgMgr) -> serde_json::Value {
    use serde_json::json;

    let metadata = mgr.installed_meta();
    let package_meta = |app: &catalog::StoreApp| installer::package_meta(app, mgr, &metadata);
    let installed = catalog::installed_apps(&catalog.apps, |app| package_meta(app).is_some());
    let apps: Vec<_> = catalog.apps.iter().map(|app| json!({
        "id": app.id, "name": app.name, "category": app.category, "desc": app.desc,
        "badge": app.badge, "icon": app.icon, "exec": installer::launch_command(app),
        "terminal": app.terminal,
    })).collect();
    let bundles: Vec<_> = catalog.bundles.iter().map(|bundle| json!({
        "id": bundle_id(bundle), "name": bundle.name, "desc": bundle.desc, "apps": bundle.apps,
    })).collect();
    let installed: std::collections::BTreeMap<_, _> = catalog.apps.iter()
        .filter(|app| installed.contains(&app.id))
        .map(|app| (&app.id, package_meta(app)))
        .collect();
    json!({ "version": catalog.version, "apps": apps, "bundles": bundles,
        "pkg_mgr": mgr.name(), "installed": installed })
}

fn run_cli(args: &[String]) -> Result<bool, String> {
    let mgr = PkgMgr::detect();
    match args {
        [flag] if flag == "--cli-catalog" || flag == "--cli-refresh" => {
            let catalog = if flag == "--cli-refresh" {
                catalog::fetch_remote_catalog()?
            } else {
                load_initial_catalog()
            };
            println!("{}", cli_catalog(catalog, mgr));
        }
        [flag, query] if flag == "--cli-search" => {
            if mgr != PkgMgr::Apt {
                return Err("Package search requires APT on this system".into());
            }
            let hits = installer::search_apt(query)?;
            println!("{}", serde_json::json!(hits));
        }
        [flag, target] if flag == "--cli-install" || flag == "--cli-remove" => {
            let catalog = load_initial_catalog();
            let find_app = |id: &str| {
                catalog.apps.iter().find(|app| app.id == id).cloned()
                    .ok_or_else(|| format!("Unknown app ID: {id}"))
            };
            let (tx, rx) = mpsc::sync_channel(256);
            if flag == "--cli-install" {
                let bundle = catalog.bundles.iter().find(|bundle| bundle_id(bundle) == *target);
                let ids: Vec<&str> = match bundle {
                    Some(bundle) => bundle.apps.iter().map(String::as_str).collect(),
                    None => target.split(',').collect(),
                };
                let mut seen = std::collections::HashSet::new();
                let apps = ids.into_iter().filter(|id| seen.insert(*id))
                    .map(find_app).collect::<Result<Vec<_>, _>>()?;
                spawn_batch_install(apps, Vec::new(), Vec::new(), mgr, tx, None);
            } else {
                spawn_remove_app(find_app(target)?, mgr, tx, None);
            }
            for message in rx {
                match message {
                    WorkerMsg::Log(line) => println!("{line}"),
                    WorkerMsg::Progress { done, total, stage } => println!("[{done}/{total}] {stage}"),
                    WorkerMsg::Done { ok, summary } => {
                        println!("{summary}");
                        return Ok(ok);
                    }
                    _ => {}
                }
            }
            return Err("Installer ended without a result".into());
        }
        _ => return Err("Usage: rustx-store --cli-catalog | --cli-refresh | --cli-install <ids or bundle ID> | --cli-remove <id> | --cli-search <query>".into()),
    }
    Ok(true)
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|flag| flag == "--privileged") {
        if args.len() != 1 {
            eprintln!("Usage: rustx-store --privileged");
            std::process::exit(1);
        }
        if !installer::is_root() {
            eprintln!("rustx-store --privileged requires root");
            std::process::exit(1);
        }
        let mut input = Vec::new();
        let result = std::io::stdin()
            .take(installer::MAX_HELPER_INPUT as u64 + 1)
            .read_to_end(&mut input)
            .map_err(|error| format!("Cannot read privileged request: {error}"))
            .and_then(|_| installer::run_privileged(&input));
        match result {
            Ok(true) => return,
            Ok(false) => std::process::exit(1),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
    }
    if args.first().is_some_and(|flag| flag.starts_with("--cli-")) {
        match run_cli(&args) {
            Ok(true) => return,
            Ok(false) => std::process::exit(1),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
    }
    let mut win = match AppWindow::with_window_class(
        "RustX Store", ("rustx-store", "RustX-Store"), (BASE_W, BASE_H), 136,
    ) {
        Ok(win) => win,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    };

    let catalog = load_initial_catalog();
    let pkg_mgr = PkgMgr::detect();
    let installed_meta = pkg_mgr.installed_meta();
    let installed = catalog::installed_apps(&catalog.apps, |app| {
        installer::package_meta(app, pkg_mgr, &installed_meta).is_some()
    });

    let mut canvas = win.init_canvas();
    let (log_w, log_h) = win.logical_canvas_size(&canvas);
    let mut state = StoreState::new(catalog, installed, installed_meta, pkg_mgr, log_w, log_h);
    state.accent = win.accent;
    let mut fonts = FontCache::new();
    let mut icons = IconCache::new();
    let mut frame = AppFrame::default();

    let (tx, rx) = mpsc::sync_channel::<WorkerMsg>(256);
    let pipe = SelfPipe::new().expect("self-pipe init failed");
    let mut refreshing = false;
    let mut removing = false;

    let animation_clock = std::time::Instant::now();

    loop {
        let mut x11_broken = false;
        let mut should_exit = false;

        loop {
            let ev = match win.poll_event() {
                Ok(event) => event,
                Err(_) => {
                    x11_broken = true;
                    break;
                }
            };
            let Some(event) = ev else { break };
            match frame.handle_event(&mut win, &mut canvas, &event) {
                WindowEvent::Resized => {
                    (state.win_w, state.win_h) = win.logical_canvas_size(&canvas);
                    state.accent = win.accent;
                    state.clamp_scroll();
                    continue;
                }
                WindowEvent::SettingsChanged => {
                    (state.win_w, state.win_h) = win.logical_canvas_size(&canvas);
                    state.accent = win.accent;
                    state.springs.set_reduced_motion(load_reduced_motion());
                    state.clamp_scroll();
                    frame.invalidate();
                    continue;
                }
                WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                    should_exit = true;
                    break;
                }
                WindowEvent::Unhandled => {}
                _ => continue,
            }
            match event {
                Event::LeaveNotify(_) => {
                    if state.hover != HitZone::None {
                        state.hover = HitZone::None;
                        win.set_cursor(AppCursor::Default);
                        frame.invalidate();
                    }
                }
                Event::MotionNotify(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let new_hov = hit_test(&state, lx, ly);
                    if new_hov != state.hover {
                        state.hover = new_hov;
                        win.set_cursor(match state.hover {
                            HitZone::SearchBox => AppCursor::Text,
                            HitZone::None => AppCursor::Default,
                            _ => AppCursor::Pointer,
                        });
                        frame.invalidate();
                    }
                }
                Event::ButtonRelease(e) if e.detail == 1 => {
                    if state.pressed != HitZone::None {
                        state.pressed = HitZone::None;
                        frame.invalidate();
                    }
                }
                Event::ButtonPress(e) => {
                    if state.pending_remove.is_some() && e.detail != 1 {
                        continue;
                    }
                    if e.detail == 4 {
                        let step = 48;
                        let next = (state.scroll_y - step).max(0);
                        if next != state.scroll_y {
                            state.scroll_y = next;
                            frame.invalidate();
                        }
                    } else if e.detail == 5 {
                        let step = 48;
                        let next = (state.scroll_y + step).min(state.max_scroll());
                        if next != state.scroll_y {
                            state.scroll_y = next;
                            frame.invalidate();
                        }
                    } else if e.detail == 1 {
                        let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                        let zone = hit_test(&state, lx, ly);
                        state.search_focused = matches!(zone, HitZone::SearchBox);
                        if matches!(
                            zone,
                            HitZone::CardToggle(_)
                                | HitZone::CardLaunch(_)
                                | HitZone::CardRemove(_)
                                | HitZone::AptToggle(_)
                                | HitZone::UpdateToggle(_)
                                | HitZone::FooterInstall
                        ) {
                            state.pressed = zone.clone();
                            state.springs.snap(SP_BTN_PRESS, 1.0);
                            state.springs.set_target(SP_BTN_PRESS, 0.0, PRESS);
                            frame.invalidate();
                        }

                        match zone {
                            HitZone::SearchBox => {
                                state.search_focused = true;
                                frame.invalidate();
                            }
                            HitZone::RefreshBtn => {
                                win.refresh_scale_and_accent();
                                state.accent = win.accent;
                                (state.win_w, state.win_h) = win.logical_canvas_size(&canvas);
                                state.clamp_scroll();
                                state.status_msg = Some((true, "Refreshing catalog & updates...".to_string()));
                                if !refreshing {
                                    refreshing = true;
                                    spawn_catalog_refresh(tx.clone(), pipe.clone());
                                }
                                if !state.updates_checking {
                                    state.updates_checking = true;
                                    spawn_check_updates(state.pkg_mgr, tx.clone(), pipe.clone());
                                }
                                frame.invalidate();
                            }
                            HitZone::Category(idx) => {
                                if let Some(&cat) = Category::SIDEBAR_LIST.get(idx) {
                                    state.category = cat;
                                    state.scroll_y = 0;
                                    let (_, by, _, _) = cat_row_rect(idx);
                                    state.springs.set_target(SP_CAT_IND_Y, by as f32, SNAPPY);
                                    if cat == Category::AptSearch && !state.query.trim().is_empty() && !state.apt_searching {
                                        state.apt_searching = true;
                                        state.apt_last_query = state.query.trim().to_string();
                                        spawn_apt_search(state.query.clone(), tx.clone(), pipe.clone());
                                    } else if cat == Category::Updates && !state.updates_checked_once && !state.updates_checking && !state.busy {
                                        state.updates_checking = true;
                                        spawn_check_updates(state.pkg_mgr, tx.clone(), pipe.clone());
                                    }
                                    frame.invalidate();
                                }
                            }
                            HitZone::Bundle(b_idx) => {
                                state.toggle_bundle(b_idx);
                                state.status_msg = None;
                                frame.invalidate();
                            }
                            HitZone::SubActionBtn => {
                                if state.category == Category::AptSearch {
                                    if !state.query.trim().is_empty() && !state.apt_searching {
                                        state.apt_searching = true;
                                        state.apt_last_query = state.query.trim().to_string();
                                        spawn_apt_search(state.query.clone(), tx.clone(), pipe.clone());
                                        frame.invalidate();
                                    }
                                } else if state.category == Category::Updates {
                                    if state.updates.is_empty() || state.updates_checking {
                                        if !state.updates_checking {
                                            state.updates_checking = true;
                                            spawn_check_updates(state.pkg_mgr, tx.clone(), pipe.clone());
                                            frame.invalidate();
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
                                        frame.invalidate();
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
                                    frame.invalidate();
                                }
                            }
                            HitZone::CardToggle(app_idx) => {
                                if let Some(app) = state.catalog.apps.get(app_idx) {
                                    if !state.installed.contains(&app.id) {
                                        if !state.queued.remove(&app.id) {
                                            state.queued.insert(app.id.clone());
                                        }
                                        state.status_msg = None;
                                        frame.invalidate();
                                    }
                                }
                            }
                            HitZone::CardLaunch(app_idx) => {
                                if let Some(app) = state.catalog.apps.get(app_idx) {
                                    launch_app(app);
                                }
                            }
                            HitZone::CardRemove(app_idx) => {
                                state.pending_remove = state.catalog.apps.get(app_idx).cloned();
                                state.springs.snap(SP_MODAL_POP, 0.0);
                                state.springs.set_target(SP_MODAL_POP, 1.0, SNAPPY);
                                frame.invalidate();
                            }
                            HitZone::CancelRemove => {
                                state.pending_remove = None;
                                frame.invalidate();
                            }
                            HitZone::ConfirmRemove => {
                                if !state.busy {
                                    if let Some(app) = state.pending_remove.take() {
                                        state.busy = true;
                                        state.progress_done = 0;
                                        state.progress_total = 1;
                                        state.stage = format!("Removing {}...", app.name);
                                        state.status_msg = None;
                                        state.logs.clear();
                                        removing = true;
                                        spawn_remove_app(app, state.pkg_mgr, tx.clone(), pipe.clone());
                                        frame.invalidate();
                                    }
                                }
                            }
                            HitZone::AptToggle(idx) => {
                                if let Some(hit) = state.apt_results.get(idx) {
                                    if !state.apt_queued.remove(&hit.pkg) {
                                        state.apt_queued.insert(hit.pkg.clone());
                                    }
                                    state.status_msg = None;
                                    frame.invalidate();
                                }
                            }
                            HitZone::UpdateToggle(idx) => {
                                if let Some(u) = state.updates.get(idx) {
                                    if !state.updates_queued.remove(&u.pkg) {
                                        state.updates_queued.insert(u.pkg.clone());
                                    }
                                    state.status_msg = None;
                                    frame.invalidate();
                                }
                            }
                            HitZone::FooterInstall => {
                                if !state.busy && state.total_queued() > 0 {
                                    let curated = state.catalog.apps.iter()
                                        .filter(|a| state.queued.contains(&a.id)).cloned().collect();
                                    let raw = state.apt_queued.difference(&state.updates_queued).cloned().collect();
                                    let upgrades = state.updates_queued.iter().cloned().collect();
                                    state.busy = true;
                                    state.progress_done = 0;
                                    state.progress_total = state.total_queued();
                                    state.stage = "Preparing selected packages...".into();
                                    state.status_msg = None;
                                    state.logs.clear();
                                    spawn_batch_install(curated, raw, upgrades, state.pkg_mgr, tx.clone(), pipe.clone());
                                    frame.invalidate();
                                }
                            }
                            HitZone::FooterClear => {
                                if !state.busy {
                                    state.queued.clear();
                                    state.apt_queued.clear();
                                    state.updates_queued.clear();
                                    state.status_msg = None;
                                    frame.invalidate();
                                }
                            }
                            HitZone::FooterLogs | HitZone::LogClose => {
                                state.show_logs = !state.show_logs;
                                state.springs.set_target(
                                    SP_LOG_DRAWER_T,
                                    if state.show_logs { 1.0 } else { 0.0 },
                                    SNAPPY,
                                );
                                state.clamp_scroll();
                                frame.invalidate();
                            }
                            HitZone::ScrollbarTrack => {
                                let (_, cy0, _, _, _) = state.grid_metrics();
                                let bot = state.content_bottom();
                                let frac = ((ly - cy0) as f32 / (bot - cy0).max(1) as f32).clamp(0.0, 1.0);
                                state.scroll_y = (frac * state.max_scroll() as f32).round() as i32;
                                frame.invalidate();
                            }
                            HitZone::None => {}
                        }
                    }
                }
                Event::KeyPress(e) => {
                    let shift = (u16::from(e.state) & u16::from(KeyButMask::SHIFT)) != 0;
                    let (sym, ch) = win.keymap.keycode_to_key(e.detail, shift);
                    if state.pending_remove.is_some() {
                        if sym == KEY_ESCAPE {
                            state.pending_remove = None;
                            frame.invalidate();
                        }
                        continue;
                    }
                    if sym == KEY_ESCAPE {
                        if !state.query.is_empty() {
                            state.query.clear();
                            state.scroll_y = 0;
                            frame.invalidate();
                        }
                    } else if sym == KEY_BACKSPACE {
                        if state.query.pop().is_some() {
                            state.scroll_y = 0;
                            frame.invalidate();
                        }
                    } else if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                        if state.category == Category::AptSearch
                            && !state.query.trim().is_empty()
                            && !state.apt_searching
                        {
                            state.apt_searching = true;
                            state.apt_last_query = state.query.trim().to_string();
                            spawn_apt_search(state.query.clone(), tx.clone(), pipe.clone());
                            frame.invalidate();
                        }
                    } else if let Some(ch) = ch {
                        if state.query.len() < 48 {
                            state.query.push(ch);
                            state.scroll_y = 0;
                            frame.invalidate();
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
        for msg in rx.try_iter().take(256) {
            frame.invalidate();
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
                    state.installed_meta = state.pkg_mgr.installed_meta();
                    state.installed = catalog::installed_apps(&state.catalog.apps, |app| {
                        installer::package_meta(app, state.pkg_mgr, &state.installed_meta).is_some()
                    });
                    if ok && !removing {
                        state.queued.retain(|id| !state.installed.contains(id));
                        state.apt_queued.clear();
                        state.updates_queued.clear();
                    }
                    removing = false;
                    state.updates_checked_once = false;
                    state.clamp_scroll();
                    state.status_msg = Some((ok, summary));
                    if state.category == Category::AptSearch && !state.apt_last_query.is_empty() && !state.apt_searching {
                        state.apt_searching = true;
                        spawn_apt_search(state.apt_last_query.clone(), tx.clone(), pipe.clone());
                    }
                    if state.category == Category::Updates && !state.updates_checking {
                        state.updates_checking = true;
                        spawn_check_updates(state.pkg_mgr, tx.clone(), pipe.clone());
                    }
                }
                WorkerMsg::AptResults(hits) => {
                    state.apt_searching = false;
                    state.apt_results = hits.unwrap_or_else(|e| {
                        state.status_msg = Some((false, e));
                        Vec::new()
                    });
                    state.clamp_scroll();
                }
                WorkerMsg::UpdatesChecked(list) => {
                    state.updates_checking = false;
                    state.updates_checked_once = list.is_ok();
                    state.updates = match list {
                        Ok(list) => list,
                        Err(error) => {
                            state.status_msg = Some((false, error));
                            continue;
                        }
                    };
                    state.updates_queued.retain(|p| state.updates.iter().any(|u| &u.pkg == p));
                    state.clamp_scroll();
                }
                WorkerMsg::CatalogRefreshed(res) => {
                    refreshing = false;
                    match res {
                        Ok(new_cat) => {
                            state.catalog = new_cat;
                            state.clamp_scroll();
                            if !matches!(state.status_msg, Some((false, _))) {
                                state.status_msg = Some((true, format!("Descriptions refreshed ({} apps)", state.catalog.apps.len())));
                            }
                        }
                        Err(e) => state.status_msg = Some((false, e)),
                    }
                }
            }
        }

        let spinning = (state.busy || state.apt_searching || state.updates_checking || refreshing)
            && !state.springs.reduced_motion;
        let was_anim = state.springs.any_active();
        let still_anim = state.springs.tick();
        if was_anim || still_anim || spinning {
            frame.invalidate();
        }
        frame.present(&win, &mut canvas, |canvas| {
            let phase = if state.springs.reduced_motion {
                0.0
            } else {
                animation_clock.elapsed().as_secs_f32() * 5.0
            };
            draw_ui(canvas, &mut fonts, &mut icons, &state, win.win_scale, phase);
        });

        let idle_ms = if spinning { 32 } else { -1 };
        let timeout = next_poll_timeout_ms(state.springs.any_active(), idle_ms);
        if win.wait_for_work(Some(&pipe), timeout).is_none() {
            break;
        }
    }
}
