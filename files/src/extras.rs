use crate::*;
use rustx_common::ui::ContextMenu;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

pub fn title(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

type FolderKey = (PathBuf, Option<SystemTime>);

pub struct FolderSizes {
    current: Option<FolderKey>,
    value: Option<Result<u64, String>>,
    generation: Arc<AtomicUsize>,
    sender: mpsc::Sender<(usize, PathBuf)>,
    receiver: mpsc::Receiver<(usize, Result<u64, String>)>,
}

impl FolderSizes {
    pub fn new(pipe: SelfPipe) -> Self {
        let (sender, work) = mpsc::channel::<(usize, PathBuf)>();
        let (done, receiver) = mpsc::channel();
        let generation = Arc::new(AtomicUsize::new(0));
        let latest = generation.clone();
        std::thread::spawn(move || {
            while let Ok((id, path)) = work.recv() {
                let result = folder_size(&path, || latest.load(Ordering::Relaxed) != id);
                if latest.load(Ordering::Relaxed) == id {
                    if done
                        .send((id, result.map_err(|error| error.to_string())))
                        .is_err()
                    {
                        break;
                    }
                    pipe.wake();
                }
            }
        });
        Self {
            current: None,
            value: None,
            generation,
            sender,
            receiver,
        }
    }

    pub fn request(&mut self, key: Option<FolderKey>) {
        if self.current == key {
            return;
        }
        let id = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.current = key;
        self.value = None;
        if let Some((path, _)) = &self.current {
            let _ = self.sender.send((id, path.clone()));
        }
    }

    pub fn collect(&mut self) -> bool {
        let mut changed = false;
        while let Ok((id, result)) = self.receiver.try_recv() {
            if self.generation.load(Ordering::Relaxed) == id {
                self.value = Some(result);
                changed = true;
            }
        }
        changed
    }
}

fn folder_size(path: &Path, cancelled: impl Fn() -> bool) -> std::io::Result<u64> {
    let mut pending = vec![path.to_path_buf()];
    let mut bytes = 0u64;
    while let Some(path) = pending.pop() {
        if cancelled() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        for child in fs::read_dir(path)? {
            if cancelled() {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            let child = child?;
            let meta = fs::symlink_metadata(child.path())?;
            if meta.is_dir() {
                pending.push(child.path());
            } else {
                bytes = bytes.saturating_add(meta.len());
            }
        }
    }
    Ok(bytes)
}

pub fn preview_width(app: &FilesApp, width: i32) -> i32 {
    if app.preview {
        (width / 4).clamp(180, 264)
    } else {
        0
    }
}

pub fn pane_bounds(app: &FilesApp, width: i32, right: bool) -> (i32, i32) {
    let end = (width - preview_width(app, width)).max(SIDEBAR_W + 2);
    let middle = (SIDEBAR_W + end) / 2;
    if app.workspace.tabs[app.workspace.active].secondary.is_none() {
        (SIDEBAR_W, end)
    } else if right {
        (middle, end)
    } else {
        (SIDEBAR_W, middle)
    }
}

pub fn active_bounds(app: &FilesApp, width: i32) -> (i32, i32) {
    pane_bounds(app, width, app.workspace.tabs[app.workspace.active].right)
}

pub fn cell_rect(mode: ViewMode, left: i32, right: i32, offset: usize) -> Rect {
    let y = TOOLBAR_H + PATHBAR_H + HEADER_H;
    let width = (right - left - 20).max(1);
    if let Some((w, h)) = mode.cell() {
        let columns = mode.columns(width);
        let w = w.min(width);
        Rect::new(
            left + 10 + (offset % columns) as i32 * w,
            y + (offset / columns) as i32 * h,
            w,
            h,
        )
    } else {
        Rect::new(left + 6, y + offset as i32 * ROW_H, width, ROW_H)
    }
}

pub enum DropTarget {
    Directory(PathBuf),
    Trash,
}

pub fn drop_target(
    app: &FilesApp,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Option<(DropTarget, Rect)> {
    match app.hit_test(x, y, width, height) {
        HoverZone::Place(index) => {
            return Some((
                DropTarget::Directory(app.places[index].1.clone()),
                Rect::new(
                    10,
                    TOOLBAR_H
                        + PATHBAR_H
                        + 10
                        + (index - app.sidebar_range(height).start) as i32 * 30,
                    SIDEBAR_W - 20,
                    26,
                ),
            ))
        }
        HoverZone::TrashPlace if !app.in_trash => {
            return Some((
                DropTarget::Trash,
                Rect::new(
                    10,
                    TOOLBAR_H
                        + PATHBAR_H
                        + 10
                        + app.places.len().min(FilesApp::max_visible_places(height)) as i32 * 30,
                    SIDEBAR_W - 20,
                    26,
                ),
            ))
        }
        HoverZone::PathSeg(index) => {
            return app
                .crumb_rects(width)
                .into_iter()
                .find(|(i, _, _, _)| *i == index)
                .map(|(_, _, path, rect)| (DropTarget::Directory(path), rect));
        }
        _ => {}
    }
    let tab = &app.workspace.tabs[app.workspace.active];
    for right_side in [false, true] {
        if right_side && tab.secondary.is_none() {
            break;
        }
        let (left, right) = pane_bounds(app, width, right_side);
        let top = TOOLBAR_H + PATHBAR_H;
        if !(left..right).contains(&x) || !(top..height - STATUS_H).contains(&y) {
            continue;
        }
        let active = tab.right == right_side;
        let pane = if right_side {
            tab.secondary.as_ref().unwrap()
        } else {
            &tab.primary
        };
        let (items, indices, scroll, path, trash) = if active {
            (
                &app.items,
                &app.filtered_indices,
                app.scroll,
                &app.cur_dir,
                app.in_trash,
            )
        } else {
            (
                &pane.items,
                &pane.filtered_indices,
                pane.scroll,
                &pane.cur_dir,
                pane.in_trash,
            )
        };
        let visible = app
            .view
            .visible(right - left - 20, height - top - HEADER_H - STATUS_H);
        if !trash {
            for offset in 0..visible {
                let Some(&index) = indices.get(scroll + offset) else {
                    break;
                };
                let rect = cell_rect(app.view, left, right, offset);
                if rect.contains(x, y) && items[index].is_dir {
                    return Some((DropTarget::Directory(items[index].path.clone()), rect));
                }
            }
        }
        if !active {
            return Some((
                if trash {
                    DropTarget::Trash
                } else {
                    DropTarget::Directory(path.clone())
                },
                Rect::new(left + 3, top, right - left - 6, height - STATUS_H - top),
            ));
        }
    }
    None
}

pub fn progress_rect(width: i32, height: i32) -> Rect {
    Rect::new((width - 278).max(0), height - STATUS_H - 55, 266, 46)
}

pub fn cancel_rect(width: i32, height: i32) -> Rect {
    let pill = progress_rect(width, height);
    Rect::new(pill.x + 194, pill.y + 9, 64, 28)
}

pub fn job_result(completed: usize, errors: Vec<String>, cancelled: bool) -> String {
    let mut status = if cancelled {
        format!("Cancelled · {completed} completed")
    } else {
        format!("{completed} item(s) completed")
    };
    if !errors.is_empty() {
        status.push_str(&format!(" · {}", errors.join("; ")));
    }
    status
}

pub fn draw_overlays(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    app: &FilesApp,
    width: i32,
    height: i32,
    accent: AccentPalette,
) {
    if let Some(gesture) = app.gesture.as_ref().filter(|g| g.moved()) {
        if gesture.paths.is_empty() {
            let band = gesture.rect();
            let (left, right) = active_bounds(app, width);
            let x = band.x.max(left);
            let y = band.y.max(TOOLBAR_H + PATHBAR_H + HEADER_H);
            let rect = Rect::new(
                x,
                y,
                (band.x + band.width).min(right) - x,
                (band.y + band.height).min(height - STATUS_H) - y,
            );
            sc.fill_rounded_rect(
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                adwaita::RADIUS_XS,
                accent.primary,
                55,
            );
            sc.stroke_rounded_rect(
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                adwaita::RADIUS_XS,
                accent.primary,
                190,
            );
        } else {
            let (x, y) = gesture.to;
            if let Some((_, rect)) = drop_target(app, x, y, width, height) {
                sc.fill_rounded_rect(
                    rect.x,
                    rect.y,
                    rect.width,
                    rect.height,
                    adwaita::RADIUS_SM,
                    accent.primary,
                    66,
                );
                sc.stroke_rounded_rect(
                    rect.x,
                    rect.y,
                    rect.width,
                    rect.height,
                    adwaita::RADIUS_SM,
                    accent.primary,
                    255,
                );
            }
            let x = (x + 12).min(width - 92).max(0);
            let y = (y + 12).min(height - 32).max(0);
            sc.fill_rounded_rect(x, y, 88, 26, adwaita::RADIUS_SM, accent.secondary_bg, 240);
            sc.draw_text(
                fonts,
                &format!("{} item(s)", gesture.paths.len()),
                x + 10,
                y + 17,
                11.5,
                accent.secondary_fg,
            );
        }
    }
    if let Some(job) = &app.progress {
        let dy = app.progress_dy();
        let canvas_end = width - preview_width(app, width);
        let r0 = progress_rect(canvas_end, height);
        let rect = Rect::new(r0.x, r0.y + dy, r0.width, r0.height);
        draw_card(sc, rect, accent);
        draw_spinner(sc, rect.x + 20, rect.y + 14, 5.5, app.spinner_phase, accent);
        sc.draw_text(
            fonts,
            &format!("{} · {}/{}", job.label, job.count(), job.total),
            rect.x + 32,
            rect.y + 19,
            11.5,
            accent.text_primary,
        );
        let frac = (job.count() as f32 / job.total.max(1) as f32).clamp(0.0, 1.0);
        draw_progress_bar(sc, rect.x + 14, rect.y + 30, 163, frac, accent);
        let c0 = cancel_rect(canvas_end, height);
        let cancel = Rect::new(c0.x, c0.y + dy, c0.width, c0.height);
        let cancel_hov = cancel.contains(app.last_ptr.0, app.last_ptr.1);
        draw_btn(
            sc,
            fonts,
            cancel.x,
            cancel.y,
            cancel.width,
            cancel.height,
            if job.cancelled() {
                "Stopping"
            } else {
                "Cancel"
            },
            cancel_hov,
            false,
            accent,
        );
    }
}

pub fn tabs(app: &FilesApp, width: i32) -> impl Iterator<Item = (usize, Rect)> {
    let count = app.workspace.tabs.len();
    let tab_width = ((width - 125) / count.min(8) as i32).clamp(55, 154);
    let visible = ((width - 125) / tab_width).max(1) as usize;
    let start = app
        .workspace
        .active
        .saturating_sub(visible - 1)
        .min(count.saturating_sub(visible));
    (start..count.min(start + visible))
        .enumerate()
        .map(move |(offset, index)| {
            (
                index,
                Rect::new(8 + offset as i32 * tab_width, 4, tab_width - 3, 26),
            )
        })
}

pub fn top_buttons(width: i32) -> [Rect; 3] {
    std::array::from_fn(|i| Rect::new(width - 108 + i as i32 * 34, 4, 32, 26))
}

pub fn preview_actions(width: i32, height: i32, drawer: i32) -> [(usize, Rect); 4] {
    let x = width - drawer + 10;
    let half = (drawer - 26) / 2;
    [
        (1, Rect::new(x, height - 90, half, 26)),
        (11, Rect::new(x + half + 6, height - 90, half, 26)),
        (14, Rect::new(x, height - 58, half, 26)),
        (24, Rect::new(x + half + 6, height - 58, half, 26)),
    ]
}

pub fn draw_preview(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    thumbs: &mut thumbs::Thumbnails,
    app: &FilesApp,
    width: i32,
    height: i32,
    accent: AccentPalette,
) {
    let drawer = preview_width(app, width);
    if drawer == 0 {
        return;
    }
    let slide_dx = app.preview_slide_dx(drawer);
    let x = width - drawer + slide_dx;
    let y = TOOLBAR_H + PATHBAR_H + 4;
    let ph = (height - STATUS_H - y).max(0);
    sc.fill_rounded_rect(x + 4, y, drawer - 10, ph, adwaita::RADIUS_MD, accent.bg_sidebar, 255);
    sc.stroke_rounded_rect(x + 4, y, drawer - 10, ph, adwaita::RADIUS_MD, accent.border_hairline, 210);
    let Some(item) = app.selected_items().first().copied() else {
        sc.draw_text(
            fonts,
            "Select a file to inspect",
            x + 16,
            y + 28,
            12.0,
            accent.text_secondary,
        );
        return;
    };
    let size = (height - y - 274).clamp(24, drawer - 32);
    let ix = x + (drawer - size) / 2;
    if !thumbs.draw(sc, item, ix, y + 12, size, accent.surface_elevated) {
        icons::draw_file_icon_sized(sc, item, ix, y + 12, size, accent);
    }
    let size_label = if item.is_dir && !item.is_symlink {
        match app.folder_sizes.value.as_ref() {
            Some(Ok(bytes)) => fmt_bytes(*bytes),
            Some(Err(_)) => "Size unavailable".into(),
            None => "Calculating size…".into(),
        }
    } else {
        fmt_bytes(item.size)
    };
    let link = fs::read_link(&item.path).ok().map(|target| {
        format!(
            "{} to {}",
            if item.path.exists() {
                "Link"
            } else {
                "Broken link"
            },
            target.display()
        )
    });
    let mut rows = vec![
        item.name.clone(),
        item.type_label().into(),
        item.path.display().to_string(),
        size_label,
        fsops::format_timestamp(item.modified_secs),
        format_mode(item.mode, item.is_dir),
    ];
    if let Some(link) = link {
        rows.push(link);
    }
    for (i, row) in rows.iter().enumerate() {
        let baseline = y + size + 32 + i as i32 * 19;
        if baseline >= height - 94 {
            break;
        }
        let text = sc.truncate_text(fonts, row, 11.5, drawer - 30);
        sc.draw_text_w(
            fonts,
            &text,
            x + 14,
            baseline,
            11.5,
            accent.text_primary,
            i == 0,
        );
    }
    if !app.in_trash {
        for ((id, rect), label) in preview_actions(width, height, drawer).into_iter().zip([
            "Open",
            "Rename",
            "Copy path",
            if item.mode & 0o100 == 0 {
                "Allow +x"
            } else {
                "Drop +x"
            },
        ]) {
            if id == 24 && (item.is_symlink || item.is_dir) {
                continue;
            }
            let r = Rect::new(rect.x + slide_dx, rect.y, rect.width, rect.height);
            let hov = r.contains(app.last_ptr.0, app.last_ptr.1);
            let lbl = sc.truncate_text(fonts, label, 11.0, (r.width - 10).max(0));
            draw_btn(
                sc,
                fonts,
                r.x,
                r.y,
                r.width,
                r.height,
                &lbl,
                hov,
                false,
                accent,
            );
        }
    }
}

pub struct Gesture {
    pub from: (i32, i32),
    pub to: (i32, i32),
    pub paths: Vec<PathBuf>,
    pub collapse: Option<PathBuf>,
    pub activate: Option<PathBuf>,
}

impl Gesture {
    pub fn moved(&self) -> bool {
        (self.from.0 - self.to.0)
            .abs()
            .max((self.from.1 - self.to.1).abs())
            >= 5
    }
    pub fn rect(&self) -> Rect {
        Rect::new(
            self.from.0.min(self.to.0),
            self.from.1.min(self.to.1),
            (self.from.0 - self.to.0).abs() + 1,
            (self.from.1 - self.to.1).abs() + 1,
        )
    }
}

pub fn selection_actions(app: &FilesApp, width: i32) -> Vec<(usize, &'static str, Rect)> {
    if app.in_trash {
        return Vec::new();
    }
    let selected = app.selected.len();
    let mut actions = Vec::new();
    if selected > 0 {
        actions.extend([(9, "Cut", 36), (8, "Copy", 44)]);
        if selected == 1 {
            actions.push((11, "Rename", 57));
        }
        actions.extend([(6, "Compress", 70), (13, "Trash", 46)]);
    }
    if app.clip.is_some() {
        actions.push((10, "Paste", 48));
    }
    let min_x = SIDEBAR_W + 10;
    let right_end = width - 116;
    let mut kept = Vec::new();
    let mut used = 0;
    for action in actions.into_iter().rev() {
        let next = used + action.2 + 4;
        if right_end - next < min_x {
            break;
        }
        used = next;
        kept.push(action);
    }
    kept.reverse();
    let mut x = right_end - used;
    kept.into_iter()
        .map(|(id, label, w)| {
            let rect = Rect::new(x, TOOLBAR_H + 5, w, 24);
            x += w + 4;
            (id, label, rect)
        })
        .collect()
}

pub fn draw_tabs(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    app: &FilesApp,
    width: i32,
    accent: AccentPalette,
) {
    let ind_x = app.springs.get_or(S_TAB_IND_X, 8.0).round() as i32;
    let ind_w = app.springs.get_or(S_TAB_IND_W, 148.0).round().max(24.0) as i32;
    let max_tab_r = (width - 116).max(8);
    if ind_x < max_tab_r {
        let cx = ind_x.max(4);
        let cw = (ind_w - (cx - ind_x)).min(max_tab_r - cx).max(16);
        sc.fill_rounded_rect(cx, 4, cw, 26, adwaita::RADIUS_SM, accent.surface_elevated, 255);
        sc.stroke_rounded_rect(cx, 4, cw, 26, adwaita::RADIUS_SM, accent.border_subtle, 220);
    }
    for (i, rect) in tabs(app, width) {
        let active = i == app.workspace.active;
        let hov = rect.contains(app.last_ptr.0, app.last_ptr.1);
        let pane = app.workspace.tabs[i].active();
        let (dir, trash) = if active {
            (&app.cur_dir, app.in_trash)
        } else {
            (&pane.cur_dir, pane.in_trash)
        };
        let label = if trash { "Trash".into() } else { title(dir) };
        if !active && hov {
            sc.fill_rounded_rect(
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                adwaita::RADIUS_SM,
                accent.surface_active,
                165,
            );
        }
        let label = sc.truncate_text(fonts, &label, 11.5, rect.width - 33);
        sc.draw_text_w(
            fonts,
            &label,
            rect.x + 9,
            rect.y + 17,
            11.5,
            if active || hov { accent.text_primary } else { accent.text_secondary },
            active,
        );
        icons::draw_control(
            sc,
            icons::Control::Close,
            rect.x + rect.width - 14,
            rect.y + 13,
            accent.text_secondary,
        );
    }
    for (i, rect) in top_buttons(width).into_iter().enumerate() {
        let active = (i == 1 && app.workspace.tabs[app.workspace.active].secondary.is_some())
            || (i == 2 && app.preview);
        let hov = rect.contains(app.last_ptr.0, app.last_ptr.1);
        let ins = app.press_inset(HoverZone::WindowTool(i));
        let b = Rect::new(rect.x + ins, rect.y + ins, rect.width - ins * 2, rect.height - ins * 2);
        let fg = draw_tonal_segment(sc, b, (adwaita::RADIUS_SM, adwaita::RADIUS_SM), hov, active, accent);
        draw_symbol(
            sc,
            [Symbol::New, Symbol::Layers, Symbol::Info][i],
            rect.x + 16,
            rect.y + 13,
            16,
            fg,
        );
    }
}

pub fn draw_other_pane(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    thumbs: &mut thumbs::Thumbnails,
    app: &FilesApp,
    width: i32,
    height: i32,
    accent: AccentPalette,
) {
    let tab = &app.workspace.tabs[app.workspace.active];
    let Some(right) = &tab.secondary else { return };
    let other = if tab.right { &tab.primary } else { right };
    let (left, end) = pane_bounds(app, width, !tab.right);
    let top = TOOLBAR_H + PATHBAR_H;
    let ph = (height - STATUS_H - top).max(0);
    sc.fill_rounded_rect(left + 3, top, end - left - 6, ph, adwaita::RADIUS_MD, accent.bg_sidebar, 255);
    sc.stroke_rounded_rect(left + 3, top, end - left - 6, ph, adwaita::RADIUS_MD, accent.border_hairline, 200);
    let details = view::DetailsColumns::new(left, end, false);
    if app.view == ViewMode::Details {
        sc.fill_rounded_rect_corners(
            left + 4,
            top + 1,
            (end - left - 8).max(0),
            HEADER_H - 1,
            adwaita::RADIUS_MD - 1,
            adwaita::RADIUS_MD - 1,
            0,
            0,
            accent.bg_header,
            255,
        );
        sc.fill_rect(left + 4, top + HEADER_H - 1, (end - left - 8).max(0), 1, accent.border_hairline, 255);
        ui::draw_details_headers(sc, fonts, &details, top + 17, accent.text_secondary);
    } else {
        let name = if other.in_trash {
            "Trash".into()
        } else {
            other.cur_dir.display().to_string()
        };
        let name = sc.truncate_text(fonts, &name, 11.5, end - left - 22);
        sc.draw_text(
            fonts,
            &name,
            left + 16,
            top + 17,
            11.5,
            accent.text_secondary,
        );
    }
    let (left_active, _) = active_bounds(app, width);
    sc.fill_rounded_rect(left_active + 8, top, 25, 3, 2, accent.primary, 255);
    let cols = app.view.columns(end - left - 20);
    let visible = app
        .view
        .visible(end - left - 20, height - top - HEADER_H - STATUS_H);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let other_sel_bg = state_layer(accent.bg_sidebar, accent.text_primary, 12);
    for offset in 0..visible {
        let row = other.scroll + offset;
        let Some(&index) = other.filtered_indices.get(row) else {
            break;
        };
        let item = &other.items[index];
        let top = top + HEADER_H;
        let selected = other.selected.contains(&row);
        if let Some((w, h)) = app.view.cell() {
            let w = w.min((end - left - 20).max(1));
            let x = left + 10 + (offset % cols) as i32 * w;
            let y = top + (offset / cols) as i32 * h;
            if selected {
                sc.fill_rounded_rect(x, y, w, h, adwaita::RADIUS_MD, other_sel_bg, 255);
            }
            let size = (w - 16).clamp(1, if app.view == ViewMode::Medium { 64 } else { 96 });
            let ix = x + (w - size) / 2;
            if !thumbs.draw(sc, item, ix, y + 9, size, accent.surface_elevated) {
                icons::draw_file_icon_sized(sc, item, ix, y + 9, size, accent);
            }
            let name = sc.truncate_text(fonts, &item.name, 11.5, w - 16);
            sc.draw_text(
                fonts,
                &name,
                x + 8,
                y + h - 16,
                11.5,
                if selected { accent.text_primary } else { accent.text_secondary },
            );
        } else {
            let y = top + offset as i32 * ROW_H;
            if selected {
                sc.fill_rounded_rect(
                    left + 6,
                    y,
                    end - left - 12,
                    ROW_H,
                    adwaita::RADIUS_SM,
                    other_sel_bg,
                    255,
                );
            }
            let name = sc.truncate_text_w(
                fonts,
                &item.name,
                12.0,
                (details.kind - details.name - 10).max(0),
                item.is_dir,
            );
            let foreground = accent.text_primary;
            sc.draw_text_w(
                fonts,
                &name,
                details.name,
                y + 19,
                12.0,
                foreground,
                item.is_dir,
            );
            ui::draw_details_metadata(sc, fonts, &details, item, now, y + 19, accent);
        }
    }
}

pub struct FileMenu {
    text: ContextMenu,
    strip: Option<[(usize, bool); 5]>,
    hovered: Option<usize>,
}

impl FileMenu {
    pub fn open(
        items: Vec<(String, usize, bool)>,
        strip: Option<[(usize, bool); 5]>,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> Self {
        let mut text = ContextMenu::open(items, x, y, width, height);
        if strip.is_some() {
            text.w = text.w.max(184);
            text.x = text.x.min((width - text.w - 8).max(4));
            text.y = text.y.clamp(42, (height - text.h - 8).max(42));
        }
        Self {
            text,
            strip,
            hovered: None,
        }
    }

    fn strip_hit(&self, x: i32, y: i32) -> Option<usize> {
        let strip = self.strip.as_ref()?;
        let dx = x - self.text.x - 6;
        if dx < 0 || !(self.text.y - 36..self.text.y).contains(&y) {
            return None;
        }
        let index = dx as usize / 34;
        strip
            .get(index)
            .filter(|(_, enabled)| *enabled)
            .map(|_| index)
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<usize> {
        self.strip_hit(x, y)
            .and_then(|i| self.strip.map(|strip| strip[i].0))
            .or_else(|| self.text.hit(x, y))
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.text.contains(x, y)
            || (self.strip.is_some()
                && (self.text.x..self.text.x + self.text.w).contains(&x)
                && (self.text.y - 36..self.text.y).contains(&y))
    }

    pub fn set_hover(&mut self, x: i32, y: i32) -> bool {
        let next = self.strip_hit(x, y);
        let changed = self.hovered != next;
        self.hovered = next;
        self.text.set_hover(x, y) || changed
    }

    pub fn draw_offset(&mut self, sc: &mut ScaledCanvas, fonts: &mut FontCache, accent: AccentPalette, dy: i32) {
        if let Some(strip) = self.strip {
            let y = self.text.y - 36 + dy;
            sc.fill_rounded_rect(self.text.x, y, self.text.w, 54, adwaita::RADIUS_MD, accent.surface, 255);
            sc.stroke_rounded_rect(self.text.x, y, self.text.w, 54, adwaita::RADIUS_MD, accent.border_subtle, 220);
            for (i, (_, enabled)) in strip.into_iter().enumerate() {
                let x = self.text.x + 6 + i as i32 * 34;
                let fg = draw_tonal_segment(
                    sc,
                    Rect::new(x, y + 4, 32, 28),
                    (adwaita::RADIUS_SM, adwaita::RADIUS_SM),
                    self.hovered == Some(i),
                    false,
                    accent,
                );
                draw_symbol(
                    sc,
                    [
                        Symbol::Pan,
                        Symbol::Copy,
                        Symbol::Save,
                        Symbol::Pen,
                        Symbol::Delete,
                    ][i],
                    x + 16,
                    y + 18,
                    16,
                    if enabled { fg } else { accent.text_muted },
                );
            }
            if let Some(i) = self.hovered {
                draw_toolbar_tooltip(
                    sc,
                    fonts,
                    self.text.x + i as i32 * 34,
                    y - 26,
                    self.text.x + self.text.w + 140,
                    ["Cut", "Copy", "Paste", "Rename", "Trash"][i],
                    accent,
                );
            }
        }
        let orig_y = self.text.y;
        self.text.y = orig_y + dy;
        self.text.draw(sc, fonts, accent);
        self.text.y = orig_y;
    }
}
