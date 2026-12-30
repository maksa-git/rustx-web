mod backend;

use backend::{
    add_files_to_archive, archive_stem, create_archive, detect_backends, extract_archive,
    list_archive, test_archive, ArchiveEntry, ArchiveStats, BackendCaps, CreateFormat,
};
use rustx_common::app::{
    fmt_bytes, next_poll_timeout_ms, AppCursor, AppFrame, AppWindow, SelfPipe, WindowEvent,
    KEY_BACKSPACE, KEY_ESCAPE, KEY_KP_ENTER, KEY_RETURN,
};
use rustx_common::gfx::{Canvas, FontCache, ScaledCanvas};
use rustx_common::icons::{draw_icon_badge, draw_icon_btn, draw_icon_input, draw_symbol_state, Symbol};
use rustx_common::motion::{load_reduced_motion, SpringPool, MAX_DT_SECS, PRESS, SNAPPY};
use rustx_common::notify::send_toast;
use rustx_common::theme::{adwaita, state_layer, AccentPalette};
use rustx_common::ui::{
    draw_btn, draw_input, draw_modal_surface, draw_primary_btn, draw_progress_bar, draw_spinner,
    draw_status_bar, draw_toolbar_background, draw_vscrollbar, toolbar_hit, ButtonStyle,
    ContextMenu, FileDialog, FileDialogMode, FileDialogOutcome, Rect, ToolbarButton, ToolbarLayout,
};
use rustx_media::classify::{classify_path, is_likely_text, open_file_in_rustx, spawn_pkg_install, FileKind};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Instant;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

const KEY_BANNER_REVEAL: u64 = 1;
const KEY_FILTER_REVEAL: u64 = 2;
const KEY_BTN_PRESS: u64 = 3;
const KEY_MENU_POP: u64 = 4;
const KEY_HOVER_CUR: u64 = 5;
const KEY_HOVER_PREV: u64 = 6;
const KEY_SEL_POP: u64 = 7;

const CREATE_MODAL_SIZE: (i32, i32) = (440, 232);

const TOOLBAR_H: i32 = 42;
const BANNER_H: i32 = 40;
const NAV_H: i32 = 30;
const HEADER_H: i32 = 26;
const ROW_H: i32 = 28;
const STATUS_H: i32 = 24;

#[derive(Clone)]
struct DisplayRow {
    display_name: String,
    full_path: String,
    is_dir: bool,
    size: u64,
    compressed: u64,
    encrypted: bool,
    is_up: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DialogPurpose {
    OpenArchive,
    ExtractTo(bool), // true = selected only
    AddFiles,
    NewArchive,
    CreatePickDest,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverZone {
    None,
    ToolBtn(usize),
    InstallTools,
    FlatToggle,
    SearchInput,
    Row(usize),
    ModalCancel,
    ModalOk,
    CreateNameInput,
    CreateFmtBtn,
    CreateDirBtn,
}

enum WorkerMsg {
    Loaded(PathBuf, Result<(ArchiveStats, Vec<ArchiveEntry>), String>),
    Preview(Result<(backend::ScratchDir, PathBuf), String>),
    Changed(Result<PathBuf, String>),
    Progress(usize, usize, String),
    OpDone(Result<String, String>),
    ToolsInstalled(Result<(), String>),
}

struct CreateModal {
    sources: Vec<PathBuf>,
    dest_dir: PathBuf,
    name: String,
    format: CreateFormat,
}

struct ArchiveApp {
    archive_path: Option<PathBuf>,
    stats: Option<ArchiveStats>,
    entries: Vec<ArchiveEntry>,
    inner_dir: String,
    flat_view: bool,
    filter: String,
    filter_focused: bool,
    rows: Vec<DisplayRow>,
    selected: HashSet<usize>,
    scroll: usize,
    busy: Option<(String, f32)>,
    status_msg: Option<String>,
    caps: BackendCaps,
    hover: HoverZone,
    pressed: HoverZone,
    last_pressed: HoverZone,
    hover_cur_row: Option<usize>,
    hover_prev_row: Option<usize>,
    ctx_menu: Option<ContextMenu>,
    dialog: Option<(FileDialog, DialogPurpose)>,
    create_modal: Option<CreateModal>,
    last_click: Option<(usize, Instant)>,
    springs: SpringPool,
    spinner_phase: f32,
    spinner_last: Option<Instant>,
}

impl ArchiveApp {
    fn confirm_dialog(&mut self, purpose: DialogPurpose, path: PathBuf, tx: mpsc::Sender<WorkerMsg>, pipe: SelfPipe) {
        match purpose {
            DialogPurpose::OpenArchive => {
                self.busy = Some(("Reading archive...".into(), 0.25));
                spawn_load_archive(path, tx, pipe);
            }
            DialogPurpose::ExtractTo(selected) => {
                let Some(arc) = self.archive_path.clone() else { return };
                let sel = selected.then(|| self.selected.iter()
                    .filter_map(|&r| self.rows.get(r))
                    .filter(|row| !row.is_up)
                    .map(|row| row.full_path.clone()).collect());
                self.busy = Some(("Extracting...".into(), 0.1));
                spawn_extract(arc, path, sel, tx, pipe);
            }
            DialogPurpose::AddFiles => {
                let Some(arc) = self.archive_path.clone() else { return };
                self.busy = Some(("Adding file...".into(), 0.1));
                std::thread::spawn(move || {
                    let res = add_files_to_archive(&arc, &[path]).map(|()| arc);
                    let _ = tx.send(WorkerMsg::Changed(res));
                    pipe.wake();
                });
            }
            DialogPurpose::NewArchive => {
                let dest_dir = path.parent().unwrap_or_else(|| std::path::Path::new(".")).to_owned();
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("archive");
                self.create_modal = Some(CreateModal {
                    name: format!("{stem}.zip"), dest_dir, sources: vec![path], format: CreateFormat::Zip,
                });
                self.springs.snap(KEY_MENU_POP, 0.0);
                self.springs.set_target(KEY_MENU_POP, 1.0, SNAPPY);
            }
            DialogPurpose::CreatePickDest => {
                if let Some(cm) = &mut self.create_modal { cm.dest_dir = path; }
            }
        }
    }

    fn set_hover_zone(&mut self, next: HoverZone) {
        if next == self.hover {
            return;
        }
        let prev_row = match self.hover {
            HoverZone::Row(r) => Some(r),
            _ => None,
        };
        let next_row = match next {
            HoverZone::Row(r) => Some(r),
            _ => None,
        };
        if prev_row != next_row {
            self.hover_prev_row = prev_row;
            let cur_val = self.springs.get(KEY_HOVER_CUR);
            self.springs.snap(KEY_HOVER_PREV, cur_val);
            self.springs.set_target(KEY_HOVER_PREV, 0.0, SNAPPY);
            self.hover_cur_row = next_row;
            self.springs.snap(KEY_HOVER_CUR, 0.0);
            self.springs.set_target(KEY_HOVER_CUR, if next_row.is_some() { 1.0 } else { 0.0 }, SNAPPY);
        }
        self.hover = next;
    }

    fn trigger_sel_pop(&mut self) {
        self.springs.snap(KEY_SEL_POP, 0.35);
        self.springs.set_target(KEY_SEL_POP, 1.0, SNAPPY);
    }

    fn press_inset(&self, zone: HoverZone) -> i32 {
        let t = self.springs.get(KEY_BTN_PRESS).clamp(0.0, 1.0);
        if zone != HoverZone::None
            && t > 0.005
            && (self.pressed == zone || (self.pressed == HoverZone::None && self.last_pressed == zone))
        {
            (t * 1.5).round() as i32
        } else {
            0
        }
    }

    fn trigger_press(&mut self, zone: HoverZone) {
        self.pressed = zone;
        self.last_pressed = zone;
        self.springs.snap(KEY_BTN_PRESS, 0.0);
        self.springs.set_target(KEY_BTN_PRESS, 1.0, PRESS);
    }

    fn menu_dy(&self) -> i32 {
        ((1.0 - self.springs.get_or(KEY_MENU_POP, 1.0).clamp(0.0, 1.0)) * -5.0).round() as i32
    }

    fn modal_dy(&self) -> i32 {
        ((1.0 - self.springs.get_or(KEY_MENU_POP, 1.0).clamp(0.0, 1.0)) * 8.0).round() as i32
    }

    fn create(&mut self, tx: mpsc::Sender<WorkerMsg>, pipe: SelfPipe) {
        let Some(cm) = self.create_modal.take() else { return };
        let name = cm.name.trim();
        if matches!(name, "" | "." | "..") || name.contains('/') {
            self.status_msg = Some("Enter a valid archive name".into());
            self.create_modal = Some(cm);
            return;
        }
        let dest = cm.dest_dir.join(name);
        self.busy = Some(("Compressing...".into(), 0.1));
        spawn_create(dest, cm.sources, cm.format, tx, pipe);
    }

    fn preview(&mut self, row: usize, tx: mpsc::Sender<WorkerMsg>, pipe: SelfPipe) {
        let (Some(arc), Some(row)) = (self.archive_path.clone(), self.rows.get(row)) else { return };
        if row.is_dir || row.is_up { return; }
        let name = row.full_path.clone();
        self.busy = Some(("Preparing preview...".into(), 0.1));
        std::thread::spawn(move || {
            let result = (|| {
                let dir = backend::ScratchDir::create(&std::env::temp_dir())?;
                let path = backend::safe_extract_path(&dir.0, &name)?;
                extract_archive(&arc, &dir.0, Some(&[name]), &mut |_, _, _| {})?;
                if !path.is_file() || matches!(classify_path(&path), FileKind::Executable)
                    || (classify_path(&path) == FileKind::Other && !is_likely_text(&path)) {
                    return Err("No built-in preview available for this file".into());
                }
                Ok((dir, path))
            })();
            let _ = tx.send(WorkerMsg::Preview(result));
            pipe.wake();
        });
    }

    fn rebuild_rows(&mut self) {
        self.last_click = None;
        self.rows.clear();
        let q = self.filter.trim().to_lowercase();
        if self.flat_view || !q.is_empty() {
            for e in &self.entries {
                if !q.is_empty() && !e.name.to_lowercase().contains(&q) {
                    continue;
                }
                self.rows.push(DisplayRow {
                    display_name: e.name.clone(),
                    full_path: e.name.clone(),
                    is_dir: e.is_dir,
                    size: e.size,
                    compressed: e.compressed_size,
                    encrypted: e.encrypted,
                    is_up: false,
                });
            }
        } else {
            if !self.inner_dir.is_empty() {
                self.rows.push(DisplayRow {
                    display_name: "..".into(),
                    full_path: String::new(),
                    is_dir: true,
                    size: 0,
                    compressed: 0,
                    encrypted: false,
                    is_up: true,
                });
            }
            let prefix = if self.inner_dir.is_empty() {
                String::new()
            } else {
                format!("{}/", self.inner_dir)
            };
            let mut seen_dirs = HashSet::new();
            let mut dir_rows = Vec::new();
            let mut file_rows = Vec::new();
            for e in &self.entries {
                let rel = if prefix.is_empty() {
                    e.name.as_str()
                } else if let Some(rest) = e.name.strip_prefix(&prefix) {
                    rest
                } else {
                    continue;
                };
                if rel.is_empty() {
                    continue;
                }
                if let Some((top_dir, _)) = rel.split_once('/') {
                    if seen_dirs.insert(top_dir.to_string()) {
                        let full = if prefix.is_empty() {
                            top_dir.to_string()
                        } else {
                            format!("{}{}", prefix, top_dir)
                        };
                        dir_rows.push(DisplayRow {
                            display_name: top_dir.to_string(),
                            full_path: full,
                            is_dir: true,
                            size: 0,
                            compressed: 0,
                            encrypted: e.encrypted,
                            is_up: false,
                        });
                    }
                } else if e.is_dir {
                    if seen_dirs.insert(rel.to_string()) {
                        dir_rows.push(DisplayRow {
                            display_name: rel.to_string(),
                            full_path: e.name.clone(),
                            is_dir: true,
                            size: 0,
                            compressed: 0,
                            encrypted: e.encrypted,
                            is_up: false,
                        });
                    }
                } else {
                    file_rows.push(DisplayRow {
                        display_name: rel.to_string(),
                        full_path: e.name.clone(),
                        is_dir: false,
                        size: e.size,
                        compressed: e.compressed_size,
                        encrypted: e.encrypted,
                        is_up: false,
                    });
                }
            }
            dir_rows.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
            file_rows.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
            self.rows.extend(dir_rows);
            self.rows.extend(file_rows);
        }
        self.selected.clear();
        self.scroll = 0;
    }

    fn visible_rows(win_h: i32) -> usize {
        ((win_h - TOOLBAR_H - BANNER_H - NAV_H - HEADER_H - STATUS_H) / ROW_H).max(4) as usize
    }

    fn toolbar_buttons(&self, win_w: i32) -> Vec<ToolbarButton<HoverZone, &'static str>> {
        let install = !self.caps.has_7z || !self.caps.has_unrar;
        let compact_install = install && win_w < 640;
        let inst_w = if compact_install { 96 } else { 124 };
        let inst_lbl = if compact_install { "Get 7z/RAR" } else { "Install 7z/RAR" };
        let right = if install { win_w - inst_w - 16 } else { win_w - 10 };
        let avail = right - 10;
        let labels: [(&str, i32); 6] = if avail < 472 {
            [
                ("Open", 46),
                ("New", 44),
                ("Ext All", 54),
                ("Ext Sel", 54),
                ("Add", 42),
                ("Test", 42),
            ]
        } else {
            [
                ("Open", 56),
                ("New Archive", 86),
                ("Extract All", 86),
                ("Extract Sel", 86),
                ("Add Files", 76),
                ("Test", 52),
            ]
        };
        let mut layout = ToolbarLayout::new(Rect::new(10, 8, avail.max(0), 26), if avail < 472 { 4 } else { 6 });
        let mut buttons = Vec::new();
        for (id, (label, width)) in labels.into_iter().enumerate() {
            let Some(bounds) = layout.place(width) else { break };
            buttons.push(ToolbarButton::new(HoverZone::ToolBtn(id), bounds, label));
        }
        if install {
            let bounds = Rect::new(win_w - inst_w - 10, 8, inst_w, 26);
            buttons.push(ToolbarButton::new(HoverZone::InstallTools, bounds, inst_lbl));
        }
        buttons
    }

    fn hit_test(&self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> HoverZone {
        if self.create_modal.is_some() {
            let (bw, bh) = CREATE_MODAL_SIZE;
            let Rect { x: bx, y: by0, .. } = Rect::centered((win_w, win_h), (bw, bh));
            let by = by0 + self.modal_dy();
            if lx >= bx + 18 && lx <= bx + bw - 18 && ly >= by + 58 && ly <= by + 90 {
                return HoverZone::CreateNameInput;
            }
            if lx >= bx + 18 && lx <= bx + 180 && ly >= by + 102 && ly <= by + 132 {
                return HoverZone::CreateFmtBtn;
            }
            if lx >= bx + 190 && lx <= bx + bw - 18 && ly >= by + 102 && ly <= by + 132 {
                return HoverZone::CreateDirBtn;
            }
            let y0 = by + bh - 46;
            if ly >= y0 && ly <= y0 + 30 {
                if lx >= bx + bw - 96 && lx <= bx + bw - 16 {
                    return HoverZone::ModalOk;
                }
                if lx >= bx + bw - 184 && lx <= bx + bw - 106 {
                    return HoverZone::ModalCancel;
                }
            }
            return HoverZone::None;
        }

        if ly < TOOLBAR_H {
            return toolbar_hit(&self.toolbar_buttons(win_w), lx, ly).unwrap_or(HoverZone::None);
        }

        let ny = TOOLBAR_H + BANNER_H;
        if ly >= ny && ly < ny + NAV_H {
            if lx >= win_w - 258 && lx <= win_w - 196 && ly >= ny + 3 && ly <= ny + 27 {
                return HoverZone::FlatToggle;
            }
            if lx >= win_w - 190 && lx <= win_w - 10 && ly >= ny + 3 && ly <= ny + 27 {
                return HoverZone::SearchInput;
            }
            return HoverZone::None;
        }

        let list_y = ny + NAV_H + HEADER_H;
        let vis = Self::visible_rows(win_h);
        if ly >= list_y && ly < win_h - STATUS_H {
            let row = ((ly - list_y) / ROW_H) as usize;
            if row < vis && self.scroll + row < self.rows.len() {
                return HoverZone::Row(self.scroll + row);
            }
        }
        HoverZone::None
    }
}

fn spawn_load_archive(path: PathBuf, tx: mpsc::Sender<WorkerMsg>, pipe: SelfPipe) {
    std::thread::spawn(move || {
        let result = list_archive(&path);
        let _ = tx.send(WorkerMsg::Loaded(path, result));
        pipe.wake();
    });
}

fn spawn_extract(
    archive: PathBuf,
    dest: PathBuf,
    selected: Option<Vec<String>>,
    tx: mpsc::Sender<WorkerMsg>,
    pipe: SelfPipe,
) {
    std::thread::spawn(move || {
        let mut last = std::time::Instant::now();
        let mut cb = |done: usize, total: usize, name: &str| {
            if last.elapsed().as_millis() < 50 { return; }
            last = std::time::Instant::now();
            let _ = tx.send(WorkerMsg::Progress(done, total, name.to_string()));
            pipe.wake();
        };
        let res = extract_archive(&archive, &dest, selected.as_deref(), &mut cb)
            .map(|n| format!("Extracted {} item(s) to {}", n, dest.display()));
        if let Ok(ref msg) = res {
            send_toast("RustX Archive", "rustx-archive", "Extraction Complete", msg, 3000);
        }
        let _ = tx.send(WorkerMsg::OpDone(res));
        pipe.wake();
    });
}

fn spawn_create(
    dest_archive: PathBuf,
    sources: Vec<PathBuf>,
    fmt: CreateFormat,
    tx: mpsc::Sender<WorkerMsg>,
    pipe: SelfPipe,
) {
    std::thread::spawn(move || {
        let mut last = std::time::Instant::now();
        let mut cb = |done: usize, total: usize, name: &str| {
            if last.elapsed().as_millis() < 50 { return; }
            last = std::time::Instant::now();
            let _ = tx.send(WorkerMsg::Progress(done, total, name.to_string()));
            pipe.wake();
        };
        let res = create_archive(&dest_archive, &sources, fmt, &mut cb)
            .map(|()| format!("Created {}", dest_archive.display()));
        if let Ok(ref msg) = res {
            send_toast("RustX Archive", "rustx-archive", "Archive Created", msg, 3000);
        }
        let _ = tx.send(WorkerMsg::Changed(res.map(|_| dest_archive)));
        pipe.wake();
    });
}

fn draw_app(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    app: &mut ArchiveApp,
    win_w: i32,
    win_h: i32,
    scale: f32,
    accent: AccentPalette,
) {
    canvas.clear(accent.bg_base);
    let mut sc = ScaledCanvas::new(canvas, scale);

    draw_toolbar_background(&mut sc, win_w, TOOLBAR_H, accent);
    for button in app.toolbar_buttons(win_w) {
        let ins = app.press_inset(button.action);
        let b = Rect::new(
            button.bounds.x + ins,
            button.bounds.y + ins,
            (button.bounds.width - ins * 2).max(1),
            (button.bounds.height - ins * 2).max(1),
        );
        if let HoverZone::ToolBtn(id) = button.action {
            let symbol = [Symbol::Folder, Symbol::Archive, Symbol::Extract, Symbol::Extract, Symbol::Plus, Symbol::Check][id];
            draw_icon_btn(&mut sc, fonts, b, button.label, symbol, app.hover == button.action, false, accent);
        } else {
            let btn = ToolbarButton::new(button.action, b, button.label);
            btn.draw(&mut sc, fonts, app.hover == button.action, ButtonStyle::Primary, accent);
        }
    }

    // AdwBanner info / stats strip with reveal animation on archive load
    let by = TOOLBAR_H;
    let banner_t = app.springs.get_or(KEY_BANNER_REVEAL, 1.0).clamp(0.0, 1.0);
    let banner_bg = if app.stats.is_some() {
        accent.soft_bg
    } else {
        accent.surface_elevated
    };
    sc.fill_rect(0, by, win_w, BANNER_H, banner_bg, 255);
    sc.fill_rect(0, by + BANNER_H - 1, win_w, 1, accent.border_hairline, 255);
    if let Some(ref st) = app.stats {
        let dy = ((1.0 - banner_t) * -5.0).round() as i32;
        let txt_pct = (banner_t * 100.0).round().clamp(0.0, 100.0) as u32;
        let fg_p = state_layer(banner_bg, accent.text_primary, txt_pct);
        let fg_s = state_layer(banner_bg, accent.text_secondary, txt_pct);
        let name = app
            .archive_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("Archive");
        let ratio = if st.total_size > 0 {
            100.0 - (st.compressed_size as f64 / st.total_size as f64) * 100.0
        } else {
            0.0
        };
        let info = format!(
            "{}  ·  {} items  ·  {} -> {} ({:.0}% saved)  ·  {}",
            st.format_label,
            st.entry_count,
            fmt_bytes(st.total_size),
            fmt_bytes(st.compressed_size),
            ratio.max(0.0),
            st.backend
        );
        let max_info_w = (win_w - 140).max(0);
        let info_disp = sc.truncate_text(fonts, &info, 11.0, max_info_w);
        let iw = sc.measure_text(fonts, &info_disp, 11.0);
        let info_x = (win_w - iw - 14).max(14);
        let max_name_w = (info_x - 26).max(0);
        let name_disp = sc.truncate_text_bold(fonts, name, 13.5, max_name_w);
        sc.draw_text_bold(fonts, &name_disp, 14, by + 24 + dy, 13.5, fg_p);
        if max_info_w >= 40 {
            sc.draw_text(fonts, &info_disp, info_x, by + 24 + dy, 11.0, fg_s);
        }
    } else {
        draw_icon_badge(&mut sc, Rect::new(10, by + 6, 28, 28), Symbol::Archive, true, accent.soft_bg, accent.primary, 17);
        let empty_msg = sc.truncate_text(
            fonts,
            "Open any .zip, .7z, .rar, .tar.gz, .tar.xz archive or create a new one",
            12.0,
            (win_w - 60).max(0),
        );
        sc.draw_text(
            fonts,
            &empty_msg,
            46,
            by + 24,
            12.0,
            accent.text_secondary,
        );
    }

    // Inner path + Flat + GtkSearchEntry filter
    let ny = by + BANNER_H;
    sc.fill_rect(0, ny, win_w, NAV_H, accent.bg_sidebar, 255);
    sc.fill_rect(0, ny + NAV_H - 1, win_w, 1, accent.border_hairline, 255);
    let inner_disp = if app.inner_dir.is_empty() {
        "Archive Root /".to_string()
    } else {
        format!("/ {}", app.inner_dir)
    };
    let inner_max_w = (win_w - 280).max(0);
    if inner_max_w >= 24 {
        let inner_disp = sc.truncate_text(fonts, &inner_disp, 11.0, inner_max_w);
        sc.draw_text(
            fonts,
            &inner_disp,
            14,
            ny + 19,
            11.0,
            if accent.is_light() { accent.text_primary } else { accent.soft_fg },
        );
    }
    let fins = app.press_inset(HoverZone::FlatToggle);
    draw_btn(
        &mut sc,
        fonts,
        win_w - 258 + fins,
        ny + 3 + fins,
        62 - fins * 2,
        24 - fins * 2,
        "Flat",
        app.hover == HoverZone::FlatToggle,
        app.flat_view,
        accent,
    );
    let filt_t = app.springs.get(KEY_FILTER_REVEAL).clamp(0.0, 1.0);
    if filt_t > 0.02 {
        let a = (filt_t * 50.0).round() as u8;
        sc.stroke_rounded_rect(win_w - 192, ny + 1, 184, 28, adwaita::RADIUS_SM + 1, accent.primary, a);
    }
    draw_icon_input(
        &mut sc,
        fonts,
        Rect::new(win_w - 190, ny + 3, 180, 24),
        &app.filter,
        "Filter entries...",
        Symbol::Search,
        app.filter_focused,
        accent,
    );

    // Table column header
    let hy = ny + NAV_H;
    sc.fill_rect(0, hy, win_w, HEADER_H, accent.bg_header, 255);
    sc.fill_rect(0, hy + HEADER_H - 1, win_w, 1, accent.border_hairline, 255);
    sc.draw_text_bold(fonts, "Entry Name", 16, hy + 17, 10.5, accent.text_secondary);
    sc.draw_text_bold(fonts, "Size", win_w - 220, hy + 17, 10.5, accent.text_secondary);
    sc.draw_text_bold(fonts, "Packed", win_w - 120, hy + 17, 10.5, accent.text_secondary);

    // Boxed-list table rows (1px hairline dividers, 9px selection & spring hover)
    let list_y = hy + HEADER_H;
    let vis = ArchiveApp::visible_rows(win_h);
    let hov_cur_t = app.springs.get(KEY_HOVER_CUR).clamp(0.0, 1.0);
    let hov_prev_t = app.springs.get(KEY_HOVER_PREV).clamp(0.0, 1.0);
    let sel_pop_t = app.springs.get_or(KEY_SEL_POP, 1.0).clamp(0.0, 1.0);
    if app.rows.is_empty() {
        let (sym, title, hint) = if app.archive_path.is_none() {
            (Symbol::Archive, "No Archive Open", "Open an archive file or create a new one from the toolbar")
        } else if !app.filter.trim().is_empty() {
            (Symbol::Search, "No Matching Entries", "Try a different filter keyword or press Escape to clear")
        } else {
            (Symbol::Folder, "Archive Is Empty", "Use Add Files to pack items into this archive")
        };
        let cx = win_w / 2;
        let cy = list_y + ((win_h - STATUS_H - list_y) / 2).min(160);
        draw_icon_badge(
            &mut sc,
            Rect::new(cx - 24, cy - 50, 48, 48),
            sym,
            false,
            accent.surface_elevated,
            accent.text_muted,
            24,
        );
        let tw = sc.measure_text_bold(fonts, title, 15.0);
        sc.draw_text_bold(fonts, title, cx - tw / 2, cy + 20, 15.0, accent.text_primary);
        let sub = sc.truncate_text(fonts, hint, 12.0, (win_w - 48).max(40));
        let sw = sc.measure_text(fonts, &sub, 12.0);
        sc.draw_text(fonts, &sub, cx - sw / 2, cy + 40, 12.0, accent.text_secondary);
    }
    for r in 0..vis {
        let Some(row) = app.rows.get(app.scroll + r) else { break };
        let ridx = app.scroll + r;
        let ry = list_y + (r as i32) * ROW_H;
        let sel = app.selected.contains(&ridx);
        let row_hov_t = if app.hover_cur_row == Some(ridx) {
            hov_cur_t
        } else if app.hover_prev_row == Some(ridx) {
            hov_prev_t
        } else {
            0.0
        };
        if sel {
            let sel_bg = state_layer(accent.bg_base, accent.soft_bg, (sel_pop_t * 100.0).round() as u32);
            let brd_a = (sel_pop_t * 155.0).round() as u8;
            sc.fill_rounded_rect(8, ry + 2, win_w - 24, ROW_H - 4, adwaita::RADIUS_SM, sel_bg, 255);
            sc.stroke_rounded_rect(8, ry + 2, win_w - 24, ROW_H - 4, adwaita::RADIUS_SM, accent.primary, brd_a);
        } else if row_hov_t > 0.01 {
            let hbg = state_layer(accent.bg_base, accent.surface_active, (row_hov_t * 75.0).round() as u32);
            sc.fill_rounded_rect(8, ry + 2, win_w - 24, ROW_H - 4, adwaita::RADIUS_SM, hbg, 255);
        }
        sc.fill_rect(10, ry + ROW_H - 1, (win_w - 26).max(1), 1, accent.border_hairline, 110);

        let (bcol, bfg) = if row.is_dir {
            (
                accent.soft_bg,
                if accent.is_light() { accent.text_primary } else { accent.soft_fg },
            )
        } else {
            (accent.surface_elevated, accent.text_secondary)
        };
        sc.fill_rounded_rect(14, ry + 6, 22, 16, adwaita::RADIUS_XS, bcol, 255);
        draw_symbol_state(
            &mut sc,
            if row.is_up { Symbol::Up } else if row.is_dir { Symbol::Folder } else { Symbol::File },
            sel,
            25,
            ry + 14,
            12,
            bfg,
        );

        let label = if row.encrypted {
            format!("{} [Encrypted]", row.display_name)
        } else {
            row.display_name.clone()
        };
        let dn = sc.truncate_text_w(fonts, &label, 11.5, (win_w - 280).max(0), row.is_dir);
        let name_fg = if sel {
            if accent.is_light() { accent.text_primary } else { accent.soft_fg }
        } else {
            accent.text_primary
        };
        sc.draw_text_w(fonts, &dn, 44, ry + 18, 11.5, name_fg, row.is_dir);
        if !row.is_dir {
            sc.draw_text(fonts, &fmt_bytes(row.size), win_w - 220, ry + 18, 10.5, accent.text_secondary);
            sc.draw_text(fonts, &fmt_bytes(row.compressed), win_w - 120, ry + 18, 10.5, accent.text_secondary);
        } else {
            sc.draw_text(fonts, "Folder", win_w - 220, ry + 18, 10.5, accent.text_secondary);
        }
    }

    draw_vscrollbar(
        &mut sc,
        win_w - 9,
        list_y + 2,
        (vis as i32) * ROW_H - 4,
        app.rows.len() as i32,
        vis as i32,
        app.scroll as i32,
        accent,
    );

    if let Some((ref label, frac)) = app.busy {
        let py = win_h - STATUS_H - 26;
        sc.fill_rect(0, py, win_w, 26, accent.bg_sidebar, 255);
        sc.fill_rect(0, py, win_w, 1, accent.border_hairline, 255);
        draw_spinner(&mut sc, 20, py + 13, 6.5, app.spinner_phase, accent);
        draw_progress_bar(&mut sc, 36, py + 13, (win_w - 252).max(60), frac.clamp(0.05, 1.0), accent);
        let txt = sc.truncate_text(fonts, label, 10.5, 196);
        sc.draw_text(fonts, &txt, win_w - 204, py + 17, 10.5, accent.text_secondary);
    }

    let left = app
        .status_msg
        .as_deref()
        .unwrap_or("Ready — Double-click file to preview or right-click to extract");
    let right = format!(
        "7z: {}  ·  RAR: {}  ·  tar: {}",
        if app.caps.has_7z { "OK" } else { "—" },
        if app.caps.has_unrar { "OK" } else { "—" },
        if app.caps.has_tar || app.caps.has_bsdtar { "OK" } else { "—" }
    );
    draw_status_bar(&mut sc, fonts, win_w, win_h, STATUS_H, left, &right, accent);

    let mdy = app.menu_dy();
    if let Some(ref mut menu) = app.ctx_menu {
        let orig_y = menu.y;
        menu.y = orig_y + mdy;
        menu.draw(&mut sc, fonts, accent);
        menu.y = orig_y;
    }
    if let Some((ref dlg, _)) = app.dialog {
        dlg.draw(&mut sc, fonts, win_w, win_h, accent);
    }
    if let Some(ref cm) = app.create_modal {
        let dy = app.modal_dy();
        let base_bounds = Rect::centered((win_w, win_h), CREATE_MODAL_SIZE);
        let bounds = Rect::new(base_bounds.x, base_bounds.y + dy, base_bounds.width, base_bounds.height);
        draw_modal_surface(&mut sc, (win_w, win_h), bounds, accent);
        let Rect { x: bx, y: by, width: bw, height: bh } = bounds;
        sc.draw_text_bold(fonts, "Create Archive", bx + 18, by + 32, 14.5, accent.text_primary);
        sc.draw_text(
            fonts,
            &format!("Packing {} item(s)", cm.sources.len()),
            bx + 18,
            by + 50,
            11.0,
            accent.text_secondary,
        );
        draw_input(&mut sc, fonts, bx + 18, by + 58, bw - 36, 32, &cm.name, "Archive name...", true, accent);
        let fi = app.press_inset(HoverZone::CreateFmtBtn);
        draw_btn(&mut sc, fonts, bx + 18 + fi, by + 102 + fi, 162 - fi * 2, 30 - fi * 2, cm.format.label(), app.hover == HoverZone::CreateFmtBtn, false, accent);
        let dir_lbl = sc.truncate_text(fonts, &format!("Folder: {}", cm.dest_dir.display()), 11.0, bw - 220);
        let di = app.press_inset(HoverZone::CreateDirBtn);
        draw_btn(&mut sc, fonts, bx + 190 + di, by + 102 + di, bw - 208 - di * 2, 30 - di * 2, &dir_lbl, app.hover == HoverZone::CreateDirBtn, false, accent);
        let y0 = by + bh - 46;
        let ci = app.press_inset(HoverZone::ModalCancel);
        let oi = app.press_inset(HoverZone::ModalOk);
        draw_btn(&mut sc, fonts, bx + bw - 184 + ci, y0 + ci, 78 - ci * 2, 30 - ci * 2, "Cancel", app.hover == HoverZone::ModalCancel, false, accent);
        draw_primary_btn(&mut sc, fonts, bx + bw - 96 + oi, y0 + oi, 80 - oi * 2, 30 - oi * 2, "Create", app.hover == HoverZone::ModalOk, accent);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() >= 2 && (args[0] == "--extract-here" || args[0] == "--extract-to-subfolder") {
        let arc = PathBuf::from(&args[1]);
        let parent = arc.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
        let dest = if args[0] == "--extract-to-subfolder" {
            parent.join(archive_stem(&arc))
        } else {
            parent
        };
        match extract_archive(&arc, &dest, None, &mut |_, _, _| {}) {
            Ok(n) => {
                send_toast(
                    "RustX Archive",
                    "rustx-archive",
                    "Extracted Archive",
                    &format!("{} item(s) -> {}", n, dest.display()),
                    3200,
                );
                return;
            }
            Err(e) => {
                eprintln!("{}", e);
                send_toast("RustX Archive", "rustx-archive", "Extraction Failed", &e, 4500);
                std::process::exit(1);
            }
        }
    }

    let mut initial_archive: Option<PathBuf> = None;
    let mut compress_sources: Vec<PathBuf> = Vec::new();
    if args.first().map(|s| s.as_str()) == Some("--compress") {
        compress_sources = args.iter().skip(1).map(PathBuf::from).collect();
    } else if let Some(first) = args.first() {
        let p = PathBuf::from(first);
        if p.is_file() {
            initial_archive = Some(p);
        }
    }

    let mut win = match AppWindow::new("RustX Archive", "rustx-archive", 880, 580) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };
    let mut canvas = win.init_canvas();
    let mut fonts = FontCache::new();
    let pipe = SelfPipe::new().expect("SelfPipe init failed");
    let (tx, rx) = mpsc::channel::<WorkerMsg>();

    let create_modal = if !compress_sources.is_empty() {
        let first = &compress_sources[0];
        let dest_dir = first
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        let stem = first
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("archive");
        let name = format!("{}.zip", stem);
        Some(CreateModal {
            sources: compress_sources,
            dest_dir,
            name,
            format: CreateFormat::Zip,
        })
    } else {
        None
    };

    let mut springs = SpringPool::new();
    springs.snap(KEY_BANNER_REVEAL, 1.0);
    springs.snap(KEY_FILTER_REVEAL, 0.0);
    springs.snap(KEY_BTN_PRESS, 0.0);
    springs.snap(KEY_MENU_POP, 1.0);
    springs.snap(KEY_HOVER_CUR, 0.0);
    springs.snap(KEY_HOVER_PREV, 0.0);
    springs.snap(KEY_SEL_POP, 1.0);
    if create_modal.is_some() {
        springs.snap(KEY_MENU_POP, 0.0);
        springs.set_target(KEY_MENU_POP, 1.0, SNAPPY);
    }

    let mut app = ArchiveApp {
        archive_path: None,
        stats: None,
        entries: Vec::new(),
        inner_dir: String::new(),
        flat_view: false,
        filter: String::new(),
        filter_focused: false,
        rows: Vec::new(),
        selected: HashSet::new(),
        scroll: 0,
        busy: initial_archive.as_ref().map(|_| ("Loading archive...".to_string(), 0.2)),
        status_msg: None,
        caps: detect_backends(),
        hover: HoverZone::None,
        pressed: HoverZone::None,
        last_pressed: HoverZone::None,
        hover_cur_row: None,
        hover_prev_row: None,
        ctx_menu: None,
        dialog: None,
        create_modal,
        last_click: None,
        springs,
        spinner_phase: 0.0,
        spinner_last: None,
    };

    if let Some(p) = initial_archive {
        win.set_title(&format!(
            "{} — RustX Archive",
            p.file_name().and_then(|s| s.to_str()).unwrap_or("Archive")
        ));
        spawn_load_archive(p, tx.clone(), pipe.clone());
    }

    let mut frame = AppFrame::default();
    let mut previews = Vec::new();
    let mut closing = false;

    loop {
        let mut x11_broken = false;
        let mut should_exit = false;
        loop {
            let ev = match win.poll_event() {
                Ok(v) => v,
                Err(_) => {
                    x11_broken = true;
                    break;
                }
            };
            let Some(event) = ev else { break };
            match frame.handle_event(&mut win, &mut canvas, &event) {
                WindowEvent::CloseRequested if app.busy.is_some() => {
                    closing = true;
                    continue;
                }
                WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                    should_exit = true;
                    break;
                }
                WindowEvent::SettingsChanged => {
                    app.springs.set_reduced_motion(load_reduced_motion());
                    frame.invalidate();
                    continue;
                }
                WindowEvent::Unhandled => {}
                _ => continue,
            }
            if app.busy.is_some() {
                match event {
                    Event::ButtonRelease(e) if e.detail == 1 => {
                        if app.pressed != HoverZone::None {
                            app.pressed = HoverZone::None;
                            app.springs.set_target(KEY_BTN_PRESS, 0.0, PRESS);
                            frame.invalidate();
                        }
                    }
                    Event::LeaveNotify(_) => {
                        if app.pressed != HoverZone::None {
                            app.pressed = HoverZone::None;
                            app.springs.set_target(KEY_BTN_PRESS, 0.0, PRESS);
                            frame.invalidate();
                        }
                        if app.hover != HoverZone::None {
                            app.set_hover_zone(HoverZone::None);
                            win.set_cursor(AppCursor::Default);
                            frame.invalidate();
                        }
                    }
                    _ => {}
                }
                continue;
            }
            match event {
                Event::LeaveNotify(_) => {
                    if app.pressed != HoverZone::None {
                        app.pressed = HoverZone::None;
                        app.springs.set_target(KEY_BTN_PRESS, 0.0, PRESS);
                        frame.invalidate();
                    }
                    if app.hover != HoverZone::None {
                        app.set_hover_zone(HoverZone::None);
                        win.set_cursor(AppCursor::Default);
                        frame.invalidate();
                    }
                }
                Event::MotionNotify(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);
                    if let Some((ref mut dlg, _)) = app.dialog {
                        if dlg.handle_motion(lx, ly, lw, lh) {
                            frame.invalidate();
                        }
                        continue;
                    }
                    let mdy = app.menu_dy();
                    if let Some(ref mut menu) = app.ctx_menu {
                        if menu.set_hover(lx, ly - mdy) {
                            frame.invalidate();
                        }
                        continue;
                    }
                    let nh = app.hit_test(lx, ly, lw, lh);
                    if nh != app.hover {
                        app.set_hover_zone(nh);
                        win.set_cursor(match nh {
                            HoverZone::SearchInput | HoverZone::CreateNameInput => AppCursor::Text,
                            HoverZone::None => AppCursor::Default,
                            _ => AppCursor::Pointer,
                        });
                        frame.invalidate();
                    }
                }
                Event::ButtonPress(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);
                    let ctrl = e.state.contains(KeyButMask::CONTROL);

                    if let Some((mut dlg, purpose)) = app.dialog.take() {
                        if e.detail == 4 || e.detail == 5 {
                            if dlg.handle_wheel(if e.detail == 4 { -1 } else { 1 }, lh) {
                                frame.invalidate();
                            }
                            app.dialog = Some((dlg, purpose));
                        } else if e.detail == 1 {
                            match dlg.handle_click(lx, ly, lw, lh) {
                                FileDialogOutcome::None => {
                                    app.dialog = Some((dlg, purpose));
                                }
                                FileDialogOutcome::Cancelled => {}
                                FileDialogOutcome::Confirmed(path) => app.confirm_dialog(purpose, path, tx.clone(), pipe.clone()),
                            }
                            frame.invalidate();
                        } else {
                            app.dialog = Some((dlg, purpose));
                        }
                        continue;
                    }

                    if e.detail == 4 || e.detail == 5 {
                        let vis = ArchiveApp::visible_rows(lh);
                        let max_s = app.rows.len().saturating_sub(vis);
                        let next = if e.detail == 4 {
                            app.scroll.saturating_sub(3)
                        } else {
                            (app.scroll + 3).min(max_s)
                        };
                        if next != app.scroll {
                            app.scroll = next;
                            frame.invalidate();
                        }
                        continue;
                    }

                    if let Some(menu) = app.ctx_menu.take() {
                        let mdy = app.menu_dy();
                        if let Some(act) = menu.hit(lx, ly - mdy) {
                            match act {
                                1 => {
                                    let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/tmp"));
                                    app.dialog = Some((
                                        FileDialog::open(FileDialogMode::PickDir, "Extract Selected To", &home, "", &[]),
                                        DialogPurpose::ExtractTo(true),
                                    ));
                                }
                                2 => {
                                    if let Some(&idx) = app.selected.iter().next() {
                                        app.preview(idx, tx.clone(), pipe.clone());
                                    }
                                }
                                _ => {}
                            }
                            frame.invalidate();
                            continue;
                        }
                        frame.invalidate();
                        if menu.contains(lx, ly - mdy) {
                            continue;
                        }
                    }

                    if e.detail == 3 && ly >= TOOLBAR_H + BANNER_H + NAV_H + HEADER_H {
                        if let HoverZone::Row(r) = app.hit_test(lx, ly, lw, lh) {
                            if !app.selected.contains(&r) {
                                app.selected.clear();
                                app.selected.insert(r);
                            }
                            let is_file = app.selected.len() == 1 && app.rows.get(r).is_some_and(|row| !row.is_dir);
                            app.ctx_menu = Some(ContextMenu::open(
                                vec![
                                    ("Extract Selected...".into(), 1, true),
                                    ("Preview File".into(), 2, is_file),
                                ],
                                lx,
                                ly,
                                lw,
                                lh,
                            ));
                            app.springs.snap(KEY_MENU_POP, 0.0);
                            app.springs.set_target(KEY_MENU_POP, 1.0, SNAPPY);
                            frame.invalidate();
                        }
                        continue;
                    }

                    if e.detail == 1 {
                        let hit = app.hit_test(lx, ly, lw, lh);
                        app.filter_focused = hit == HoverZone::SearchInput;
                        if matches!(
                            hit,
                            HoverZone::ToolBtn(_)
                                | HoverZone::InstallTools
                                | HoverZone::FlatToggle
                                | HoverZone::CreateFmtBtn
                                | HoverZone::CreateDirBtn
                                | HoverZone::ModalCancel
                                | HoverZone::ModalOk
                        ) {
                            app.trigger_press(hit);
                        } else {
                            app.pressed = HoverZone::None;
                            app.springs.snap(KEY_BTN_PRESS, 0.0);
                        }
                        match hit {
                            HoverZone::ModalCancel => {
                                app.create_modal = None;
                            }
                            HoverZone::CreateFmtBtn => {
                                if let Some(ref mut cm) = app.create_modal {
                                    let old_ext = format!(".{}", cm.format.ext());
                                    cm.format = cm.format.next();
                                    let base = cm.name.strip_suffix(&old_ext).unwrap_or(&cm.name).to_string();
                                    cm.name = format!("{}.{}", base, cm.format.ext());
                                }
                            }
                            HoverZone::CreateDirBtn => {
                                if let Some(ref cm) = app.create_modal {
                                    app.dialog = Some((
                                        FileDialog::open(FileDialogMode::PickDir, "Destination Folder", &cm.dest_dir, "", &[]),
                                        DialogPurpose::CreatePickDest,
                                    ));
                                }
                            }
                            HoverZone::ModalOk => app.create(tx.clone(), pipe.clone()),
                            HoverZone::ToolBtn(0) => {
                                let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/tmp"));
                                app.dialog = Some((
                                    FileDialog::open(FileDialogMode::OpenFile, "Open Archive", &home, "", &[]),
                                    DialogPurpose::OpenArchive,
                                ));
                            }
                            HoverZone::ToolBtn(1) => {
                                let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/tmp"));
                                app.dialog = Some((
                                    FileDialog::open(FileDialogMode::OpenFile, "Pick File to Compress", &home, "", &[]),
                                    DialogPurpose::NewArchive,
                                ));
                            }
                            HoverZone::ToolBtn(2) => {
                                if app.archive_path.is_some() {
                                    let start = app
                                        .archive_path
                                        .as_ref()
                                        .and_then(|p| p.parent())
                                        .map(|p| p.to_path_buf())
                                        .unwrap_or_else(|| PathBuf::from("/tmp"));
                                    app.dialog = Some((
                                        FileDialog::open(FileDialogMode::PickDir, "Extract All To", &start, "", &[]),
                                        DialogPurpose::ExtractTo(false),
                                    ));
                                }
                            }
                            HoverZone::ToolBtn(3) => {
                                if app.archive_path.is_some() && !app.selected.is_empty() {
                                    let start = app
                                        .archive_path
                                        .as_ref()
                                        .and_then(|p| p.parent())
                                        .map(|p| p.to_path_buf())
                                        .unwrap_or_else(|| PathBuf::from("/tmp"));
                                    app.dialog = Some((
                                        FileDialog::open(FileDialogMode::PickDir, "Extract Selected To", &start, "", &[]),
                                        DialogPurpose::ExtractTo(true),
                                    ));
                                }
                            }
                            HoverZone::ToolBtn(4) => {
                                if app.archive_path.is_some() {
                                    let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/tmp"));
                                    app.dialog = Some((
                                        FileDialog::open(FileDialogMode::OpenFile, "Add File to Archive", &home, "", &[]),
                                        DialogPurpose::AddFiles,
                                    ));
                                }
                            }
                            HoverZone::ToolBtn(5) => {
                                if let Some(arc) = app.archive_path.clone() {
                                    app.busy = Some(("Checking integrity...".into(), 0.1));
                                    let (sender, wake) = (tx.clone(), pipe.clone());
                                    std::thread::spawn(move || {
                                        let _ = sender.send(WorkerMsg::OpDone(test_archive(&arc)));
                                        wake.wake();
                                    });
                                }
                            }
                            HoverZone::InstallTools => {
                                app.busy = Some(("Installing 7zip & unrar...".into(), 0.4));
                                let tx2 = tx.clone();
                                let p2 = pipe.clone();
                                std::thread::spawn(move || {
                                    let res = spawn_pkg_install(
                                        &["7zip", "unrar-free"],
                                        &["7zip", "unrar"],
                                        &["p7zip", "unrar"],
                                        &["7zip", "unrar"],
                                    )
                                    .join()
                                    .unwrap_or_else(|_| Err("Installer panicked".into()));
                                    let _ = tx2.send(WorkerMsg::ToolsInstalled(res));
                                    p2.wake();
                                });
                            }
                            HoverZone::FlatToggle => {
                                app.flat_view = !app.flat_view;
                                app.rebuild_rows();
                            }
                            HoverZone::Row(r) => {
                                let now = std::time::Instant::now();
                                let dbl = app
                                    .last_click
                                    .map(|(pr, t)| pr == r && now.duration_since(t).as_millis() < 400)
                                    .unwrap_or(false);
                                app.last_click = Some((r, now));
                                if ctrl {
                                    if app.selected.contains(&r) {
                                        app.selected.remove(&r);
                                    } else {
                                        app.selected.insert(r);
                                        app.trigger_sel_pop();
                                    }
                                } else {
                                    app.selected.clear();
                                    app.selected.insert(r);
                                    app.trigger_sel_pop();
                                    if dbl {
                                        if let Some(row) = app.rows.get(r).cloned() {
                                            if row.is_up {
                                                if let Some((parent, _)) = app.inner_dir.rsplit_once('/') {
                                                    app.inner_dir = parent.to_string();
                                                } else {
                                                    app.inner_dir.clear();
                                                }
                                                app.rebuild_rows();
                                            } else if row.is_dir {
                                                app.inner_dir = row.full_path;
                                                app.rebuild_rows();
                                            } else {
                                                app.preview(r, tx.clone(), pipe.clone());
                                            }
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                        frame.invalidate();
                    }
                }
                Event::ButtonRelease(e) => {
                    if e.detail == 1 && app.pressed != HoverZone::None {
                        app.pressed = HoverZone::None;
                        app.springs.set_target(KEY_BTN_PRESS, 0.0, PRESS);
                        frame.invalidate();
                    }
                }
                Event::KeyPress(e) => {
                    let shift = e.state.contains(KeyButMask::SHIFT);
                    let (sym, ch) = win.keymap.keycode_to_key(e.detail, shift);
                    if let Some((ref mut dlg, purpose)) = app.dialog {
                        match dlg.handle_key(sym, ch) {
                            FileDialogOutcome::None => {}
                            FileDialogOutcome::Cancelled => app.dialog = None,
                            FileDialogOutcome::Confirmed(path) => {
                                app.dialog = None;
                                app.confirm_dialog(purpose, path, tx.clone(), pipe.clone());
                            }
                        }
                        frame.invalidate();
                        continue;
                    }
                    if let Some(ref mut cm) = app.create_modal {
                        if sym == KEY_ESCAPE {
                            app.create_modal = None;
                        } else if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                            app.create(tx.clone(), pipe.clone());
                        } else if sym == KEY_BACKSPACE {
                            cm.name.pop();
                        } else if let Some(c) = ch {
                            if !c.is_control() && c != '/' {
                                cm.name.push(c);
                            }
                        }
                        frame.invalidate();
                        continue;
                    }
                    if app.filter_focused {
                        if sym == KEY_ESCAPE {
                            app.filter.clear();
                            app.filter_focused = false;
                            app.rebuild_rows();
                        } else if sym == KEY_BACKSPACE {
                            app.filter.pop();
                            app.rebuild_rows();
                        } else if let Some(c) = ch {
                            if !c.is_control() {
                                app.filter.push(c);
                                app.rebuild_rows();
                            }
                        }
                        frame.invalidate();
                    }
                }
                _ => {}
            }
        }

        while let Ok(msg) = rx.try_recv() {
            match msg {
                WorkerMsg::Loaded(path, Ok((st, entries))) => {
                    win.set_title(&format!("{} — RustX Archive", path.file_name().unwrap_or_default().to_string_lossy()));
                    app.archive_path = Some(path);
                    app.inner_dir.clear();
                    app.filter.clear();
                    app.busy = None;
                    app.stats = Some(st);
                    app.entries = entries;
                    app.status_msg = None;
                    app.rebuild_rows();
                    app.springs.snap(KEY_BANNER_REVEAL, 0.0);
                    app.springs.set_target(KEY_BANNER_REVEAL, 1.0, SNAPPY);
                }
                WorkerMsg::Preview(Ok((dir, path))) => {
                    app.busy = None;
                    if !closing {
                        open_file_in_rustx(&path);
                        previews.push(dir);
                    }
                }
                WorkerMsg::Changed(Ok(path)) => {
                    app.busy = Some(("Reading archive...".into(), 0.2));
                    spawn_load_archive(path, tx.clone(), pipe.clone());
                }
                WorkerMsg::Loaded(_, Err(err)) | WorkerMsg::Changed(Err(err)) | WorkerMsg::Preview(Err(err)) => {
                    app.busy = None;
                    app.status_msg = Some(err);
                }
                WorkerMsg::Progress(done, total, name) => {
                    let frac = (done as f32 / total.max(1) as f32).clamp(0.05, 1.0);
                    app.busy = Some((name, frac));
                }
                WorkerMsg::OpDone(Ok(msg)) => {
                    app.busy = None;
                    app.status_msg = Some(msg);
                }
                WorkerMsg::OpDone(Err(err)) => {
                    app.busy = None;
                    app.status_msg = Some(err);
                }
                WorkerMsg::ToolsInstalled(res) => {
                    app.busy = None;
                    app.caps = detect_backends();
                    match res {
                        Ok(()) => app.status_msg = Some("7zip & unrar installed".into()),
                        Err(err) => app.status_msg = Some(err),
                    }
                }
            }
            frame.invalidate();
        }

        if x11_broken || should_exit || (closing && app.busy.is_none()) {
            break;
        }
        let filter_target = if app.filter_focused || !app.filter.is_empty() { 1.0 } else { 0.0 };
        app.springs.set_target(KEY_FILTER_REVEAL, filter_target, SNAPPY);
        let was_anim = app.springs.any_active();
        let still_anim = app.springs.tick();
        let busy_anim = app.busy.is_some() && !app.springs.reduced_motion;
        if busy_anim {
            let now = Instant::now();
            let dt = match app.spinner_last {
                Some(prev) => now.duration_since(prev).as_secs_f32().min(MAX_DT_SECS),
                None => 0.016,
            };
            app.spinner_last = Some(now);
            app.spinner_phase = (app.spinner_phase + dt * 5.2) % std::f32::consts::TAU;
        } else {
            app.spinner_last = None;
        }
        let anim_active = was_anim || still_anim;
        if anim_active || busy_anim {
            frame.invalidate();
        }
        frame.present(&win, &mut canvas, |canvas| {
            let (lw, lh) = win.logical_size(canvas);
            draw_app(canvas, &mut fonts, &mut app, lw, lh, win.win_scale, win.accent);
        });
        let timeout = next_poll_timeout_ms(app.springs.any_active() || busy_anim, -1);
        if win.wait_for_work(Some(&pipe), timeout).is_none() {
            break;
        }
    }
}
