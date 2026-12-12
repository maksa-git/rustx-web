use rustx_common::app::{
    draw_btn, draw_danger_btn, draw_status_bar, fmt_bytes, wait_x11_or_pipe, AppCursor, AppWindow,
    ContextMenu, FileDialog, FileDialogMode, FileDialogOutcome, SelfPipe, KEY_ESCAPE, KEY_LEFT,
    KEY_RIGHT, KEY_SPACE,
};
use rustx_common::gfx::{union_expose_rect, Canvas, FontCache, ScaledCanvas};
use rustx_common::notify::send_toast;
use rustx_common::theme::{self as th, AccentPalette};
use rustx_media::classify::is_image_ext;
use rustx_media::image_decode::{
    decode_image_file, flip_horizontal, flip_vertical, rotate_90_ccw, rotate_90_cw, save_rgba_png,
    DecodedImage,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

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

fn tool_buttons(win_w: i32) -> Vec<(i32, i32, i32, i32, &'static str)> {
    let mut x = 10;
    let mut out = Vec::new();
    for &lbl in &TOOL_LABELS {
        let w = match lbl {
            "Wallpaper" => 78,
            "Delete" | "Flip H" => 54,
            "Open" | "Prev" | "Next" | "100%" | "Rot L" | "Rot R" | "Save" | "Slide" | "Info" => 48,
            "Fit" => 36,
            _ => 48,
        };
        if x + w > win_w - 8 {
            break;
        }
        out.push((x, 8, w, 26, lbl));
        x += w + 5;
    }
    out
}

pub fn discover_gallery_images(path: &Path) -> Vec<PathBuf> {
    let Some(dir) = path.parent() else {
        return vec![path.to_path_buf()];
    };
    let mut list: Vec<PathBuf> = fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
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
    if list.is_empty() && path.is_file() {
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

fn write_custom_wallpaper_conf(path: &Path) -> Result<(), String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    let conf_path = PathBuf::from(home).join(".config/rustx-shell/settings.conf");
    if let Some(parent) = conf_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let existing = fs::read_to_string(&conf_path).unwrap_or_default();
    let mut lines: Vec<String> = existing
        .lines()
        .filter(|l| !l.trim_start().starts_with("CUSTOM_WALLPAPER="))
        .map(|l| l.to_string())
        .collect();
    lines.push(format!("CUSTOM_WALLPAPER={}", path.display()));
    let mut out = lines.join("\n");
    out.push('\n');
    fs::write(&conf_path, out).map_err(|e| format!("Failed saving wallpaper config: {}", e))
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
            let (bw, bh) = (360, 152);
            let (bx, by) = ((win_w - bw) / 2, (win_h - bh) / 2);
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
            for (i, (bx, by, bw, bh, _)) in tool_buttons(win_w).iter().enumerate() {
                if lx >= *bx && lx <= *bx + *bw && ly >= *by && ly <= *by + *bh {
                    return HoverZone::ToolBtn(i);
                }
            }
            return HoverZone::None;
        }
        if ly < win_h - STATUS_H {
            return HoverZone::Viewport;
        }
        HoverZone::None
    }
}

fn spawn_decode(
    path: PathBuf,
    tx: mpsc::Sender<(PathBuf, Result<DecodedImage, String>)>,
    pipe: SelfPipe,
) {
    std::thread::spawn(move || {
        let res = decode_image_file(&path, 1600);
        let _ = tx.send((path, res));
        pipe.wake();
    });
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
    canvas.clear(0x090B10);
    let mut sc = ScaledCanvas::new(canvas, scale);

    // Toolbar
    sc.fill_vgradient_rect(0, 0, win_w, TOOLBAR_H, th::BG_HEADER, th::BG_SIDEBAR, 255);
    sc.fill_rect(0, TOOLBAR_H - 1, win_w, 1, th::BORDER_HAIRLINE, 255);
    for (i, &(bx, by, bw, bh, lbl)) in tool_buttons(win_w).iter().enumerate() {
        let hov = app.hover == HoverZone::ToolBtn(i);
        let act = (lbl == "Fit" && app.fit_mode)
            || (lbl == "Slide" && app.slideshow)
            || (lbl == "Info" && app.show_info);
        if lbl == "Delete" {
            draw_danger_btn(&mut sc, fonts, bx, by, bw, bh, lbl, hov);
        } else {
            draw_btn(&mut sc, fonts, bx, by, bw, bh, lbl, hov, act, accent);
        }
    }

    let view_y = TOOLBAR_H;
    let view_h = (win_h - TOOLBAR_H - STATUS_H).max(40);

    if app.loading {
        sc.draw_text_bold(fonts, "Decoding image...", win_w / 2 - 64, view_y + view_h / 2, 14.0, th::TEXT_SECONDARY);
    } else if let Some(ref img) = app.image {
        let dw = ((img.width as f32) * app.zoom).round().max(1.0) as i32;
        let dh = ((img.height as f32) * app.zoom).round().max(1.0) as i32;
        let dx = (win_w - dw) / 2 + app.pan_x.round() as i32;
        let dy = view_y + (view_h - dh) / 2 + app.pan_y.round() as i32;
        sc.blit_rgba_scaled_fit(dx, dy, dw, dh, img.width, img.height, &img.rgba, true);
    } else {
        sc.fill_vgradient_rounded_rect(win_w / 2 - 190, view_y + view_h / 2 - 58, 380, 116, 14, th::SURFACE_ELEVATED, th::BG_HEADER, 255);
        sc.stroke_rounded_rect(win_w / 2 - 190, view_y + view_h / 2 - 58, 380, 116, 14, th::BORDER_SUBTLE, 255);
        sc.draw_text_bold(fonts, "RustX Photo Viewer", win_w / 2 - 74, view_y + view_h / 2 - 12, 15.5, th::TEXT_PRIMARY);
        sc.draw_text(
            fonts,
            "Click Open to view PNG, JPEG, WebP, GIF, SVG, TIFF, BMP & more",
            win_w / 2 - 166,
            view_y + view_h / 2 + 18,
            11.0,
            th::TEXT_SECONDARY,
        );
    }

    // Re-draw toolbar and status bar margins cleanly in case image panned over them
    if app.image.is_some() {
        sc.fill_vgradient_rect(0, 0, win_w, TOOLBAR_H, th::BG_HEADER, th::BG_SIDEBAR, 255);
        sc.fill_rect(0, TOOLBAR_H - 1, win_w, 1, th::BORDER_HAIRLINE, 255);
        for (i, &(bx, by, bw, bh, lbl)) in tool_buttons(win_w).iter().enumerate() {
            let hov = app.hover == HoverZone::ToolBtn(i);
            let act = (lbl == "Fit" && app.fit_mode)
                || (lbl == "Slide" && app.slideshow)
                || (lbl == "Info" && app.show_info);
            if lbl == "Delete" {
                draw_danger_btn(&mut sc, fonts, bx, by, bw, bh, lbl, hov);
            } else {
                draw_btn(&mut sc, fonts, bx, by, bw, bh, lbl, hov, act, accent);
            }
        }
    }

    if app.show_info {
        if let Some(ref img) = app.image {
            let iw = 248;
            let ih = 152;
            let ix = win_w - iw - 14;
            let iy = TOOLBAR_H + 12;
            sc.fill_vgradient_rounded_rect(ix, iy, iw, ih, 10, th::SURFACE_ELEVATED, th::BG_SIDEBAR, 240);
            sc.stroke_rounded_rect(ix, iy, iw, ih, 10, th::BORDER_STRONG, 255);
            sc.draw_text_bold(fonts, "Image Details", ix + 14, iy + 24, 12.5, th::TEXT_PRIMARY);
            let mp = (img.width as f64 * img.height as f64) / 1_000_000.0;
            let rows = [
                ("Format", img.format.clone()),
                ("Dimensions", format!("{} × {} ({:.1} MP)", img.width, img.height, mp)),
                ("File Size", fmt_bytes(img.file_bytes)),
                ("Zoom", format!("{:.0}%", app.zoom * 100.0)),
            ];
            for (r, (k, v)) in rows.iter().enumerate() {
                let ry = iy + 50 + (r as i32) * 24;
                sc.draw_text(fonts, k, ix + 14, ry, 11.0, th::TEXT_SECONDARY);
                let vw = sc.measure_text_bold(fonts, v, 11.0);
                sc.draw_text_bold(fonts, v, ix + iw - 14 - vw, ry, 11.0, th::TEXT_PRIMARY);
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
        sc.fill_rect(0, 0, win_w, win_h, 0x040609, 175);
        let (bw, bh) = (360, 152);
        let (bx, by) = ((win_w - bw) / 2, (win_h - bh) / 2);
        sc.fill_vgradient_rounded_rect(bx, by, bw, bh, 12, th::SURFACE_ELEVATED, th::BG_BASE, 255);
        sc.stroke_rounded_rect(bx, by, bw, bh, 12, th::BORDER_STRONG, 255);
        sc.draw_text_bold(fonts, "Delete Image?", bx + 18, by + 32, 14.5, th::TEXT_PRIMARY);
        let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("image");
        sc.draw_text(fonts, &format!("Delete \"{}\" permanently?", fname), bx + 18, by + 68, 12.0, th::TEXT_SECONDARY);
        let y0 = by + bh - 46;
        draw_btn(&mut sc, fonts, bx + bw - 184, y0, 78, 30, "Cancel", app.hover == HoverZone::ModalCancel, false, accent);
        draw_danger_btn(&mut sc, fonts, bx + bw - 96, y0, 80, 30, "Delete", app.hover == HoverZone::ModalOk);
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
    let (tx, rx) = mpsc::channel::<(PathBuf, Result<DecodedImage, String>)>();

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
        spawn_decode(p, tx.clone(), pipe.clone());
    }

    let mut dirty = true;
    let mut expose_rect: Option<(i32, i32, i32, i32)> = None;
    let mut last_slide = std::time::Instant::now();

    let open_gallery_idx = |app: &mut PhotoApp, idx: usize, win: &AppWindow| {
        if let Some(p) = app.gallery.get(idx).cloned() {
            app.gallery_idx = idx;
            app.current_path = Some(p.clone());
            app.loading = true;
            app.modified_pixels = false;
            win.set_title(&format!(
                "{} — RustX Photo",
                p.file_name().and_then(|s| s.to_str()).unwrap_or("Photo")
            ));
            spawn_decode(p, tx.clone(), pipe.clone());
        }
    };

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
                        if app.fit_mode {
                            let (lw, lh) = win.logical_size(&canvas);
                            app.fit_now(lw, lh);
                        }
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
                    if app.dragging_pan {
                        app.pan_x += (lx - app.drag_last.0) as f32;
                        app.pan_y += (ly - app.drag_last.1) as f32;
                        app.drag_last = (lx, ly);
                        app.fit_mode = false;
                        dirty = true;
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
                        dirty = true;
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
                            dirty = true;
                        } else {
                            app.dialog = Some((dlg, purpose));
                        }
                        continue;
                    }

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
                            dirty = true;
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
                                        if write_custom_wallpaper_conf(p).is_ok() {
                                            send_toast("RustX Photo", "rustx-photo", "Wallpaper Saved", "Open Settings -> Appearance to refresh if needed", 2800);
                                            app.status_msg = Some("Wallpaper updated in settings".into());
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
                            dirty = true;
                            continue;
                        }
                        dirty = true;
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
                                ("Delete File".into(), 6, true),
                            ],
                            lx,
                            ly,
                            lw,
                            lh,
                        ));
                        dirty = true;
                        continue;
                    }

                    if e.detail == 1 {
                        app.status_msg = None;
                        match app.hit_test(lx, ly, lw, lh) {
                            HoverZone::ModalCancel => app.confirm_delete = None,
                            HoverZone::ModalOk => {
                                if let Some(p) = app.confirm_delete.take() {
                                    if fs::remove_file(&p).is_ok() {
                                        app.gallery.retain(|x| x != &p);
                                        if app.gallery.is_empty() {
                                            app.image = None;
                                            app.current_path = None;
                                        } else {
                                            let next = app.gallery_idx.min(app.gallery.len() - 1);
                                            open_gallery_idx(&mut app, next, &win);
                                        }
                                        app.status_msg = Some("Deleted image".into());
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
                                Some("Wallpaper") => {
                                    if let Some(ref p) = app.current_path {
                                        if app.modified_pixels {
                                            if let Some(ref img) = app.image {
                                                let wp_out = p.with_file_name("rustx-wallpaper.png");
                                                let _ = save_rgba_png(&wp_out, img);
                                                let _ = write_custom_wallpaper_conf(&wp_out);
                                            }
                                        } else {
                                            let _ = write_custom_wallpaper_conf(p);
                                        }
                                        app.status_msg = Some("Set as custom wallpaper".into());
                                        send_toast("RustX Photo", "rustx-photo", "Wallpaper Set", "Applied to desktop config", 2800);
                                    }
                                }
                                Some("Slide") => {
                                    app.slideshow = !app.slideshow;
                                    last_slide = std::time::Instant::now();
                                }
                                Some("Info") => app.show_info = !app.show_info,
                                Some("Delete") => {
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
                                if purpose == DialogPurpose::OpenImage {
                                    app.gallery = discover_gallery_images(&path);
                                    let idx = app.gallery.iter().position(|x| x == &path).unwrap_or(0);
                                    open_gallery_idx(&mut app, idx, &win);
                                } else if purpose == DialogPurpose::SaveCopy {
                                    if let Some(ref img) = app.image {
                                        let _ = save_rgba_png(&path, img);
                                    }
                                }
                            }
                        }
                        dirty = true;
                        continue;
                    }
                    if app.confirm_delete.is_some() && sym == KEY_ESCAPE {
                        app.confirm_delete = None;
                        dirty = true;
                        continue;
                    }
                    match sym {
                        KEY_LEFT if !app.gallery.is_empty() => {
                            let prev = if app.gallery_idx == 0 { app.gallery.len() - 1 } else { app.gallery_idx - 1 };
                            open_gallery_idx(&mut app, prev, &win);
                            dirty = true;
                        }
                        KEY_RIGHT | KEY_SPACE if !app.gallery.is_empty() => {
                            let next = (app.gallery_idx + 1) % app.gallery.len();
                            open_gallery_idx(&mut app, next, &win);
                            dirty = true;
                        }
                        _ if ch == Some('v') => {
                            if let Some(img) = app.image.take() {
                                app.image = Some(flip_vertical(&img));
                                app.modified_pixels = true;
                                dirty = true;
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        while let Ok((p, res)) = rx.try_recv() {
            if app.current_path.as_ref() == Some(&p) {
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
                dirty = true;
            }
        }

        if app.slideshow && !app.gallery.is_empty() && last_slide.elapsed().as_millis() >= 3000 {
            last_slide = std::time::Instant::now();
            let next = (app.gallery_idx + 1) % app.gallery.len();
            open_gallery_idx(&mut app, next, &win);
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

        let timeout = if app.slideshow { 1000 } else { -1 };
        let (_, pipe_in, x_err) = wait_x11_or_pipe(win.x11_fd, pipe.fd(), timeout);
        if pipe_in {
            pipe.drain();
        }
        if x_err {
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
