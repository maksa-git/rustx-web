mod fsops;

use fsops::{
    copy_recursive, delete_recursive, discover_mounts, disk_usage, format_mode, format_rel_age,
    move_item, scan_dir, unique_copy_name, FileItem, SortKey,
};
use rustx_common::app::{
    draw_btn, draw_danger_btn, draw_input, draw_primary_btn, draw_status_bar, draw_vscrollbar,
    draw_toolbar_tooltip, fmt_bytes, wait_x11_or_pipe, AppCursor, AppWindow, ContextMenu, SelfPipe, KEY_BACKSPACE,
    KEY_DELETE, KEY_ESCAPE, KEY_KP_ENTER, KEY_RETURN,
};
use rustx_common::gfx::{union_expose_rect, Canvas, FontCache, ScaledCanvas};
use rustx_common::icons::{draw_symbol, Symbol};
use rustx_common::notify::{send_toast, write_custom_wallpaper_setting};
use rustx_common::theme::{m3e, AccentPalette};
use rustx_common::trash::{
    trash_count, trash_delete_permanent, trash_empty, trash_list, trash_move, trash_restore,
    TrashEntry,
};
use rustx_media::classify::{launch_app_with_args, open_file_in_rustx, resolve_rustx_bin, FileKind};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{SystemTime, UNIX_EPOCH};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

const SIDEBAR_W: i32 = 220;
const NAV: [(Symbol, &str); 4] = [
    (Symbol::Back, "Back"), (Symbol::Forward, "Forward"),
    (Symbol::Up, "Up one folder"), (Symbol::Refresh, "Refresh"),
];
const TOOL_WIDTHS: [i32; 4] = [64, 54, 32, 72];

fn nav_x(index: usize) -> i32 {
    10 + index as i32 * 34
}

fn filter_rect(win_w: i32) -> (i32, i32) {
    let x = nav_x(NAV.len()) + 8;
    (x, (win_w - x - 258).clamp(90, 240))
}
const TOOLBAR_H: i32 = 42;
const PATHBAR_H: i32 = 34;
const HEADER_H: i32 = 26;
const ROW_H: i32 = 30;
const STATUS_H: i32 = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PromptKind {
    NewFolder,
    NewFile,
    Rename,
}

#[derive(Clone)]
enum ConfirmAction {
    DeletePaths(Vec<PathBuf>),
    DeleteTrash(Vec<TrashEntry>),
    EmptyTrash,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverZone {
    None,
    Place(usize),
    TrashPlace,
    NavBtn(usize),
    ToolBtn(usize),
    PathSeg(usize),
    PathBarInput,
    FilterInput,
    ColHead(usize),
    Row(usize),
    ModalCancel,
    ModalOk,
}

enum WorkerDone {
    Reload(String),
    Error(String),
}

struct ClipOp {
    cut: bool,
    paths: Vec<PathBuf>,
}

struct FilesApp {
    cur_dir: PathBuf,
    in_trash: bool,
    trash_entries: Vec<TrashEntry>,
    trash_items_count: usize,
    history_back: Vec<PathBuf>,
    history_fwd: Vec<PathBuf>,
    places: Vec<(String, PathBuf)>,
    items: Vec<FileItem>,
    filtered_indices: Vec<usize>,
    selected: HashSet<usize>,
    anchor_row: Option<usize>,
    filter: String,
    filter_focused: bool,
    path_edit: Option<String>,
    show_hidden: bool,
    sort_key: SortKey,
    sort_asc: bool,
    scroll: usize,
    disk_free: Option<(u64, u64)>,
    clip: Option<ClipOp>,
    status_msg: Option<String>,
    hover: HoverZone,
    ctx_menu: Option<ContextMenu>,
    prompt: Option<(PromptKind, String, Option<PathBuf>)>,
    confirm_modal: Option<ConfirmAction>,
    props_item: Option<FileItem>,
    last_click: Option<(usize, std::time::Instant)>,
}

impl FilesApp {
    fn build_places() -> Vec<(String, PathBuf)> {
        let home = std::env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/tmp"));
        let mut out: Vec<(String, PathBuf)> = [
            ("Home", home.clone()),
            ("Desktop", home.join("Desktop")),
            ("Documents", home.join("Documents")),
            ("Downloads", home.join("Downloads")),
            ("Pictures", home.join("Pictures")),
            ("Music", home.join("Music")),
            ("Videos", home.join("Videos")),
        ]
        .into_iter()
        .filter(|(_, p)| p.is_dir())
        .map(|(l, p)| (l.to_string(), p))
        .collect();
        for (lbl, mp) in discover_mounts() {
            if !out.iter().any(|(_, p)| p == &mp) {
                out.push((lbl, mp));
            }
        }
        if !out.iter().any(|(_, p)| p == Path::new("/")) {
            out.push(("Root /".to_string(), PathBuf::from("/")));
        }
        out
    }

    fn reload(&mut self) {
        self.places = Self::build_places();
        self.trash_items_count = trash_count();
        self.disk_free = disk_usage(&self.cur_dir);
        if self.in_trash {
            let mut entries = trash_list();
            entries.sort_by(|a, b| {
                let dir_ord = b.is_dir.cmp(&a.is_dir);
                if dir_ord != std::cmp::Ordering::Equal {
                    return dir_ord;
                }
                let ord = match self.sort_key {
                    SortKey::Name => a.trash_name.to_lowercase().cmp(&b.trash_name.to_lowercase()),
                    SortKey::Size => a
                        .size
                        .cmp(&b.size)
                        .then_with(|| a.trash_name.to_lowercase().cmp(&b.trash_name.to_lowercase())),
                    SortKey::Modified => a
                        .deleted_at
                        .cmp(&b.deleted_at)
                        .then_with(|| a.trash_name.to_lowercase().cmp(&b.trash_name.to_lowercase())),
                    SortKey::Type => a
                        .orig_path
                        .cmp(&b.orig_path)
                        .then_with(|| a.trash_name.to_lowercase().cmp(&b.trash_name.to_lowercase())),
                };
                if self.sort_asc {
                    ord
                } else {
                    ord.reverse()
                }
            });
            self.items = entries
                .iter()
                .map(|e| FileItem {
                    name: e.trash_name.clone(),
                    path: e.file_path.clone(),
                    kind: if e.is_dir {
                        FileKind::Directory
                    } else {
                        rustx_media::classify::classify_path(&e.orig_path)
                    },
                    is_dir: e.is_dir,
                    size: e.size,
                    modified_secs: 0,
                    is_hidden: e.trash_name.starts_with('.'),
                    mode: 0o644,
                })
                .collect();
            self.trash_entries = entries;
            self.trash_items_count = self.trash_entries.len();
            self.rebuild_filter();
            return;
        }
        self.trash_entries.clear();
        match scan_dir(&self.cur_dir, self.show_hidden, self.sort_key, self.sort_asc) {
            Ok(list) => {
                self.items = list;
                self.rebuild_filter();
            }
            Err(e) => {
                self.items.clear();
                self.filtered_indices.clear();
                self.status_msg = Some(e);
            }
        }
    }

    fn navigate_to_trash(&mut self) {
        self.in_trash = true;
        self.path_edit = None;
        self.filter.clear();
        self.reload();
    }

    fn selected_trash_entries(&self) -> Vec<TrashEntry> {
        let mut idxs: Vec<usize> = self.selected.iter().copied().collect();
        idxs.sort_unstable();
        idxs.into_iter()
            .filter_map(|row| {
                self.filtered_indices
                    .get(row)
                    .and_then(|&i| self.trash_entries.get(i))
                    .cloned()
            })
            .collect()
    }

    fn move_paths_to_trash(&mut self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        let mut moved = 0usize;
        let mut last_err = None;
        for p in paths {
            match trash_move(p) {
                Ok(_) => moved += 1,
                Err(e) => last_err = Some(e),
            }
        }
        self.reload();
        if let Some(err) = last_err {
            self.status_msg = Some(err);
        } else if moved > 0 {
            self.status_msg = Some(format!(
                "Moved {} item{} to Trash",
                moved,
                if moved == 1 { "" } else { "s" }
            ));
        }
    }

    fn restore_trash_entries(&mut self, entries: &[TrashEntry]) {
        if entries.is_empty() {
            return;
        }
        let mut restored = 0usize;
        let mut last_err = None;
        for e in entries {
            match trash_restore(e) {
                Ok(_) => restored += 1,
                Err(err) => last_err = Some(err),
            }
        }
        self.reload();
        if let Some(err) = last_err {
            self.status_msg = Some(err);
        } else if restored > 0 {
            self.status_msg = Some(format!(
                "Restored {} item{}",
                restored,
                if restored == 1 { "" } else { "s" }
            ));
        }
    }

    fn rebuild_filter(&mut self) {
        let q = self.filter.trim().to_lowercase();
        self.filtered_indices = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, it)| q.is_empty() || it.name.to_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect();
        self.selected.clear();
        self.anchor_row = None;
        self.scroll = 0;
    }

    fn navigate_to(&mut self, dir: PathBuf, record_history: bool) {
        if !dir.is_dir() {
            self.status_msg = Some(format!("Not a folder: {}", dir.display()));
            return;
        }
        if record_history && !self.in_trash && dir != self.cur_dir {
            self.history_back.push(self.cur_dir.clone());
            self.history_fwd.clear();
        }
        self.in_trash = false;
        self.cur_dir = dir;
        self.path_edit = None;
        self.filter.clear();
        self.reload();
    }

    fn breadcrumbs(&self) -> Vec<(String, PathBuf)> {
        let mut out = Vec::new();
        let mut cur = PathBuf::new();
        for comp in self.cur_dir.components() {
            cur.push(comp);
            let lbl = match comp {
                std::path::Component::RootDir => "/".to_string(),
                _ => comp.as_os_str().to_string_lossy().into_owned(),
            };
            out.push((lbl, cur.clone()));
        }
        if out.is_empty() {
            out.push(("/".to_string(), PathBuf::from("/")));
        }
        out
    }

    fn selected_items(&self) -> Vec<&FileItem> {
        let mut idxs: Vec<usize> = self.selected.iter().copied().collect();
        idxs.sort_unstable();
        idxs.into_iter()
            .filter_map(|row| self.filtered_indices.get(row).and_then(|&i| self.items.get(i)))
            .collect()
    }

    fn visible_rows(win_h: i32) -> usize {
        ((win_h - TOOLBAR_H - PATHBAR_H - HEADER_H - STATUS_H) / ROW_H).max(4) as usize
    }

    fn max_visible_places(win_h: i32) -> usize {
        (((win_h - TOOLBAR_H - PATHBAR_H - STATUS_H - 92) / 30).max(1)) as usize
    }

    fn hit_test(&self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> HoverZone {
        if self.prompt.is_some() || self.confirm_modal.is_some() || self.props_item.is_some() {
            let bw = if self.props_item.is_some() { 420 } else { 380 };
            let bh = if self.props_item.is_some() { 264 } else { 160 };
            let bx = (win_w - bw) / 2;
            let by = (win_h - bh) / 2;
            let y0 = by + bh - 46;
            if ly >= y0 && ly <= y0 + 30 {
                if lx >= bx + bw - 96 && lx <= bx + bw - 16 {
                    return HoverZone::ModalOk;
                }
                if self.props_item.is_none() && lx >= bx + bw - 184 && lx <= bx + bw - 106 {
                    return HoverZone::ModalCancel;
                }
            }
            return HoverZone::None;
        }

        if ly < TOOLBAR_H {
            for i in 0..NAV.len() {
                let x = nav_x(i);
                if (x..x + 32).contains(&lx) && (8..34).contains(&ly) {
                    return HoverZone::NavBtn(i);
                }
            }
            let (filter_x, filter_w) = filter_rect(win_w);
            if lx >= filter_x && lx <= filter_x + filter_w && ly >= 8 && ly <= 34 {
                return HoverZone::FilterInput;
            }
            let mut tx = win_w - 246;
            for (i, w) in TOOL_WIDTHS.into_iter().enumerate() {
                if (tx..tx + w).contains(&lx) && (8..34).contains(&ly) {
                    return HoverZone::ToolBtn(i);
                }
                tx += w + if i == 2 { 2 } else { 5 };
            }
            return HoverZone::None;
        }

        if ly < TOOLBAR_H + PATHBAR_H {
            if !self.in_trash {
                if self.path_edit.is_none() {
                    let mut px = SIDEBAR_W + 10;
                    for (i, (lbl, _)) in self.breadcrumbs().iter().enumerate() {
                        let bw = (lbl.len() as i32 * 7 + 16).clamp(24, 150);
                        if lx >= px && lx <= px + bw && ly >= TOOLBAR_H + 5 && ly <= TOOLBAR_H + 29 {
                            return HoverZone::PathSeg(i);
                        }
                        px += bw + 10;
                    }
                }
                if lx >= SIDEBAR_W + 6 {
                    return HoverZone::PathBarInput;
                }
            }
            return HoverZone::None;
        }

        if lx < SIDEBAR_W {
            let base_y = TOOLBAR_H + PATHBAR_H + 10;
            let vis_places = self.places.len().min(Self::max_visible_places(win_h));
            if ly >= base_y {
                let idx = ((ly - base_y) / 30) as usize;
                if idx < vis_places {
                    return HoverZone::Place(idx);
                }
                if idx == vis_places {
                    return HoverZone::TrashPlace;
                }
            }
            return HoverZone::None;
        }

        let hy = TOOLBAR_H + PATHBAR_H;
        if ly >= hy && ly < hy + HEADER_H {
            let col_w = win_w - SIDEBAR_W;
            let rel_x = lx - SIDEBAR_W;
            if rel_x < col_w - 240 {
                return HoverZone::ColHead(0);
            } else if rel_x < col_w - 150 {
                return HoverZone::ColHead(1);
            } else if rel_x < col_w - 78 {
                return HoverZone::ColHead(2);
            } else {
                return HoverZone::ColHead(3);
            }
        }

        let list_y = hy + HEADER_H;
        let vis = Self::visible_rows(win_h);
        if ly >= list_y && ly < win_h - STATUS_H {
            let row = ((ly - list_y) / ROW_H) as usize;
            if row < vis && self.scroll + row < self.filtered_indices.len() {
                return HoverZone::Row(self.scroll + row);
            }
        }
        HoverZone::None
    }
}

fn kind_badge_color(kind: FileKind, accent: AccentPalette) -> (u32, u32, &'static str) {
    match kind {
        FileKind::Directory => (accent.soft_bg, accent.soft_fg, "DIR"),
        FileKind::Text => (accent.secondary_bg, accent.secondary_fg, "TXT"),
        FileKind::Document => (accent.secondary_bg, accent.secondary_fg, "DOC"),
        FileKind::Image => (accent.tertiary_bg, accent.tertiary_fg, "IMG"),
        FileKind::Video => (accent.tertiary_bg, accent.tertiary_fg, "VID"),
        FileKind::Audio => (accent.tertiary_bg, accent.tertiary_fg, "AUD"),
        FileKind::Archive => (accent.secondary_bg, accent.secondary_fg, "ARC"),
        FileKind::Executable => (accent.danger_bg, accent.danger_fg, "BIN"),
        FileKind::Other => (accent.surface_active, accent.text_secondary, "DAT"),
    }
}

fn draw_app(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    app: &FilesApp,
    win_w: i32,
    win_h: i32,
    scale: f32,
    accent: AccentPalette,
) {
    canvas.clear(accent.bg_base);
    let mut sc = ScaledCanvas::new(canvas, scale);

    // Top Toolbar
    sc.fill_rect(0, 0, win_w, TOOLBAR_H, accent.bg_header, 255);
    sc.fill_rect(0, TOOLBAR_H - 1, win_w, 1, accent.border_hairline, 255);
    for (i, &(icon, _)) in NAV.iter().enumerate() {
        let x = nav_x(i);
        let left = if i == 0 { 13 } else { 4 };
        let right = if i + 1 == NAV.len() { 13 } else { 4 };
        let bg = if app.hover == HoverZone::NavBtn(i) { accent.surface_active } else { accent.secondary_bg };
        sc.fill_rounded_rect_corners(x, 8, 32, 26, left, right, right, left, bg, 255);
        draw_symbol(&mut sc, icon, x + 16, 21, 16, accent.secondary_fg);
    }

    let (filter_x, filter_w) = filter_rect(win_w);
    sc.fill_rounded_rect(filter_x, 8, filter_w, 26, 13, accent.input_bg, 255);
    if app.filter_focused {
        sc.stroke_rounded_rect(filter_x, 8, filter_w, 26, 13, accent.primary, 220);
    }
    draw_symbol(&mut sc, Symbol::Search, filter_x + 15, 21, 15, accent.text_secondary);
    let (query, query_color) = if app.filter.is_empty() && !app.filter_focused {
        ("Search files…".into(), accent.text_muted)
    } else {
        (format!("{}{}", app.filter, if app.filter_focused { "|" } else { "" }), accent.text_primary)
    };
    let query = sc.truncate_text(fonts, &query, 11.5, filter_w - 39);
    sc.draw_text(fonts, &query, filter_x + 28, 25, 11.5, query_color);

    let mut tx = win_w - 246;
    let sort_lbl = format!("{}{}", app.sort_key.label(), if app.sort_asc { "↑" } else { "↓" });
    let tool_defs = if app.in_trash {
        [
            ("Restore", !app.selected.is_empty()),
            ("Delete", false),
            ("Empty", !app.trash_entries.is_empty()),
            (sort_lbl.as_str(), false),
        ]
    } else {
        [
            ("+ Folder", false),
            ("+ File", false),
            ("Hidden", app.show_hidden),
            (sort_lbl.as_str(), false),
        ]
    };
    for (i, ((lbl, act), w)) in tool_defs.into_iter().zip(TOOL_WIDTHS).enumerate() {
        let hot = app.hover == HoverZone::ToolBtn(i);
        if i < 2 {
            draw_btn(&mut sc, fonts, tx, 8, w, 26, lbl, hot, act, accent);
        } else {
            let (bg, fg) = if act {
                (if hot { accent.hover } else { accent.primary }, accent.on_primary)
            } else {
                (if hot { accent.surface_active } else { accent.secondary_bg }, accent.secondary_fg)
            };
            let (l, r) = if i == 2 { (13, 4) } else { (4, 13) };
            sc.fill_rounded_rect_corners(tx, 8, w, 26, l, r, r, l, bg, 255);
            if i == 2 {
                let icon = if app.in_trash { Symbol::Delete } else if app.show_hidden { Symbol::Eye } else { Symbol::EyeOff };
                draw_symbol(&mut sc, icon, tx + w / 2, 21, 16, fg);
            } else {
                draw_symbol(&mut sc, Symbol::Sort, tx + 13, 21, 14, fg);
                sc.draw_text(fonts, lbl, tx + 23, 25, 10.5, fg);
            }
        }
        tx += w + if i == 2 { 2 } else { 5 };
    }

    // Sidebar (M3 Navigation Drawer pills)
    let body_y = TOOLBAR_H;
    let body_h = (win_h - TOOLBAR_H - STATUS_H).max(40);
    sc.fill_rect(0, body_y, SIDEBAR_W, body_h, accent.bg_sidebar, 255);

    let vis_places = app.places.len().min(FilesApp::max_visible_places(win_h));
    for (i, (lbl, path)) in app.places.iter().take(vis_places).enumerate() {
        let py = body_y + PATHBAR_H + 10 + (i as i32) * 30;
        let act = !app.in_trash && app.cur_dir == *path;
        let hov = app.hover == HoverZone::Place(i);
        if act {
            sc.fill_rounded_rect(10, py, SIDEBAR_W - 20, 26, 13, accent.secondary_bg, 255);
        } else if hov {
            sc.fill_rounded_rect(10, py, SIDEBAR_W - 20, 26, 13, accent.surface_elevated, 255);
        }
        let disp = sc.truncate_text(fonts, lbl, 11.5, SIDEBAR_W - 36);
        sc.draw_text_w(
            fonts,
            &disp,
            20,
            py + 17,
            11.5,
            if act { accent.secondary_fg } else { accent.text_primary },
            act,
        );
    }

    // Trash sidebar item right below visible Places
    {
        let ty = body_y + PATHBAR_H + 10 + (vis_places as i32) * 30;
        let act = app.in_trash;
        let hov = app.hover == HoverZone::TrashPlace;
        if act {
            sc.fill_rounded_rect(10, ty, SIDEBAR_W - 20, 26, 13, accent.secondary_bg, 255);
        } else if hov {
            sc.fill_rounded_rect(10, ty, SIDEBAR_W - 20, 26, 13, accent.surface_elevated, 255);
        }
        let t_lbl = if app.trash_items_count > 0 {
            format!("Trash ({})", app.trash_items_count)
        } else {
            "Trash".to_string()
        };
        sc.draw_text_w(
            fonts,
            &t_lbl,
            20,
            ty + 17,
            11.5,
            if act { accent.secondary_fg } else { accent.text_primary },
            act,
        );
    }

    if let Some((avail, total)) = app.disk_free {
        let dy = win_h - STATUS_H - 44;
        sc.fill_rounded_rect(10, dy, SIDEBAR_W - 20, 36, 14, accent.surface, 255);
        sc.stroke_rounded_rect(10, dy, SIDEBAR_W - 20, 36, 14, accent.border_hairline, 200);
        let used = total.saturating_sub(avail);
        let frac = if total > 0 { (used as f32 / total as f32).clamp(0.0, 1.0) } else { 0.0 };
        sc.draw_text(fonts, &format!("{} free", fmt_bytes(avail)), 18, dy + 15, 10.5, accent.text_secondary);
        sc.fill_rounded_rect(18, dy + 22, SIDEBAR_W - 36, 6, 3, accent.bg_deep, 255);
        let fw = (((SIDEBAR_W - 36) as f32) * frac).round() as i32;
        if fw > 0 {
            sc.fill_rounded_rect(18, dy + 22, fw.max(4), 6, 3, accent.primary, 255);
        }
    }

    // Pathbar
    let pb_x = SIDEBAR_W + 1;
    let pb_w = win_w - pb_x;
    sc.fill_rect(pb_x, TOOLBAR_H, pb_w, PATHBAR_H, accent.surface, 255);
    sc.fill_rect(pb_x, TOOLBAR_H + PATHBAR_H - 1, pb_w, 1, accent.border_hairline, 255);
    if app.in_trash {
        sc.fill_rounded_rect(SIDEBAR_W + 10, TOOLBAR_H + 5, 62, 24, 12, accent.tertiary_bg, 255);
        sc.draw_text_bold(fonts, "Trash", SIDEBAR_W + 22, TOOLBAR_H + 21, 11.5, accent.tertiary_fg);
        let cnt = format!("{} item{}", app.trash_entries.len(), if app.trash_entries.len() == 1 { "" } else { "s" });
        sc.draw_text(fonts, &cnt, SIDEBAR_W + 84, TOOLBAR_H + 21, 11.5, accent.text_secondary);
    } else if let Some(ref edit) = app.path_edit {
        draw_input(&mut sc, fonts, SIDEBAR_W + 10, TOOLBAR_H + 4, pb_w - 20, 26, edit, "/path...", true, accent);
    } else {
        let mut px = SIDEBAR_W + 10;
        let crumbs = app.breadcrumbs();
        for (i, (lbl, _)) in crumbs.iter().enumerate() {
            let bw = (lbl.len() as i32 * 7 + 16).clamp(24, 150);
            if px + bw > win_w - 16 {
                break;
            }
            let act = i + 1 == crumbs.len();
            let hov = app.hover == HoverZone::PathSeg(i);
            sc.fill_rounded_rect(
                px,
                TOOLBAR_H + 5,
                bw,
                24,
                12,
                if act { accent.soft_bg } else if hov { accent.surface_active } else { accent.bg_sidebar },
                255,
            );
            let txt = sc.truncate_text(fonts, lbl, 11.0, bw - 10);
            sc.draw_text_w(
                fonts,
                &txt,
                px + 8,
                TOOLBAR_H + 21,
                11.0,
                if act { accent.soft_fg } else { accent.text_secondary },
                act,
            );
            if i + 1 < crumbs.len() {
                sc.draw_text(fonts, "/", px + bw + 3, TOOLBAR_H + 21, 11.0, accent.text_muted);
            }
            px += bw + 10;
        }
    }

    // Column Header
    let hy = TOOLBAR_H + PATHBAR_H;
    sc.fill_rect(pb_x, hy, pb_w, HEADER_H, accent.bg_header, 255);
    sc.fill_rect(pb_x, hy + HEADER_H - 1, pb_w, 1, accent.border_hairline, 255);
    let col_name_x = SIDEBAR_W + 44;
    let col_kind_x = if app.in_trash {
        win_w - 360.min((pb_w / 2).max(240))
    } else {
        win_w - 240
    };
    let col_size_x = if app.in_trash { win_w - 196 } else { win_w - 150 };
    let col_mod_x = if app.in_trash { win_w - 132 } else { win_w - 78 };
    sc.draw_text_bold(fonts, "Name", col_name_x, hy + 17, 10.5, accent.text_secondary);
    sc.draw_text_bold(
        fonts,
        if app.in_trash { "Original Location" } else { "Kind" },
        col_kind_x,
        hy + 17,
        10.5,
        accent.text_secondary,
    );
    sc.draw_text_bold(fonts, "Size", col_size_x, hy + 17, 10.5, accent.text_secondary);
    sc.draw_text_bold(
        fonts,
        if app.in_trash { "Deleted" } else { "Modified" },
        col_mod_x,
        hy + 17,
        10.5,
        accent.text_secondary,
    );

    // Rows
    let list_y = hy + HEADER_H;
    let vis = FilesApp::visible_rows(win_h);
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    if app.filtered_indices.is_empty() {
        let empty_msg = if app.in_trash { "Trash is empty" } else { "Folder is empty" };
        sc.draw_text(
            fonts,
            empty_msg,
            SIDEBAR_W + (pb_w - 90) / 2,
            list_y + 80,
            13.0,
            accent.text_muted,
        );
    }

    for r in 0..vis {
        let Some(&idx) = app.filtered_indices.get(app.scroll + r) else { break };
        let item = &app.items[idx];
        let row_idx = app.scroll + r;
        let ry = list_y + (r as i32) * ROW_H;
        let sel = app.selected.contains(&row_idx);
        let hov = app.hover == HoverZone::Row(row_idx);
        if sel {
            sc.fill_rounded_rect(SIDEBAR_W + 6, ry + 1, pb_w - 20, ROW_H - 2, 14, accent.secondary_bg, 255);
        } else if hov {
            sc.fill_rounded_rect(SIDEBAR_W + 6, ry + 1, pb_w - 20, ROW_H - 2, 14, accent.surface_active, 255);
        } else {
            sc.fill_rounded_rect(SIDEBAR_W + 6, ry + 1, pb_w - 20, ROW_H - 2, m3e::SHAPE_EXTRA_SMALL, accent.surface_elevated, 255);
        }

        let (bcol, tag_fg, tag) = kind_badge_color(item.kind, accent);
        sc.fill_rounded_rect(SIDEBAR_W + 14, ry + 6, 26, 18, 9, bcol, 255);
        sc.draw_text_bold(fonts, tag, SIDEBAR_W + 17, ry + 18, 8.5, tag_fg);

        let name_w = (col_kind_x - col_name_x - 10).max(60);
        let disp_name = sc.truncate_text_w(fonts, &item.name, 12.0, name_w, item.is_dir);
        sc.draw_text_w(
            fonts,
            &disp_name,
            col_name_x,
            ry + 19,
            12.0,
            if sel { accent.soft_fg } else if item.is_hidden { accent.text_secondary } else { accent.text_primary },
            item.is_dir,
        );
        if app.in_trash {
            if let Some(te) = app.trash_entries.get(idx) {
                let orig = te
                    .orig_path
                    .parent()
                    .unwrap_or(Path::new("/"))
                    .to_string_lossy()
                    .into_owned();
                let orig_disp = sc.truncate_text(fonts, &orig, 10.5, (col_size_x - col_kind_x - 10).max(60));
                sc.draw_text(fonts, &orig_disp, col_kind_x, ry + 19, 10.5, accent.text_secondary);
                let sz = if item.is_dir { "—".to_string() } else { fmt_bytes(item.size) };
                sc.draw_text(fonts, &sz, col_size_x, ry + 19, 10.5, accent.text_secondary);
                let del_fmt = te.deleted_at.replace('T', " ");
                let del_short = sc.truncate_text(fonts, if del_fmt.is_empty() { "—" } else { &del_fmt }, 10.0, 122);
                sc.draw_text(fonts, &del_short, col_mod_x, ry + 19, 10.0, accent.text_muted);
            }
        } else {
            sc.draw_text(fonts, item.kind.label(), col_kind_x, ry + 19, 10.5, accent.text_secondary);
            let sz = if item.is_dir { "—".to_string() } else { fmt_bytes(item.size) };
            sc.draw_text(fonts, &sz, col_size_x, ry + 19, 10.5, accent.text_secondary);
            sc.draw_text(fonts, &format_rel_age(item.modified_secs, now_secs), col_mod_x, ry + 19, 10.5, accent.text_muted);
        }
    }

    draw_vscrollbar(
        &mut sc,
        win_w - 9,
        list_y + 2,
        (vis as i32) * ROW_H - 4,
        app.filtered_indices.len() as i32,
        vis as i32,
        app.scroll as i32,
        accent,
    );

    // Status bar
    let sel_items = app.selected_items();
    let sel_bytes: u64 = sel_items.iter().map(|i| i.size).sum();
    let left = if let Some(ref msg) = app.status_msg {
        msg.clone()
    } else if !sel_items.is_empty() {
        format!("{} items  ·  {} selected ({})", app.filtered_indices.len(), sel_items.len(), fmt_bytes(sel_bytes))
    } else {
        format!("{} items", app.filtered_indices.len())
    };
    let right = if app.in_trash {
        "Trash".to_string()
    } else {
        app.cur_dir.to_string_lossy().into_owned()
    };
    draw_status_bar(&mut sc, fonts, win_w, win_h, STATUS_H, &left, &right, accent);

    match app.hover {
        HoverZone::NavBtn(i) => draw_toolbar_tooltip(&mut sc, fonts, nav_x(i), 38, win_w, NAV[i].1, accent),
        HoverZone::ToolBtn(2) => {
            let label = if app.in_trash { "Empty Trash" } else if app.show_hidden { "Hide hidden files" } else { "Show hidden files" };
            draw_toolbar_tooltip(&mut sc, fonts, win_w - 121, 38, win_w, label, accent);
        }
        _ => {}
    }

    if let Some(ref menu) = app.ctx_menu {
        menu.draw(&mut sc, fonts, accent);
    }

    // Prompt / Delete / Properties modals (M3 22px flat tonal surface)
    if let Some((kind, ref txt, _)) = app.prompt {
        sc.fill_rect(0, 0, win_w, win_h, accent.bg_deep, 175);
        let (bw, bh) = (380, 160);
        let (bx, by) = ((win_w - bw) / 2, (win_h - bh) / 2);
        sc.fill_rounded_rect(bx, by, bw, bh, 22, accent.surface_elevated, 255);
        sc.stroke_rounded_rect(bx, by, bw, bh, 22, accent.border_subtle, 235);
        let title = match kind {
            PromptKind::NewFolder => "Create New Folder",
            PromptKind::NewFile => "Create New Text File",
            PromptKind::Rename => "Rename Item",
        };
        sc.draw_text_bold(fonts, title, bx + 18, by + 30, 14.5, accent.text_primary);
        draw_input(&mut sc, fonts, bx + 18, by + 54, bw - 36, 32, txt, "Enter name...", true, accent);
        let y0 = by + bh - 46;
        draw_btn(&mut sc, fonts, bx + bw - 184, y0, 78, 30, "Cancel", app.hover == HoverZone::ModalCancel, false, accent);
        draw_primary_btn(&mut sc, fonts, bx + bw - 96, y0, 80, 30, "Confirm", app.hover == HoverZone::ModalOk, accent);
    } else if let Some(ref action) = app.confirm_modal {
        sc.fill_rect(0, 0, win_w, win_h, accent.bg_deep, 175);
        let (bw, bh) = (380, 160);
        let (bx, by) = ((win_w - bw) / 2, (win_h - bh) / 2);
        sc.fill_rounded_rect(bx, by, bw, bh, 22, accent.surface_elevated, 255);
        sc.stroke_rounded_rect(bx, by, bw, bh, 22, accent.border_subtle, 235);
        let (title, msg, ok_lbl) = match action {
            ConfirmAction::DeletePaths(targets) => (
                "Confirm Permanent Delete",
                if targets.len() == 1 {
                    format!("Delete \"{}\" permanently? (Cannot be undone)", targets[0].file_name().and_then(|s| s.to_str()).unwrap_or("item"))
                } else {
                    format!("Delete {} selected items permanently?", targets.len())
                },
                "Delete",
            ),
            ConfirmAction::DeleteTrash(entries) => (
                "Delete Permanently from Trash",
                if entries.len() == 1 {
                    format!("Permanently erase \"{}\" from Trash?", entries[0].trash_name)
                } else {
                    format!("Permanently erase {} items from Trash?", entries.len())
                },
                "Erase",
            ),
            ConfirmAction::EmptyTrash => (
                "Empty Trash?",
                format!("Permanently erase all {} item{} in Trash?", app.trash_entries.len(), if app.trash_entries.len() == 1 { "" } else { "s" }),
                "Empty",
            ),
        };
        sc.draw_text_bold(fonts, title, bx + 18, by + 32, 14.5, accent.text_primary);
        let msg_disp = sc.truncate_text(fonts, &msg, 12.0, bw - 36);
        sc.draw_text(fonts, &msg_disp, bx + 18, by + 68, 12.0, accent.text_secondary);
        let y0 = by + bh - 46;
        draw_btn(&mut sc, fonts, bx + bw - 184, y0, 78, 30, "Cancel", app.hover == HoverZone::ModalCancel, false, accent);
        draw_danger_btn(&mut sc, fonts, bx + bw - 96, y0, 80, 30, ok_lbl, app.hover == HoverZone::ModalOk);
    } else if let Some(ref item) = app.props_item {
        sc.fill_rect(0, 0, win_w, win_h, accent.bg_deep, 175);
        let (bw, bh) = (420, 264);
        let (bx, by) = ((win_w - bw) / 2, (win_h - bh) / 2);
        sc.fill_rounded_rect(bx, by, bw, bh, 22, accent.surface_elevated, 255);
        sc.stroke_rounded_rect(bx, by, bw, bh, 22, accent.border_subtle, 235);
        sc.draw_text_bold(fonts, "Properties", bx + 18, by + 30, 14.5, accent.text_primary);
        let rows = [
            ("Name", item.name.clone()),
            ("Kind", item.kind.label().to_string()),
            ("Path", item.path.to_string_lossy().into_owned()),
            ("Size", if item.is_dir { "Directory".into() } else { fmt_bytes(item.size) }),
            ("Permissions", format!("{} ({:03o})", format_mode(item.mode, item.is_dir), item.mode)),
            ("Modified", format_rel_age(item.modified_secs, now_secs)),
        ];
        for (i, (k, v)) in rows.iter().enumerate() {
            let ry = by + 58 + (i as i32) * 26;
            sc.draw_text(fonts, k, bx + 18, ry, 11.5, accent.text_secondary);
            let tv = sc.truncate_text(fonts, v, 11.5, bw - 135);
            sc.draw_text_bold(fonts, &tv, bx + 115, ry, 11.5, accent.text_primary);
        }
        let y0 = by + bh - 46;
        draw_primary_btn(&mut sc, fonts, bx + bw - 96, y0, 80, 30, "Close", app.hover == HoverZone::ModalOk, accent);
    }
}

fn run_archive_action(
    flag: &'static str,
    archive_path: PathBuf,
    tx: mpsc::Sender<WorkerDone>,
    pipe: SelfPipe,
) {
    std::thread::spawn(move || {
        let bin = resolve_rustx_bin("rustx-archive");
        let res = Command::new(&bin)
            .arg(flag)
            .arg(&archive_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output();
        match res {
            Ok(out) if out.status.success() => {
                let _ = tx.send(WorkerDone::Reload("Archive extracted".to_string()));
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                let _ = tx.send(WorkerDone::Error(if err.is_empty() {
                    "Archive extraction failed".to_string()
                } else {
                    err
                }));
            }
            Err(e) => {
                let _ = tx.send(WorkerDone::Error(format!("Failed launching rustx-archive: {}", e)));
            }
        }
        pipe.wake();
    });
}

fn main() {
    let mut start_in_trash = false;
    let mut start_dir_arg: Option<PathBuf> = None;
    for arg in std::env::args().skip(1) {
        if arg == "--trash" || arg == "trash://" {
            start_in_trash = true;
        } else {
            let p = PathBuf::from(&arg);
            if p.is_dir() {
                start_dir_arg = Some(p);
            }
        }
    }
    let start_dir = start_dir_arg.unwrap_or_else(|| {
        std::env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/tmp"))
    });

    let mut win = match AppWindow::new("RustX Files", "rustx-files", 960, 620) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };
    let mut canvas = win.init_canvas();
    let mut fonts = FontCache::new();
    let pipe = SelfPipe::new().expect("SelfPipe init failed");
    let (tx, rx) = mpsc::channel::<WorkerDone>();

    let mut app = FilesApp {
        cur_dir: start_dir,
        in_trash: start_in_trash,
        trash_entries: Vec::new(),
        trash_items_count: trash_count(),
        history_back: Vec::new(),
        history_fwd: Vec::new(),
        places: FilesApp::build_places(),
        items: Vec::new(),
        filtered_indices: Vec::new(),
        selected: HashSet::new(),
        anchor_row: None,
        filter: String::new(),
        filter_focused: false,
        path_edit: None,
        show_hidden: false,
        sort_key: SortKey::Name,
        sort_asc: true,
        scroll: 0,
        disk_free: None,
        clip: None,
        status_msg: None,
        hover: HoverZone::None,
        ctx_menu: None,
        prompt: None,
        confirm_modal: None,
        props_item: None,
        last_click: None,
    };
    app.reload();
    win.set_title(&if app.in_trash {
        "Trash — RustX Files".to_string()
    } else {
        format!("{} — RustX Files", app.cur_dir.display())
    });

    let mut dirty = true;
    let mut expose_rect: Option<(i32, i32, i32, i32)> = None;

    loop {
        let mut x11_broken = false;
        let mut should_exit = false;
        loop {
            let ev = match win.conn.poll_for_event() {
                Ok(v) => v,
                Err(_) => {
                    x11_broken = true;
                    break;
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
                        dirty = true;
                    }
                }
                Event::PropertyNotify(e) if e.window == win.screen.root => {
                    if win.refresh_scale_and_accent() {
                        dirty = true;
                    }
                }
                Event::ClientMessage(e) if win.is_close_msg(&e) => {
                    should_exit = true;
                    break;
                }
                Event::DestroyNotify(e) if e.window == win.win => {
                    should_exit = true;
                    break;
                }
                Event::SelectionRequest(req) => win.handle_selection_request(&req),
                Event::MotionNotify(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);
                    if let Some(ref mut menu) = app.ctx_menu {
                        if menu.set_hover(lx, ly) {
                            dirty = true;
                        }
                        continue;
                    }
                    let nh = app.hit_test(lx, ly, lw, lh);
                    if nh != app.hover {
                        app.hover = nh;
                        win.set_cursor(match nh {
                            HoverZone::FilterInput | HoverZone::PathBarInput => AppCursor::Text,
                            HoverZone::None => AppCursor::Default,
                            _ => AppCursor::Pointer,
                        });
                        dirty = true;
                    }
                }
                Event::LeaveNotify(_) if app.hover != HoverZone::None => {
                    app.hover = HoverZone::None;
                    win.set_cursor(AppCursor::Default);
                    dirty = true;
                }
                Event::ButtonPress(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);
                    let ctrl = e.state.contains(KeyButMask::CONTROL);
                    let shift = e.state.contains(KeyButMask::SHIFT);

                    if e.detail == 4 || e.detail == 5 {
                        let vis = FilesApp::visible_rows(lh);
                        let max_s = app.filtered_indices.len().saturating_sub(vis);
                        let next = if e.detail == 4 {
                            app.scroll.saturating_sub(3)
                        } else {
                            (app.scroll + 3).min(max_s)
                        };
                        if next != app.scroll {
                            app.scroll = next;
                            dirty = true;
                        }
                        continue;
                    }

                    if let Some(menu) = app.ctx_menu.take() {
                        if let Some(act) = menu.hit(lx, ly) {
                            let sel: Vec<FileItem> = app.selected_items().into_iter().cloned().collect();
                            match act {
                                1 => {
                                    if let Some(first) = sel.first() {
                                        if first.is_dir {
                                            app.navigate_to(first.path.clone(), true);
                                            win.set_title(&format!("{} — RustX Files", app.cur_dir.display()));
                                        } else {
                                            open_file_in_rustx(&first.path);
                                        }
                                    }
                                }
                                2 => {
                                    if let Some(first) = sel.first() {
                                        launch_app_with_args("rustx-notepad", &[&first.path]);
                                    }
                                }
                                3 => {
                                    if let Some(first) = sel.first() {
                                        launch_app_with_args("rustx-archive", &[&first.path]);
                                    }
                                }
                                4 => {
                                    if let Some(first) = sel.first() {
                                        app.status_msg = Some("Extracting archive...".into());
                                        run_archive_action("--extract-here", first.path.clone(), tx.clone(), pipe.clone());
                                    }
                                }
                                5 => {
                                    if let Some(first) = sel.first() {
                                        app.status_msg = Some("Extracting archive to subfolder...".into());
                                        run_archive_action("--extract-to-subfolder", first.path.clone(), tx.clone(), pipe.clone());
                                    }
                                }
                                6 => {
                                    let paths: Vec<PathBuf> = sel.iter().map(|i| i.path.clone()).collect();
                                    let refs: Vec<&Path> = paths.iter().map(|p| p.as_path()).collect();
                                    let mut args: Vec<&Path> = Vec::with_capacity(refs.len() + 1);
                                    args.push(Path::new("--compress"));
                                    args.extend(refs);
                                    launch_app_with_args("rustx-archive", &args);
                                }
                                7 => {
                                    let target_dir = sel
                                        .first()
                                        .filter(|i| i.is_dir)
                                        .map(|i| i.path.clone())
                                        .unwrap_or_else(|| app.cur_dir.clone());
                                    let term = resolve_rustx_bin("rustx-terminal");
                                    let _ = Command::new(&term)
                                        .current_dir(&target_dir)
                                        .stdin(Stdio::null())
                                        .stdout(Stdio::null())
                                        .stderr(Stdio::null())
                                        .spawn();
                                }
                                8 | 9 => {
                                    let paths: Vec<PathBuf> = sel.iter().map(|i| i.path.clone()).collect();
                                    app.clip = Some(ClipOp { cut: act == 9, paths });
                                    app.status_msg = Some(format!(
                                        "{} {} item(s)",
                                        if act == 9 { "Cut" } else { "Copied" },
                                        sel.len()
                                    ));
                                }
                                10 => {
                                    if let Some(clip) = app.clip.take() {
                                        for src in &clip.paths {
                                            let name = src.file_name().and_then(|s| s.to_str()).unwrap_or("item");
                                            let dst = unique_copy_name(&app.cur_dir, name);
                                            let res = if clip.cut { move_item(src, &dst) } else { copy_recursive(src, &dst) };
                                            if let Err(err) = res {
                                                app.status_msg = Some(err);
                                            }
                                        }
                                        app.reload();
                                    }
                                }
                                11 => {
                                    if let Some(first) = sel.first() {
                                        app.prompt = Some((PromptKind::Rename, first.name.clone(), Some(first.path.clone())));
                                    }
                                }
                                12 => {
                                    for item in &sel {
                                        let dst = unique_copy_name(&app.cur_dir, &item.name);
                                        let _ = copy_recursive(&item.path, &dst);
                                    }
                                    app.reload();
                                }
                                13 => {
                                    if !sel.is_empty() {
                                        let paths: Vec<PathBuf> = sel.iter().map(|i| i.path.clone()).collect();
                                        app.move_paths_to_trash(&paths);
                                    }
                                }
                                14 => {
                                    if let Some(first) = sel.first() {
                                        win.copy_to_clipboard(first.path.to_string_lossy().into_owned());
                                        app.status_msg = Some("Path copied to clipboard".into());
                                    }
                                }
                                15 => {
                                    if let Some(first) = sel.first() {
                                        app.props_item = Some(first.clone());
                                    }
                                }
                                16 => {
                                    if let Some(first) = sel.first() {
                                        match write_custom_wallpaper_setting(&first.path) {
                                            Ok(()) => {
                                                app.status_msg = Some("Wallpaper applied to desktop".into());
                                                send_toast("RustX Files", "rustx-files", "Wallpaper Set", "Applied to desktop", 2600);
                                            }
                                            Err(err) => {
                                                app.status_msg = Some(err);
                                            }
                                        }
                                    }
                                }
                                17 => {
                                    if !sel.is_empty() {
                                        app.confirm_modal = Some(ConfirmAction::DeletePaths(
                                            sel.iter().map(|i| i.path.clone()).collect(),
                                        ));
                                    }
                                }
                                18 => {
                                    if let Some(first) = sel.first() {
                                        launch_app_with_args("rustx-documents", &[&first.path]);
                                    }
                                }
                                20 => {
                                    let sel_t = app.selected_trash_entries();
                                    app.restore_trash_entries(&sel_t);
                                }
                                21 => {
                                    let sel_t = app.selected_trash_entries();
                                    if !sel_t.is_empty() {
                                        app.confirm_modal = Some(ConfirmAction::DeleteTrash(sel_t));
                                    }
                                }
                                22 => {
                                    if !app.trash_entries.is_empty() {
                                        app.confirm_modal = Some(ConfirmAction::EmptyTrash);
                                    }
                                }
                                _ => {}
                            }
                            dirty = true;
                            continue;
                        }
                        dirty = true;
                        if menu.contains(lx, ly) {
                            continue;
                        }
                    }

                    if e.detail == 3 && ly >= TOOLBAR_H + PATHBAR_H + HEADER_H && lx >= SIDEBAR_W && ly < lh - STATUS_H {
                        if let HoverZone::Row(row) = app.hit_test(lx, ly, lw, lh) {
                            if !app.selected.contains(&row) {
                                app.selected.clear();
                                app.selected.insert(row);
                                app.anchor_row = Some(row);
                            }
                        }
                        let sel = app.selected_items();
                        let has_sel = !sel.is_empty();
                        let one = sel.len() == 1;
                        let mut items = Vec::new();
                        if app.in_trash {
                            items.push(("Restore".into(), 20, has_sel));
                            items.push(("Delete Permanently...".into(), 21, has_sel));
                            items.push(("Empty Trash...".into(), 22, !app.trash_entries.is_empty()));
                        } else {
                            let is_arc = one && sel[0].kind == FileKind::Archive;
                            let is_img = one && !sel[0].is_dir && sel[0].kind == FileKind::Image;
                            let is_doc_or_markup = one
                                && !sel[0].is_dir
                                && (sel[0].kind == FileKind::Document
                                    || matches!(
                                        sel[0]
                                            .path
                                            .extension()
                                            .and_then(|e| e.to_str())
                                            .map(|s| s.to_ascii_lowercase())
                                            .as_deref(),
                                        Some(
                                            "md" | "markdown"
                                                | "html"
                                                | "htm"
                                                | "xhtml"
                                                | "csv"
                                                | "tsv"
                                                | "txt"
                                                | "xml"
                                        )
                                    ));
                            let is_file = one && !sel[0].is_dir;
                            let can_paste = app.clip.is_some();

                            items.push(("Open".into(), 1, one));
                            if is_doc_or_markup {
                                items.push(("Open in Documents".into(), 18, true));
                            }
                            if is_file {
                                items.push(("Open in Notepad".into(), 2, true));
                            }
                            if is_img {
                                items.push(("Set as Wallpaper".into(), 16, true));
                            }
                            if is_arc {
                                items.push(("Open in Archive Manager".into(), 3, true));
                                items.push(("Extract Here".into(), 4, true));
                                items.push(("Extract to Subfolder".into(), 5, true));
                            }
                            if has_sel {
                                items.push(("Compress to Archive...".into(), 6, true));
                            }
                            items.push(("Open Terminal Here".into(), 7, true));
                            items.push(("Copy".into(), 8, has_sel));
                            items.push(("Cut".into(), 9, has_sel));
                            items.push(("Paste".into(), 10, can_paste));
                            if one {
                                items.push(("Rename".into(), 11, true));
                            }
                            items.push(("Duplicate".into(), 12, has_sel));
                            items.push(("Move to Trash".into(), 13, has_sel));
                            items.push(("Delete Permanently...".into(), 17, has_sel));
                            if one {
                                items.push(("Copy Path".into(), 14, true));
                                items.push(("Properties".into(), 15, true));
                            }
                        }
                        app.ctx_menu = Some(ContextMenu::open(items, lx, ly, lw, lh));
                        dirty = true;
                        continue;
                    }

                    if e.detail == 1 {
                        app.status_msg = None;
                        let hit = app.hit_test(lx, ly, lw, lh);
                        app.filter_focused = hit == HoverZone::FilterInput;
                        if hit != HoverZone::PathBarInput {
                            app.path_edit = None;
                        }
                        match hit {
                            HoverZone::ModalCancel => {
                                app.prompt = None;
                                app.confirm_modal = None;
                                app.props_item = None;
                            }
                            HoverZone::ModalOk => {
                                if let Some((kind, txt, orig)) = app.prompt.take() {
                                    let name = txt.trim();
                                    if !name.is_empty() && !name.contains('/') {
                                        let target = app.cur_dir.join(name);
                                        match kind {
                                            PromptKind::NewFolder => {
                                                let _ = fs::create_dir_all(&target);
                                            }
                                            PromptKind::NewFile => {
                                                let _ = fs::write(&target, b"");
                                                launch_app_with_args("rustx-notepad", &[&target]);
                                            }
                                            PromptKind::Rename => {
                                                if let Some(src) = orig {
                                                    let _ = fs::rename(src, target);
                                                }
                                            }
                                        }
                                        app.reload();
                                    }
                                } else if let Some(action) = app.confirm_modal.take() {
                                    match action {
                                        ConfirmAction::DeletePaths(targets) => {
                                            for p in targets {
                                                if let Err(err) = delete_recursive(&p) {
                                                    app.status_msg = Some(err);
                                                }
                                            }
                                        }
                                        ConfirmAction::DeleteTrash(entries) => {
                                            for e in &entries {
                                                if let Err(err) = trash_delete_permanent(e) {
                                                    app.status_msg = Some(err);
                                                }
                                            }
                                        }
                                        ConfirmAction::EmptyTrash => match trash_empty() {
                                            Ok(n) => {
                                                app.status_msg = Some(format!(
                                                    "Emptied {} item{} from Trash",
                                                    n,
                                                    if n == 1 { "" } else { "s" }
                                                ));
                                            }
                                            Err(err) => app.status_msg = Some(err),
                                        },
                                    }
                                    app.reload();
                                } else {
                                    app.props_item = None;
                                }
                            }
                            HoverZone::Place(idx) => {
                                if let Some((_, p)) = app.places.get(idx).cloned() {
                                    app.navigate_to(p, true);
                                    win.set_title(&format!("{} — RustX Files", app.cur_dir.display()));
                                }
                            }
                            HoverZone::TrashPlace => {
                                app.navigate_to_trash();
                                win.set_title("Trash — RustX Files");
                            }
                            HoverZone::NavBtn(0) => {
                                if let Some(prev) = app.history_back.pop() {
                                    if !app.in_trash {
                                        app.history_fwd.push(app.cur_dir.clone());
                                    }
                                    app.navigate_to(prev, false);
                                    win.set_title(&format!("{} — RustX Files", app.cur_dir.display()));
                                }
                            }
                            HoverZone::NavBtn(1) => {
                                if let Some(next) = app.history_fwd.pop() {
                                    if !app.in_trash {
                                        app.history_back.push(app.cur_dir.clone());
                                    }
                                    app.navigate_to(next, false);
                                    win.set_title(&format!("{} — RustX Files", app.cur_dir.display()));
                                }
                            }
                            HoverZone::NavBtn(2) => {
                                if !app.in_trash {
                                    if let Some(parent) = app.cur_dir.parent().map(|p| p.to_path_buf()) {
                                        app.navigate_to(parent, true);
                                        win.set_title(&format!("{} — RustX Files", app.cur_dir.display()));
                                    }
                                }
                            }
                            HoverZone::NavBtn(3) => {
                                app.reload();
                            }
                            HoverZone::ToolBtn(0) => {
                                if app.in_trash {
                                    let sel_t = app.selected_trash_entries();
                                    if sel_t.is_empty() {
                                        app.status_msg = Some("Select item(s) to restore".into());
                                    } else {
                                        app.restore_trash_entries(&sel_t);
                                    }
                                } else {
                                    app.prompt = Some((PromptKind::NewFolder, "New Folder".into(), None));
                                }
                            }
                            HoverZone::ToolBtn(1) => {
                                if app.in_trash {
                                    let sel_t = app.selected_trash_entries();
                                    if sel_t.is_empty() {
                                        app.status_msg = Some("Select item(s) to erase permanently".into());
                                    } else {
                                        app.confirm_modal = Some(ConfirmAction::DeleteTrash(sel_t));
                                    }
                                } else {
                                    app.prompt = Some((PromptKind::NewFile, "notes.txt".into(), None));
                                }
                            }
                            HoverZone::ToolBtn(2) => {
                                if app.in_trash {
                                    if !app.trash_entries.is_empty() {
                                        app.confirm_modal = Some(ConfirmAction::EmptyTrash);
                                    }
                                } else {
                                    app.show_hidden = !app.show_hidden;
                                    app.reload();
                                }
                            }
                            HoverZone::ToolBtn(3) => {
                                app.sort_key = app.sort_key.next();
                                app.reload();
                            }
                            HoverZone::PathSeg(idx) => {
                                if let Some((_, p)) = app.breadcrumbs().get(idx) {
                                    app.navigate_to(p.clone(), true);
                                    win.set_title(&format!("{} — RustX Files", app.cur_dir.display()));
                                }
                            }
                            HoverZone::PathBarInput => {
                                app.path_edit = Some(app.cur_dir.to_string_lossy().into_owned());
                            }
                            HoverZone::ColHead(c) => {
                                let k = match c {
                                    0 => SortKey::Name,
                                    1 => SortKey::Type,
                                    2 => SortKey::Size,
                                    _ => SortKey::Modified,
                                };
                                if app.sort_key == k {
                                    app.sort_asc = !app.sort_asc;
                                } else {
                                    app.sort_key = k;
                                    app.sort_asc = true;
                                }
                                app.reload();
                            }
                            HoverZone::Row(row) => {
                                let now = std::time::Instant::now();
                                let dbl = app
                                    .last_click
                                    .map(|(pr, t)| pr == row && now.duration_since(t).as_millis() < 400)
                                    .unwrap_or(false);
                                app.last_click = Some((row, now));

                                if ctrl {
                                    if app.selected.contains(&row) {
                                        app.selected.remove(&row);
                                    } else {
                                        app.selected.insert(row);
                                    }
                                    app.anchor_row = Some(row);
                                } else if shift {
                                    let a = app.anchor_row.unwrap_or(row);
                                    let (lo, hi) = if a < row { (a, row) } else { (row, a) };
                                    app.selected.clear();
                                    for r in lo..=hi {
                                        app.selected.insert(r);
                                    }
                                } else {
                                    app.selected.clear();
                                    app.selected.insert(row);
                                    app.anchor_row = Some(row);
                                    if dbl {
                                        if app.in_trash {
                                            app.status_msg = Some("Click Restore or right-click to recover trashed items".into());
                                        } else if let Some(&idx) = app.filtered_indices.get(row) {
                                            let item = app.items[idx].clone();
                                            if item.is_dir {
                                                app.navigate_to(item.path, true);
                                                win.set_title(&format!("{} — RustX Files", app.cur_dir.display()));
                                            } else {
                                                open_file_in_rustx(&item.path);
                                            }
                                        }
                                    }
                                }
                            }
                            HoverZone::FilterInput | HoverZone::None | HoverZone::NavBtn(_) | HoverZone::ToolBtn(_) => {
                                if hit == HoverZone::None {
                                    app.selected.clear();
                                }
                            }
                        }
                        dirty = true;
                    }
                }
                Event::KeyPress(e) => {
                    let shift = e.state.contains(KeyButMask::SHIFT);
                    let (sym, ch) = win.keymap.keycode_to_key(e.detail, shift);

                    if let Some((kind, ref mut txt, ref mut orig)) = app.prompt {
                        if sym == KEY_ESCAPE {
                            app.prompt = None;
                        } else if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                            let name = txt.trim().to_string();
                            let k = kind;
                            let o = orig.take();
                            app.prompt = None;
                            if !name.is_empty() && !name.contains('/') {
                                let target = app.cur_dir.join(&name);
                                match k {
                                    PromptKind::NewFolder => {
                                        let _ = fs::create_dir_all(&target);
                                    }
                                    PromptKind::NewFile => {
                                        let _ = fs::write(&target, b"");
                                        launch_app_with_args("rustx-notepad", &[&target]);
                                    }
                                    PromptKind::Rename => {
                                        if let Some(src) = o {
                                            let _ = fs::rename(src, target);
                                        }
                                    }
                                }
                                app.reload();
                            }
                        } else if sym == KEY_BACKSPACE {
                            txt.pop();
                        } else if let Some(c) = ch {
                            if !c.is_control() && c != '/' {
                                txt.push(c);
                            }
                        }
                        dirty = true;
                        continue;
                    }

                    if app.confirm_modal.is_some() {
                        if sym == KEY_ESCAPE {
                            app.confirm_modal = None;
                        } else if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                            if let Some(action) = app.confirm_modal.take() {
                                match action {
                                    ConfirmAction::DeletePaths(targets) => {
                                        for p in targets {
                                            let _ = delete_recursive(&p);
                                        }
                                    }
                                    ConfirmAction::DeleteTrash(entries) => {
                                        for e in &entries {
                                            let _ = trash_delete_permanent(e);
                                        }
                                    }
                                    ConfirmAction::EmptyTrash => {
                                        let _ = trash_empty();
                                    }
                                }
                                app.reload();
                            }
                        }
                        dirty = true;
                        continue;
                    }

                    if app.props_item.is_some() && (sym == KEY_ESCAPE || sym == KEY_RETURN) {
                        app.props_item = None;
                        dirty = true;
                        continue;
                    }

                    if let Some(ref mut edit) = app.path_edit {
                        if sym == KEY_ESCAPE {
                            app.path_edit = None;
                        } else if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                            let target = PathBuf::from(edit.trim());
                            app.path_edit = None;
                            app.navigate_to(target, true);
                            win.set_title(&format!("{} — RustX Files", app.cur_dir.display()));
                        } else if sym == KEY_BACKSPACE {
                            edit.pop();
                        } else if let Some(c) = ch {
                            if !c.is_control() {
                                edit.push(c);
                            }
                        }
                        dirty = true;
                        continue;
                    }

                    if app.filter_focused {
                        if sym == KEY_ESCAPE {
                            app.filter.clear();
                            app.filter_focused = false;
                            app.rebuild_filter();
                        } else if sym == KEY_BACKSPACE {
                            app.filter.pop();
                            app.rebuild_filter();
                        } else if let Some(c) = ch {
                            if !c.is_control() {
                                app.filter.push(c);
                                app.rebuild_filter();
                            }
                        }
                        dirty = true;
                        continue;
                    }

                    if sym == KEY_DELETE && !app.selected.is_empty() {
                        if app.in_trash {
                            let sel_t = app.selected_trash_entries();
                            if !sel_t.is_empty() {
                                app.confirm_modal = Some(ConfirmAction::DeleteTrash(sel_t));
                            }
                        } else {
                            let paths: Vec<PathBuf> = app.selected_items().into_iter().map(|i| i.path.clone()).collect();
                            app.move_paths_to_trash(&paths);
                        }
                        dirty = true;
                    } else if sym == KEY_BACKSPACE && !app.in_trash {
                        if let Some(parent) = app.cur_dir.parent().map(|p| p.to_path_buf()) {
                            app.navigate_to(parent, true);
                            win.set_title(&format!("{} — RustX Files", app.cur_dir.display()));
                            dirty = true;
                        }
                    }
                }
                _ => {}
            }
        }

        while let Ok(msg) = rx.try_recv() {
            match msg {
                WorkerDone::Reload(msg) => {
                    app.reload();
                    app.status_msg = Some(msg);
                    send_toast("RustX Files", "rustx-files", "Archive Extracted", &app.cur_dir.to_string_lossy(), 2600);
                }
                WorkerDone::Error(err) => {
                    app.status_msg = Some(err);
                }
            }
            dirty = true;
        }

        if x11_broken || should_exit {
            break;
        }
        if dirty {
            let (lw, lh) = win.logical_size(&canvas);
            draw_app(&mut canvas, &mut fonts, &app, lw, lh, win.win_scale, win.accent);
        }
        if dirty || expose_rect.is_some() {
            win.present(&canvas, dirty, expose_rect);
            dirty = false;
            expose_rect = None;
        }
        let (_, pipe_in, x_err) = wait_x11_or_pipe(win.x11_fd, pipe.fd(), -1);
        if pipe_in {
            pipe.drain();
        }
        if x_err {
            break;
        }
    }
}
