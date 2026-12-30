mod ebook;
mod model;
mod office;
mod pdf;
mod render;

use ebook::{open_document, DocOpenResult};
use model::{
    blocks_to_plain_text, export_sheet_csv, load_bookmarks, load_recent_docs, record_recent_doc,
    slides_to_plain_text, toggle_bookmark, DocContent, JumpTarget, LoadedDoc,
};
use render::{
    draw_app, hit_test_ui, DialogPurpose, DocState, HoverZone, PageCacheKey, SidebarTab, ZoomMode,
    SP_BTN_PRESS, SP_DIALOG, SP_FINDBAR, SP_SIDEBAR_SLIDE, SP_SIDEBAR_TAB,
};
use rustx_common::app::{
    next_poll_timeout_ms, AppCursor, AppFrame, AppWindow, SelfPipe, WindowEvent, KEY_BACKSPACE,
    KEY_DOWN, KEY_ESCAPE, KEY_KP_ENTER, KEY_LEFT, KEY_PAGE_DOWN, KEY_PAGE_UP, KEY_RETURN,
    KEY_RIGHT, KEY_UP,
};
use rustx_common::gfx::{FontCache, ScaledCanvas};
use rustx_common::motion::{load_reduced_motion, PRESS, SNAPPY};
use rustx_common::notify::send_toast;
use rustx_common::ui::{FileDialog, FileDialogMode, FileDialogOutcome};
use rustx_media::classify::spawn_pkg_install;
use rustx_media::image_decode::{save_rgba_png, DecodedImage};
use rustx_common::shell_files::save_document;
use rustx_common::worker::LatestWorker;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

enum WorkerMsg {
    Opened(PathBuf, DocOpenResult),
    PageReady(PageCacheKey, Result<DecodedImage, String>),
    ToolInstalled(PathBuf, Result<(), String>),
}

const DOC_EXT_FILTER: &[&str] = &[
    "pdf", "docx", "odt", "rtf", "xlsx", "xlsm", "xlsb", "xls", "ods", "csv", "tsv", "pptx",
    "odp", "epub", "fb2", "cbz", "cbr", "cbt", "xps", "oxps", "md", "markdown", "html", "htm",
    "xhtml", "txt", "djvu", "ps", "eps", "doc", "ppt",
];

type RenderJob = Box<dyn FnOnce() -> WorkerMsg + Send>;

fn spawn_render_page(
    doc: &LoadedDoc,
    key: PageCacheKey,
    worker: &LatestWorker<RenderJob, WorkerMsg>,
) {
    match &doc.content {
        DocContent::Pdf(pdf) => {
            let pdf = pdf.clone();
            let k = key.clone();
            worker.submit(Box::new(move || {
                let z = (k.zoom_milli as f32 / 1000.0).clamp(0.2, 4.0);
                let res = pdf.render_page(k.page_idx, z, k.rot, k.invert);
                WorkerMsg::PageReady(k, res)
            }));
        }
        DocContent::RasterPages { pages, _temp_dir, .. } => {
            if let Some(src) = pages.get(key.page_idx).cloned() {
                let temp = _temp_dir.clone();
                let k = key.clone();
                worker.submit(Box::new(move || {
                    let _keep_alive = temp;
                    let mut res = src.decode(1600);
                    if let Ok(ref mut img) = res {
                        match k.rot % 4 {
                            1 => *img = rustx_media::image_decode::rotate_90_cw(img),
                            2 => *img = rustx_media::image_decode::rotate_90_cw(&rustx_media::image_decode::rotate_90_cw(img)),
                            3 => *img = rustx_media::image_decode::rotate_90_ccw(img),
                            _ => {}
                        }
                        if k.invert {
                            for px in img.rgba.chunks_exact_mut(4) {
                                px[0] = 255 - px[0];
                                px[1] = 255 - px[1];
                                px[2] = 255 - px[2];
                            }
                        }
                    }
                    WorkerMsg::PageReady(k, res)
                }));
            }
        }
        _ => {}
    }
}

fn copy_current_content(win: &mut AppWindow, state: &mut DocState) {
    let Some(ref doc) = state.doc else { return };
    let text = match &doc.content {
        DocContent::Pdf(pdf) => pdf.extract_page_text(state.cur_page),
        DocContent::Slides(slides) => slides
            .get(state.cur_page)
            .map(|s| format!("{}\n\n{}", s.title, blocks_to_plain_text(&s.blocks)))
            .unwrap_or_default(),
        DocContent::Reflow { blocks, .. } => blocks_to_plain_text(blocks),
        DocContent::Spreadsheet { sheets } => {
            let (r, c) = state.sel_cell;
            sheets
                .get(state.cur_sheet)
                .and_then(|s| s.rows.get(r))
                .and_then(|row| row.get(c))
                .cloned()
                .unwrap_or_default()
        }
        _ => String::new(),
    };
    if text.trim().is_empty() {
        state.set_status("Nothing copyable on current view");
    } else {
        let len = text.len();
        win.copy_to_clipboard(text);
        state.set_status(format!("Copied {} bytes to clipboard", len));
    }
}

fn export_doc_to_path(state: &DocState, dest: &Path, vw: i32, vh: i32) -> Result<String, String> {
    let Some(ref doc) = state.doc else {
        return Err("No document open".into());
    };
    match &doc.content {
        DocContent::Pdf(_) | DocContent::RasterPages { .. } => {
            let key = state.desired_page_key(vw, vh);
            let img = state
                .page_cache
                .get(&key)
                .ok_or_else(|| "Current page still rendering".to_string())?;
            save_rgba_png(dest, img)?;
            Ok(format!("Exported page PNG to {}", dest.display()))
        }
        DocContent::Spreadsheet { sheets } => {
            let sheet = sheets.get(state.cur_sheet).ok_or("Invalid worksheet")?;
            export_sheet_csv(sheet, dest)?;
            Ok(format!("Exported sheet CSV to {}", dest.display()))
        }
        DocContent::Slides(slides) => {
            save_document(dest, |f| f.write_all(slides_to_plain_text(slides).as_bytes())).map_err(|e| e.to_string())?;
            Ok(format!("Exported slides text to {}", dest.display()))
        }
        DocContent::Reflow { blocks, .. } => {
            save_document(dest, |f| f.write_all(blocks_to_plain_text(blocks).as_bytes())).map_err(|e| e.to_string())?;
            Ok(format!("Exported text to {}", dest.display()))
        }
        DocContent::NeedsExternalTool { .. } => Err("Nothing to export yet".into()),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--info") {
        let Some(p) = args.get(1) else {
            eprintln!("Usage: rustx-documents --info <path>");
            std::process::exit(1);
        };
        match open_document(Path::new(p), "") {
            DocOpenResult::Loaded(doc) => {
                println!(
                    "Format: {}\nTitle: {}\nAuthor: {}\nPages: {}\nWords: {}\nBytes: {}",
                    doc.meta.format,
                    doc.meta.title,
                    doc.meta.author,
                    doc.meta.page_count,
                    doc.meta.word_count,
                    doc.meta.file_bytes
                );
                // Drop the document so converter and comic scratch directories are removed.
                return;
            }
            DocOpenResult::NeedsPassword => {
                eprintln!("Encrypted PDF requires password");
                std::process::exit(2);
            }
            DocOpenResult::Error(e) => {
                eprintln!("{}", e);
                std::process::exit(1);
            }
        }
    }

    let mut win = match AppWindow::new("RustX Documents", "rustx-documents", 1120, 760) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };

    let mut fonts = FontCache::new();
    let mut canvas = win.init_canvas();
    let (tx, rx) = mpsc::channel::<WorkerMsg>();
    let pipe = SelfPipe::new().expect("self-pipe");
    let opener = LatestWorker::new(pipe.clone(), |(path, password): (PathBuf, String)| {
        let res = open_document(&path, &password);
        WorkerMsg::Opened(path, res)
    });
    let renderer = LatestWorker::new(pipe.clone(), |job: RenderJob| job());
    let mut requested_page = None;

    let mut state = DocState::new(load_recent_docs());

    if let Some(arg_path) = args.into_iter().find(|a| !a.starts_with('-')) {
        let p = PathBuf::from(arg_path);
        state.loading = true;
        state.loading_msg = format!("Opening {}...", p.display());
        opener.submit((p, String::new()));
    }

    let mut frame = AppFrame::with_minimum_size(320, 240);

    'app: loop {
        let (lw, lh) = win.logical_size(&canvas);
        let (_, _, vw, vh) = state.view_rect(lw, lh);

        if let Some(ref doc) = state.doc {
            if matches!(doc.content, DocContent::Pdf(_) | DocContent::RasterPages { .. }) {
                let key = state.desired_page_key(vw, vh);
                // A failed render is retried only after navigating away or reloading.
                if requested_page.as_ref() != Some(&key) {
                    requested_page = Some(key.clone());
                    state.render_error = None;
                    if state.page_cache.contains_key(&key) {
                        renderer.cancel();
                    } else {
                        spawn_render_page(doc, key, &renderer);
                    }
                }
            }
        }

        let waiting_page_render = state.doc.as_ref().is_some_and(|d| {
            matches!(d.content, DocContent::Pdf(_) | DocContent::RasterPages { .. })
                && state.render_error.is_none()
                && state.current_cached_image(vw, vh).is_none()
        });
        let spinning = (state.installing_tool || waiting_page_render) && !state.springs.reduced_motion;

        let was_anim = state.springs.any_active();
        let still_anim = state.springs.tick();
        if was_anim || still_anim || spinning {
            frame.invalidate();
        }

        frame.present(&win, &mut canvas, |canvas| {
            let mut sc = ScaledCanvas::new(canvas, win.win_scale);
            draw_app(&mut sc, &mut fonts, &mut state, lw, lh, win.accent);
        });

        let idle_ms = if spinning { 16 } else { -1 };
        let wait = next_poll_timeout_ms(state.springs.any_active(), idle_ms);
        let Some(worker_ready) = win.wait_for_work(Some(&pipe), wait) else {
            break;
        };
        if worker_ready {
            for msg in renderer.take().into_iter().chain(opener.take()).chain(rx.try_iter()) {
                match msg {
                    WorkerMsg::Opened(path, res) => match res {
                        DocOpenResult::Loaded(doc) => {
                            renderer.cancel();
                            requested_page = None;
                            record_recent_doc(&path);
                            let bm = load_bookmarks(&path);
                            let rec = load_recent_docs();
                            win.set_title(&format!("{} — RustX Documents", doc.meta.title));
                            state.set_loaded_doc(doc, bm, rec);
                            frame.invalidate();
                        }
                        DocOpenResult::NeedsPassword => {
                            state.loading = false;
                            let err = state
                                .password_prompt
                                .as_ref()
                                .map(|_| "Incorrect password. Try again.".to_string());
                            state.password_prompt = Some((path, String::new(), err));
                            state.springs.snap(SP_DIALOG, 8.0);
                            state.springs.set_target(SP_DIALOG, 0.0, SNAPPY);
                            frame.invalidate();
                        }
                        DocOpenResult::Error(e) => {
                            state.loading = false;
                            state.password_prompt = None;
                            state.set_status(e.clone());
                            state.error_msg = Some(e);
                            frame.invalidate();
                        }
                    },
                    WorkerMsg::PageReady(key, res) => {
                        match res {
                            Ok(img) => state.cache_page_image(key, img),
                            Err(e) => state.render_error = Some(e),
                        }
                        frame.invalidate();
                    }
                    WorkerMsg::ToolInstalled(path, res) => {
                        state.installing_tool = false;
                        if state.loading || !state.doc.as_ref().is_some_and(|d| d.path == path) {
                            frame.invalidate();
                            continue;
                        }
                        match res {
                            Ok(()) => {
                                if let Some(p) = state.doc.as_ref().map(|d| d.path.clone()) {
                                    state.loading = true;
                                    state.loading_msg = "Reloading document...".into();
                                    opener.submit((p, String::new()));
                                }
                            }
                            Err(e) => state.set_status(e),
                        }
                        frame.invalidate();
                    }
                }
            }
        }

        while let Ok(Some(event)) = win.poll_event() {
            match frame.handle_event(&mut win, &mut canvas, &event) {
                WindowEvent::CloseRequested | WindowEvent::Destroyed => break 'app,
                WindowEvent::SettingsChanged => {
                    state.springs.set_reduced_motion(load_reduced_motion());
                    frame.invalidate();
                    continue;
                }
                WindowEvent::Unhandled => {}
                _ => continue,
            }
            let (lw, lh) = win.logical_size(&canvas);
            let (_, _, vw, vh) = state.view_rect(lw, lh);
            match event {
                Event::MotionNotify(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    if let Some((ref mut dlg, _)) = state.dialog {
                        if dlg.handle_motion(lx, ly, lw, lh) {
                            frame.invalidate();
                        }
                        continue;
                    }
                    if state.dragging_pan {
                        let dx = lx - state.drag_last.0;
                        let dy = ly - state.drag_last.1;
                        state.drag_last = (lx, ly);
                        state.scroll_x = (state.scroll_x - dx).max(0);
                        state.scroll_y = (state.scroll_y - dy).max(0);
                        state.reflow_scroll = (state.reflow_scroll - dy)
                            .clamp(0, (state.reflow_layout.total_h - vh).max(0));
                        frame.invalidate();
                        continue;
                    }
                    let next = hit_test_ui(&state, lx, ly, lw, lh);
                    let cur = match next {
                        HoverZone::FindInput | HoverZone::PwdInput => AppCursor::Text,
                        HoverZone::Viewport if state.dragging_pan => AppCursor::Grabbing,
                        HoverZone::Viewport => AppCursor::Default,
                        HoverZone::None => AppCursor::Default,
                        _ => AppCursor::Pointer,
                    };
                    win.set_cursor(cur);
                    if next != state.hover {
                        state.hover = next;
                        frame.invalidate();
                    }
                }
                Event::LeaveNotify(_) => {
                    if state.hover != HoverZone::None {
                        state.hover = HoverZone::None;
                        frame.invalidate();
                    }
                }
                Event::ButtonPress(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    if let Some((ref mut dlg, purpose)) = state.dialog {
                        if e.detail == 4 || e.detail == 5 {
                            let d = if e.detail == 4 { -1 } else { 1 };
                            if dlg.handle_wheel(d, lh) {
                                frame.invalidate();
                            }
                            continue;
                        }
                        if e.detail == 1 {
                            match dlg.handle_click(lx, ly, lw, lh) {
                                FileDialogOutcome::Cancelled => {
                                    state.dialog = None;
                                    frame.invalidate();
                                }
                                FileDialogOutcome::Confirmed(p) => {
                                    state.dialog = None;
                                    match purpose {
                                        DialogPurpose::OpenDoc => {
                                            state.loading = true;
                                            state.loading_msg = format!("Opening {}...", p.display());
                                            opener.submit((p, String::new()));
                                        }
                                        DialogPurpose::ExportFile => {
                                            match export_doc_to_path(&state, &p, vw, vh) {
                                                Ok(msg) => {
                                                    state.set_status(msg.clone());
                                                    send_toast("RustX Documents", "rustx-documents", "Exported", &msg, 2600);
                                                }
                                                Err(err) => state.set_status(err),
                                            }
                                        }
                                    }
                                    frame.invalidate();
                                }
                                FileDialogOutcome::None => frame.invalidate(),
                            }
                        }
                        continue;
                    }

                    if e.detail == 4 || e.detail == 5 {
                        let up = e.detail == 4;
                        let ctrl = e.state.contains(KeyButMask::CONTROL);
                        let shift = e.state.contains(KeyButMask::SHIFT);
                        if state.sidebar_open && lx < render::SIDEBAR_W && state.doc.is_some() {
                            if up {
                                state.sidebar_scroll = state.sidebar_scroll.saturating_sub(2);
                            } else {
                                state.sidebar_scroll += 2;
                            }
                            frame.invalidate();
                            continue;
                        }
                        if ctrl {
                            let factor = if up { 1.15 } else { 1.0 / 1.15 };
                            let cur_z = state.effective_visual_zoom(vw, vh);
                            let next_z = (cur_z * factor).clamp(0.25, 4.0);
                            state.zoom_val = next_z;
                            state.zoom_mode = ZoomMode::Custom(next_z);
                            state.reflow_version = state.reflow_version.wrapping_add(1);
                            state.pulse_page_hint();
                            frame.invalidate();
                            continue;
                        }
                        if let Some(ref doc) = state.doc {
                            match &doc.content {
                                DocContent::Reflow { .. } => {
                                    let delta = if up { -64 } else { 64 };
                                    let max_s = (state.reflow_layout.total_h - vh).max(0);
                                    state.reflow_scroll = (state.reflow_scroll + delta).clamp(0, max_s);
                                }
                                DocContent::Spreadsheet { sheets } => {
                                    if let Some(sheet) = sheets.get(state.cur_sheet) {
                                        if shift {
                                            state.sheet_col_scroll = if up {
                                                state.sheet_col_scroll.saturating_sub(2)
                                            } else {
                                                (state.sheet_col_scroll + 2).min(sheet.col_count.saturating_sub(1))
                                            };
                                        } else {
                                            state.sheet_row_scroll = if up {
                                                state.sheet_row_scroll.saturating_sub(3)
                                            } else {
                                                (state.sheet_row_scroll + 3).min(sheet.rows.len().saturating_sub(1))
                                            };
                                        }
                                    }
                                }
                                DocContent::Slides(slides) => {
                                    if up {
                                        state.cur_page = state.cur_page.saturating_sub(1);
                                    } else if state.cur_page + 1 < slides.len() {
                                        state.cur_page += 1;
                                    }
                                }
                                DocContent::Pdf(_) | DocContent::RasterPages { .. } => {
                                    let total = doc.meta.page_count.max(1);
                                    let step = 72;
                                    let img_h = state
                                        .page_cache
                                        .get(&state.desired_page_key(vw, vh))
                                        .map(|im| im.height as i32)
                                        .unwrap_or(vh);
                                    if img_h <= vh - 20 {
                                        if up {
                                            state.cur_page = state.cur_page.saturating_sub(1);
                                        } else if state.cur_page + 1 < total {
                                            state.cur_page += 1;
                                        }
                                        state.scroll_y = 0;
                                    } else if up {
                                        if state.scroll_y == 0 && state.cur_page > 0 {
                                            state.cur_page -= 1;
                                        } else {
                                            state.scroll_y = (state.scroll_y - step).max(0);
                                        }
                                    } else {
                                        let max_sy = (img_h - vh + 24).max(0);
                                        if state.scroll_y >= max_sy && state.cur_page + 1 < total {
                                            state.cur_page += 1;
                                            state.scroll_y = 0;
                                        } else {
                                            state.scroll_y = (state.scroll_y + step).min(max_sy);
                                        }
                                    }
                                }
                                DocContent::NeedsExternalTool { .. } => {}
                            }
                            frame.invalidate();
                        }
                        continue;
                    }

                    if e.detail == 1 {
                        state.status_msg = None;
                        let hit = hit_test_ui(&state, lx, ly, lw, lh);
                        if matches!(
                            hit,
                            HoverZone::Tool(_)
                                | HoverZone::FindPrev
                                | HoverZone::FindNext
                                | HoverZone::FindClose
                        ) {
                            state.pressed = hit;
                            state.springs.snap(SP_BTN_PRESS, 1.0);
                            state.springs.set_target(SP_BTN_PRESS, 0.0, PRESS);
                        }
                        state.find_focused = hit == HoverZone::FindInput;
                        let now = std::time::Instant::now();
                        state.last_click = Some((now, lx, ly));

                        match hit {
                            HoverZone::ModalCancel => {
                                state.show_info = false;
                                if state.password_prompt.is_some() {
                                    opener.cancel();
                                    state.loading = false;
                                }
                                state.password_prompt = None;
                            }
                            HoverZone::ModalOk => {
                                if let Some((p, pwd, _)) = state.password_prompt.clone() {
                                    state.loading = true;
                                    state.loading_msg = "Unlocking PDF...".into();
                                    opener.submit((p, pwd));
                                }
                            }
                            HoverZone::WelcomeOpen => {
                                let home = std::env::var("HOME").unwrap_or_else(|_| "/home".into());
                                state.dialog = Some((
                                    FileDialog::open(
                                        FileDialogMode::OpenFile,
                                        "Open Document",
                                        Path::new(&home),
                                        "",
                                        DOC_EXT_FILTER,
                                    ),
                                    DialogPurpose::OpenDoc,
                                ));
                            }
                            HoverZone::RecentItem(idx) => {
                                if let Some(p) = state.recent.get(idx).cloned() {
                                    let pb = PathBuf::from(p);
                                    state.loading = true;
                                    state.loading_msg = format!("Opening {}...", pb.display());
                                    opener.submit((pb, String::new()));
                                }
                            }
                            HoverZone::SidebarTab(t) => {
                                state.sidebar_tab = t;
                                state.sidebar_scroll = 0;
                                let idx = match t {
                                    SidebarTab::Contents => 0.0,
                                    SidebarTab::Pages => 1.0,
                                    SidebarTab::Bookmarks => 2.0,
                                };
                                state.springs.set_target(SP_SIDEBAR_TAB, idx, SNAPPY);
                            }
                            HoverZone::SidebarRow(idx) => {
                                if let Some(ref doc) = state.doc {
                                    match state.sidebar_tab {
                                        SidebarTab::Contents => {
                                            if let Some(item) = doc.toc.get(idx) {
                                                let tgt = item.target;
                                                state.jump_to_target(tgt);
                                            }
                                        }
                                        SidebarTab::Pages => {
                                            if matches!(doc.content, DocContent::Spreadsheet { .. }) {
                                                if idx < doc.meta.page_count {
                                                    state.jump_to_target(JumpTarget::Sheet(idx));
                                                    state.pulse_page_hint();
                                                }
                                            } else if idx < doc.meta.page_count {
                                                state.cur_page = idx;
                                                state.scroll_x = 0;
                                                state.scroll_y = 0;
                                                state.pulse_page_hint();
                                            }
                                        }
                                        SidebarTab::Bookmarks => {
                                            if let Some(&pg) = state.bookmarks.get(idx) {
                                                let target = match doc.content {
                                                    DocContent::Spreadsheet { .. } => JumpTarget::Sheet(pg),
                                                    _ => JumpTarget::Page(pg),
                                                };
                                                state.jump_to_target(target);
                                                state.pulse_page_hint();
                                            }
                                        }
                                    }
                                }
                            }
                            HoverZone::FindPrev => state.step_find(-1),
                            HoverZone::FindNext => state.step_find(1),
                            HoverZone::FindClose => {
                                state.find_open = false;
                                state.find_focused = false;
                                state.springs.set_target(SP_FINDBAR, 0.0, SNAPPY);
                            }
                            HoverZone::SheetTab(idx) => {
                                state.jump_to_target(JumpTarget::Sheet(idx));
                                state.pulse_page_hint();
                            }
                            HoverZone::SheetCell(r, c) => {
                                state.sel_cell = (r, c);
                            }
                            HoverZone::InstallToolBtn => {
                                if !state.installing_tool {
                                    if let Some(ref d) = state.doc {
                                        if let DocContent::NeedsExternalTool { apt, pacman, dnf, apk, .. } = &d.content {
                                            state.installing_tool = true;
                                            let path = d.path.clone();
                                            let h = spawn_pkg_install(apt, pacman, dnf, apk);
                                            let tx_i = tx.clone();
                                            let pipe_i = pipe.clone();
                                            thread::spawn(move || {
                                                let r = h.join().unwrap_or_else(|_| Err("Installer panicked".into()));
                                                let _ = tx_i.send(WorkerMsg::ToolInstalled(path, r));
                                                pipe_i.wake();
                                            });
                                        }
                                    }
                                }
                            }
                            HoverZone::Tool(id) => match id {
                                0 => {
                                    let dir = state
                                        .doc
                                        .as_ref()
                                        .and_then(|d| d.path.parent().map(Path::to_path_buf))
                                        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into())));
                                    state.dialog = Some((
                                        FileDialog::open(
                                            FileDialogMode::OpenFile,
                                            "Open Document",
                                            &dir,
                                            "",
                                            DOC_EXT_FILTER,
                                        ),
                                        DialogPurpose::OpenDoc,
                                    ));
                                }
                                1 => {
                                    state.sidebar_open = !state.sidebar_open;
                                    state.springs.set_target(
                                        SP_SIDEBAR_SLIDE,
                                        if state.sidebar_open { 1.0 } else { 0.0 },
                                        SNAPPY,
                                    );
                                }
                                2 => {
                                    if matches!(state.doc.as_ref().map(|d| &d.content), Some(DocContent::Spreadsheet { .. })) {
                                        if state.cur_sheet > 0 {
                                            state.jump_to_target(JumpTarget::Sheet(state.cur_sheet - 1));
                                            state.pulse_page_hint();
                                        }
                                    } else {
                                        let prev = state.cur_page;
                                        state.cur_page = state.cur_page.saturating_sub(1);
                                        state.scroll_x = 0;
                                        state.scroll_y = 0;
                                        if state.cur_page != prev {
                                            state.pulse_page_hint();
                                        }
                                    }
                                }
                                3 => {
                                    if let Some(ref d) = state.doc {
                                        if let DocContent::Spreadsheet { sheets } = &d.content {
                                            if state.cur_sheet + 1 < sheets.len() {
                                                state.jump_to_target(JumpTarget::Sheet(state.cur_sheet + 1));
                                                state.pulse_page_hint();
                                            }
                                        } else if state.cur_page + 1 < d.meta.page_count {
                                            state.cur_page += 1;
                                            state.scroll_x = 0;
                                            state.scroll_y = 0;
                                            state.pulse_page_hint();
                                        }
                                    }
                                }
                                4 => {
                                    let nz = (state.effective_visual_zoom(vw, vh) - 0.2).clamp(0.25, 4.0);
                                    state.zoom_val = nz;
                                    state.zoom_mode = ZoomMode::Custom(nz);
                                    state.reflow_version = state.reflow_version.wrapping_add(1);
                                    state.pulse_page_hint();
                                }
                                5 => {
                                    state.zoom_mode = ZoomMode::FitWidth;
                                    state.scroll_x = 0;
                                    state.scroll_y = 0;
                                    state.pulse_page_hint();
                                }
                                6 => {
                                    state.zoom_mode = ZoomMode::FitPage;
                                    state.scroll_x = 0;
                                    state.scroll_y = 0;
                                    state.pulse_page_hint();
                                }
                                7 => {
                                    state.zoom_val = 1.0;
                                    state.zoom_mode = ZoomMode::Custom(1.0);
                                    state.reflow_version = state.reflow_version.wrapping_add(1);
                                    state.pulse_page_hint();
                                }
                                8 => {
                                    let nz = (state.effective_visual_zoom(vw, vh) + 0.2).clamp(0.25, 4.0);
                                    state.zoom_val = nz;
                                    state.zoom_mode = ZoomMode::Custom(nz);
                                    state.reflow_version = state.reflow_version.wrapping_add(1);
                                    state.pulse_page_hint();
                                }
                                9 => state.rot_quarters = (state.rot_quarters + 1) % 4,
                                10 => {
                                    if matches!(state.doc.as_ref().map(|d| &d.content), Some(DocContent::Reflow { .. })) {
                                        state.paper_reflow = !state.paper_reflow;
                                    } else {
                                        state.night_visual = !state.night_visual;
                                    }
                                }
                                11 => {
                                    state.find_open = !state.find_open;
                                    state.find_focused = state.find_open;
                                    state.springs.set_target(
                                        SP_FINDBAR,
                                        if state.find_open { 1.0 } else { 0.0 },
                                        SNAPPY,
                                    );
                                }
                                12 => copy_current_content(&mut win, &mut state),
                                13 => {
                                    if let Some(ref d) = state.doc {
                                        let dir = d.path.parent().unwrap_or(Path::new("/tmp"));
                                        let ext = match &d.content {
                                            DocContent::Pdf(_) | DocContent::RasterPages { .. } => "png",
                                            DocContent::Spreadsheet { .. } => "csv",
                                            _ => "txt",
                                        };
                                        let stem = d.path.file_stem().and_then(|s| s.to_str()).unwrap_or("export");
                                        state.dialog = Some((
                                            FileDialog::open(
                                                FileDialogMode::SaveFile,
                                                "Export Document View",
                                                dir,
                                                &format!("{}.{}", stem, ext),
                                                &[],
                                            ),
                                            DialogPurpose::ExportFile,
                                        ));
                                    }
                                }
                                14 => {
                                    if let Some(ref d) = state.doc {
                                        let index = state.current_index();
                                        let label = if matches!(d.content, DocContent::Spreadsheet { .. }) { "sheet" } else { "page" };
                                        state.bookmarks = toggle_bookmark(&d.path, index);
                                        let msg = if state.bookmarks.contains(&index) {
                                            format!("Bookmarked {label} {}", index + 1)
                                        } else {
                                            format!("Removed bookmark for {label} {}", index + 1)
                                        };
                                        state.set_status(msg);
                                    }
                                }
                                15 => {
                                    state.show_info = !state.show_info;
                                    if state.show_info {
                                        state.springs.snap(SP_DIALOG, 8.0);
                                        state.springs.set_target(SP_DIALOG, 0.0, SNAPPY);
                                    }
                                }
                                _ => {}
                            },
                            HoverZone::Viewport => {
                                if matches!(
                                    state.doc.as_ref().map(|d| &d.content),
                                    Some(DocContent::Pdf(_)) | Some(DocContent::RasterPages { .. }) | Some(DocContent::Reflow { .. })
                                ) {
                                    state.dragging_pan = true;
                                    state.drag_last = (lx, ly);
                                    win.set_cursor(AppCursor::Grabbing);
                                }
                            }
                            HoverZone::PwdInput | HoverZone::FindInput | HoverZone::None => {}
                        }
                        frame.invalidate();
                    }
                }
                Event::ButtonRelease(e) => {
                    if e.detail == 1 {
                        let had_press = state.pressed != HoverZone::None;
                        state.pressed = HoverZone::None;
                        let was_dragging = state.dragging_pan;
                        if was_dragging {
                            state.dragging_pan = false;
                            win.set_cursor(AppCursor::Default);
                        }
                        if had_press || was_dragging {
                            frame.invalidate();
                        }
                    }
                }
                Event::KeyPress(e) => {
                    let shift = e.state.contains(KeyButMask::SHIFT);
                    let (sym, ch) = win.keymap.keycode_to_key(e.detail, shift);
                    if let Some((ref mut dlg, purpose)) = state.dialog {
                        match dlg.handle_key(sym, ch) {
                            FileDialogOutcome::Cancelled => state.dialog = None,
                            FileDialogOutcome::Confirmed(p) => {
                                state.dialog = None;
                                match purpose {
                                    DialogPurpose::OpenDoc => {
                                        state.loading = true;
                                        state.loading_msg = format!("Opening {}...", p.display());
                                        opener.submit((p, String::new()));
                                    }
                                    DialogPurpose::ExportFile => {
                                        match export_doc_to_path(&state, &p, vw, vh) {
                                            Ok(msg) => state.set_status(msg),
                                            Err(err) => state.set_status(err),
                                        }
                                    }
                                }
                            }
                            FileDialogOutcome::None => {}
                        }
                        frame.invalidate();
                        continue;
                    }

                    if let Some((ref p, ref mut pwd, _)) = state.password_prompt {
                        if sym == KEY_ESCAPE {
                            opener.cancel();
                            state.loading = false;
                            state.password_prompt = None;
                        } else if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                            let p_clone = p.clone();
                            let pw_clone = pwd.clone();
                            state.loading = true;
                            state.loading_msg = "Unlocking PDF...".into();
                            opener.submit((p_clone, pw_clone));
                        } else if sym == KEY_BACKSPACE {
                            pwd.pop();
                        } else if let Some(c) = ch {
                            if !c.is_control() {
                                pwd.push(c);
                            }
                        }
                        frame.invalidate();
                        continue;
                    }

                    if state.find_open && state.find_focused {
                        if sym == KEY_ESCAPE {
                            state.find_open = false;
                            state.find_focused = false;
                            state.springs.set_target(SP_FINDBAR, 0.0, SNAPPY);
                        } else if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                            state.step_find(if shift { -1 } else { 1 });
                        } else if sym == KEY_BACKSPACE {
                            state.find_query.pop();
                            state.run_search();
                        } else if let Some(c) = ch {
                            if !c.is_control() {
                                state.find_query.push(c);
                                state.run_search();
                            }
                        }
                        frame.invalidate();
                        continue;
                    }

                    if sym == KEY_ESCAPE && state.show_info {
                        state.show_info = false;
                        frame.invalidate();
                    } else if let Some(ref doc) = state.doc {
                        if matches!(doc.content, DocContent::Spreadsheet { .. }) {
                            match sym {
                                KEY_LEFT => state.move_cell(-1, 0, vw, vh),
                                KEY_RIGHT => state.move_cell(1, 0, vw, vh),
                                KEY_UP => state.move_cell(0, -1, vw, vh),
                                KEY_DOWN => state.move_cell(0, 1, vw, vh),
                                KEY_PAGE_UP if state.cur_sheet > 0 => state.jump_to_target(JumpTarget::Sheet(state.cur_sheet - 1)),
                                KEY_PAGE_DOWN => state.jump_to_target(JumpTarget::Sheet(state.cur_sheet + 1)),
                                _ => continue,
                            }
                            frame.invalidate();
                            continue;
                        }
                        match sym {
                            KEY_LEFT | KEY_PAGE_UP => {
                                let changed = if state.cur_page > 0 {
                                    state.cur_page -= 1;
                                    state.scroll_x = 0;
                                    state.scroll_y = 0;
                                    true
                                } else {
                                    false
                                };
                                if matches!(doc.content, DocContent::Reflow { .. }) {
                                    state.reflow_scroll = (state.reflow_scroll - 240).max(0);
                                }
                                if changed {
                                    state.pulse_page_hint();
                                }
                                frame.invalidate();
                            }
                            KEY_RIGHT | KEY_PAGE_DOWN => {
                                let changed = if state.cur_page + 1 < doc.meta.page_count {
                                    state.cur_page += 1;
                                    state.scroll_x = 0;
                                    state.scroll_y = 0;
                                    true
                                } else {
                                    false
                                };
                                if matches!(doc.content, DocContent::Reflow { .. }) {
                                    let max_s = (state.reflow_layout.total_h - vh).max(0);
                                    state.reflow_scroll = (state.reflow_scroll + 240).min(max_s);
                                }
                                if changed {
                                    state.pulse_page_hint();
                                }
                                frame.invalidate();
                            }
                            KEY_UP => {
                                if matches!(doc.content, DocContent::Reflow { .. }) {
                                    state.reflow_scroll = (state.reflow_scroll - 64).max(0);
                                } else {
                                    state.scroll_y = (state.scroll_y - 64).max(0);
                                }
                                frame.invalidate();
                            }
                            KEY_DOWN => {
                                if matches!(doc.content, DocContent::Reflow { .. }) {
                                    let max_s = (state.reflow_layout.total_h - vh).max(0);
                                    state.reflow_scroll = (state.reflow_scroll + 64).min(max_s);
                                } else {
                                    state.scroll_y = state.scroll_y.saturating_add(64);
                                }
                                frame.invalidate();
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }
}
