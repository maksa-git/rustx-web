use rustx_common::app::{
    fmt_bytes, AppCursor, AppFrame, AppWindow, SelfPipe, WindowEvent, KEY_ESCAPE, KEY_LEFT,
    KEY_RIGHT, KEY_SPACE,
};
use rustx_common::gfx::{Canvas, FontCache, ScaledCanvas};
use rustx_common::notify::{send_toast, write_custom_wallpaper_setting};
use rustx_common::theme::AccentPalette;
use rustx_common::icons::{draw_icon_badge, draw_icon_btn, Symbol};
use rustx_common::trash::trash_move;
use rustx_common::ui::{
    draw_btn, draw_danger_btn, draw_modal_surface, draw_status_bar, draw_toolbar_background,
    toolbar_hit, ButtonStyle, ContextMenu, FileDialog, FileDialogMode, FileDialogOutcome, Rect,
    ToolbarButton, ToolbarLayout,
};
use rustx_media::classify::is_image_ext;
use rustx_media::image_decode::{
    decode_image_file, flip_horizontal, flip_vertical, rotate_90_ccw, rotate_90_cw, save_rgba_png,
    DecodedImage,
};
use std::fs;
use std::path::{Path, PathBuf};
use rustx_common::worker::LatestWorker;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

const TRASH_MODAL_SIZE: (i32, i32) = (360, 152);

const TOOLBAR_H: i32 = 42;
const STATUS_H: i32 = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
enum DialogPurpose {
    OpenImage,
    SaveCopy,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverZone {
    None,
    ToolBtn(usize),
    Viewport,
    ModalCancel,
    ModalOk,
}

const TOOL_LABELS: [&str; 13] = [
    "Open",
    "Prev",
    "Next",
    "Fit",
    "100%",
    "Rot L",
    "Rot R",
    "Flip H",
    "Save",
    "Wallpaper",
    "Slide",
    "Info",
    "Delete",
];

fn tool_buttons(win_w: i32) -> Vec<ToolbarButton<usize, &'static str>> {
    let mut layout = ToolbarLayout::new(Rect::new(10, 8, win_w - 18, 26), 5);
    let mut buttons = Vec::new();
    for (id, &label) in TOOL_LABELS.iter().enumerate() {
        let width = match label {
            "Wallpaper" => 78,
            "Delete" | "Flip H" => 54,
            "Fit" => 36,
            _ => 48,
        };
        let Some(bounds) = layout.place(width) else { break };
        buttons.push(ToolbarButton::new(id, bounds, label));
    }
    buttons
}

pub fn discover_gallery_images(path: &Path) -> Vec<PathBuf> {
    let Some(dir) = path.parent() else {
        return vec![path.to_path_buf()];
    };
    let mut list: Vec<PathBuf> = fs::read_dir(if dir.as_os_str().is_empty() { Path::new(".") } else { dir })
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| dir.join(e.file_name()))
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| is_image_ext(&e.to_ascii_lowercase()))
                    .unwrap_or(false)
        })
        .collect();
    list.sort_by(|a, b| {
        a.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase()
            .cmp(&b.file_name().and_then(|s| s.to_str()).unwrap_or("").to_lowercase())
    });
    if !list.iter().any(|p| p == path) && path.is_file() {
        list.push(path.to_path_buf());
    }
    list
}

pub fn compute_fit_zoom(img_w: u32, img_h: u32, view_w: i32, view_h: i32) -> f32 {
    if img_w == 0 || img_h == 0 || view_w <= 20 || view_h <= 20 {
        return 1.0;
    }
    let zw = (view_w - 24) as f32 / img_w as f32;
    let zh = (view_h - 24) as f32 / img_h as f32;
    zw.min(zh).min(1.0).clamp(0.05, 8.0)
}

fn apply_photo_as_wallpaper(
    p: &Path,
    img: Option<&DecodedImage>,
    modified_pixels: bool,
) -> Result<(), String> {
    if modified_pixels {
        if let Some(decoded) = img {
            let home = std::env::var_os("HOME").ok_or("No home directory")?;
            let dir = PathBuf::from(home).join(".local/share/rustx-photo");
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let wp_out = dir.join("wallpaper.png");
            save_rgba_png(&wp_out, decoded)?;
            return write_custom_wallpaper_setting(&wp_out);
        }
    }
    write_custom_wallpaper_setting(p)
}

struct PhotoApp {
    gallery: Vec<PathBuf>,
    gallery_idx: usize,
    current_path: Option<PathBuf>,
    image: Option<DecodedImage>,
    loading: bool,
    zoom: f32,
    fit_mode: bool,
    pan_x: f32,
    pan_y: f32,
    dragging_pan: bool,
    drag_last: (i32, i32),
    slideshow: bool,
    show_info: bool,
    modified_pixels: bool,
    status_msg: Option<String>,
    hover: HoverZone,
    ctx_menu: Option<ContextMenu>,
    dialog: Option<(FileDialog, DialogPurpose)>,
    confirm_delete: Option<PathBuf>,
}

impl PhotoApp {
    fn fit_now(&mut self, win_w: i32, win_h: i32) {
        if let Some(ref img) = self.image {
            self.zoom = compute_fit_zoom(img.width, img.height, win_w, win_h - TOOLBAR_H - STATUS_H);
            self.pan_x = 0.0;
            self.pan_y = 0.0;
            self.fit_mode = true;
        }
    }

    fn hit_test(&self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> HoverZone {
        if self.confirm_delete.is_some() {
            let (bw, bh) = TRASH_MODAL_SIZE;
            let Rect { x: bx, y: by, .. } = Rect::centered((win_w, win_h), (bw, bh));
            let y0 = by + bh - 46;
            if ly >= y0 && ly <= y0 + 30 {
                if lx >= bx + bw - 120 && lx <= bx + bw - 16 {
                    return HoverZone::ModalOk;
                }
                if lx >= bx + bw - 208 && lx <= bx + bw - 130 {
                    return HoverZone::ModalCancel;
                }
            }
            return HoverZone::None;
        }
        if ly < TOOLBAR_H {
            return toolbar_hit(&tool_buttons(win_w), lx, ly)
                .map_or(HoverZone::None, HoverZone::ToolBtn);
        }
        if ly < win_h - STATUS_H {
            return HoverZone::Viewport;
        }
        HoverZone::None
    }
}

fn draw_app(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    app: &PhotoApp,
    win_w: i32,
    win_h: i32,
    scale: f32,
    accent: AccentPalette,
) {
    canvas.clear(accent.bg_deep);
    let mut sc = ScaledCanvas::new(canvas, scale);

    let view_y = TOOLBAR_H;
    let view_h = (win_h - TOOLBAR_H - STATUS_H).max(40);

    if app.loading {
        sc.draw_text_bold(fonts, "Decoding image...", win_w / 2 - 64, view_y + view_h / 2, 14.0, accent.text_secondary);
    } else if let Some(ref img) = app.image {
        let dw = ((img.width as f32) * app.zoom).round().max(1.0) as i32;
        let dh = ((img.height as f32) * app.zoom).round().max(1.0) as i32;
        let dx = (win_w - dw) / 2 + app.pan_x.round() as i32;
        let dy = view_y + (view_h - dh) / 2 + app.pan_y.round() as i32;
        sc.blit_rgba_scaled_fit(dx, dy, dw, dh, img.width, img.height, &img.rgba, true);
    } else {
        sc.fill_rounded_rect(win_w / 2 - 190, view_y + view_h / 2 - 58, 380, 116, 22, accent.surface_elevated, 255);
        sc.stroke_rounded_rect(win_w / 2 - 190, view_y + view_h / 2 - 58, 380, 116, 22, accent.border_hairline, 220);
        draw_icon_badge(&mut sc, Rect::new(win_w / 2 - 155, view_y + view_h / 2 - 47, 48, 48), Symbol::Photo, true, accent.soft_bg, accent.primary, 24);
        sc.draw_text_bold(fonts, "RustX Photo Viewer", win_w / 2 - 74, view_y + view_h / 2 - 12, 15.5, accent.text_primary);
        sc.draw_text(
            fonts,
            "Click Open to view PNG, JPEG, WebP, GIF, SVG, TIFF, BMP & more",
            win_w / 2 - 166,
            view_y + view_h / 2 + 18,
            11.0,
            accent.text_secondary,
        );
    }

    // Paint the toolbar after the viewport so a panned image can't cover it.
    draw_toolbar_background(&mut sc, win_w, TOOLBAR_H, accent);
    for button in tool_buttons(win_w) {
        let selected = match button.label {
            "Fit" => app.fit_mode,
            "Slide" => app.slideshow,
            "Info" => app.show_info,
            _ => false,
        };
        let symbol = match button.label {
            "Open" => Some(Symbol::Folder), "Prev" => Some(Symbol::Back), "Next" => Some(Symbol::Forward),
            "Fit" => Some(Symbol::Fit), "100%" => Some(Symbol::ActualSize),
            "Rot L" => Some(Symbol::RotateLeft), "Rot R" => Some(Symbol::RotateRight),
            "Save" => Some(Symbol::Save), "Slide" => Some(Symbol::Play), "Info" => Some(Symbol::Info),
            _ => None,
        };
        if let Some(symbol) = symbol {
            draw_icon_btn(&mut sc, fonts, button.bounds, "", symbol, app.hover == HoverZone::ToolBtn(button.action), selected, accent);
        } else {
            let style = if button.label == "Delete" { ButtonStyle::Danger } else { ButtonStyle::Tonal { selected } };
            button.draw(&mut sc, fonts, app.hover == HoverZone::ToolBtn(button.action), style, accent);
        }
    }

    if app.show_info {
        if let Some(ref img) = app.image {
            let iw = 248;
            let ih = 152;
            let ix = win_w - iw - 14;
            let iy = TOOLBAR_H + 12;
            sc.fill_rounded_rect(ix, iy, iw, ih, 20, accent.bg_sidebar, 245);
            sc.stroke_rounded_rect(ix, iy, iw, ih, 20, accent.border_subtle, 230);
            sc.draw_text_bold(fonts, "Image Details", ix + 16, iy + 24, 12.5, accent.text_primary);
            let mp = (img.width as f64 * img.height as f64) / 1_000_000.0;
            let rows = [
                ("Format", img.format.clone()),
                ("Dimensions", format!("{} × {} ({:.1} MP)", img.width, img.height, mp)),
                ("File Size", fmt_bytes(img.file_bytes)),
                ("Zoom", format!("{:.0}%", app.zoom * 100.0)),
            ];
            for (r, (k, v)) in rows.iter().enumerate() {
                let ry = iy + 50 + (r as i32) * 24;
                sc.draw_text(fonts, k, ix + 16, ry, 11.0, accent.text_secondary);
                let vw = sc.measure_text_bold(fonts, v, 11.0);
                sc.draw_text_bold(fonts, v, ix + iw - 16 - vw, ry, 11.0, accent.text_primary);
            }
        }
    }

    let left = if let Some(ref msg) = app.status_msg {
        msg.clone()
    } else if let Some(ref img) = app.image {
        let name = app
            .current_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("Image");
        format!(
            "{}  ·  {} × {}  ·  {} ({})",
            name,
            img.width,
            img.height,
            img.format,
            fmt_bytes(img.file_bytes)
        )
    } else {
        "No image loaded".to_string()
    };
    let right = if app.gallery.is_empty() {
        format!("{:.0}%", app.zoom * 100.0)
    } else {
        format!("{}/{}  ·  {:.0}%", app.gallery_idx + 1, app.gallery.len(), app.zoom * 100.0)
    };
    draw_status_bar(&mut sc, fonts, win_w, win_h, STATUS_H, &left, &right, accent);

    if let Some(ref menu) = app.ctx_menu {
        menu.draw(&mut sc, fonts, accent);
    }
    if let Some((ref dlg, _)) = app.dialog {
        dlg.draw(&mut sc, fonts, win_w, win_h, accent);
    }
    if let Some(ref p) = app.confirm_delete {
        let bounds = Rect::centered((win_w, win_h), TRASH_MODAL_SIZE);
        draw_modal_surface(&mut sc, (win_w, win_h), bounds, accent);
        let Rect { x: bx, y: by, width: bw, height: bh } = bounds;
        sc.draw_text_bold(fonts, "Move to Trash?", bx + 18, by + 32, 14.5, accent.text_primary);
        let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("image");
        let msg = sc.truncate_text(fonts, &format!("Move \"{}\" to Trash?", fname), 12.0, bw - 36);
        sc.draw_text(fonts, &msg, bx + 18, by + 68, 12.0, accent.text_secondary);
        let y0 = by + bh - 46;
        draw_btn(&mut sc, fonts, bx + bw - 208, y0, 78, 30, "Cancel", app.hover == HoverZone::ModalCancel, false, accent);
        draw_danger_btn(&mut sc, fonts, bx + bw - 120, y0, 104, 30, "Move to Trash", app.hover == HoverZone::ModalOk);
    }
}

fn main() {
    let initial_path = std::env::args().nth(1).map(PathBuf::from).filter(|p| p.is_file());

    let mut win = match AppWindow::new("RustX Photo", "rustx-photo", 940, 620) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };
    let mut canvas = win.init_canvas();
    let mut fonts = FontCache::new();
    let pipe = SelfPipe::new().expect("SelfPipe init failed");
    let decoder = LatestWorker::new(pipe.clone(), |path: PathBuf| decode_image_file(&path, 1600));

    let (gallery, gallery_idx) = if let Some(ref p) = initial_path {
        let g = discover_gallery_images(p);
        let idx = g.iter().position(|x| x == p).unwrap_or(0);
        (g, idx)
    } else {
        (Vec::new(), 0)
    };

    let mut app = PhotoApp {
        gallery,
        gallery_idx,
        current_path: initial_path.clone(),
        image: None,
        loading: initial_path.is_some(),
        zoom: 1.0,
        fit_mode: true,
        pan_x: 0.0,
        pan_y: 0.0,
        dragging_pan: false,
        drag_last: (0, 0),
        slideshow: false,
        show_info: false,
        modified_pixels: false,
        status_msg: None,
        hover: HoverZone::None,
        ctx_menu: None,
        dialog: None,
        confirm_delete: None,
    };

    if let Some(p) = initial_path {
        win.set_title(&format!(
            "{} — RustX Photo",
            p.file_name().and_then(|s| s.to_str()).unwrap_or("Photo")
        ));
        decoder.submit(p);
    }

    let mut frame = AppFrame::default();
    let mut last_slide = std::time::Instant::now();

    let open_gallery_idx = |app: &mut PhotoApp, idx: usize, win: &AppWindow| {
        if let Some(p) = app.gallery.get(idx).cloned() {
            app.gallery_idx = idx;
            app.current_path = Some(p.clone());
            app.loading = true;
            app.image = None;
            app.ctx_menu = None;
            app.dragging_pan = false;
            app.status_msg = None;
            app.modified_pixels = false;
            win.set_title(&format!(
                "{} — RustX Photo",
                p.file_name().and_then(|s| s.to_str()).unwrap_or("Photo")
            ));
            decoder.submit(p);
        }
    };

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
                    if app.fit_mode {
                        let (lw, lh) = win.logical_size(&canvas);
                        app.fit_now(lw, lh);
                    }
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
                    if let Some((ref mut dlg, _)) = app.dialog {
                        if dlg.handle_motion(lx, ly, lw, lh) {
                            frame.invalidate();
                        }
                        continue;
                    }
                    if let Some(ref mut menu) = app.ctx_menu {
                        if menu.set_hover(lx, ly) {
                            frame.invalidate();
                        }
                        continue;
                    }
                    if app.dragging_pan {
                        app.pan_x += (lx - app.drag_last.0) as f32;
                        app.pan_y += (ly - app.drag_last.1) as f32;
                        app.drag_last = (lx, ly);
                        app.fit_mode = false;
                        frame.invalidate();
                        continue;
                    }
                    let nh = app.hit_test(lx, ly, lw, lh);
                    if nh != app.hover {
                        app.hover = nh;
                        win.set_cursor(match nh {
                            HoverZone::Viewport if app.image.is_some() => AppCursor::Grab,
                            HoverZone::ToolBtn(_) | HoverZone::ModalCancel | HoverZone::ModalOk => AppCursor::Pointer,
                            _ => AppCursor::Default,
                        });
                        frame.invalidate();
                    }
                }
                Event::ButtonRelease(e) if e.detail == 1 => {
                    if app.dragging_pan {
                        app.dragging_pan = false;
                        win.set_cursor(AppCursor::Grab);
                    }
                }
                Event::ButtonPress(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);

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
                                FileDialogOutcome::Confirmed(path) => match purpose {
                                    DialogPurpose::OpenImage => {
                                        app.gallery = discover_gallery_images(&path);
                                        let idx = app.gallery.iter().position(|x| x == &path).unwrap_or(0);
                                        open_gallery_idx(&mut app, idx, &win);
                                    }
                                    DialogPurpose::SaveCopy => {
                                        if let Some(ref img) = app.image {
                                            match save_rgba_png(&path, img) {
                                                Ok(()) => app.status_msg = Some(format!("Saved {}", path.display())),
                                                Err(err) => app.status_msg = Some(err),
                                            }
                                        }
                                    }
                                },
                            }
                            frame.invalidate();
                        } else {
                            app.dialog = Some((dlg, purpose));
                        }
                        continue;
                    }

                    if app.confirm_delete.is_some() && e.detail != 1 { continue; }
                    if e.detail == 4 || e.detail == 5 {
                        if let Some(ref img) = app.image {
                            let old_zoom = app.zoom;
                            let factor = if e.detail == 4 { 1.15 } else { 1.0 / 1.15 };
                            app.zoom = (app.zoom * factor).clamp(0.1, 8.0);
                            app.fit_mode = false;
                            let view_y = TOOLBAR_H;
                            let view_h = lh - TOOLBAR_H - STATUS_H;
                            let cx = (lw / 2) as f32 + app.pan_x;
                            let cy = (view_y + view_h / 2) as f32 + app.pan_y;
                            let ratio = app.zoom / old_zoom;
                            app.pan_x += (lx as f32 - cx) * (1.0 - ratio);
                            app.pan_y += (ly as f32 - cy) * (1.0 - ratio);
                            let _ = img;
                            frame.invalidate();
                        }
                        continue;
                    }

                    if let Some(menu) = app.ctx_menu.take() {
                        if let Some(act) = menu.hit(lx, ly) {
                            match act {
                                1 => app.fit_now(lw, lh),
                                2 => {
                                    app.zoom = 1.0;
                                    app.pan_x = 0.0;
                                    app.pan_y = 0.0;
                                    app.fit_mode = false;
                                }
                                3 => {
                                    if let Some(img) = app.image.take() {
                                        app.image = Some(rotate_90_cw(&img));
                                        app.modified_pixels = true;
                                        if app.fit_mode {
                                            app.fit_now(lw, lh);
                                        }
                                    }
                                }
                                4 => {
                                    if let Some(img) = app.image.take() {
                                        app.image = Some(flip_horizontal(&img));
                                        app.modified_pixels = true;
                                    }
                                }
                                5 => {
                                    if let Some(ref p) = app.current_path {
                                        match apply_photo_as_wallpaper(p, app.image.as_ref(), app.modified_pixels) {
                                            Ok(()) => {
                                                send_toast("RustX Photo", "rustx-photo", "Wallpaper Set", "Applied to desktop", 2600);
                                                app.status_msg = Some("Wallpaper applied to desktop".into());
                                            }
                                            Err(err) => app.status_msg = Some(err),
                                        }
                                    }
                                }
                                6 => {
                                    if app.current_path.is_some() {
                                        app.confirm_delete = app.current_path.clone();
                                    }
                                }
                                _ => {}
                            }
                            frame.invalidate();
                            continue;
                        }
                        frame.invalidate();
                        if menu.contains(lx, ly) {
                            continue;
                        }
                    }

                    if e.detail == 3 && ly >= TOOLBAR_H && ly < lh - STATUS_H && app.image.is_some() {
                        app.ctx_menu = Some(ContextMenu::open(
                            vec![
                                ("Fit to Window".into(), 1, true),
                                ("Actual Size (100%)".into(), 2, true),
                                ("Rotate 90° Right".into(), 3, true),
                                ("Flip Horizontal".into(), 4, true),
                                ("Set as Wallpaper".into(), 5, true),
                                ("Move to Trash".into(), 6, true),
                            ],
                            lx,
                            ly,
                            lw,
                            lh,
                        ));
                        frame.invalidate();
                        continue;
                    }

                    if e.detail == 1 {
                        app.status_msg = None;
                        match app.hit_test(lx, ly, lw, lh) {
                            HoverZone::ModalCancel => app.confirm_delete = None,
                            HoverZone::ModalOk => {
                                if let Some(p) = app.confirm_delete.take() {
                                    if let Err(err) = trash_move(&p) {
                                        app.status_msg = Some(err);
                                    } else {
                                        app.gallery.retain(|x| x != &p);
                                        if app.gallery.is_empty() {
                                            app.image = None;
                                            app.current_path = None;
                                            app.slideshow = false;
                                            app.loading = false;
                                            decoder.cancel();
                                            win.set_title("RustX Photo");
                                        } else {
                                            let next = app.gallery_idx.min(app.gallery.len() - 1);
                                            open_gallery_idx(&mut app, next, &win);
                                        }
                                        app.status_msg = Some("Moved to Trash".into());
                                    }
                                }
                            }
                            HoverZone::ToolBtn(i) => match TOOL_LABELS.get(i).copied() {
                                Some("Open") => {
                                    let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/tmp"));
                                    app.dialog = Some((
                                        FileDialog::open(
                                            FileDialogMode::OpenFile,
                                            "Open Image",
                                            &home,
                                            "",
                                            &["png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "tiff", "ico"],
                                        ),
                                        DialogPurpose::OpenImage,
                                    ));
                                }
                                Some("Prev") if !app.gallery.is_empty() => {
                                    let prev = if app.gallery_idx == 0 { app.gallery.len() - 1 } else { app.gallery_idx - 1 };
                                    open_gallery_idx(&mut app, prev, &win);
                                }
                                Some("Next") if !app.gallery.is_empty() => {
                                    let next = (app.gallery_idx + 1) % app.gallery.len();
                                    open_gallery_idx(&mut app, next, &win);
                                }
                                Some("Fit") => app.fit_now(lw, lh),
                                Some("100%") => {
                                    app.zoom = 1.0;
                                    app.pan_x = 0.0;
                                    app.pan_y = 0.0;
                                    app.fit_mode = false;
                                }
                                Some("Rot L") => {
                                    if let Some(img) = app.image.take() {
                                        app.image = Some(rotate_90_ccw(&img));
                                        app.modified_pixels = true;
                                        if app.fit_mode {
                                            app.fit_now(lw, lh);
                                        }
                                    }
                                }
                                Some("Rot R") => {
                                    if let Some(img) = app.image.take() {
                                        app.image = Some(rotate_90_cw(&img));
                                        app.modified_pixels = true;
                                        if app.fit_mode {
                                            app.fit_now(lw, lh);
                                        }
                                    }
                                }
                                Some("Flip H") => {
                                    if let Some(img) = app.image.take() {
                                        app.image = Some(flip_horizontal(&img));
                                        app.modified_pixels = true;
                                    }
                                }
                                Some("Save") if app.image.is_some() => {
                                    let start = app
                                        .current_path
                                        .as_ref()
                                        .and_then(|p| p.parent())
                                        .map(|p| p.to_path_buf())
                                        .unwrap_or_else(|| PathBuf::from("/tmp"));
                                    app.dialog = Some((
                                        FileDialog::open(FileDialogMode::SaveFile, "Save PNG Copy", &start, "edited.png", &["png"]),
                                        DialogPurpose::SaveCopy,
                                    ));
                                }
                                Some("Wallpaper") if app.image.is_some() => {
                                    if let Some(ref p) = app.current_path {
                                        match apply_photo_as_wallpaper(p, app.image.as_ref(), app.modified_pixels) {
                                            Ok(()) => {
                                                app.status_msg = Some("Wallpaper applied to desktop".into());
                                                send_toast("RustX Photo", "rustx-photo", "Wallpaper Set", "Applied to desktop", 2600);
                                            }
                                            Err(err) => app.status_msg = Some(err),
                                        }
                                    }
                                }
                                Some("Slide") => {
                                    app.slideshow = !app.slideshow;
                                    last_slide = std::time::Instant::now();
                                }
                                Some("Info") => app.show_info = !app.show_info,
                                Some("Delete") if !app.loading => {
                                    if app.current_path.is_some() {
                                        app.confirm_delete = app.current_path.clone();
                                    }
                                }
                                _ => {}
                            },
                            HoverZone::Viewport if app.image.is_some() => {
                                app.dragging_pan = true;
                                app.drag_last = (lx, ly);
                                win.set_cursor(AppCursor::Grabbing);
                            }
                            _ => {}
                        }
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
                                if purpose == DialogPurpose::OpenImage {
                                    app.gallery = discover_gallery_images(&path);
                                    let idx = app.gallery.iter().position(|x| x == &path).unwrap_or(0);
                                    open_gallery_idx(&mut app, idx, &win);
                                } else if purpose == DialogPurpose::SaveCopy {
                                    if let Some(ref img) = app.image {
                                        app.status_msg = Some(match save_rgba_png(&path, img) {
                                            Ok(()) => format!("Saved {}", path.display()),
                                            Err(err) => err,
                                        });
                                    }
                                }
                            }
                        }
                        frame.invalidate();
                        continue;
                    }
                    if app.confirm_delete.is_some() {
                        if sym == KEY_ESCAPE { app.confirm_delete = None; }
                        frame.invalidate();
                        continue;
                    }
                    match sym {
                        KEY_LEFT if !app.gallery.is_empty() => {
                            let prev = if app.gallery_idx == 0 { app.gallery.len() - 1 } else { app.gallery_idx - 1 };
                            open_gallery_idx(&mut app, prev, &win);
                            frame.invalidate();
                        }
                        KEY_RIGHT | KEY_SPACE if !app.gallery.is_empty() => {
                            let next = (app.gallery_idx + 1) % app.gallery.len();
                            open_gallery_idx(&mut app, next, &win);
                            frame.invalidate();
                        }
                        _ if ch == Some('v') => {
                            if let Some(img) = app.image.take() {
                                app.image = Some(flip_vertical(&img));
                                app.modified_pixels = true;
                                frame.invalidate();
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        if let Some(res) = decoder.take() {
            last_slide = std::time::Instant::now();
            app.loading = false;
            match res {
                Ok(img) => {
                    app.image = Some(img);
                    let (lw, lh) = win.logical_size(&canvas);
                    app.fit_now(lw, lh);
                    app.status_msg = None;
                }
                Err(err) => {
                    app.image = None;
                    app.status_msg = Some(err);
                }
            }
            frame.invalidate();
        }

        if app.slideshow && app.gallery.len() > 1 && !app.loading && app.dialog.is_none()
            && app.confirm_delete.is_none() && app.ctx_menu.is_none() && last_slide.elapsed().as_millis() >= 3000 {
            last_slide = std::time::Instant::now();
            let next = (app.gallery_idx + 1) % app.gallery.len();
            open_gallery_idx(&mut app, next, &win);
            frame.invalidate();
        }

        if x11_broken || should_exit {
            break;
        }
        frame.present(&win, &mut canvas, |canvas| {
            let (lw, lh) = win.logical_size(canvas);
            draw_app(canvas, &mut fonts, &app, lw, lh, win.win_scale, win.accent);
        });

        let timeout = if app.slideshow { 1000 } else { -1 };
        if win.wait_for_work(Some(&pipe), timeout).is_none() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_zoom_scales_down_large_images_only() {
        let z1 = compute_fit_zoom(3840, 2160, 940, 560);
        assert!(z1 > 0.2 && z1 < 0.3);
        let z2 = compute_fit_zoom(200, 100, 940, 560);
        assert!((z2 - 1.0).abs() < 0.001);
    }

    #[test]
    fn gallery_discovery_sorts_images_only() {
        let dir = PathBuf::from(format!("/tmp/rustx-photo-gal-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("b.jpg"), b"x").unwrap();
        fs::write(dir.join("a.png"), b"x").unwrap();
        fs::write(dir.join("notes.txt"), b"x").unwrap();

        let g = discover_gallery_images(&dir.join("b.jpg"));
        assert_eq!(g.len(), 2);
        assert!(g[0].ends_with("a.png"));
        assert!(g[1].ends_with("b.jpg"));
        let _ = fs::remove_dir_all(&dir);
    }
}
