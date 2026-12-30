use rustx_common::app::{
    fmt_bytes, next_poll_timeout_ms, AppCursor, AppFrame, AppWindow, SelfPipe, WindowEvent,
    KEY_ESCAPE, KEY_LEFT, KEY_RIGHT, KEY_SPACE,
};
use rustx_common::gfx::{Canvas, FontCache, ScaledCanvas};
use rustx_common::icons::{draw_icon_badge, draw_icon_btn, draw_symbol_state, Symbol};
use rustx_common::motion::{load_reduced_motion, SpringPool, PRESS, SETTLE, SMOOTH, SNAPPY};
use rustx_common::notify::{send_toast, write_custom_wallpaper_setting};
use rustx_common::theme::{adwaita, state_layer, AccentPalette};
use rustx_common::trash::trash_move;
use rustx_common::ui::{
    draw_btn, draw_danger_btn, draw_flat_btn, draw_linked_btn, draw_modal_surface,
    draw_spinner, draw_status_bar, toolbar_hit, ContextMenu, FileDialog,
    FileDialogMode, FileDialogOutcome, Rect, ToolbarButton, ToolbarLayout,
};
use rustx_media::classify::is_image_ext;
use rustx_media::image_decode::{
    decode_image_file, flip_horizontal, flip_vertical, rotate_90_ccw, rotate_90_cw, save_rgba_png,
    DecodedImage,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;
use rustx_common::worker::LatestWorker;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

const TRASH_MODAL_SIZE: (i32, i32) = (360, 152);

fn trash_modal_rect(win_w: i32, win_h: i32) -> Rect {
    let w = TRASH_MODAL_SIZE.0.min((win_w - 16).max(200));
    let h = TRASH_MODAL_SIZE.1.min((win_h - 16).max(100));
    Rect::centered((win_w, win_h), (w, h))
}

const TOOLBAR_H: i32 = 46;
const STATUS_H: i32 = 24;

const SP_INFO_SLIDE: u64 = 1;
const SP_MODAL_POP: u64 = 2;
const SP_STATUS_FADE: u64 = 3;
const SP_BTN_PRESS: u64 = 4;
const SP_OSD_PREV: u64 = 5;
const SP_OSD_NEXT: u64 = 6;
const SP_IMG_REVEAL: u64 = 7;
const SP_ZOOM_HINT: u64 = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum DialogPurpose {
    OpenImage,
    SaveCopy,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverZone {
    None,
    ToolBtn(usize),
    OsdPrev,
    OsdNext,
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
    let mut layout = ToolbarLayout::new(Rect::new(10, 10, win_w - 18, 26), 1);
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
        // Keep seamless 1px gaps inside linked groups and 6px between groups.
        let group_break = matches!(label, "Open" | "Next" | "100%" | "Flip H" | "Save" | "Wallpaper" | "Slide" | "Info");
        if group_break {
            layout.advance(5);
        }
    }
    buttons
}

fn osd_arrow_rects(win_w: i32, win_h: i32) -> (Rect, Rect) {
    let view_y = TOOLBAR_H;
    let view_h = (win_h - TOOLBAR_H - STATUS_H).max(40);
    let ay = view_y + (view_h - 36) / 2;
    (Rect::new(14, ay, 36, 36), Rect::new((win_w - 50).max(14), ay, 36, 36))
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
    pressed_tool: Option<usize>,
    pressed_osd: Option<HoverZone>,
    springs: SpringPool,
    spinner_start: Instant,
}

impl PhotoApp {
    fn set_status(&mut self, msg: impl Into<String>) {
        self.status_msg = Some(msg.into());
        self.springs.snap(SP_STATUS_FADE, 0.0);
        self.springs.set_target(SP_STATUS_FADE, 1.0, SETTLE);
    }

    fn pulse_zoom_hint(&mut self) {
        self.springs.snap(SP_ZOOM_HINT, 1.0);
        self.springs.set_target(SP_ZOOM_HINT, 0.0, SETTLE);
    }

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
            let Rect { x: bx, y: by, width: bw, height: bh } = trash_modal_rect(win_w, win_h);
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
            if self.gallery.len() > 1 && self.image.is_some() {
                let (prev_r, next_r) = osd_arrow_rects(win_w, win_h);
                if prev_r.contains(lx, ly) {
                    return HoverZone::OsdPrev;
                }
                if next_r.contains(lx, ly) {
                    return HoverZone::OsdNext;
                }
            }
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

    let press_dy = (app.springs.get(SP_BTN_PRESS).clamp(0.0, 1.0) * 1.5).round() as i32;
    let reveal_t = app.springs.get_or(SP_IMG_REVEAL, 1.0).clamp(0.0, 1.0);

    if app.loading {
        let phase = if app.springs.reduced_motion {
            0.0
        } else {
            app.spinner_start.elapsed().as_secs_f32() * 5.0
        };
        draw_spinner(&mut sc, win_w / 2, view_y + view_h / 2 - 14, 16.0, phase, accent);
        let msg = "Decoding image...";
        let tw = sc.measure_text_bold(fonts, msg, 13.0);
        sc.draw_text_bold(fonts, msg, win_w / 2 - tw / 2, view_y + view_h / 2 + 24, 13.0, accent.text_secondary);
    } else if let Some(ref img) = app.image {
        let dw = ((img.width as f32) * app.zoom).round().max(1.0) as i32;
        let dh = ((img.height as f32) * app.zoom).round().max(1.0) as i32;
        let settle_dy = ((1.0 - reveal_t) * 4.0).round() as i32;
        let dx = (win_w - dw) / 2 + app.pan_x.round() as i32;
        let dy = view_y + (view_h - dh) / 2 + app.pan_y.round() as i32 + settle_dy;
        sc.blit_rgba_scaled_fit(dx, dy, dw, dh, img.width, img.height, &img.rgba, true);

        if app.gallery.len() > 1 {
            let (prev_r, next_r) = osd_arrow_rects(win_w, win_h);
            for (r, sym, key, zone, dir) in [
                (prev_r, Symbol::ChevronLeft, SP_OSD_PREV, HoverZone::OsdPrev, -1),
                (next_r, Symbol::ChevronRight, SP_OSD_NEXT, HoverZone::OsdNext, 1),
            ] {
                let ht = app.springs.get(key).clamp(0.0, 1.0);
                let ox = (ht * 1.5).round() as i32 * dir;
                let oy = if app.pressed_osd == Some(zone) { press_dy } else { 0 };
                let bx = r.x + ox;
                let by = r.y + oy;
                let rad = r.height / 2;
                let bg_alpha = (218.0 + ht * 26.0).round() as u8;
                let pill_bg = if ht > 0.25 {
                    state_layer(0x2A2A2E, 0xFFFFFF, (ht * 10.0).round() as u32)
                } else {
                    0x2A2A2E
                };
                sc.fill_rounded_rect(bx, by + 2, r.width, r.height, rad, 0x000000, (52.0 + ht * 20.0).round() as u8);
                sc.fill_rounded_rect(bx, by, r.width, r.height, rad, pill_bg, bg_alpha);
                sc.stroke_rounded_rect(bx, by, r.width, r.height, rad, 0xFFFFFF, (18.0 + ht * 14.0).round() as u8);
                let fg = if ht > 0.25 { 0xFFFFFF } else { accent.text_secondary };
                draw_symbol_state(&mut sc, sym, false, bx + r.width / 2, by + r.height / 2, 18, fg);
            }
        }

        let zoom_t = app.springs.get(SP_ZOOM_HINT).clamp(0.0, 1.0);
        if zoom_t > 0.04 {
            let ztxt = format!("{:.0}%", app.zoom * 100.0);
            let pw = (sc.measure_text_bold(fonts, &ztxt, 11.5) + 24).max(54);
            let ph = 26;
            let px = win_w / 2 - pw / 2;
            let py = win_h - STATUS_H - ph - 14 + ((1.0 - zoom_t) * 4.0).round() as i32;
            let alpha = (zoom_t * 234.0).round() as u8;
            sc.fill_rounded_rect(px, py, pw, ph, ph / 2, 0x2A2A2E, alpha);
            sc.stroke_rounded_rect(px, py, pw, ph, ph / 2, 0xFFFFFF, (zoom_t * 20.0).round() as u8);
            let tw = sc.measure_text_bold(fonts, &ztxt, 11.5);
            let fg = state_layer(0x2A2A2E, 0xFFFFFF, (zoom_t * 100.0).round() as u32);
            sc.draw_text_bold(fonts, &ztxt, px + (pw - tw) / 2, py + 17, 11.5, fg);
        }
    } else {
        let cw = 380.min((win_w - 24).max(220));
        let cx = win_w / 2 - cw / 2;
        let cy = view_y + view_h / 2 - 58;
        sc.fill_rounded_rect(cx, cy, cw, 116, adwaita::RADIUS_MD, 0x303034, 255);
        draw_icon_badge(&mut sc, Rect::new(cx + 28, cy + 16, 44, 44), Symbol::Photo, true, accent.soft_bg, accent.soft_fg, 24);
        let title = sc.truncate_text_bold(fonts, "RustX Photo Viewer", 15.5, (cw - 96).max(80));
        sc.draw_text_bold(fonts, &title, cx + 84, cy + 44, 15.5, accent.text_primary);
        let sub = sc.truncate_text(
            fonts,
            "Click Open to view PNG, JPEG, WebP, GIF, SVG, TIFF, BMP & more",
            11.0,
            (cw - 48).max(80),
        );
        sc.draw_text(fonts, &sub, cx + 24, cy + 82, 11.0, accent.text_secondary);
    }

    // Paint the seamless headerbar after the viewport so a panned image can't cover it.
    sc.fill_rect(0, 0, win_w, TOOLBAR_H, accent.bg_deep, 255);
    for button in tool_buttons(win_w) {
        let hov = app.hover == HoverZone::ToolBtn(button.action);
        let mut bounds = button.bounds;
        if app.pressed_tool == Some(button.action) {
            bounds.y += press_dy;
        }
        let selected = match button.label {
            "Fit" => app.fit_mode,
            "Slide" => app.slideshow,
            "Info" => app.show_info,
            _ => false,
        };
        let symbol = match button.label {
            "Open" => Some(Symbol::Folder),
            "Prev" => Some(Symbol::Back),
            "Next" => Some(Symbol::Forward),
            "Fit" => Some(Symbol::Fit),
            "100%" => Some(Symbol::ActualSize),
            "Rot L" => Some(Symbol::RotateLeft),
            "Rot R" => Some(Symbol::RotateRight),
            "Save" => Some(Symbol::Save),
            "Slide" => Some(Symbol::Play),
            "Info" => Some(Symbol::Info),
            _ => None,
        };
        match button.label {
            "Prev" | "Fit" | "Rot L" => {
                draw_linked_btn(&mut sc, fonts, bounds, (adwaita::RADIUS_SM, 0), "", hov, selected, accent);
                if let Some(sym) = symbol {
                    let fg = if selected { accent.on_primary } else if hov { accent.text_primary } else { accent.text_secondary };
                    draw_symbol_state(&mut sc, sym, selected, bounds.x + bounds.width / 2, bounds.y + bounds.height / 2, 16, fg);
                }
            }
            "Rot R" => {
                draw_linked_btn(&mut sc, fonts, bounds, (0, 0), "", hov, selected, accent);
                if let Some(sym) = symbol {
                    let fg = if selected { accent.on_primary } else if hov { accent.text_primary } else { accent.text_secondary };
                    draw_symbol_state(&mut sc, sym, selected, bounds.x + bounds.width / 2, bounds.y + bounds.height / 2, 16, fg);
                }
            }
            "Next" | "100%" | "Flip H" => {
                let lbl = if symbol.is_some() { "" } else { button.label };
                draw_linked_btn(&mut sc, fonts, bounds, (0, adwaita::RADIUS_SM), lbl, hov, selected, accent);
                if let Some(sym) = symbol {
                    let fg = if selected { accent.on_primary } else if hov { accent.text_primary } else { accent.text_secondary };
                    draw_symbol_state(&mut sc, sym, selected, bounds.x + bounds.width / 2, bounds.y + bounds.height / 2, 16, fg);
                }
            }
            "Delete" => {
                draw_danger_btn(&mut sc, fonts, bounds.x, bounds.y, bounds.width, bounds.height, button.label, hov);
            }
            _ => {
                if let Some(sym) = symbol {
                    draw_icon_btn(&mut sc, fonts, bounds, "", sym, hov, selected, accent);
                } else {
                    draw_flat_btn(&mut sc, fonts, bounds.x, bounds.y, bounds.width, bounds.height, button.label, hov, selected, accent);
                }
            }
        }
    }

    let info_t = app.springs.get(SP_INFO_SLIDE).clamp(0.0, 1.0);
    if info_t > 0.01 {
        if let Some(ref img) = app.image {
            let iw = 248;
            let ih = 158;
            let ix = win_w - iw - 12 + ((1.0 - info_t) * 16.0).round() as i32;
            let iy = TOOLBAR_H + 12;
            let bg_alpha = (info_t * 244.0).round() as u8;
            let brd_alpha = (info_t * 22.0).round() as u8;
            sc.fill_rounded_rect(ix + 1, iy + 3, iw, ih, adwaita::RADIUS_MD, 0x000000, (info_t * 64.0).round() as u8);
            sc.fill_rounded_rect(ix, iy, iw, ih, adwaita::RADIUS_MD, 0x2A2A2E, bg_alpha);
            sc.stroke_rounded_rect(ix, iy, iw, ih, adwaita::RADIUS_MD, 0xFFFFFF, brd_alpha);
            let fg_pct = (info_t * 100.0).round() as u32;
            let fg_pri = state_layer(0x2A2A2E, 0xFFFFFF, fg_pct);
            let fg_sec = state_layer(0x2A2A2E, accent.text_secondary, fg_pct);
            sc.draw_text_bold(fonts, "Image Details", ix + 16, iy + 25, 12.5, fg_pri);
            sc.fill_rect(ix + 1, iy + 36, iw - 2, 1, 0xFFFFFF, (info_t * 20.0).round() as u8);
            let mp = (img.width as f64 * img.height as f64) / 1_000_000.0;
            let rows = [
                ("Format", img.format.clone()),
                ("Dimensions", format!("{} × {} ({:.1} MP)", img.width, img.height, mp)),
                ("File Size", fmt_bytes(img.file_bytes)),
                ("Zoom", format!("{:.0}%", app.zoom * 100.0)),
            ];
            for (r, (k, v)) in rows.iter().enumerate() {
                let ry = iy + 58 + (r as i32) * 24;
                sc.draw_text(fonts, k, ix + 16, ry, 11.0, fg_sec);
                let vw = sc.measure_text_bold(fonts, v, 11.0);
                sc.draw_text_bold(fonts, v, ix + iw - 16 - vw, ry, 11.0, fg_pri);
            }
        }
    }

    let fade_t = app.springs.get(SP_STATUS_FADE).clamp(0.0, 1.0);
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
    let mut status_accent = accent;
    if fade_t < 0.99 {
        let pct = (fade_t * 100.0).round() as u32;
        status_accent.text_secondary = state_layer(
            accent.bg_sidebar,
            accent.text_secondary,
            pct,
        );
    }
    draw_status_bar(&mut sc, fonts, win_w, win_h, STATUS_H, &left, &right, status_accent);

    if let Some(ref menu) = app.ctx_menu {
        menu.draw(&mut sc, fonts, accent);
    }
    if let Some((ref dlg, _)) = app.dialog {
        dlg.draw(&mut sc, fonts, win_w, win_h, accent);
    }
    if let Some(ref p) = app.confirm_delete {
        let modal_t = app.springs.get(SP_MODAL_POP).clamp(0.0, 1.0);
        let mut bounds = trash_modal_rect(win_w, win_h);
        bounds.y += ((1.0 - modal_t) * 8.0).round() as i32;
        draw_modal_surface(&mut sc, (win_w, win_h), bounds, accent);
        let Rect { x: bx, y: by, width: bw, height: bh } = bounds;
        sc.draw_text_bold(fonts, "Move to Trash?", bx + 18, by + 32, 15.0, accent.text_primary);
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
        pressed_tool: None,
        pressed_osd: None,
        springs: SpringPool::with_reduced_motion(load_reduced_motion()),
        spinner_start: Instant::now(),
    };
    app.springs.snap(SP_STATUS_FADE, 1.0);
    app.springs.snap(SP_IMG_REVEAL, 1.0);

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
                Event::LeaveNotify(_) => {
                    if app.hover != HoverZone::None {
                        app.hover = HoverZone::None;
                        app.springs.set_target(SP_OSD_PREV, 0.0, SNAPPY);
                        app.springs.set_target(SP_OSD_NEXT, 0.0, SNAPPY);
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
                        app.springs.set_target(SP_OSD_PREV, if nh == HoverZone::OsdPrev { 1.0 } else { 0.0 }, SNAPPY);
                        app.springs.set_target(SP_OSD_NEXT, if nh == HoverZone::OsdNext { 1.0 } else { 0.0 }, SNAPPY);
                        win.set_cursor(match nh {
                            HoverZone::Viewport if app.image.is_some() => AppCursor::Grab,
                            HoverZone::ToolBtn(_)
                            | HoverZone::OsdPrev
                            | HoverZone::OsdNext
                            | HoverZone::ModalCancel
                            | HoverZone::ModalOk => AppCursor::Pointer,
                            _ => AppCursor::Default,
                        });
                        frame.invalidate();
                    }
                }
                Event::ButtonRelease(e) if e.detail == 1 => {
                    let had_press = app.pressed_tool.take().is_some() || app.pressed_osd.take().is_some();
                    if app.dragging_pan {
                        app.dragging_pan = false;
                        win.set_cursor(AppCursor::Grab);
                    }
                    if had_press {
                        frame.invalidate();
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
                                                Ok(()) => app.set_status(format!("Saved {}", path.display())),
                                                Err(err) => app.set_status(err),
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
                        if app.image.is_some() {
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
                            app.pulse_zoom_hint();
                            frame.invalidate();
                        }
                        continue;
                    }

                    if let Some(menu) = app.ctx_menu.take() {
                        if let Some(act) = menu.hit(lx, ly) {
                            match act {
                                1 => {
                                    app.fit_now(lw, lh);
                                    app.pulse_zoom_hint();
                                }
                                2 => {
                                    app.zoom = 1.0;
                                    app.pan_x = 0.0;
                                    app.pan_y = 0.0;
                                    app.fit_mode = false;
                                    app.pulse_zoom_hint();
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
                                                app.set_status("Wallpaper applied to desktop");
                                            }
                                            Err(err) => app.set_status(err),
                                        }
                                    }
                                }
                                6 => {
                                    if app.current_path.is_some() {
                                        app.confirm_delete = app.current_path.clone();
                                        app.springs.snap(SP_MODAL_POP, 0.0);
                                        app.springs.set_target(SP_MODAL_POP, 1.0, SNAPPY);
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
                                        app.set_status(err);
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
                                        app.set_status("Moved to Trash");
                                    }
                                }
                            }
                            HoverZone::ToolBtn(i) => {
                                app.pressed_tool = Some(i);
                                app.springs.snap(SP_BTN_PRESS, 1.0);
                                app.springs.set_target(SP_BTN_PRESS, 0.0, PRESS);
                                match TOOL_LABELS.get(i).copied() {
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
                                Some("Fit") => {
                                    app.fit_now(lw, lh);
                                    app.pulse_zoom_hint();
                                }
                                Some("100%") => {
                                    app.zoom = 1.0;
                                    app.pan_x = 0.0;
                                    app.pan_y = 0.0;
                                    app.fit_mode = false;
                                    app.pulse_zoom_hint();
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
                                                app.set_status("Wallpaper applied to desktop");
                                                send_toast("RustX Photo", "rustx-photo", "Wallpaper Set", "Applied to desktop", 2600);
                                            }
                                            Err(err) => app.set_status(err),
                                        }
                                    }
                                }
                                Some("Slide") => {
                                    app.slideshow = !app.slideshow;
                                    last_slide = std::time::Instant::now();
                                }
                                Some("Info") => {
                                    app.show_info = !app.show_info;
                                    app.springs.set_target(
                                        SP_INFO_SLIDE,
                                        if app.show_info { 1.0 } else { 0.0 },
                                        SMOOTH,
                                    );
                                }
                                Some("Delete") if !app.loading => {
                                    if app.current_path.is_some() {
                                        app.confirm_delete = app.current_path.clone();
                                        app.springs.snap(SP_MODAL_POP, 0.0);
                                        app.springs.set_target(SP_MODAL_POP, 1.0, SNAPPY);
                                    }
                                }
                                _ => {}
                            }
                            }
                            HoverZone::OsdPrev if !app.gallery.is_empty() => {
                                app.pressed_osd = Some(HoverZone::OsdPrev);
                                app.springs.snap(SP_BTN_PRESS, 1.0);
                                app.springs.set_target(SP_BTN_PRESS, 0.0, PRESS);
                                let prev = if app.gallery_idx == 0 { app.gallery.len() - 1 } else { app.gallery_idx - 1 };
                                open_gallery_idx(&mut app, prev, &win);
                            }
                            HoverZone::OsdNext if !app.gallery.is_empty() => {
                                app.pressed_osd = Some(HoverZone::OsdNext);
                                app.springs.snap(SP_BTN_PRESS, 1.0);
                                app.springs.set_target(SP_BTN_PRESS, 0.0, PRESS);
                                let next = (app.gallery_idx + 1) % app.gallery.len();
                                open_gallery_idx(&mut app, next, &win);
                            }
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
                                        let msg = match save_rgba_png(&path, img) {
                                            Ok(()) => format!("Saved {}", path.display()),
                                            Err(err) => err,
                                        };
                                        app.set_status(msg);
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
                    app.springs.snap(SP_IMG_REVEAL, 0.0);
                    app.springs.set_target(SP_IMG_REVEAL, 1.0, SMOOTH);
                    app.springs.snap(SP_STATUS_FADE, 0.0);
                    app.springs.set_target(SP_STATUS_FADE, 1.0, SETTLE);
                }
                Err(err) => {
                    app.image = None;
                    app.status_msg = Some(err);
                    app.springs.snap(SP_STATUS_FADE, 0.0);
                    app.springs.set_target(SP_STATUS_FADE, 1.0, SETTLE);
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
        let spinning = app.loading && !app.springs.reduced_motion;
        let was_anim = app.springs.any_active();
        let still_anim = app.springs.tick();
        if was_anim || still_anim || spinning {
            frame.invalidate();
        }
        frame.present(&win, &mut canvas, |canvas| {
            let (lw, lh) = win.logical_size(canvas);
            draw_app(canvas, &mut fonts, &app, lw, lh, win.win_scale, win.accent);
        });

        let idle_ms = if spinning {
            16
        } else if app.slideshow {
            1000
        } else {
            -1
        };
        let timeout = next_poll_timeout_ms(app.springs.any_active(), idle_ms);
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
