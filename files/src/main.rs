mod extras;
mod fsops;
mod icons;
mod jobs;
mod state;
mod thumbs;
mod ui;
mod view;
mod watch;

use fsops::{
    discover_mounts, disk_usage, format_mode, format_rel_age, scan_dir, unique_copy_name, FileItem,
    SortKey,
};
use rustx_common::app::{
    fmt_bytes, next_poll_timeout_ms, AppCursor, AppFrame, AppWindow, SelfPipe, WindowEvent,
    KEY_BACKSPACE, KEY_DELETE, KEY_DOWN, KEY_END, KEY_ESCAPE, KEY_HOME, KEY_KP_ENTER, KEY_LEFT,
    KEY_RETURN, KEY_RIGHT, KEY_UP,
};
use rustx_common::gfx::{Canvas, FontCache, ScaledCanvas};
use rustx_common::icons::{draw_icon_badge, draw_symbol, Symbol};
use rustx_common::motion::{load_reduced_motion, SpringPool, MAX_DT_SECS, PRESS, SNAPPY};
use rustx_common::notify::{send_toast, write_custom_wallpaper_setting};
use rustx_common::theme::{adwaita, state_layer, AccentPalette};
use rustx_common::trash::{
    trash_count, trash_delete_permanent, trash_list, trash_move, trash_restore, TrashEntry,
};
use rustx_common::ui::{
    draw_btn, draw_card, draw_danger_btn, draw_input, draw_modal_surface, draw_primary_btn,
    draw_progress_bar, draw_spinner, draw_status_bar, draw_tonal_segment,
    draw_toolbar_tooltip, draw_vscrollbar, Rect,
};
use rustx_media::classify::{
    launch_app_with_args, open_file_in_rustx, resolve_rustx_bin, FileKind,
};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use view::ViewMode;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

const ACTION_MODAL_SIZE: (i32, i32) = (380, 160);
const PROPERTIES_MODAL_SIZE: (i32, i32) = (420, 264);

const S_TAB_IND_X: u64 = 1;
const S_TAB_IND_W: u64 = 2;
const S_VIEW_IND_X: u64 = 3;
const S_VIEW_XFADE: u64 = 4;
const S_PREVIEW_SLIDE: u64 = 5;
const S_ROW_HOV_CUR: u64 = 6;
const S_ROW_HOV_PREV: u64 = 7;
const S_PLACE_HOV_CUR: u64 = 8;
const S_PLACE_HOV_PREV: u64 = 9;
const S_BTN_PRESS: u64 = 10;
const S_MENU_POP: u64 = 11;
const S_MODAL_POP: u64 = 12;
const S_PROGRESS_REVEAL: u64 = 13;
const S_FILTER_FOCUS: u64 = 14;

const SIDEBAR_W: i32 = 220;
const NAV: [(Symbol, &str); 4] = [
    (Symbol::Back, "Back"),
    (Symbol::Forward, "Forward"),
    (Symbol::Up, "Up one folder"),
    (Symbol::Refresh, "Refresh"),
];
const TOOL_WIDTHS: [i32; 4] = [64, 54, 32, 72];

fn nav_x(index: usize) -> i32 {
    SIDEBAR_W + 10 + index as i32 * 32
}

fn toolbar_actions(win_w: i32, trash: bool) -> impl Iterator<Item = (usize, Rect)> {
    let (mut x, widths): (_, &[i32]) = if trash {
        (win_w - 246, &TOOL_WIDTHS)
    } else {
        (win_w - 116, &[68, 32])
    };
    widths.iter().copied().enumerate().map(move |(id, width)| {
        let bounds = Rect::new(x, TAB_H + 8, width, 26);
        x += width + if id == 2 { 2 } else { 5 };
        (id, bounds)
    })
}

fn filter_rect(win_w: i32, in_trash: bool) -> (i32, i32) {
    let x = nav_x(NAV.len()) + 8;
    let reserve = if in_trash { 256 } else { 126 };
    (x, (win_w - x - reserve).clamp(0, 240))
}
const TAB_H: i32 = 34;
const TOOLBAR_H: i32 = 42 + TAB_H;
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
    DeletePaths(Vec<FileItem>),
    DeleteTrash(Vec<TrashEntry>),
    EmptyTrash(Vec<TrashEntry>),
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
    View(usize),
    WindowTool(usize),
    ModalCancel,
    ModalOk,
}

enum WorkerDone {
    Batch {
        completed: usize,
        errors: Vec<String>,
    },
    FileJob {
        original: Vec<PathBuf>,
        completed: Vec<PathBuf>,
        errors: Vec<String>,
        cut: bool,
    },
}

struct ClipOp {
    cut: bool,
    paths: Vec<PathBuf>,
}

#[derive(Clone)]
struct Location {
    directory: PathBuf,
    trash: bool,
}

macro_rules! pane_state {
    ($($field:ident: $ty:ty),+ $(,)?) => {
        #[derive(Default, Clone)]
        struct PaneState { $($field: $ty,)+ }

        impl FilesApp {
            fn save_pane(&mut self) {
                *self.workspace.tabs[self.workspace.active].active_mut() =
                    PaneState { $($field: self.$field.clone(),)+ };
            }

            fn restore_pane(&mut self) {
                let pane = self.workspace.tabs[self.workspace.active].active().clone();
                $(self.$field = pane.$field;)+
                self.filter_focused = false;
                self.path_edit = None;
                self.last_click = None;
                self.refresh_preserving_selection();
            }
        }
    }
}

pane_state! {
    cur_dir: PathBuf, in_trash: bool, history_back: Vec<Location>, history_fwd: Vec<Location>,
    filter: String, scroll: usize, selected: HashSet<usize>, anchor_row: Option<usize>,
    items: Vec<FileItem>, filtered_indices: Vec<usize>,
}

impl PaneState {
    fn watched_path(&self) -> PathBuf {
        if self.in_trash {
            rustx_common::trash::trash_info_dir()
        } else {
            self.cur_dir.clone()
        }
    }
}

struct FilesApp {
    cur_dir: PathBuf,
    in_trash: bool,
    trash_entries: Vec<TrashEntry>,
    trash_items_count: usize,
    history_back: Vec<Location>,
    history_fwd: Vec<Location>,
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
    view: ViewMode,
    disk_free: Option<(u64, u64)>,
    clip: Option<ClipOp>,
    progress: Option<jobs::Progress>,
    status_msg: Option<String>,
    hover: HoverZone,
    ctx_menu: Option<extras::FileMenu>,
    prompt: Option<(PromptKind, String, Option<PathBuf>)>,
    confirm_modal: Option<ConfirmAction>,
    props_item: Option<FileItem>,
    last_click: Option<(PathBuf, std::time::Instant)>,
    workspace: state::Workspace<PaneState>,
    pins: Vec<PathBuf>,
    preview: bool,
    folder_sizes: extras::FolderSizes,
    gesture: Option<extras::Gesture>,
    menu_folder: Option<PathBuf>,
    sidebar_scroll: usize,
    springs: SpringPool,
    pressed: HoverZone,
    last_pressed: HoverZone,
    hover_cur_row: Option<usize>,
    hover_prev_row: Option<usize>,
    hover_cur_place: Option<HoverZone>,
    hover_prev_place: Option<HoverZone>,
    last_ptr: (i32, i32),
    spinner_phase: f32,
    spinner_last: Option<Instant>,
}

impl FilesApp {
    fn set_hover_zone(&mut self, next: HoverZone) {
        if next == self.hover {
            return;
        }
        let next_row = match next {
            HoverZone::Row(r) => Some(r),
            _ => None,
        };
        if next_row != self.hover_cur_row {
            let prev_t = if self.hover_cur_row.is_some() {
                self.springs.get(S_ROW_HOV_CUR).clamp(0.0, 1.0)
            } else {
                0.0
            };
            self.hover_prev_row = self.hover_cur_row;
            self.hover_cur_row = next_row;
            self.springs.snap(S_ROW_HOV_PREV, prev_t);
            self.springs.set_target(S_ROW_HOV_PREV, 0.0, SNAPPY);
            self.springs.snap(S_ROW_HOV_CUR, 0.0);
            self.springs.set_target(S_ROW_HOV_CUR, if next_row.is_some() { 1.0 } else { 0.0 }, SNAPPY);
        }
        let next_place = match next {
            HoverZone::Place(_) | HoverZone::TrashPlace => Some(next),
            _ => None,
        };
        if next_place != self.hover_cur_place {
            let prev_t = if self.hover_cur_place.is_some() {
                self.springs.get(S_PLACE_HOV_CUR).clamp(0.0, 1.0)
            } else {
                0.0
            };
            self.hover_prev_place = self.hover_cur_place;
            self.hover_cur_place = next_place;
            self.springs.snap(S_PLACE_HOV_PREV, prev_t);
            self.springs.set_target(S_PLACE_HOV_PREV, 0.0, SNAPPY);
            self.springs.snap(S_PLACE_HOV_CUR, 0.0);
            self.springs.set_target(S_PLACE_HOV_CUR, if next_place.is_some() { 1.0 } else { 0.0 }, SNAPPY);
        }
        self.hover = next;
    }

    fn press_inset(&self, zone: HoverZone) -> i32 {
        let t = self.springs.get(S_BTN_PRESS).clamp(0.0, 1.0);
        if t > 0.005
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
        self.springs.snap(S_BTN_PRESS, 0.0);
        self.springs.set_target(S_BTN_PRESS, 1.0, PRESS);
    }

    fn progress_dy(&self) -> i32 {
        ((1.0 - self.springs.get(S_PROGRESS_REVEAL).clamp(0.0, 1.0)) * 10.0).round() as i32
    }

    fn preview_slide_dx(&self, drawer: i32) -> i32 {
        ((1.0 - self.springs.get(S_PREVIEW_SLIDE).clamp(0.0, 1.0)) * drawer as f32).round() as i32
    }

    fn modal_dy(&self) -> i32 {
        ((1.0 - self.springs.get(S_MODAL_POP).clamp(0.0, 1.0)) * 8.0).round() as i32
    }

    fn menu_dy(&self) -> i32 {
        ((1.0 - self.springs.get(S_MENU_POP).clamp(0.0, 1.0)) * -5.0).round() as i32
    }

    fn view_dy(&self) -> i32 {
        ((1.0 - self.springs.get_or(S_VIEW_XFADE, 1.0).clamp(0.0, 1.0)) * 4.0).round() as i32
    }

    fn sync_springs(&mut self, win_w: i32) {
        if let Some((_, rect)) = extras::tabs(self, win_w).find(|(i, _)| *i == self.workspace.active) {
            self.springs.set_target(S_TAB_IND_X, rect.x as f32, SNAPPY);
            self.springs.set_target(S_TAB_IND_W, rect.width as f32, SNAPPY);
        }
        let view_idx = match self.view {
            ViewMode::Details => 0,
            ViewMode::Medium => 1,
            ViewMode::Large => 2,
        };
        let view_x = win_w - 112 + view_idx * 34;
        self.springs.set_target(S_VIEW_IND_X, view_x as f32, SNAPPY);
        if self.preview {
            self.springs.set_target(S_PREVIEW_SLIDE, 1.0, SNAPPY);
        } else {
            self.springs.snap(S_PREVIEW_SLIDE, 0.0);
        }
        self.springs.set_target(
            S_FILTER_FOCUS,
            if self.filter_focused || !self.filter.is_empty() { 1.0 } else { 0.0 },
            SNAPPY,
        );
        if self.progress.is_some() {
            self.springs.set_target(S_PROGRESS_REVEAL, 1.0, SNAPPY);
        } else {
            self.springs.snap(S_PROGRESS_REVEAL, 0.0);
        }
        if self.ctx_menu.is_some() {
            self.springs.set_target(S_MENU_POP, 1.0, SNAPPY);
        } else {
            self.springs.snap(S_MENU_POP, 0.0);
        }
        if self.modal_open() {
            self.springs.set_target(S_MODAL_POP, 1.0, SNAPPY);
        } else {
            self.springs.snap(S_MODAL_POP, 0.0);
        }
    }

    fn build_places() -> Vec<(String, PathBuf)> {
        let home = std::env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/tmp"));
        [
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
        .collect()
    }

    fn reload(&mut self) {
        self.places = Self::build_places();
        for path in &self.pins {
            self.places.push((extras::title(path), path.clone()));
        }
        for (label, mount) in discover_mounts() {
            if !self.places.iter().any(|(_, path)| *path == mount) {
                self.places.push((label, mount));
            }
        }
        if !self.places.iter().any(|(_, path)| path == Path::new("/")) {
            self.places.push(("Root /".into(), PathBuf::from("/")));
        }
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
                    SortKey::Name => a
                        .trash_name
                        .to_lowercase()
                        .cmp(&b.trash_name.to_lowercase()),
                    SortKey::Size => a.size.cmp(&b.size).then_with(|| {
                        a.trash_name
                            .to_lowercase()
                            .cmp(&b.trash_name.to_lowercase())
                    }),
                    SortKey::Modified => a.deleted_at.cmp(&b.deleted_at).then_with(|| {
                        a.trash_name
                            .to_lowercase()
                            .cmp(&b.trash_name.to_lowercase())
                    }),
                    SortKey::Type => a.orig_path.cmp(&b.orig_path).then_with(|| {
                        a.trash_name
                            .to_lowercase()
                            .cmp(&b.trash_name.to_lowercase())
                    }),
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
                    modified_at: fs::metadata(&e.file_path)
                        .ok()
                        .and_then(|m| m.modified().ok()),
                    is_hidden: e.trash_name.starts_with('.'),
                    mode: 0o644,
                    identity: None, // Trash operations revalidate their own metadata.
                    is_symlink: fs::symlink_metadata(&e.file_path)
                        .map(|m| m.file_type().is_symlink())
                        .unwrap_or(false),
                })
                .collect();
            self.trash_entries = entries;
            self.trash_items_count = self.trash_entries.len();
            self.rebuild_filter();
            return;
        }
        self.trash_entries.clear();
        match scan_dir(
            &self.cur_dir,
            self.show_hidden,
            self.sort_key,
            self.sort_asc,
        ) {
            Ok(list) => {
                self.items = list;
                self.rebuild_filter();
            }
            Err(e) => {
                self.items.clear();
                self.rebuild_filter();
                self.status_msg = Some(e);
            }
        }
    }

    fn toggle_pin(&mut self, path: PathBuf) {
        let mut pins = self.pins.clone();
        if pins.contains(&path) {
            pins.retain(|pin| pin != &path);
        } else {
            pins.push(path);
        }
        match state::save_pins(&state::pins_path(), &pins) {
            Ok(()) => {
                self.pins = pins;
                self.refresh_preserving_selection();
            }
            Err(error) => self.status_msg = Some(format!("Could not save bookmarks: {error}")),
        }
    }

    fn new_tab(&mut self, path: PathBuf) {
        self.save_pane();
        self.workspace.add(PaneState {
            cur_dir: path,
            ..PaneState::default()
        });
        self.restore_pane();
    }

    fn refresh_preserving_selection(&mut self) {
        let selected: HashSet<PathBuf> = self
            .selected_items()
            .iter()
            .map(|i| i.path.clone())
            .collect();
        let anchor = self
            .anchor_row
            .and_then(|row| self.filtered_indices.get(row))
            .map(|&i| self.items[i].path.clone());
        let old_scroll = self.scroll;
        self.reload();
        self.selected = self
            .filtered_indices
            .iter()
            .enumerate()
            .filter_map(|(row, &idx)| selected.contains(&self.items[idx].path).then_some(row))
            .collect();
        self.anchor_row = anchor
            .and_then(|path| {
                self.filtered_indices
                    .iter()
                    .position(|&index| self.items[index].path == path)
            })
            .or_else(|| self.selected.iter().min().copied());
        self.scroll = old_scroll.min(self.filtered_indices.len().saturating_sub(1));
    }

    fn refresh_other_pane(&mut self) {
        let index = self.workspace.active;
        if self.workspace.tabs[index].secondary.is_none() {
            return;
        }
        let status = self.status_msg.take();
        let focus = self.filter_focused;
        let path_edit = self.path_edit.take();
        let last_click = self.last_click.take();
        self.save_pane();
        self.workspace.tabs[index].right ^= true;
        self.restore_pane();
        self.save_pane();
        self.workspace.tabs[index].right ^= true;
        self.restore_pane();
        self.filter_focused = focus;
        self.path_edit = path_edit;
        self.last_click = last_click;
        self.status_msg = status.or(self.status_msg.take());
    }

    fn navigate_to_trash(&mut self) {
        if !self.in_trash {
            self.history_back.push(self.location());
            self.history_fwd.clear();
            self.load_location(Location {
                directory: self.cur_dir.clone(),
                trash: true,
            });
        }
    }

    fn location(&self) -> Location {
        Location {
            directory: self.cur_dir.clone(),
            trash: self.in_trash,
        }
    }

    fn load_location(&mut self, location: Location) {
        self.cur_dir = location.directory;
        self.in_trash = location.trash;
        self.path_edit = None;
        self.filter_focused = false;
        self.filter.clear();
        self.last_click = None;
        self.reload();
    }

    fn history_step(&mut self, forward: bool) {
        let current = self.location();
        let (from, to) = if forward {
            (&mut self.history_fwd, &mut self.history_back)
        } else {
            (&mut self.history_back, &mut self.history_fwd)
        };
        if let Some(next) = from.pop() {
            to.push(current);
            self.load_location(next);
        }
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

    fn batch<T: Send + 'static>(
        &mut self,
        label: &'static str,
        items: Vec<T>,
        tx: &mpsc::Sender<WorkerDone>,
        pipe: &SelfPipe,
        work: impl FnMut(&T) -> Result<(), String> + Send + 'static,
    ) {
        if items.is_empty() || self.progress.is_some() {
            return;
        }
        let progress = jobs::Progress::new(label, items.len());
        self.progress = Some(progress.clone());
        let (tx, pipe) = (tx.clone(), pipe.clone());
        std::thread::spawn(move || {
            let (completed, errors) = jobs::run_batch(items, &progress, &pipe, work);
            let _ = tx.send(WorkerDone::Batch {
                completed: completed.len(),
                errors,
            });
            pipe.wake();
        });
    }

    fn confirm_job(
        &mut self,
        action: ConfirmAction,
        tx: &mpsc::Sender<WorkerDone>,
        pipe: &SelfPipe,
    ) {
        match action {
            ConfirmAction::DeletePaths(paths) => {
                self.batch("Deleting", paths, tx, pipe, FileItem::delete_if_unchanged)
            }
            ConfirmAction::DeleteTrash(entries) => {
                self.batch("Deleting", entries, tx, pipe, trash_delete_permanent)
            }
            ConfirmAction::EmptyTrash(entries) => {
                self.batch("Emptying Trash", entries, tx, pipe, trash_delete_permanent)
            }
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

    fn navigate_to(&mut self, dir: PathBuf) {
        if !dir.is_dir() {
            self.status_msg = Some(format!("Not a folder: {}", dir.display()));
            return;
        }
        if self.in_trash || dir != self.cur_dir {
            self.history_back.push(self.location());
            self.history_fwd.clear();
        }
        self.load_location(Location {
            directory: dir,
            trash: false,
        });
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

    fn pathbar_end(&self, width: i32) -> i32 {
        extras::selection_actions(self, width)
            .first()
            .map_or(width - 120, |a| a.2.x - 5)
    }

    fn crumb_rects(&self, width: i32) -> Vec<(usize, String, PathBuf, Rect)> {
        let start = SIDEBAR_W + 32;
        let mut remaining = (self.pathbar_end(width) - 28) - start;
        let mut visible = Vec::new();
        for (i, (name, path)) in self.breadcrumbs().into_iter().enumerate().rev() {
            if remaining < 24 {
                break;
            }
            let w = (name.chars().count() as i32 * 7 + 16)
                .clamp(24, 150)
                .min(remaining);
            visible.push((i, name, path, Rect::new(0, TOOLBAR_H + 5, w, 24)));
            remaining -= w + 5;
        }
        visible.reverse();
        let mut x = start;
        for (_, _, _, rect) in &mut visible {
            rect.x = x;
            x += rect.width + 5;
        }
        visible
    }

    fn selected_items(&self) -> Vec<&FileItem> {
        let mut idxs: Vec<usize> = self.selected.iter().copied().collect();
        idxs.sort_unstable();
        idxs.into_iter()
            .filter_map(|row| {
                self.filtered_indices
                    .get(row)
                    .and_then(|&i| self.items.get(i))
            })
            .collect()
    }

    fn paste(&mut self, tx: mpsc::Sender<WorkerDone>, pipe: SelfPipe) {
        if self.in_trash || self.progress.is_some() {
            return;
        }
        let Some(clip) = &self.clip else { return };
        let paths = clip.paths.clone();
        let cut = clip.cut;
        self.start_transfer(paths, cut, tx, pipe);
    }

    fn start_transfer(
        &mut self,
        paths: Vec<PathBuf>,
        cut: bool,
        tx: mpsc::Sender<WorkerDone>,
        pipe: SelfPipe,
    ) {
        if !self.in_trash {
            self.transfer_to(paths, self.cur_dir.clone(), cut, tx, pipe);
        }
    }

    fn transfer_to(
        &mut self,
        paths: Vec<PathBuf>,
        dir: PathBuf,
        cut: bool,
        tx: mpsc::Sender<WorkerDone>,
        pipe: SelfPipe,
    ) {
        if self.progress.is_some() || paths.is_empty() {
            return;
        }
        let progress = jobs::Progress::new(if cut { "Moving" } else { "Copying" }, paths.len());
        self.progress = Some(progress.clone());
        std::thread::spawn(move || {
            let original = paths.clone();
            let destination = fs::canonicalize(&dir).ok();
            let (completed, errors) = jobs::run_batch(paths, &progress, &pipe, |src| {
                if cut
                    && destination.is_some()
                    && src.parent().and_then(|p| fs::canonicalize(p).ok()) == destination
                    && fs::symlink_metadata(src).is_ok()
                {
                    return Ok(());
                }
                let name = src.file_name().ok_or("Invalid filename")?;
                let dst = unique_copy_name(&dir, name);
                fsops::transfer(src, &dst, cut, &|| progress.cancelled())
            });
            let _ = tx.send(WorkerDone::FileJob {
                original,
                completed,
                errors,
                cut,
            });
            pipe.wake();
        });
    }

    fn apply_prompt(&mut self, kind: PromptKind, name: &str, orig: Option<PathBuf>) {
        if kind == PromptKind::Rename
            && orig
                .as_deref()
                .and_then(Path::file_name)
                .is_some_and(|old| old.to_string_lossy() == name)
        {
            return;
        }
        if name.is_empty() || name == "." || name == ".." || name.contains('/') {
            self.status_msg = Some("Enter a valid file name".into());
            return;
        }
        let target = self.cur_dir.join(name);
        let result = match kind {
            PromptKind::NewFolder => fs::create_dir(&target),
            PromptKind::NewFile => fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
                .map(|_| ()),
            PromptKind::Rename => match orig {
                Some(src) if src == target => Ok(()),
                Some(src) => fsops::rename_no_replace(&src, &target),
                None => Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "Missing source",
                )),
            },
        };
        match result {
            Ok(()) => {
                if kind == PromptKind::NewFile {
                    launch_app_with_args("rustx-notepad", &[&target]);
                }
                self.reload();
            }
            Err(err) => self.status_msg = Some(format!("Could not complete operation: {}", err)),
        }
    }

    fn visible_rows(&self, win_w: i32, win_h: i32) -> usize {
        let (left, right) = extras::active_bounds(self, win_w);
        self.view.visible(
            right - left - 20,
            win_h - TOOLBAR_H - PATHBAR_H - HEADER_H - STATUS_H,
        )
    }

    fn columns(&self, width: i32) -> usize {
        let (left, right) = extras::active_bounds(self, width);
        self.view.columns(right - left - 20)
    }

    fn modal_open(&self) -> bool {
        self.prompt.is_some() || self.confirm_modal.is_some() || self.props_item.is_some()
    }

    fn max_visible_places(win_h: i32) -> usize {
        let top = TOOLBAR_H + PATHBAR_H + 10;
        let bottom = win_h - STATUS_H - 52;
        ((bottom - top - 30) / 30).max(0) as usize
    }

    fn sidebar_range(&self, height: i32) -> std::ops::Range<usize> {
        let visible = self.places.len().min(Self::max_visible_places(height));
        let start = self.sidebar_scroll.min(self.places.len() - visible);
        start..start + visible
    }

    fn hit_test(&self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> HoverZone {
        if self.prompt.is_some() || self.confirm_modal.is_some() || self.props_item.is_some() {
            let (bw, bh) = if self.props_item.is_some() {
                PROPERTIES_MODAL_SIZE
            } else {
                ACTION_MODAL_SIZE
            };
            let Rect { x: bx, y: by, .. } = Rect::centered((win_w, win_h), (bw, bh));
            let y0 = by + self.modal_dy() + bh - 46;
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

        if ly < TAB_H {
            if lx < SIDEBAR_W {
                if lx < 42 {
                    return HoverZone::FilterInput;
                }
                if lx >= SIDEBAR_W - 42 && !self.in_trash {
                    return HoverZone::ToolBtn(1);
                }
                return HoverZone::None;
            }
            return extras::top_buttons(win_w)
                .iter()
                .position(|r| r.contains(lx, ly))
                .map_or(HoverZone::None, HoverZone::WindowTool);
        }
        if ly < TOOLBAR_H {
            if lx < SIDEBAR_W {
                return HoverZone::None;
            }
            for i in 0..NAV.len() {
                let x = nav_x(i);
                if (x..x + 32).contains(&lx) && (TAB_H + 8..TAB_H + 34).contains(&ly) {
                    return HoverZone::NavBtn(i);
                }
            }
            let (filter_x, filter_w) = filter_rect(win_w, self.in_trash);
            if filter_w >= 28 && lx >= filter_x && lx <= filter_x + filter_w && (TAB_H + 8..TAB_H + 34).contains(&ly)
            {
                return HoverZone::FilterInput;
            }
            for (id, bounds) in toolbar_actions(win_w, self.in_trash) {
                if bounds.contains(lx, ly) {
                    return HoverZone::ToolBtn(id);
                }
            }
            return HoverZone::None;
        }

        if ly < TOOLBAR_H + PATHBAR_H {
            if lx >= win_w - 112 && lx < win_w - 10 && ly >= TOOLBAR_H + 5 && ly < TOOLBAR_H + 29 {
                return HoverZone::View(((lx - (win_w - 112)) / 34) as usize);
            }
            if !self.in_trash {
                if self.path_edit.is_none() {
                    for (i, _, _, rect) in self.crumb_rects(win_w) {
                        if rect.contains(lx, ly) {
                            return HoverZone::PathSeg(i);
                        }
                    }
                }
                if lx >= SIDEBAR_W + 6 && lx < self.pathbar_end(win_w) {
                    return HoverZone::PathBarInput;
                }
            }
            return HoverZone::None;
        }

        if lx < SIDEBAR_W {
            let base_y = TOOLBAR_H + PATHBAR_H + 10;
            let places = self.sidebar_range(win_h);
            if ly >= base_y {
                let idx = ((ly - base_y) / 30) as usize;
                if idx < places.len() {
                    return HoverZone::Place(places.start + idx);
                }
                if idx == places.len() {
                    return HoverZone::TrashPlace;
                }
            }
            return HoverZone::None;
        }

        let (left, right) = extras::active_bounds(self, win_w);
        if !(left..right).contains(&lx) {
            return HoverZone::None;
        }
        let hy = TOOLBAR_H + PATHBAR_H;
        if self.view == ViewMode::Details && ly >= hy && ly < hy + HEADER_H {
            return HoverZone::ColHead(
                view::DetailsColumns::new(left, right, self.in_trash).sort_column(lx),
            );
        }

        let list_y = hy + HEADER_H + self.view_dy();
        let vis = self.visible_rows(win_w, win_h);
        if ly >= list_y && ly < win_h - STATUS_H {
            if lx < left + 6 || lx >= right - 10 {
                return HoverZone::None;
            }
            let index = if let Some((cw, ch)) = self.view.cell() {
                let x = lx - left - 10;
                let columns = self.columns(win_w);
                if x < 0 || x / cw >= columns as i32 {
                    return HoverZone::None;
                }
                if !(3..cw - 3).contains(&(x % cw)) || !(3..ch - 3).contains(&((ly - list_y) % ch))
                {
                    return HoverZone::None;
                }
                ((ly - list_y) / ch) as usize * columns + (x / cw) as usize
            } else {
                ((ly - list_y) / ROW_H) as usize
            };
            if index < vis && self.scroll + index < self.filtered_indices.len() {
                return HoverZone::Row(self.scroll + index);
            }
        }
        HoverZone::None
    }
}

fn run_archive_action(
    app: &mut FilesApp,
    flag: &'static str,
    path: PathBuf,
    tx: &mpsc::Sender<WorkerDone>,
    pipe: &SelfPipe,
) {
    use std::os::unix::process::CommandExt;
    if app.progress.is_some() {
        return;
    }
    let progress = jobs::Progress::new("Extracting", 1);
    app.progress = Some(progress.clone());
    let (tx, pipe) = (tx.clone(), pipe.clone());
    std::thread::spawn(move || {
        let (completed, errors) = jobs::run_batch(vec![path], &progress, &pipe, |path| {
            let mut child = Command::new(resolve_rustx_bin("rustx-archive"))
                .arg(flag)
                .arg(path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn()
                .map_err(|error| error.to_string())?;
            loop {
                if progress.cancelled() {
                    unsafe {
                        libc::kill(-(child.id() as i32), libc::SIGTERM);
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("Cancelled".into());
                }
                if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
                    return if status.success() {
                        Ok(())
                    } else {
                        Err(format!("Extraction failed: {status}"))
                    };
                }
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
        });
        let _ = tx.send(WorkerDone::Batch {
            completed: completed.len(),
            errors,
        });
        pipe.wake();
    });
}

fn dispatch_action(
    app: &mut FilesApp,
    win: &mut AppWindow,
    act: usize,
    tx: &mpsc::Sender<WorkerDone>,
    pipe: &SelfPipe,
) {
    let sel: Vec<FileItem> = app.selected_items().into_iter().cloned().collect();
    match act {
        1 => {
            if let Some(first) = sel.first() {
                if first.is_dir {
                    app.navigate_to(first.path.clone());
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
                run_archive_action(app, "--extract-here", first.path.clone(), tx, pipe);
            }
        }
        5 => {
            if let Some(first) = sel.first() {
                app.status_msg = Some("Extracting archive to subfolder...".into());
                run_archive_action(app, "--extract-to-subfolder", first.path.clone(), tx, pipe);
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
            match Command::new(&term)
                .current_dir(&target_dir)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(mut child) => {
                    std::thread::spawn(move || {
                        let _ = child.wait();
                    });
                }
                Err(error) => app.status_msg = Some(format!("Could not open Terminal: {error}")),
            }
        }
        8 | 9 => {
            let paths: Vec<PathBuf> = sel.iter().map(|i| i.path.clone()).collect();
            app.clip = Some(ClipOp {
                cut: act == 9,
                paths,
            });
            app.status_msg = Some(format!(
                "{} {} item(s)",
                if act == 9 { "Cut" } else { "Copied" },
                sel.len()
            ));
        }
        10 => {
            app.paste(tx.clone(), pipe.clone());
        }
        11 => {
            if let Some(first) = sel.first() {
                app.prompt = Some((
                    PromptKind::Rename,
                    first.name.clone(),
                    Some(first.path.clone()),
                ));
            }
        }
        12 => {
            let paths = sel.iter().map(|i| i.path.clone()).collect();
            app.start_transfer(paths, false, tx.clone(), pipe.clone());
        }
        13 => {
            if !sel.is_empty() {
                let paths: Vec<PathBuf> = sel.iter().map(|i| i.path.clone()).collect();
                app.batch("Moving to Trash", paths, &tx, &pipe, |path| {
                    trash_move(path).map(|_| ())
                });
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
                        send_toast(
                            "RustX Files",
                            "rustx-files",
                            "Wallpaper Set",
                            "Applied to desktop",
                            2600,
                        );
                    }
                    Err(err) => {
                        app.status_msg = Some(err);
                    }
                }
            }
        }
        17 => {
            if !sel.is_empty() {
                app.confirm_modal = Some(ConfirmAction::DeletePaths(sel));
            }
        }
        18 => {
            if let Some(first) = sel.first() {
                launch_app_with_args("rustx-documents", &[&first.path]);
            }
        }
        20 => {
            let sel_t = app.selected_trash_entries();
            app.batch("Restoring", sel_t, &tx, &pipe, |entry| {
                trash_restore(entry).map(|_| ())
            });
        }
        21 => {
            let sel_t = app.selected_trash_entries();
            if !sel_t.is_empty() {
                app.confirm_modal = Some(ConfirmAction::DeleteTrash(sel_t));
            }
        }
        22 => {
            if !app.trash_entries.is_empty() {
                app.confirm_modal = Some(ConfirmAction::EmptyTrash(app.trash_entries.clone()));
            }
        }
        23 => {
            if let Some(path) = app.menu_folder.take().or_else(|| {
                sel.first()
                    .filter(|item| item.is_dir)
                    .map(|item| item.path.clone())
            }) {
                app.toggle_pin(path);
            }
        }
        24 => {
            if let Some(item) = sel.first().filter(|item| !item.is_symlink && !item.is_dir) {
                match fsops::toggle_executable(&item.path) {
                    Ok(()) => app.refresh_preserving_selection(),
                    Err(error) => app.status_msg = Some(error.to_string()),
                }
            }
        }
        25 => app.prompt = Some((PromptKind::NewFolder, "New Folder".into(), None)),
        26 => app.prompt = Some((PromptKind::NewFile, "notes.txt".into(), None)),
        27 => {
            app.show_hidden ^= true;
            app.refresh_preserving_selection();
        }
        28..=31 => {
            let key = [
                SortKey::Name,
                SortKey::Type,
                SortKey::Size,
                SortKey::Modified,
            ][act - 28];
            app.sort_asc = app.sort_key != key || !app.sort_asc;
            app.sort_key = key;
            app.refresh_preserving_selection();
        }
        _ => {}
    }
}

fn main() {
    let mut start_in_trash = false;
    let mut start_dir_arg: Option<PathBuf> = None;
    for arg in std::env::args_os().skip(1) {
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
    let start_dir = std::path::absolute(&start_dir).unwrap_or(start_dir);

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
    let mut thumbs = thumbs::Thumbnails::new(pipe.clone());
    let (tx, rx) = mpsc::channel::<WorkerDone>();
    let (watch_tx, watch_rx) = watch::start(pipe.clone());
    let (other_watch_tx, other_watch_rx) = watch::start(pipe.clone());
    let mut watched: Option<PathBuf> = None;
    let mut other_watched = None;
    let mut shown_location = None;

    let mut app = FilesApp {
        cur_dir: start_dir.clone(),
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
        view: ViewMode::Details,
        disk_free: None,
        clip: None,
        progress: None,
        status_msg: None,
        hover: HoverZone::None,
        ctx_menu: None,
        prompt: None,
        confirm_modal: None,
        props_item: None,
        last_click: None,
        workspace: state::Workspace::new(PaneState {
            cur_dir: start_dir,
            ..PaneState::default()
        }),
        pins: state::load_pins(&state::pins_path()),
        preview: false,
        folder_sizes: extras::FolderSizes::new(pipe.clone()),
        gesture: None,
        menu_folder: None,
        sidebar_scroll: 0,
        springs: {
            let mut s = SpringPool::with_reduced_motion(load_reduced_motion());
            s.snap(S_TAB_IND_X, 8.0);
            s.snap(S_TAB_IND_W, 151.0);
            s.snap(S_VIEW_IND_X, (1080 - 112) as f32);
            s.snap(S_VIEW_XFADE, 1.0);
            s.snap(S_PREVIEW_SLIDE, 0.0);
            s.snap(S_ROW_HOV_CUR, 0.0);
            s.snap(S_ROW_HOV_PREV, 0.0);
            s.snap(S_PLACE_HOV_CUR, 0.0);
            s.snap(S_PLACE_HOV_PREV, 0.0);
            s.snap(S_BTN_PRESS, 0.0);
            s.snap(S_MENU_POP, 0.0);
            s.snap(S_MODAL_POP, 0.0);
            s.snap(S_PROGRESS_REVEAL, 0.0);
            s.snap(S_FILTER_FOCUS, 0.0);
            s
        },
        pressed: HoverZone::None,
        last_pressed: HoverZone::None,
        hover_cur_row: None,
        hover_prev_row: None,
        hover_cur_place: None,
        hover_prev_place: None,
        last_ptr: (-1, -1),
        spinner_phase: 0.0,
        spinner_last: None,
    };
    app.reload();
    {
        let (lw, _) = win.logical_size(&canvas);
        if let Some((_, rect)) = extras::tabs(&app, lw).find(|(i, _)| *i == app.workspace.active) {
            app.springs.snap(S_TAB_IND_X, rect.x as f32);
            app.springs.snap(S_TAB_IND_W, rect.width as f32);
        }
        app.springs.snap(S_VIEW_IND_X, (lw - 112) as f32);
    }
    win.set_title(&if app.in_trash {
        "Trash — RustX Files".to_string()
    } else {
        format!("{} — RustX Files", app.cur_dir.display())
    });

    let mut frame = AppFrame::default();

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
                WindowEvent::Resized => {
                    let (lw, _) = win.logical_size(&canvas);
                    if let Some((_, rect)) = extras::tabs(&app, lw).find(|(i, _)| *i == app.workspace.active) {
                        app.springs.snap(S_TAB_IND_X, rect.x as f32);
                        app.springs.snap(S_TAB_IND_W, rect.width as f32);
                    }
                    let view_idx = match app.view {
                        ViewMode::Details => 0,
                        ViewMode::Medium => 1,
                        ViewMode::Large => 2,
                    };
                    app.springs.snap(S_VIEW_IND_X, (lw - 112 + view_idx * 34) as f32);
                    frame.invalidate();
                    continue;
                }
                WindowEvent::SettingsChanged => {
                    app.springs.set_reduced_motion(load_reduced_motion());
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
                Event::MotionNotify(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);
                    app.last_ptr = (lx, ly);
                    if let Some(gesture) = &mut app.gesture {
                        gesture.to = (lx, ly);
                        if gesture.moved() && gesture.paths.is_empty() {
                            let band = gesture.rect();
                            let (left, right) = extras::active_bounds(&app, lw);
                            app.selected = (0..app.visible_rows(lw, lh))
                                .filter(|&offset| {
                                    let cell = extras::cell_rect(app.view, left, right, offset);
                                    cell.x < band.x + band.width
                                        && cell.x + cell.width > band.x
                                        && cell.y < band.y + band.height
                                        && cell.y + cell.height > band.y
                                })
                                .map(|offset| app.scroll + offset)
                                .filter(|&row| row < app.filtered_indices.len())
                                .collect();
                            app.anchor_row = app.selected.iter().min().copied();
                        }
                        frame.invalidate();
                    }
                    if app.ctx_menu.is_some() {
                        let mdy = app.menu_dy();
                        if let Some(ref mut menu) = app.ctx_menu {
                            if menu.set_hover(lx, ly - mdy) {
                                frame.invalidate();
                            }
                        }
                        continue;
                    }
                    let nh = app.hit_test(lx, ly, lw, lh);
                    if nh != app.hover {
                        app.set_hover_zone(nh);
                        win.set_cursor(match nh {
                            HoverZone::FilterInput | HoverZone::PathBarInput => AppCursor::Text,
                            HoverZone::None => AppCursor::Default,
                            _ => AppCursor::Pointer,
                        });
                        frame.invalidate();
                    } else if ly < TAB_H
                        || (app.preview && lx >= lw - extras::preview_width(&app, lw))
                        || (app.progress.is_some()
                            && extras::progress_rect(lw - extras::preview_width(&app, lw), lh)
                                .contains(lx, ly))
                    {
                        frame.invalidate();
                    }
                }
                Event::LeaveNotify(_) => {
                    app.last_ptr = (-1, -1);
                    if app.pressed != HoverZone::None {
                        app.pressed = HoverZone::None;
                        app.springs.set_target(S_BTN_PRESS, 0.0, PRESS);
                        frame.invalidate();
                    }
                    if app.hover != HoverZone::None {
                        app.set_hover_zone(HoverZone::None);
                        win.set_cursor(AppCursor::Default);
                        frame.invalidate();
                    }
                }
                Event::ButtonRelease(e) if e.detail == 1 => {
                    if app.pressed != HoverZone::None {
                        app.pressed = HoverZone::None;
                        app.springs.set_target(S_BTN_PRESS, 0.0, PRESS);
                        frame.invalidate();
                    }
                    if let Some(mut gesture) = app.gesture.take() {
                        gesture.to = win.to_logical(e.event_x, e.event_y);
                        let (lw, lh) = win.logical_size(&canvas);
                        if gesture.moved() && !gesture.paths.is_empty() {
                            app.last_click = None;
                            if let Some((target, _)) =
                                extras::drop_target(&app, gesture.to.0, gesture.to.1, lw, lh)
                            {
                                match target {
                                    extras::DropTarget::Directory(dir) => app.transfer_to(
                                        gesture.paths,
                                        dir,
                                        !e.state.contains(KeyButMask::CONTROL),
                                        tx.clone(),
                                        pipe.clone(),
                                    ),
                                    extras::DropTarget::Trash => app.batch(
                                        "Moving to Trash",
                                        gesture.paths,
                                        &tx,
                                        &pipe,
                                        |path| trash_move(path).map(|_| ()),
                                    ),
                                }
                            }
                        } else if !gesture.moved() {
                            if let Some(path) = gesture.activate {
                                app.last_click = None;
                                if path.is_dir() {
                                    app.navigate_to(path);
                                } else {
                                    open_file_in_rustx(&path);
                                }
                            } else if let Some(path) = gesture.collapse {
                                if let Some(row) = app
                                    .filtered_indices
                                    .iter()
                                    .position(|&i| app.items[i].path == path)
                                {
                                    app.selected.clear();
                                    app.selected.insert(row);
                                    app.anchor_row = Some(row);
                                }
                            }
                        }
                        frame.invalidate();
                    }
                }
                Event::ButtonPress(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);
                    let ctrl = e.state.contains(KeyButMask::CONTROL);
                    let shift = e.state.contains(KeyButMask::SHIFT);

                    if app.modal_open()
                        && (e.detail != 1 || app.hit_test(lx, ly, lw, lh) == HoverZone::None)
                    {
                        continue;
                    }
                    if app.ctx_menu.is_some() && matches!(e.detail, 4 | 5) {
                        continue;
                    }
                    if !app.modal_open() && app.ctx_menu.is_none() {
                        let canvas_end = lw - extras::preview_width(&app, lw);
                        if e.detail == 1 && app.progress.is_some() {
                            let dy = app.progress_dy();
                            let p0 = extras::progress_rect(canvas_end, lh);
                            let pr = Rect::new(p0.x, p0.y + dy, p0.width, p0.height);
                            if pr.contains(lx, ly) {
                                let c0 = extras::cancel_rect(canvas_end, lh);
                                let cr = Rect::new(c0.x, c0.y + dy, c0.width, c0.height);
                                if cr.contains(lx, ly) {
                                    if let Some(job) = &app.progress {
                                        job.cancel();
                                    }
                                    frame.invalidate();
                                }
                                continue;
                            }
                        }
                        if ly < TAB_H && e.detail == 1 {
                            if lx < SIDEBAR_W {
                                if lx < 42 {
                                    app.filter_focused = true;
                                    frame.invalidate();
                                } else if lx >= SIDEBAR_W - 42 && !app.in_trash {
                                    let hidden = if app.show_hidden {
                                        "Hide Hidden Files"
                                    } else {
                                        "Show Hidden Files"
                                    };
                                    let mut items = vec![
                                        ("New Folder".into(), 25, true),
                                        ("New Text File".into(), 26, true),
                                        (hidden.into(), 27, true),
                                    ];
                                    items.extend(
                                        [
                                            SortKey::Name,
                                            SortKey::Type,
                                            SortKey::Size,
                                            SortKey::Modified,
                                        ]
                                        .into_iter()
                                        .enumerate()
                                        .map(|(i, key)| {
                                            let direction = if app.sort_key != key {
                                                ""
                                            } else if app.sort_asc {
                                                " (ascending)"
                                            } else {
                                                " (descending)"
                                            };
                                            (
                                                format!("Sort by {}{direction}", key.label()),
                                                28 + i,
                                                true,
                                            )
                                        }),
                                    );
                                    app.ctx_menu = Some(extras::FileMenu::open(
                                        items,
                                        None,
                                        SIDEBAR_W - 180,
                                        TAB_H,
                                        lw,
                                        lh,
                                    ));
                                    frame.invalidate();
                                }
                                continue;
                            }
                            if let Some(index) = extras::top_buttons(lw)
                                .iter()
                                .position(|r| r.contains(lx, ly))
                            {
                                app.trigger_press(HoverZone::WindowTool(index));
                                match index {
                                    0 => app.new_tab(app.cur_dir.clone()),
                                    1 => {
                                        app.save_pane();
                                        let tab = &mut app.workspace.tabs[app.workspace.active];
                                        if tab.secondary.is_some() {
                                            if tab.right {
                                                tab.primary = tab.secondary.take().unwrap();
                                            }
                                            tab.secondary = None;
                                            tab.right = false;
                                        } else {
                                            tab.secondary = Some(tab.primary.clone());
                                        }
                                    }
                                    _ => {
                                        app.preview = !app.preview;
                                    }
                                }
                            } else if let Some((index, rect)) =
                                extras::tabs(&app, lw).find(|(_, rect)| rect.contains(lx, ly))
                            {
                                app.save_pane();
                                if lx >= rect.x + rect.width - 24 {
                                    if app.workspace.tabs.len() == 1 {
                                        should_exit = true;
                                        break;
                                    }
                                    app.workspace.close(index);
                                } else {
                                    app.workspace.active = index;
                                }
                                app.restore_pane();
                            }
                            frame.invalidate();
                            continue;
                        }
                        if ly >= TOOLBAR_H + PATHBAR_H && ly < lh - STATUS_H {
                            let drawer = extras::preview_width(&app, lw);
                            if drawer > 0 && lx >= lw - drawer {
                                if e.detail == 1 && !app.in_trash && !app.selected.is_empty() {
                                    let slide_dx = app.preview_slide_dx(drawer);
                                    if let Some((id, _)) = extras::preview_actions(lw, lh, drawer)
                                        .into_iter()
                                        .find(|(_, rect)| Rect::new(rect.x + slide_dx, rect.y, rect.width, rect.height).contains(lx, ly))
                                    {
                                        dispatch_action(&mut app, &mut win, id, &tx, &pipe);
                                        frame.invalidate();
                                    }
                                }
                                continue;
                            }
                            let (left, right) = extras::active_bounds(&app, lw);
                            if lx >= SIDEBAR_W
                                && !(left..right).contains(&lx)
                                && matches!(e.detail, 1..=5)
                            {
                                app.save_pane();
                                app.workspace.tabs[app.workspace.active].right ^= true;
                                app.restore_pane();
                                frame.invalidate();
                            }
                        }
                        if e.detail == 1 {
                            if let Some((id, _, _)) = extras::selection_actions(&app, lw)
                                .into_iter()
                                .find(|(_, _, rect)| rect.contains(lx, ly))
                            {
                                dispatch_action(&mut app, &mut win, id, &tx, &pipe);
                                frame.invalidate();
                                continue;
                            }
                        }
                        let hit = app.hit_test(lx, ly, lw, lh);
                        if e.detail == 2 && !app.in_trash {
                            let path = match hit {
                                HoverZone::Row(row) => app
                                    .filtered_indices
                                    .get(row)
                                    .map(|&i| &app.items[i])
                                    .filter(|item| item.is_dir)
                                    .map(|item| item.path.clone()),
                                HoverZone::Place(index) => Some(app.places[index].1.clone()),
                                HoverZone::PathSeg(index) => {
                                    app.breadcrumbs().get(index).map(|(_, p)| p.clone())
                                }
                                _ => None,
                            };
                            if let Some(path) = path {
                                app.new_tab(path);
                                frame.invalidate();
                            }
                            continue;
                        }
                        if e.detail == 3 {
                            if let HoverZone::Place(index) = hit {
                                let path = app.places[index].1.clone();
                                let label = if app.pins.contains(&path) {
                                    "Unpin from Sidebar"
                                } else {
                                    "Pin to Sidebar"
                                };
                                app.menu_folder = Some(path);
                                app.ctx_menu = Some(extras::FileMenu::open(
                                    vec![(label.into(), 23, true)],
                                    None,
                                    lx,
                                    ly,
                                    lw,
                                    lh,
                                ));
                                frame.invalidate();
                                continue;
                            }
                        }
                    }

                    if e.detail == 4 || e.detail == 5 {
                        if ly < TAB_H && !app.modal_open() {
                            let index = if e.detail == 4 {
                                app.workspace.active.saturating_sub(1)
                            } else {
                                (app.workspace.active + 1).min(app.workspace.tabs.len() - 1)
                            };
                            if index != app.workspace.active {
                                app.save_pane();
                                app.workspace.active = index;
                                app.restore_pane();
                                frame.invalidate();
                            }
                            continue;
                        }
                        if lx < SIDEBAR_W && ly >= TOOLBAR_H + PATHBAR_H {
                            let range = app.sidebar_range(lh);
                            let max = app.places.len() - range.len();
                            app.sidebar_scroll = if e.detail == 4 {
                                range.start.saturating_sub(2)
                            } else {
                                (range.start + 2).min(max)
                            };
                            frame.invalidate();
                            continue;
                        }
                        let vis = app.visible_rows(lw, lh);
                        let cols = app.columns(lw);
                        let max_s = app
                            .filtered_indices
                            .len()
                            .saturating_sub(vis)
                            .div_ceil(cols)
                            * cols;
                        let step = if app.view == ViewMode::Details {
                            3
                        } else {
                            cols
                        };
                        let next = if e.detail == 4 {
                            app.scroll.saturating_sub(step)
                        } else {
                            (app.scroll + step).min(max_s)
                        };
                        if next != app.scroll {
                            app.scroll = next;
                            frame.invalidate();
                        }
                        continue;
                    }

                    if let Some(menu) = app.ctx_menu.take() {
                        let mdy = app.menu_dy();
                        if let Some(act) = menu.hit(lx, ly - mdy).filter(|_| e.detail == 1) {
                            dispatch_action(&mut app, &mut win, act, &tx, &pipe);
                            app.menu_folder = None;
                            frame.invalidate();
                            continue;
                        }
                        app.menu_folder = None;
                        frame.invalidate();
                        if menu.contains(lx, ly - mdy) {
                            continue;
                        }
                    }

                    if !app.modal_open()
                        && e.detail == 3
                        && ly >= TOOLBAR_H + PATHBAR_H + HEADER_H
                        && lx >= SIDEBAR_W
                        && ly < lh - STATUS_H
                    {
                        app.menu_folder = None;
                        if let HoverZone::Row(row) = app.hit_test(lx, ly, lw, lh) {
                            if !app.selected.contains(&row) {
                                app.selected.clear();
                                app.selected.insert(row);
                                app.anchor_row = Some(row);
                            }
                        } else {
                            app.selected.clear();
                            app.anchor_row = None;
                        }
                        let sel = app.selected_items();
                        let has_sel = !sel.is_empty();
                        let one = sel.len() == 1;
                        let mut items = Vec::new();
                        if app.in_trash {
                            items.push(("Restore".into(), 20, has_sel));
                            items.push(("Delete Permanently...".into(), 21, has_sel));
                            items.push((
                                "Empty Trash...".into(),
                                22,
                                !app.trash_entries.is_empty(),
                            ));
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
                            items.push(("Open Terminal Here".into(), 7, true));
                            if !has_sel {
                                items.push(("New Folder".into(), 25, true));
                                items.push(("New Text File".into(), 26, true));
                            }
                            if one && sel[0].is_dir {
                                let label = if app.pins.contains(&sel[0].path) {
                                    "Unpin from Sidebar"
                                } else {
                                    "Pin to Sidebar"
                                };
                                items.push((label.into(), 23, true));
                            }
                            if has_sel {
                                items.push(("Duplicate".into(), 12, true));
                                items.push(("Delete Permanently...".into(), 17, true));
                            }
                            if one {
                                items.push(("Copy Path".into(), 14, true));
                                items.push(("Properties".into(), 15, true));
                            }
                        }
                        let strip = (!app.in_trash).then_some([
                            (9, has_sel),
                            (8, has_sel),
                            (10, app.clip.is_some()),
                            (11, one),
                            (13, has_sel),
                        ]);
                        app.ctx_menu = Some(extras::FileMenu::open(items, strip, lx, ly, lw, lh));
                        frame.invalidate();
                        continue;
                    }

                    if e.detail == 1 {
                        app.status_msg = None;
                        let hit = app.hit_test(lx, ly, lw, lh);
                        let (left, right) = extras::active_bounds(&app, lw);
                        if !app.modal_open()
                            && (left..right).contains(&lx)
                            && (TOOLBAR_H + PATHBAR_H + HEADER_H..lh - STATUS_H).contains(&ly)
                        {
                            match hit {
                                HoverZone::Row(row) if !app.in_trash && !shift => {
                                    let paths = if app.selected.contains(&row) {
                                        app.selected_items()
                                            .into_iter()
                                            .map(|item| item.path.clone())
                                            .collect()
                                    } else {
                                        vec![app.items[app.filtered_indices[row]].path.clone()]
                                    };
                                    app.gesture = Some(extras::Gesture {
                                        from: (lx, ly),
                                        to: (lx, ly),
                                        paths,
                                        collapse: (!ctrl
                                            && app.selected.len() > 1
                                            && app.selected.contains(&row))
                                        .then(|| app.items[app.filtered_indices[row]].path.clone()),
                                        activate: None,
                                    });
                                }
                                HoverZone::None => {
                                    app.gesture = Some(extras::Gesture {
                                        from: (lx, ly),
                                        to: (lx, ly),
                                        paths: Vec::new(),
                                        collapse: None,
                                        activate: None,
                                    });
                                }
                                _ => {}
                            }
                        }
                        app.filter_focused = hit == HoverZone::FilterInput;
                        if hit != HoverZone::PathBarInput {
                            app.path_edit = None;
                        }
                        if matches!(
                            hit,
                            HoverZone::NavBtn(_)
                                | HoverZone::ToolBtn(_)
                                | HoverZone::View(_)
                                | HoverZone::ModalCancel
                                | HoverZone::ModalOk
                        ) {
                            app.trigger_press(hit);
                        } else {
                            app.pressed = HoverZone::None;
                        }
                        match hit {
                            HoverZone::ModalCancel => {
                                app.prompt = None;
                                app.confirm_modal = None;
                                app.props_item = None;
                            }
                            HoverZone::ModalOk => {
                                if let Some((kind, txt, orig)) = app.prompt.take() {
                                    app.apply_prompt(kind, &txt, orig);
                                } else if let Some(action) = app.confirm_modal.take() {
                                    app.confirm_job(action, &tx, &pipe);
                                } else {
                                    app.props_item = None;
                                }
                            }
                            HoverZone::Place(idx) => {
                                if let Some((_, p)) = app.places.get(idx).cloned() {
                                    app.navigate_to(p);
                                    win.set_title(&format!(
                                        "{} — RustX Files",
                                        app.cur_dir.display()
                                    ));
                                }
                            }
                            HoverZone::TrashPlace => {
                                app.navigate_to_trash();
                                win.set_title("Trash — RustX Files");
                            }
                            HoverZone::NavBtn(0) => app.history_step(false),
                            HoverZone::NavBtn(1) => app.history_step(true),
                            HoverZone::NavBtn(2) => {
                                if !app.in_trash {
                                    if let Some(parent) =
                                        app.cur_dir.parent().map(|p| p.to_path_buf())
                                    {
                                        app.navigate_to(parent);
                                        win.set_title(&format!(
                                            "{} — RustX Files",
                                            app.cur_dir.display()
                                        ));
                                    }
                                }
                            }
                            HoverZone::NavBtn(3) => {
                                app.reload();
                            }
                            HoverZone::ToolBtn(0) => {
                                if app.in_trash {
                                    dispatch_action(&mut app, &mut win, 20, &tx, &pipe);
                                } else {
                                    dispatch_action(&mut app, &mut win, 25, &tx, &pipe);
                                }
                            }
                            HoverZone::ToolBtn(1) => {
                                if app.in_trash {
                                    dispatch_action(&mut app, &mut win, 21, &tx, &pipe);
                                } else {
                                    let hidden = if app.show_hidden {
                                        "Hide Hidden Files"
                                    } else {
                                        "Show Hidden Files"
                                    };
                                    let mut items = vec![
                                        ("New Text File".into(), 26, true),
                                        (hidden.into(), 27, true),
                                    ];
                                    items.extend(
                                        [
                                            SortKey::Name,
                                            SortKey::Type,
                                            SortKey::Size,
                                            SortKey::Modified,
                                        ]
                                        .into_iter()
                                        .enumerate()
                                        .map(|(i, key)| {
                                            let direction = if app.sort_key != key {
                                                ""
                                            } else if app.sort_asc {
                                                " (ascending)"
                                            } else {
                                                " (descending)"
                                            };
                                            (
                                                format!("Sort by {}{direction}", key.label()),
                                                28 + i,
                                                true,
                                            )
                                        }),
                                    );
                                    app.ctx_menu = Some(extras::FileMenu::open(
                                        items, None, lx, TOOLBAR_H, lw, lh,
                                    ));
                                }
                            }
                            HoverZone::ToolBtn(2) => {
                                dispatch_action(&mut app, &mut win, 22, &tx, &pipe)
                            }
                            HoverZone::ToolBtn(3) => {
                                app.sort_key = app.sort_key.next();
                                app.reload();
                            }
                            HoverZone::PathSeg(idx) => {
                                if let Some((_, p)) = app.breadcrumbs().get(idx) {
                                    app.navigate_to(p.clone());
                                    win.set_title(&format!(
                                        "{} — RustX Files",
                                        app.cur_dir.display()
                                    ));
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
                            HoverZone::View(i) => {
                                let next_view =
                                    [ViewMode::Details, ViewMode::Medium, ViewMode::Large][i];
                                if app.view != next_view {
                                    app.view = next_view;
                                    app.springs.snap(S_VIEW_XFADE, 0.0);
                                    app.springs.set_target(S_VIEW_XFADE, 1.0, SNAPPY);
                                }
                                app.scroll = 0;
                            }
                            HoverZone::Row(row) => {
                                let now = std::time::Instant::now();
                                let path = &app.items[app.filtered_indices[row]].path;
                                let dbl = app.last_click.as_ref().is_some_and(|(previous, t)| {
                                    previous == path && now.duration_since(*t).as_millis() < 400
                                });
                                app.last_click = (!ctrl && !shift).then(|| (path.clone(), now));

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
                                    if !app.selected.contains(&row) || dbl {
                                        app.selected.clear();
                                        app.selected.insert(row);
                                    }
                                    app.anchor_row = Some(row);
                                    if dbl {
                                        if app.in_trash {
                                            app.status_msg = Some("Click Restore or right-click to recover trashed items".into());
                                        } else if let Some(gesture) = &mut app.gesture {
                                            gesture.activate = Some(
                                                app.items[app.filtered_indices[row]].path.clone(),
                                            );
                                        }
                                    }
                                }
                            }
                            HoverZone::FilterInput
                            | HoverZone::None
                            | HoverZone::NavBtn(_)
                            | HoverZone::ToolBtn(_)
                            | HoverZone::WindowTool(_) => {
                                if hit == HoverZone::None {
                                    app.selected.clear();
                                }
                            }
                        }
                        frame.invalidate();
                    }
                }
                Event::KeyPress(e) => {
                    let shift = e.state.contains(KeyButMask::SHIFT);
                    let ctrl = e.state.contains(KeyButMask::CONTROL);
                    let (sym, ch) = win.keymap.keycode_to_key(e.detail, shift);
                    if sym == KEY_ESCAPE && (app.ctx_menu.is_some() || app.gesture.is_some()) {
                        app.ctx_menu = None;
                        app.gesture = None;
                        app.menu_folder = None;
                        frame.invalidate();
                        continue;
                    }
                    if app.ctx_menu.is_some() || app.gesture.is_some() {
                        continue;
                    }

                    if let Some((kind, ref mut txt, ref mut orig)) = app.prompt {
                        if sym == KEY_ESCAPE {
                            app.prompt = None;
                        } else if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                            let name = std::mem::take(txt);
                            let k = kind;
                            let o = orig.take();
                            app.prompt = None;
                            app.apply_prompt(k, &name, o);
                        } else if sym == KEY_BACKSPACE {
                            txt.pop();
                        } else if let Some(c) = ch {
                            if !c.is_control() && c != '/' {
                                txt.push(c);
                            }
                        }
                        frame.invalidate();
                        continue;
                    }

                    if app.confirm_modal.is_some() {
                        if sym == KEY_ESCAPE {
                            app.confirm_modal = None;
                        } else if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                            if let Some(action) = app.confirm_modal.take() {
                                app.confirm_job(action, &tx, &pipe);
                            }
                        }
                        frame.invalidate();
                        continue;
                    }

                    if app.props_item.is_some() {
                        if matches!(sym, KEY_ESCAPE | KEY_RETURN | KEY_KP_ENTER) {
                            app.props_item = None;
                            frame.invalidate();
                        }
                        continue;
                    }

                    if let Some(ref mut edit) = app.path_edit {
                        if sym == KEY_ESCAPE {
                            app.path_edit = None;
                        } else if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                            let target = app.cur_dir.join(edit.as_str());
                            app.path_edit = None;
                            app.navigate_to(target);
                            win.set_title(&format!("{} — RustX Files", app.cur_dir.display()));
                        } else if sym == KEY_BACKSPACE {
                            edit.pop();
                        } else if let Some(c) = ch {
                            if !c.is_control() {
                                edit.push(c);
                            }
                        }
                        frame.invalidate();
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
                        frame.invalidate();
                        continue;
                    }

                    if ctrl && matches!(sym, 0x61 | 0x41) {
                        app.selected = (0..app.filtered_indices.len()).collect();
                        frame.invalidate();
                    } else if ctrl && matches!(sym, 0x63 | 0x43 | 0x78 | 0x58) && !app.in_trash {
                        let paths: Vec<_> = app
                            .selected_items()
                            .iter()
                            .map(|i| i.path.clone())
                            .collect();
                        if !paths.is_empty() {
                            app.clip = Some(ClipOp {
                                cut: matches!(sym, 0x78 | 0x58),
                                paths,
                            });
                            app.status_msg = Some("Selection ready to paste".into());
                        }
                        frame.invalidate();
                    } else if ctrl && matches!(sym, 0x76 | 0x56) {
                        app.paste(tx.clone(), pipe.clone());
                        frame.invalidate();
                    } else if sym == 0xffbf && !app.in_trash {
                        if let Some(item) = app.selected_items().first() {
                            app.prompt = Some((
                                PromptKind::Rename,
                                item.name.clone(),
                                Some(item.path.clone()),
                            ));
                        }
                        frame.invalidate();
                    } else if sym == KEY_ESCAPE {
                        if app.ctx_menu.take().is_none() {
                            app.filter.clear();
                            app.rebuild_filter();
                        }
                        frame.invalidate();
                    } else if matches!(
                        sym,
                        KEY_UP | KEY_DOWN | KEY_LEFT | KEY_RIGHT | KEY_HOME | KEY_END
                    ) && !app.filtered_indices.is_empty()
                    {
                        let (lw, lh) = win.logical_size(&canvas);
                        let cols = app.columns(lw);
                        let current = app
                            .anchor_row
                            .unwrap_or(0)
                            .min(app.filtered_indices.len() - 1);
                        let row = match sym {
                            KEY_HOME => 0,
                            KEY_END => app.filtered_indices.len() - 1,
                            KEY_UP => current.saturating_sub(cols),
                            KEY_DOWN => (current + cols).min(app.filtered_indices.len() - 1),
                            KEY_LEFT => current.saturating_sub(1),
                            _ => (current + 1).min(app.filtered_indices.len() - 1),
                        };
                        app.selected.clear();
                        app.selected.insert(row);
                        app.anchor_row = Some(row);
                        let vis = app.visible_rows(lw, lh);
                        if row < app.scroll {
                            app.scroll = row / cols * cols;
                        } else if row >= app.scroll + vis {
                            app.scroll = (row / cols + 1).saturating_sub(vis / cols) * cols;
                        }
                        frame.invalidate();
                    } else if (sym == KEY_RETURN || sym == KEY_KP_ENTER) && !app.in_trash {
                        if let Some(item) = app.selected_items().first().cloned().cloned() {
                            if item.is_dir {
                                app.navigate_to(item.path);
                                win.set_title(&format!("{} — RustX Files", app.cur_dir.display()));
                            } else {
                                open_file_in_rustx(&item.path);
                            }
                        }
                        frame.invalidate();
                    } else if sym == KEY_DELETE && !app.selected.is_empty() {
                        if app.in_trash {
                            let sel_t = app.selected_trash_entries();
                            if !sel_t.is_empty() {
                                app.confirm_modal = Some(ConfirmAction::DeleteTrash(sel_t));
                            }
                        } else if shift {
                            dispatch_action(&mut app, &mut win, 17, &tx, &pipe);
                        } else {
                            let paths: Vec<PathBuf> = app
                                .selected_items()
                                .into_iter()
                                .map(|i| i.path.clone())
                                .collect();
                            app.batch("Moving to Trash", paths, &tx, &pipe, |path| {
                                trash_move(path).map(|_| ())
                            });
                        }
                        frame.invalidate();
                    } else if sym == KEY_BACKSPACE {
                        if app.in_trash {
                            app.navigate_to(app.cur_dir.clone());
                            frame.invalidate();
                        } else if let Some(parent) = app.cur_dir.parent().map(|p| p.to_path_buf()) {
                            app.navigate_to(parent);
                            win.set_title(&format!("{} — RustX Files", app.cur_dir.display()));
                            frame.invalidate();
                        }
                    }
                }
                _ => {}
            }
        }

        let mut job_finished = false;
        while let Ok(msg) = rx.try_recv() {
            match msg {
                WorkerDone::Batch { completed, errors } => {
                    let job = app.progress.take();
                    let cancelled = job.as_ref().is_some_and(|job| job.cancelled());
                    if !cancelled
                        && completed == 1
                        && errors.is_empty()
                        && job.is_some_and(|job| job.label == "Extracting")
                    {
                        send_toast(
                            "RustX Files",
                            "rustx-files",
                            "Archive Extracted",
                            "Extraction complete",
                            2600,
                        );
                    }
                    app.refresh_preserving_selection();
                    app.status_msg = Some(extras::job_result(completed, errors, cancelled));
                }
                WorkerDone::FileJob {
                    original,
                    completed,
                    errors,
                    cut,
                } => {
                    let cancelled = app.progress.take().is_some_and(|job| job.cancelled());
                    if cut {
                        if let Some(clip) = &mut app.clip {
                            if clip.cut && clip.paths == original {
                                let moved: HashSet<_> = completed.iter().collect();
                                clip.paths.retain(|p| !moved.contains(p));
                                if clip.paths.is_empty() {
                                    app.clip = None;
                                }
                            }
                        }
                    }
                    app.refresh_preserving_selection();
                    app.status_msg = Some(extras::job_result(completed.len(), errors, cancelled));
                }
            }
            job_finished = true;
            frame.invalidate();
        }
        let desired = Some(if app.in_trash {
            rustx_common::trash::trash_info_dir()
        } else {
            app.cur_dir.clone()
        });
        let tab = &app.workspace.tabs[app.workspace.active];
        let other_desired = tab.secondary.as_ref().map(|right| {
            if tab.right {
                tab.primary.watched_path()
            } else {
                right.watched_path()
            }
        });
        let mut refresh_other = job_finished;
        while let Ok(path) = other_watch_rx.try_recv() {
            refresh_other |= other_desired.as_ref() == Some(&path);
        }
        if refresh_other {
            app.refresh_other_pane();
            frame.invalidate();
        }
        let mut refresh = false;
        while let Ok(path) = watch_rx.try_recv() {
            refresh |= desired.as_ref() == Some(&path);
        }
        if refresh {
            app.refresh_preserving_selection();
            frame.invalidate();
        }
        let (lw, lh) = win.logical_size(&canvas);
        let cols = app.columns(lw);
        let max_scroll = app
            .filtered_indices
            .len()
            .saturating_sub(app.visible_rows(lw, lh))
            .div_ceil(cols)
            * cols;
        app.scroll = (app.scroll / cols * cols).min(max_scroll);
        if watched != desired {
            let _ = watch_tx.send(desired.clone());
            watched = desired;
        }
        if other_watched != other_desired {
            let _ = other_watch_tx.send(other_desired.clone());
            other_watched = other_desired;
        }
        let location = (app.cur_dir.clone(), app.in_trash);
        if shown_location.as_ref() != Some(&location) {
            win.set_title(&if app.in_trash {
                "Trash — RustX Files".into()
            } else {
                format!("{} — RustX Files", app.cur_dir.display())
            });
            shown_location = Some(location);
        }

        if x11_broken || should_exit {
            if let Some(job) = &app.progress {
                job.cancel();
            }
            break;
        }
        if thumbs.collect() {
            frame.invalidate();
        }
        let inspected_folder = if app.preview {
            app.selected_items()
                .first()
                .filter(|item| item.is_dir && !item.is_symlink)
                .map(|item| (item.path.clone(), item.modified_at))
        } else {
            None
        };
        app.folder_sizes.request(inspected_folder);
        if app.folder_sizes.collect() {
            frame.invalidate();
        }
        let (lw, _) = win.logical_size(&canvas);
        app.sync_springs(lw);
        let was_anim = app.springs.any_active();
        let still_anim = app.springs.tick();
        let busy_anim = app.progress.is_some() && !app.springs.reduced_motion;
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
        if was_anim || still_anim || busy_anim {
            frame.invalidate();
        }
        frame.present(&win, &mut canvas, |canvas| {
            let (lw, lh) = win.logical_size(canvas);
            ui::draw_app(
                canvas,
                &mut fonts,
                &mut thumbs,
                &mut app,
                lw,
                lh,
                win.win_scale,
                win.accent,
            );
        });
        let timeout = next_poll_timeout_ms(app.springs.any_active() || busy_anim, -1);
        if win.wait_for_work(Some(&pipe), timeout).is_none() {
            break;
        }
    }
    if let Some(job) = &app.progress {
        // Close the window immediately, but let a worker discard a staged
        // copy or finish its current Trash transaction before process exit.
        job.cancel();
        drop(win);
        drop(tx);
        let _ = rx.recv();
    }
}
