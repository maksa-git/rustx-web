mod backend;

use backend::{
    add_files_to_archive, archive_stem, create_archive, detect_backends, extract_archive,
    list_archive, test_archive, ArchiveEntry, ArchiveStats, BackendCaps, CreateFormat,
};
use rustx_common::app::{
    draw_btn, draw_input, draw_primary_btn, draw_status_bar, draw_vscrollbar, fmt_bytes,
    wait_x11_or_pipe, AppCursor, AppWindow, ContextMenu, FileDialog, FileDialogMode,
    FileDialogOutcome, SelfPipe, KEY_BACKSPACE, KEY_ESCAPE, KEY_KP_ENTER, KEY_RETURN,
};
use rustx_common::gfx::{union_expose_rect, Canvas, FontCache, ScaledCanvas};
use rustx_common::notify::send_toast;
use rustx_common::theme::AccentPalette;
use rustx_media::classify::{open_file_in_rustx, spawn_pkg_install};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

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
    Loaded(Result<(ArchiveStats, Vec<ArchiveEntry>), String>),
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
    ctx_menu: Option<ContextMenu>,
    dialog: Option<(FileDialog, DialogPurpose)>,
    create_modal: Option<CreateModal>,
    last_click: Option<(usize, std::time::Instant)>,
}

impl ArchiveApp {
    fn rebuild_rows(&mut self) {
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

    fn hit_test(&self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> HoverZone {
        if self.create_modal.is_some() {
            let (bw, bh) = (440, 232);
            let (bx, by) = ((win_w - bw) / 2, (win_h - bh) / 2);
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
            let mut x = 10;
            for (i, &w) in [56, 86, 86, 86, 76, 52].iter().enumerate() {
                if lx >= x && lx <= x + w && ly >= 8 && ly <= 34 {
                    return HoverZone::ToolBtn(i);
                }
                x += w + 6;
            }
            if (!self.caps.has_7z || !self.caps.has_unrar) && lx >= win_w - 134 && lx <= win_w - 10 && ly >= 8 && ly <= 34 {
                return HoverZone::InstallTools;
            }
            return HoverZone::None;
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
        let _ = tx.send(WorkerMsg::Loaded(list_archive(&path)));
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
        let mut cb = |done: usize, total: usize, name: &str| {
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
        let mut cb = |done: usize, total: usize, name: &str| {
            let _ = tx.send(WorkerMsg::Progress(done, total, name.to_string()));
            pipe.wake();
        };
        let res = create_archive(&dest_archive, &sources, fmt, &mut cb)
            .map(|()| format!("Created {}", dest_archive.display()));
        if let Ok(ref msg) = res {
            send_toast("RustX Archive", "rustx-archive", "Archive Created", msg, 3000);
        }
        let _ = tx.send(WorkerMsg::OpDone(res));
        pipe.wake();
    });
}

fn draw_app(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    app: &ArchiveApp,
    win_w: i32,
    win_h: i32,
    scale: f32,
    accent: AccentPalette,
) {
    canvas.clear(accent.bg_base);
    let mut sc = ScaledCanvas::new(canvas, scale);

    // Toolbar
    sc.fill_rect(0, 0, win_w, TOOLBAR_H, accent.bg_header, 255);
    sc.fill_rect(0, TOOLBAR_H - 1, win_w, 1, accent.border_hairline, 255);
    let mut x = 10;
    let labels = [("Open", 56), ("New Archive", 86), ("Extract All", 86), ("Extract Sel", 86), ("Add Files", 76), ("Test", 52)];
    for (i, (lbl, w)) in labels.iter().enumerate() {
        draw_btn(&mut sc, fonts, x, 8, *w, 26, lbl, app.hover == HoverZone::ToolBtn(i), false, accent);
        x += *w + 6;
    }
    if !app.caps.has_7z || !app.caps.has_unrar {
        draw_primary_btn(&mut sc, fonts, win_w - 134, 8, 124, 26, "Install 7z/RAR", app.hover == HoverZone::InstallTools, accent);
    }

    // Banner
    let by = TOOLBAR_H;
    sc.fill_rect(0, by, win_w, BANNER_H, accent.surface, 255);
    sc.fill_rect(0, by + BANNER_H - 1, win_w, 1, accent.border_hairline, 255);
    if let Some(ref st) = app.stats {
        let name = app
            .archive_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("Archive");
        sc.draw_text_bold(fonts, name, 14, by + 24, 13.5, accent.text_primary);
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
        let iw = sc.measure_text(fonts, &info, 11.0);
        sc.draw_text(fonts, &info, (win_w - iw - 14).max(200), by + 24, 11.0, accent.text_secondary);
    } else {
        sc.draw_text(
            fonts,
            "Open any .zip, .7z, .rar, .tar.gz, .tar.xz archive or create a new one",
            14,
            by + 24,
            12.0,
            accent.text_secondary,
        );
    }

    // Inner path + Flat + Filter
    let ny = by + BANNER_H;
    sc.fill_rect(0, ny, win_w, NAV_H, accent.bg_sidebar, 255);
    sc.fill_rect(0, ny + NAV_H - 1, win_w, 1, accent.border_hairline, 255);
    let inner_disp = if app.inner_dir.is_empty() {
        "Archive Root /".to_string()
    } else {
        format!("/ {}", app.inner_dir)
    };
    sc.draw_text(fonts, &inner_disp, 14, ny + 19, 11.0, accent.soft_fg);
    draw_btn(&mut sc, fonts, win_w - 258, ny + 3, 62, 24, "Flat", app.hover == HoverZone::FlatToggle, app.flat_view, accent);
    draw_input(&mut sc, fonts, win_w - 190, ny + 3, 180, 24, &app.filter, "Filter entries...", app.filter_focused, accent);

    // Header
    let hy = ny + NAV_H;
    sc.fill_rect(0, hy, win_w, HEADER_H, accent.bg_header, 255);
    sc.fill_rect(0, hy + HEADER_H - 1, win_w, 1, accent.border_hairline, 255);
    sc.draw_text_bold(fonts, "Entry Name", 16, hy + 17, 10.5, accent.text_secondary);
    sc.draw_text_bold(fonts, "Size", win_w - 220, hy + 17, 10.5, accent.text_secondary);
    sc.draw_text_bold(fonts, "Packed", win_w - 120, hy + 17, 10.5, accent.text_secondary);

    // Rows (M3 14px pill highlights)
    let list_y = hy + HEADER_H;
    let vis = ArchiveApp::visible_rows(win_h);
    for r in 0..vis {
        let Some(row) = app.rows.get(app.scroll + r) else { break };
        let ridx = app.scroll + r;
        let ry = list_y + (r as i32) * ROW_H;
        let sel = app.selected.contains(&ridx);
        let hov = app.hover == HoverZone::Row(ridx);
        if sel {
            sc.fill_rounded_rect(8, ry + 2, win_w - 24, ROW_H - 4, 14, accent.soft_bg, 255);
            sc.stroke_rounded_rect(8, ry + 2, win_w - 24, ROW_H - 4, 14, accent.primary, 175);
        } else if hov {
            sc.fill_rounded_rect(8, ry + 2, win_w - 24, ROW_H - 4, 14, accent.surface_elevated, 255);
        }
        let (bcol, bfg) = if row.is_dir {
            (accent.primary, accent.on_primary)
        } else {
            (accent.tertiary_bg, accent.tertiary_fg)
        };
        sc.fill_rounded_rect(14, ry + 6, 26, 16, 8, bcol, 235);
        sc.draw_text_bold(fonts, if row.is_up { "UP" } else if row.is_dir { "DIR" } else { "FIL" }, 17, ry + 17, 8.0, bfg);

        let label = if row.encrypted {
            format!("{} [Encrypted]", row.display_name)
        } else {
            row.display_name.clone()
        };
        let dn = sc.truncate_text_w(fonts, &label, 11.5, win_w - 280, row.is_dir);
        sc.draw_text_w(fonts, &dn, 46, ry + 18, 11.5, if sel { accent.soft_fg } else { accent.text_primary }, row.is_dir);
        if !row.is_dir {
            sc.draw_text(fonts, &fmt_bytes(row.size), win_w - 220, ry + 18, 10.5, accent.text_secondary);
            sc.draw_text(fonts, &fmt_bytes(row.compressed), win_w - 120, ry + 18, 10.5, accent.text_muted);
        } else {
            sc.draw_text(fonts, "Folder", win_w - 220, ry + 18, 10.5, accent.text_muted);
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
        let py = win_h - STATUS_H - 22;
        sc.fill_rect(0, py, win_w, 22, accent.surface, 255);
        sc.fill_rounded_rect(12, py + 6, win_w - 220, 10, 5, accent.bg_deep, 255);
        let fw = (((win_w - 220) as f32) * frac.clamp(0.05, 1.0)).round() as i32;
        sc.fill_rounded_rect(12, py + 6, fw.max(10), 10, 5, accent.primary, 255);
        let txt = sc.truncate_text(fonts, label, 10.0, 190);
        sc.draw_text(fonts, &txt, win_w - 200, py + 15, 10.0, accent.soft_fg);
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

    if let Some(ref menu) = app.ctx_menu {
        menu.draw(&mut sc, fonts, accent);
    }
    if let Some((ref dlg, _)) = app.dialog {
        dlg.draw(&mut sc, fonts, win_w, win_h, accent);
    }
    if let Some(ref cm) = app.create_modal {
        sc.fill_rect(0, 0, win_w, win_h, accent.bg_deep, 175);
        let (bw, bh) = (440, 232);
        let (bx, by) = ((win_w - bw) / 2, (win_h - bh) / 2);
        sc.fill_rounded_rect(bx, by, bw, bh, 22, accent.surface_elevated, 255);
        sc.stroke_rounded_rect(bx, by, bw, bh, 22, accent.border_subtle, 235);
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
        draw_btn(&mut sc, fonts, bx + 18, by + 102, 162, 30, cm.format.label(), app.hover == HoverZone::CreateFmtBtn, false, accent);
        let dir_lbl = sc.truncate_text(fonts, &format!("Folder: {}", cm.dest_dir.display()), 11.0, bw - 220);
        draw_btn(&mut sc, fonts, bx + 190, by + 102, bw - 208, 30, &dir_lbl, app.hover == HoverZone::CreateDirBtn, false, accent);
        let y0 = by + bh - 46;
        draw_btn(&mut sc, fonts, bx + bw - 184, y0, 78, 30, "Cancel", app.hover == HoverZone::ModalCancel, false, accent);
        draw_primary_btn(&mut sc, fonts, bx + bw - 96, y0, 80, 30, "Create", app.hover == HoverZone::ModalOk, accent);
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

    let mut app = ArchiveApp {
        archive_path: initial_archive.clone(),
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
        ctx_menu: None,
        dialog: None,
        create_modal,
        last_click: None,
    };

    if let Some(p) = initial_archive {
        win.set_title(&format!(
            "{} — RustX Archive",
            p.file_name().and_then(|s| s.to_str()).unwrap_or("Archive")
        ));
        spawn_load_archive(p, tx.clone(), pipe.clone());
    }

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
                Event::MotionNotify(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);
                    if let Some((ref mut dlg, _)) = app.dialog {
                        if dlg.handle_motion(lx, ly, lw, lh) {
                            dirty = true;
                        }
                        continue;
                    }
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
                            HoverZone::SearchInput | HoverZone::CreateNameInput => AppCursor::Text,
                            HoverZone::None => AppCursor::Default,
                            _ => AppCursor::Pointer,
                        });
                        dirty = true;
                    }
                }
                Event::ButtonPress(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);
                    let ctrl = e.state.contains(KeyButMask::CONTROL);

                    if let Some((mut dlg, purpose)) = app.dialog.take() {
                        if e.detail == 4 || e.detail == 5 {
                            if dlg.handle_wheel(if e.detail == 4 { -1 } else { 1 }, lh) {
                                dirty = true;
                            }
                            app.dialog = Some((dlg, purpose));
                        } else if e.detail == 1 {
                            match dlg.handle_click(lx, ly, lw, lh) {
                                FileDialogOutcome::None => {
                                    app.dialog = Some((dlg, purpose));
                                }
                                FileDialogOutcome::Cancelled => {}
                                FileDialogOutcome::Confirmed(path) => match purpose {
                                    DialogPurpose::OpenArchive => {
                                        app.archive_path = Some(path.clone());
                                        app.inner_dir.clear();
                                        app.busy = Some(("Reading archive...".into(), 0.25));
                                        win.set_title(&format!(
                                            "{} — RustX Archive",
                                            path.file_name().and_then(|s| s.to_str()).unwrap_or("Archive")
                                        ));
                                        spawn_load_archive(path, tx.clone(), pipe.clone());
                                    }
                                    DialogPurpose::ExtractTo(sel_only) => {
                                        if let Some(ref arc) = app.archive_path {
                                            let sel = if sel_only {
                                                Some(
                                                    app.selected
                                                        .iter()
                                                        .filter_map(|&r| app.rows.get(r))
                                                        .filter(|row| !row.is_up)
                                                        .map(|row| row.full_path.clone())
                                                        .collect::<Vec<_>>(),
                                                )
                                            } else {
                                                None
                                            };
                                            app.busy = Some(("Extracting...".into(), 0.1));
                                            spawn_extract(arc.clone(), path, sel, tx.clone(), pipe.clone());
                                        }
                                    }
                                    DialogPurpose::AddFiles => {
                                        if let Some(ref arc) = app.archive_path {
                                            if let Err(err) = add_files_to_archive(arc, &[path]) {
                                                app.status_msg = Some(err);
                                            } else {
                                                app.status_msg = Some("Added file to archive".into());
                                                spawn_load_archive(arc.clone(), tx.clone(), pipe.clone());
                                            }
                                        } else {
                                            let dir = path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("/tmp"));
                                            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("archive");
                                            let name = format!("{}.zip", stem);
                                            app.create_modal = Some(CreateModal {
                                                sources: vec![path],
                                                dest_dir: dir,
                                                name,
                                                format: CreateFormat::Zip,
                                            });
                                        }
                                    }
                                    DialogPurpose::CreatePickDest => {
                                        if let Some(ref mut cm) = app.create_modal {
                                            cm.dest_dir = path;
                                        }
                                    }
                                },
                            }
                            dirty = true;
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
                            dirty = true;
                        }
                        continue;
                    }

                    if let Some(menu) = app.ctx_menu.take() {
                        if let Some(act) = menu.hit(lx, ly) {
                            match act {
                                1 => {
                                    let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/tmp"));
                                    app.dialog = Some((
                                        FileDialog::open(FileDialogMode::PickDir, "Extract Selected To", &home, "", &[]),
                                        DialogPurpose::ExtractTo(true),
                                    ));
                                }
                                2 => {
                                    if let (Some(arc), Some(row)) = (
                                        app.archive_path.as_ref(),
                                        app.selected.iter().next().and_then(|&r| app.rows.get(r)),
                                    ) {
                                        let tmp = PathBuf::from(format!("/tmp/rustx-arc-preview-{}", std::process::id()));
                                        let sel = vec![row.full_path.clone()];
                                        if extract_archive(arc, &tmp, Some(&sel), &mut |_, _, _| {}).is_ok() {
                                            open_file_in_rustx(&tmp.join(&row.full_path));
                                        }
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

                    if e.detail == 3 && ly >= TOOLBAR_H + BANNER_H + NAV_H + HEADER_H {
                        if let HoverZone::Row(r) = app.hit_test(lx, ly, lw, lh) {
                            if !app.selected.contains(&r) {
                                app.selected.clear();
                                app.selected.insert(r);
                            }
                            let is_file = app.rows.get(r).is_some_and(|row| !row.is_dir);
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
                            dirty = true;
                        }
                        continue;
                    }

                    if e.detail == 1 {
                        let hit = app.hit_test(lx, ly, lw, lh);
                        app.filter_focused = hit == HoverZone::SearchInput;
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
                            HoverZone::ModalOk => {
                                if let Some(cm) = app.create_modal.take() {
                                    let dest = cm.dest_dir.join(cm.name.trim());
                                    app.archive_path = Some(dest.clone());
                                    app.busy = Some(("Compressing...".into(), 0.1));
                                    spawn_create(dest.clone(), cm.sources, cm.format, tx.clone(), pipe.clone());
                                    win.set_title(&format!(
                                        "{} — RustX Archive",
                                        dest.file_name().and_then(|s| s.to_str()).unwrap_or("Archive")
                                    ));
                                }
                            }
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
                                    DialogPurpose::AddFiles,
                                ));
                                app.archive_path = None;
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
                                if let Some(ref arc) = app.archive_path {
                                    match test_archive(arc) {
                                        Ok(ok) => app.status_msg = Some(ok),
                                        Err(err) => app.status_msg = Some(err),
                                    }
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
                                    }
                                } else {
                                    app.selected.clear();
                                    app.selected.insert(r);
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
                                            } else if let Some(ref arc) = app.archive_path {
                                                let tmp = PathBuf::from(format!("/tmp/rustx-arc-preview-{}", std::process::id()));
                                                let sel = vec![row.full_path.clone()];
                                                if extract_archive(arc, &tmp, Some(&sel), &mut |_, _, _| {}).is_ok() {
                                                    open_file_in_rustx(&tmp.join(&row.full_path));
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                        dirty = true;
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
                                if purpose == DialogPurpose::OpenArchive {
                                    app.archive_path = Some(path.clone());
                                    app.busy = Some(("Reading archive...".into(), 0.25));
                                    spawn_load_archive(path, tx.clone(), pipe.clone());
                                } else if purpose == DialogPurpose::CreatePickDest {
                                    if let Some(ref mut cm) = app.create_modal {
                                        cm.dest_dir = path;
                                    }
                                }
                            }
                        }
                        dirty = true;
                        continue;
                    }
                    if let Some(ref mut cm) = app.create_modal {
                        if sym == KEY_ESCAPE {
                            app.create_modal = None;
                        } else if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                            let cm_done = app.create_modal.take().unwrap();
                            let dest = cm_done.dest_dir.join(cm_done.name.trim());
                            app.archive_path = Some(dest.clone());
                            app.busy = Some(("Compressing...".into(), 0.1));
                            spawn_create(dest, cm_done.sources, cm_done.format, tx.clone(), pipe.clone());
                        } else if sym == KEY_BACKSPACE {
                            cm.name.pop();
                        } else if let Some(c) = ch {
                            if !c.is_control() && c != '/' {
                                cm.name.push(c);
                            }
                        }
                        dirty = true;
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
                        dirty = true;
                    }
                }
                _ => {}
            }
        }

        while let Ok(msg) = rx.try_recv() {
            match msg {
                WorkerMsg::Loaded(Ok((st, entries))) => {
                    app.busy = None;
                    app.stats = Some(st);
                    app.entries = entries;
                    app.status_msg = None;
                    app.rebuild_rows();
                }
                WorkerMsg::Loaded(Err(err)) => {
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
                    if let Some(ref p) = app.archive_path {
                        if p.is_file() {
                            spawn_load_archive(p.clone(), tx.clone(), pipe.clone());
                        }
                    }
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
