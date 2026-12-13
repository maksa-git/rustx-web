mod annotate;
mod capture;

use annotate::{
    composite_screenshot, sample_pixel_hex, Annotation, BeautifyOpts, CropRect, BEAUTIFY_PRESETS,
};
use capture::{
    capture_root_region, list_capture_windows, run_region_selector_overlay,
    run_window_picker_overlay, RegionOutcome,
};
use chrono::Local;
use rustx_common::app::{
    draw_btn, draw_input, draw_status_bar, draw_toolbar_tooltip, fmt_bytes,
    wait_x11_or_pipe, AppCursor, AppWindow, FileDialog, FileDialogMode, FileDialogOutcome,
    SelfPipe, KEY_BACKSPACE, KEY_ESCAPE, KEY_KP_ENTER, KEY_RETURN,
};
use rustx_common::gfx::{union_expose_rect, FontCache, ScaledCanvas};
use rustx_common::icons::{draw_symbol, Symbol};
use rustx_common::notify::{send_toast, write_custom_wallpaper_setting};
use rustx_common::theme::AccentPalette;
use rustx_media::classify::launch_app_with_args;
use rustx_media::image_decode::{
    decode_image_file, encode_rgba_to_png_bytes, save_rgba_encoded, save_rgba_png, DecodedImage,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

const TOP_H: i32 = 44;
const STYLE_H: i32 = 38;
const RAIL_W: i32 = 102;
const TOOL_SIZE: i32 = 28;
const TOOL_STEP: i32 = 32;
const STRIP_H: i32 = 54;
const STATUS_H: i32 = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Pan,
    Arrow,
    Line,
    Rect,
    RoundRect,
    FillBox,
    Ellipse,
    Pen,
    Highlight,
    Text,
    StepBadge,
    Pixelate,
    Redact,
    Crop,
    Eyedropper,
}

const TOOLS: &[(Tool, &str, Symbol)] = &[
    (Tool::Pan, "Move / Pan", Symbol::Pan),
    (Tool::Arrow, "Arrow", Symbol::Arrow),
    (Tool::Line, "Line", Symbol::Line),
    (Tool::Rect, "Rectangle", Symbol::Rect),
    (Tool::RoundRect, "Rounded rectangle", Symbol::RoundRect),
    (Tool::FillBox, "Filled rectangle", Symbol::FillBox),
    (Tool::Ellipse, "Ellipse", Symbol::Ellipse),
    (Tool::Pen, "Freehand", Symbol::Pen),
    (Tool::Highlight, "Highlight", Symbol::Highlight),
    (Tool::Text, "Text", Symbol::Text),
    (Tool::StepBadge, "Step number", Symbol::Number),
    (Tool::Pixelate, "Pixelate", Symbol::Pixelate),
    (Tool::Redact, "Redact", Symbol::Redact),
    (Tool::Crop, "Crop", Symbol::Crop),
    (Tool::Eyedropper, "Color picker", Symbol::Picker),
];

const STYLE_ACTIONS: [(Symbol, &str); 9] = [
    (Symbol::Sparkle, "Beautify"),
    (Symbol::Layers, "Next frame preset"),
    (Symbol::Undo, "Undo"),
    (Symbol::Redo, "Redo"),
    (Symbol::Delete, "Clear annotations"),
    (Symbol::NoCrop, "Remove crop"),
    (Symbol::Fit, "Fit to window"),
    (Symbol::ActualSize, "Actual size (100%)"),
    (Symbol::Number, "Reset step number"),
];

const CAPTURE_SYMBOLS: [Symbol; 8] = [
    Symbol::Timer, Symbol::Cursor, Symbol::Folder, Symbol::Save,
    Symbol::New, Symbol::Copy, Symbol::Photo, Symbol::Forward,
];

fn tool_rect(index: usize, win_h: i32) -> (i32, i32) {
    let start_y = TOP_H + STYLE_H + 8;
    let two_column_end = start_y + ((TOOLS.len() - 1) / 2) as i32 * TOOL_STEP + TOOL_SIZE;
    let columns = if two_column_end <= win_h - STATUS_H { 2 } else { 3 };
    let start_x = (RAIL_W - (columns as i32 - 1) * TOOL_STEP - TOOL_SIZE) / 2;
    (
        start_x + (index % columns) as i32 * TOOL_STEP,
        start_y + (index / columns) as i32 * TOOL_STEP,
    )
}

const PALETTE_SWATCHES: [u32; 8] = [
    0xEF4444, // Red
    0xF59E0B, // Amber
    0xFACC15, // Yellow
    0x10B981, // Emerald
    0x3B82F6, // Cobalt
    0x8B5CF6, // Violet
    0xFFFFFF, // White
    0x111827, // Black
];

const STROKE_SIZES: [f32; 4] = [2.0, 4.0, 7.0, 12.0];
const DELAYS: [u64; 4] = [0, 3, 5, 10];

#[derive(Clone, Copy, PartialEq, Eq)]
enum DialogPurpose {
    OpenImage,
    SaveAs,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverZone {
    None,
    TopBtn(usize),
    ToolBtn(usize),
    Swatch(usize),
    StrokeBtn(usize),
    StyleAction(usize),
    StripItem(usize),
    Canvas,
}

#[derive(Clone)]
struct CaptureItem {
    label: String,
    base: DecodedImage,
    annotations: Vec<Annotation>,
    undo: Vec<Vec<Annotation>>,
    redo: Vec<Vec<Annotation>>,
    crop: Option<CropRect>,
    beautify: BeautifyOpts,
    step_counter: u32,
}

struct ShotApp {
    captures: Vec<CaptureItem>,
    active_idx: usize,
    composited: Option<DecodedImage>,
    comp_dirty: bool,

    tool: Tool,
    color_idx: usize,
    custom_color: Option<u32>,
    stroke_idx: usize,
    delay_idx: usize,
    include_cursor: bool,

    zoom: f32,
    fit_mode: bool,
    pan_x: f32,
    pan_y: f32,

    drawing: bool,
    drag_start: (f32, f32),
    drag_cur: (f32, f32),
    pen_pts: Vec<(f32, f32)>,
    dragging_pan: bool,
    pan_last: (i32, i32),

    text_edit: Option<(f32, f32, String)>,
    last_hex: String,
    status_msg: Option<String>,
    hover: HoverZone,
    dialog: Option<(FileDialog, DialogPurpose)>,
}

impl ShotApp {
    fn new(initial: Option<(String, DecodedImage)>) -> Self {
        let mut captures = Vec::new();
        if let Some((lbl, img)) = initial {
            captures.push(CaptureItem {
                label: lbl,
                base: img,
                annotations: Vec::new(),
                undo: Vec::new(),
                redo: Vec::new(),
                crop: None,
                beautify: BeautifyOpts::default(),
                step_counter: 1,
            });
        }
        Self {
            captures,
            active_idx: 0,
            composited: None,
            comp_dirty: true,
            tool: Tool::Arrow,
            color_idx: 0,
            custom_color: None,
            stroke_idx: 1,
            delay_idx: 0,
            include_cursor: false,
            zoom: 1.0,
            fit_mode: true,
            pan_x: 0.0,
            pan_y: 0.0,
            drawing: false,
            drag_start: (0.0, 0.0),
            drag_cur: (0.0, 0.0),
            pen_pts: Vec::new(),
            dragging_pan: false,
            pan_last: (0, 0),
            text_edit: None,
            last_hex: "#3B82F6".into(),
            status_msg: None,
            hover: HoverZone::None,
            dialog: None,
        }
    }

    fn current(&self) -> Option<&CaptureItem> {
        self.captures.get(self.active_idx)
    }

    fn current_mut(&mut self) -> Option<&mut CaptureItem> {
        self.captures.get_mut(self.active_idx)
    }

    fn active_color(&self) -> u32 {
        self.custom_color
            .unwrap_or_else(|| PALETTE_SWATCHES[self.color_idx % PALETTE_SWATCHES.len()])
    }

    fn active_stroke(&self) -> f32 {
        STROKE_SIZES[self.stroke_idx % STROKE_SIZES.len()]
    }

    fn add_capture(&mut self, label: String, img: DecodedImage) {
        self.captures.insert(
            0,
            CaptureItem {
                label,
                base: img,
                annotations: Vec::new(),
                undo: Vec::new(),
                redo: Vec::new(),
                crop: None,
                beautify: BeautifyOpts::default(),
                step_counter: 1,
            },
        );
        self.captures.truncate(12);
        self.active_idx = 0;
        self.fit_mode = true;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        self.text_edit = None;
        self.comp_dirty = true;
    }

    fn push_undo(&mut self) {
        if let Some(item) = self.current_mut() {
            item.undo.push(item.annotations.clone());
            item.undo.truncate(40);
            item.redo.clear();
        }
    }

    fn undo(&mut self) {
        if let Some(item) = self.current_mut() {
            if let Some(prev) = item.undo.pop() {
                item.redo.push(item.annotations.clone());
                item.annotations = prev;
                self.comp_dirty = true;
            }
        }
    }

    fn redo(&mut self) {
        if let Some(item) = self.current_mut() {
            if let Some(next) = item.redo.pop() {
                item.undo.push(item.annotations.clone());
                item.annotations = next;
                self.comp_dirty = true;
            }
        }
    }

    fn ensure_composited(&mut self, fonts: &mut FontCache) {
        if !self.comp_dirty {
            return;
        }
        if let Some(item) = self.captures.get(self.active_idx) {
            self.composited = Some(composite_screenshot(
                &item.base,
                &item.annotations,
                item.crop,
                Some(&item.beautify),
                fonts,
            ));
        } else {
            self.composited = None;
        }
        self.comp_dirty = false;
    }

    fn canvas_rect(&self, win_w: i32, win_h: i32) -> (i32, i32, i32, i32) {
        let vx = RAIL_W;
        let vy = TOP_H + STYLE_H;
        let vw = (win_w - RAIL_W).max(160);
        let vh = (win_h - vy - STRIP_H - STATUS_H).max(120);
        (vx, vy, vw, vh)
    }

    fn image_display_rect(&self, win_w: i32, win_h: i32) -> Option<(i32, i32, i32, i32, f32)> {
        let img = self.composited.as_ref()?;
        let (vx, vy, vw, vh) = self.canvas_rect(win_w, win_h);
        let iw = img.width.max(1) as f32;
        let ih = img.height.max(1) as f32;
        let scale = if self.fit_mode {
            ((vw - 28).max(40) as f32 / iw)
                .min((vh - 24).max(40) as f32 / ih)
                .clamp(0.05, 4.0)
        } else {
            self.zoom.clamp(0.1, 8.0)
        };
        let dw = (iw * scale).round().max(8.0) as i32;
        let dh = (ih * scale).round().max(8.0) as i32;
        let cx = vx + vw / 2 + self.pan_x.round() as i32;
        let cy = vy + vh / 2 + self.pan_y.round() as i32;
        Some((cx - dw / 2, cy - dh / 2, dw, dh, scale))
    }

    /// Converts logical window coordinates to base image pixel coordinates (accounting for beautify pad / crop).
    fn logical_to_base_px(&self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> Option<(f32, f32)> {
        let (dx, dy, _, _, scale) = self.image_display_rect(win_w, win_h)?;
        let comp_x = (lx - dx) as f32 / scale;
        let comp_y = (ly - dy) as f32 / scale;
        let item = self.current()?;
        let pad = if item.beautify.enabled {
            item.beautify.padding as f32
        } else {
            0.0
        };
        let cx = item.crop.map(|c| c.x as f32).unwrap_or(0.0);
        let cy = item.crop.map(|c| c.y as f32).unwrap_or(0.0);
        Some((
            (comp_x - pad + cx).clamp(0.0, item.base.width as f32),
            (comp_y - pad + cy).clamp(0.0, item.base.height as f32),
        ))
    }

    fn base_to_logical(&self, bx: f32, by: f32, win_w: i32, win_h: i32) -> Option<(i32, i32)> {
        let (dx, dy, _, _, scale) = self.image_display_rect(win_w, win_h)?;
        let item = self.current()?;
        let pad = if item.beautify.enabled {
            item.beautify.padding as f32
        } else {
            0.0
        };
        let cx = item.crop.map(|c| c.x as f32).unwrap_or(0.0);
        let cy = item.crop.map(|c| c.y as f32).unwrap_or(0.0);
        Some((
            dx + ((bx - cx + pad) * scale).round() as i32,
            dy + ((by - cy + pad) * scale).round() as i32,
        ))
    }

    fn build_drag_annotation(&self) -> Option<Annotation> {
        let color = self.active_color();
        let width = self.active_stroke();
        let (x0, y0) = self.drag_start;
        let (x1, y1) = self.drag_cur;
        match self.tool {
            Tool::Arrow => Some(Annotation::Arrow { x0, y0, x1, y1, color, width }),
            Tool::Line => Some(Annotation::Line { x0, y0, x1, y1, color, width }),
            Tool::Rect => Some(Annotation::Rect {
                x: x0.min(x1),
                y: y0.min(y1),
                w: (x1 - x0).abs(),
                h: (y1 - y0).abs(),
                color,
                width,
                filled: false,
            }),
            Tool::RoundRect => Some(Annotation::RoundedRect {
                x: x0.min(x1),
                y: y0.min(y1),
                w: (x1 - x0).abs(),
                h: (y1 - y0).abs(),
                radius: (width * 2.5).clamp(8.0, 24.0),
                color,
                width,
            }),
            Tool::FillBox => Some(Annotation::Rect {
                x: x0.min(x1),
                y: y0.min(y1),
                w: (x1 - x0).abs(),
                h: (y1 - y0).abs(),
                color,
                width,
                filled: true,
            }),
            Tool::Ellipse => Some(Annotation::Ellipse {
                cx: (x0 + x1) * 0.5,
                cy: (y0 + y1) * 0.5,
                rx: (x1 - x0).abs() * 0.5,
                ry: (y1 - y0).abs() * 0.5,
                color,
                width,
            }),
            Tool::Pen => Some(Annotation::Freehand {
                points: self.pen_pts.clone(),
                color,
                width,
            }),
            Tool::Highlight => Some(Annotation::Highlight {
                points: self.pen_pts.clone(),
                color,
                width: (width * 4.5).max(16.0),
            }),
            Tool::Pixelate => Some(Annotation::Pixelate {
                x: x0.min(x1),
                y: y0.min(y1),
                w: (x1 - x0).abs(),
                h: (y1 - y0).abs(),
                block_size: (width as u32 * 3).max(10),
            }),
            Tool::Redact => Some(Annotation::Redact {
                x: x0.min(x1),
                y: y0.min(y1),
                w: (x1 - x0).abs(),
                h: (y1 - y0).abs(),
                color: 0x090C12,
            }),
            _ => None,
        }
    }
}

fn default_screenshots_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join("Pictures/Screenshots")
}

fn default_screenshot_filename(ext: &str) -> String {
    format!("Screenshot_{}.{}", Local::now().format("%Y-%m-%d_%H-%M-%S"), ext)
}

fn quick_save_screenshot(img: &DecodedImage) -> Result<PathBuf, String> {
    let dir = default_screenshots_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Failed creating dir: {}", e))?;
    let p = dir.join(format!("Screenshot_{}.png", Local::now().format("%Y-%m-%d_%H-%M-%S%.9f")));
    save_rgba_png(&p, img)?;
    Ok(p)
}

fn crop_image(src: &DecodedImage, x: u32, y: u32, w: u32, h: u32) -> DecodedImage {
    let cx = x.min(src.width.saturating_sub(1));
    let cy = y.min(src.height.saturating_sub(1));
    let cw = w.max(1).min(src.width - cx);
    let ch = h.max(1).min(src.height - cy);
    let mut out = vec![0u8; (cw as usize) * (ch as usize) * 4];
    for row in 0..ch {
        let s0 = (((cy + row) * src.width + cx) * 4) as usize;
        let d0 = ((row * cw) * 4) as usize;
        out[d0..d0 + (cw * 4) as usize].copy_from_slice(&src.rgba[s0..s0 + (cw * 4) as usize]);
    }
    DecodedImage {
        width: cw,
        height: ch,
        rgba: out,
        format: "PNG".into(),
        file_bytes: (cw as u64) * (ch as u64) * 4,
    }
}

fn capture_with_mode(
    mode: &str,
    delay_secs: u64,
    include_cursor: bool,
    accent: AccentPalette,
) -> Result<Option<(String, DecodedImage, Option<RegionOutcome>)>, String> {
    if delay_secs > 0 {
        thread::sleep(Duration::from_secs(delay_secs));
    }
    let (conn, screen_num) = x11rb::connect(None).map_err(|e| format!("X11 connect failed: {}", e))?;
    let screen = conn.setup().roots[screen_num].clone();
    let sw = screen.width_in_pixels as u32;
    let sh = screen.height_in_pixels as u32;
    let frozen = capture_root_region(&conn, &screen, 0, 0, sw, sh, include_cursor)?;

    match mode {
        "region" => {
            let outcome = run_region_selector_overlay(&frozen, accent)?;
            match outcome {
                RegionOutcome::Cancelled => Ok(None),
                RegionOutcome::Edit(x, y, w, h)
                | RegionOutcome::Copy(x, y, w, h)
                | RegionOutcome::Save(x, y, w, h) => {
                    let sub = crop_image(&frozen, x, y, w, h);
                    Ok(Some(("Region".into(), sub, Some(outcome))))
                }
            }
        }
        "window" => {
            let wins = list_capture_windows(&conn, &screen, 0);
            if wins.is_empty() {
                return Ok(Some(("Full".into(), frozen, None)));
            }
            if let Some(w) = run_window_picker_overlay(&frozen, &wins, accent)? {
                let sub = crop_image(&frozen, w.x.max(0) as u32, w.y.max(0) as u32, w.w, w.h);
                Ok(Some((w.title, sub, None)))
            } else {
                Ok(None)
            }
        }
        _ => Ok(Some(("Full".into(), frozen, None))),
    }
}

fn perform_capture_from_studio(win: &AppWindow, app: &mut ShotApp, mode: &str) {
    let delay = DELAYS[app.delay_idx % DELAYS.len()];
    let _ = win.conn.unmap_window(win.win);
    let _ = win.conn.flush();
    thread::sleep(Duration::from_millis(180));

    let res = capture_with_mode(mode, delay, app.include_cursor, win.accent);

    let _ = win.conn.map_window(win.win);
    let _ = win.conn.flush();

    match res {
        Ok(Some((lbl, img, region_out))) => {
            app.add_capture(lbl, img.clone());
            match region_out {
                Some(RegionOutcome::Save(_, _, _, _)) => {
                    match quick_save_screenshot(&img) {
                        Ok(p) => {
                            let msg = format!("Saved {}", p.display());
                            app.status_msg = Some(msg.clone());
                            send_toast("RustX Shot", "rustx-shot", "Screenshot Saved", &msg, 2600);
                        }
                        Err(e) => app.status_msg = Some(e),
                    }
                }
                _ => {
                    app.status_msg = Some(format!("Captured {}x{}", img.width, img.height));
                }
            }
        }
        Ok(None) => app.status_msg = Some("Capture cancelled".into()),
        Err(e) => app.status_msg = Some(e),
    }
}

fn top_buttons(has_img: bool, delay: u64, cursor: bool, win_w: i32) -> Vec<(i32, i32, i32, i32, String, usize)> {
    let defs = [
        ("Fullscreen".into(), 78, 0, true),
        ("Region".into(), 58, 1, true),
        ("Window".into(), 62, 2, true),
        (format!("Delay: {}s", delay), 54, 3, true),
        (format!("Cursor: {}", if cursor { "On" } else { "Off" }), 30, 4, true),
        ("Open image".into(), 30, 5, true),
        ("Save image".into(), 30, 6, has_img),
        ("Save As".into(), 30, 7, has_img),
        ("Copy Image".into(), 30, 8, has_img),
        ("Set as wallpaper".into(), 30, 9, has_img),
        ("Open in RustX Photo".into(), 30, 10, has_img),
    ];
    let mut x = 10;
    let mut out = Vec::new();
    for (lbl, w, id, en) in defs {
        if !en {
            continue;
        }
        if x + w > win_w - 10 {
            break;
        }
        out.push((x, 9, w, 26, lbl, id));
        x += w + 5;
    }
    out
}

fn style_action_buttons(win_w: i32) -> impl Iterator<Item = (usize, i32)> {
    (0..STYLE_ACTIONS.len())
        .map(|id| (id, 338 + id as i32 * 30))
        .take_while(move |&(_, x)| x + 26 <= win_w - 8)
}

fn hit_test_studio(app: &ShotApp, lx: i32, ly: i32, win_w: i32, win_h: i32) -> HoverZone {
    let has_img = !app.captures.is_empty();
    let delay = DELAYS[app.delay_idx % DELAYS.len()];
    if ly < TOP_H {
        for (bx, by, bw, bh, _, id) in top_buttons(has_img, delay, app.include_cursor, win_w) {
            if lx >= bx && lx <= bx + bw && ly >= by && ly <= by + bh {
                return HoverZone::TopBtn(id);
            }
        }
        return HoverZone::None;
    }
    if ly < TOP_H + STYLE_H {
        for i in 0..PALETTE_SWATCHES.len() {
            let sx = 12 + (i as i32) * 23;
            let sy = TOP_H + 9;
            if lx >= sx && lx <= sx + 20 && ly >= sy && ly <= sy + 20 {
                return HoverZone::Swatch(i);
            }
        }
        let stroke_x = 12 + 8 * 23 + 8;
        for i in 0..STROKE_SIZES.len() {
            let bx = stroke_x + (i as i32) * 33;
            if lx >= bx && lx <= bx + 30 && ly >= TOP_H + 7 && ly <= TOP_H + 31 {
                return HoverZone::StrokeBtn(i);
            }
        }
        for (id, bx) in style_action_buttons(win_w) {
            if (bx..bx + 26).contains(&lx) && (TOP_H + 6..TOP_H + 32).contains(&ly) {
                return HoverZone::StyleAction(id);
            }
        }
        return HoverZone::None;
    }
    if lx < RAIL_W && ly < win_h - STATUS_H {
        for (i, _) in TOOLS.iter().enumerate() {
            let (x, y) = tool_rect(i, win_h);
            if y + TOOL_SIZE <= win_h - STATUS_H
                && (x..x + TOOL_SIZE).contains(&lx)
                && (y..y + TOOL_SIZE).contains(&ly)
            {
                return HoverZone::ToolBtn(i);
            }
        }
        return HoverZone::None;
    }
    let strip_y = win_h - STATUS_H - STRIP_H;
    if lx >= RAIL_W && ly >= strip_y && ly < win_h - STATUS_H {
        let mut sx = RAIL_W + 10;
        for (i, _) in app.captures.iter().enumerate() {
            let sw = 124;
            if lx >= sx && lx <= sx + sw && ly >= strip_y + 10 && ly <= strip_y + 44 {
                return HoverZone::StripItem(i);
            }
            sx += sw + 8;
        }
        return HoverZone::None;
    }
    let (vx, vy, vw, vh) = app.canvas_rect(win_w, win_h);
    if lx >= vx && lx < vx + vw && ly >= vy && ly < vy + vh {
        return HoverZone::Canvas;
    }
    HoverZone::None
}

fn draw_studio(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    app: &mut ShotApp,
    win_w: i32,
    win_h: i32,
    accent: AccentPalette,
) {
    app.ensure_composited(fonts);
    sc.fill_rect(0, 0, win_w, win_h, accent.bg_base, 255);
    let mut tooltip = None;

    // Top Capture Bar
    sc.fill_rect(0, 0, win_w, TOP_H, accent.bg_header, 255);
    sc.fill_rect(0, TOP_H - 1, win_w, 1, accent.border_hairline, 255);
    let delay = DELAYS[app.delay_idx % DELAYS.len()];
    for (bx, by, bw, bh, lbl, id) in top_buttons(!app.captures.is_empty(), delay, app.include_cursor, win_w) {
        let hov = app.hover == HoverZone::TopBtn(id);
        let active = (id == 4 && app.include_cursor) || (id == 3 && delay > 0);
        if id <= 2 {
            draw_btn(sc, fonts, bx, by, bw, bh, &lbl, hov, id == 1 && app.captures.is_empty(), accent);
        } else {
            let (bg, fg) = if active || id == 6 {
                (if hov { accent.hover } else { accent.primary }, accent.on_primary)
            } else {
                (if hov { accent.surface_active } else { accent.secondary_bg }, accent.secondary_fg)
            };
            sc.fill_rounded_rect(bx, by, bw, bh, if active { 9 } else { 13 }, bg, 255);
            let cx = if id == 3 { bx + 14 } else { bx + bw / 2 };
            draw_symbol(sc, CAPTURE_SYMBOLS[id - 3], cx, by + bh / 2, 16, fg);
            if id == 3 {
                sc.draw_text_bold(fonts, &format!("{delay}s"), bx + 25, by + 17, 11.0, fg);
            }
            if hov {
                tooltip = Some((bx, TOP_H + STYLE_H + 4, lbl));
            }
        }
    }

    // Secondary Style Bar
    sc.fill_rect(0, TOP_H, win_w, STYLE_H, accent.bg_sidebar, 255);
    sc.fill_rect(0, TOP_H + STYLE_H - 1, win_w, 1, accent.border_hairline, 255);
    for (i, &col) in PALETTE_SWATCHES.iter().enumerate() {
        let sx = 12 + (i as i32) * 23;
        let sy = TOP_H + 9;
        sc.fill_rounded_rect(sx, sy, 20, 20, 10, col, 255);
        let sel = app.custom_color.is_none() && app.color_idx == i;
        sc.stroke_rounded_rect(
            sx,
            sy,
            20,
            20,
            10,
            if sel { accent.text_primary } else { accent.border_subtle },
            255,
        );
    }
    let stroke_x = 12 + 8 * 23 + 8;
    for (i, &sz) in STROKE_SIZES.iter().enumerate() {
        let bx = stroke_x + (i as i32) * 33;
        let active = app.stroke_idx == i;
        let hot = app.hover == HoverZone::StrokeBtn(i);
        let (bg, fg) = if active {
            (accent.primary, accent.on_primary)
        } else {
            (if hot { accent.surface_active } else { accent.secondary_bg }, accent.secondary_fg)
        };
        let (l, r) = (if i == 0 { 12 } else { 4 }, if i + 1 == STROKE_SIZES.len() { 12 } else { 4 });
        sc.fill_rounded_rect_corners(bx, TOP_H + 7, 30, 24, l, r, r, l, bg, 255);
        let thickness = (sz * 0.6).ceil() as i32;
        sc.fill_rounded_rect(bx + 7, TOP_H + 19 - thickness / 2, 16, thickness, thickness / 2, fg, 255);
        if hot {
            tooltip = Some((bx, TOP_H + STYLE_H + 4, format!("{sz}px stroke")));
        }
    }
    let beautify_on = app.current().map(|c| c.beautify.enabled).unwrap_or(false);
    for (id, bx) in style_action_buttons(win_w) {
        let (symbol, label) = STYLE_ACTIONS[id];
        let hot = app.hover == HoverZone::StyleAction(id);
        let active = (id == 0 && beautify_on) || (id == 6 && app.fit_mode);
        let (bg, fg) = if active {
            (accent.primary, accent.on_primary)
        } else {
            (if hot { accent.surface_active } else { accent.secondary_bg }, accent.secondary_fg)
        };
        sc.fill_rounded_rect(bx, TOP_H + 6, 26, 26, if active { 9 } else { 13 }, bg, 255);
        draw_symbol(sc, symbol, bx + 13, TOP_H + 19, 16, fg);
        if hot {
            tooltip = Some((bx, TOP_H + STYLE_H + 4, label.into()));
        }
    }

    // Left Tool Rail
    let body_y = TOP_H + STYLE_H;
    let body_h = win_h - STATUS_H - body_y;
    sc.fill_rect(0, body_y, RAIL_W, body_h, accent.bg_sidebar, 255);
    sc.fill_rect(RAIL_W - 1, body_y, 1, body_h, accent.border_hairline, 255);
    for (i, &(tool, label, symbol)) in TOOLS.iter().enumerate() {
        let (x, y) = tool_rect(i, win_h);
        if y + TOOL_SIZE > win_h - STATUS_H {
            break;
        }
        let hot = app.hover == HoverZone::ToolBtn(i);
        let active = tool == app.tool;
        let (bg, fg) = if active {
            (if hot { accent.hover } else { accent.primary }, accent.on_primary)
        } else {
            (if hot { accent.surface_active } else { accent.secondary_bg }, accent.secondary_fg)
        };
        sc.fill_rounded_rect(x, y, TOOL_SIZE, TOOL_SIZE, if active { 12 } else { TOOL_SIZE / 2 }, bg, 255);
        draw_symbol(sc, symbol, x + TOOL_SIZE / 2, y + TOOL_SIZE / 2, 18, fg);
        if hot {
            tooltip = Some((RAIL_W + 5, y + 4, label.into()));
        }
    }

    // Center Canvas
    let (vx, vy, vw, vh) = app.canvas_rect(win_w, win_h);
    sc.fill_rect(vx, vy, vw, vh, accent.bg_deep, 255);

    if let Some(ref img) = app.composited {
        if let Some((dx, dy, dw, dh, scale)) = app.image_display_rect(win_w, win_h) {
            sc.blit_rgba_scaled_clipped(
                dx,
                dy,
                dw,
                dh,
                img.width,
                img.height,
                &img.rgba,
                true,
                vx,
                vy,
                vw,
                vh,
            );
            sc.stroke_rounded_rect(dx.max(vx), dy.max(vy), dw.min(vw), dh.min(vh), 2, accent.border_subtle, 220);

            if app.drawing {
                if let (Some((lx0, ly0)), Some((lx1, ly1))) = (
                    app.base_to_logical(app.drag_start.0, app.drag_start.1, win_w, win_h),
                    app.base_to_logical(app.drag_cur.0, app.drag_cur.1, win_w, win_h),
                ) {
                    let col = if app.tool == Tool::Crop { 0x38BDF8 } else { app.active_color() };
                    match app.tool {
                        Tool::Line | Tool::Arrow => {
                            sc.draw_line(lx0, ly0, lx1, ly1, col, 255);
                        }
                        Tool::Pen | Tool::Highlight => {
                            for w in app.pen_pts.windows(2) {
                                if let (Some((a, b)), Some((c, d))) = (
                                    app.base_to_logical(w[0].0, w[0].1, win_w, win_h),
                                    app.base_to_logical(w[1].0, w[1].1, win_w, win_h),
                                ) {
                                    sc.draw_line(a, b, c, d, col, 220);
                                }
                            }
                        }
                        _ => {
                            let rx = lx0.min(lx1);
                            let ry = ly0.min(ly1);
                            let rw = (lx1 - lx0).abs().max(2);
                            let rh = (ly1 - ly0).abs().max(2);
                            sc.stroke_rounded_rect(rx, ry, rw, rh, 2, col, 240);
                        }
                    }
                    let _ = scale;
                }
            }

            if let Some((bx, by, ref txt)) = app.text_edit {
                if let Some((tx, ty)) = app.base_to_logical(bx, by, win_w, win_h) {
                    draw_input(
                        sc,
                        fonts,
                        tx,
                        ty - 16,
                        220.min(vw - 20),
                        30,
                        txt,
                        "Type annotation + Enter...",
                        true,
                        accent,
                    );
                }
            }
        }
    } else {
        let cw = 440.min(vw - 32);
        let cx = vx + (vw - cw) / 2;
        let cy = vy + (vh - 150) / 2;
        sc.fill_rounded_rect(cx, cy, cw, 150, 22, accent.surface_elevated, 255);
        sc.stroke_rounded_rect(cx, cy, cw, 150, 22, accent.border_hairline, 210);
        sc.draw_text_bold(fonts, "RustX Shot Studio", cx + 24, cy + 38, 17.0, accent.text_primary);
        sc.draw_text(
            fonts,
            "Capture Fullscreen, Region (4x Loupe) or Window, or Open an image.",
            cx + 24,
            cy + 68,
            12.0,
            accent.text_secondary,
        );
        sc.draw_text(
            fonts,
            "Annotate with Arrows, Steps #1-#N, Highlighter, Text, Pixelate & Redact.",
            cx + 24,
            cy + 92,
            11.5,
            accent.soft_fg,
        );
    }

    // Bottom Session Captures Strip (M3 14px pill items)
    let strip_y = win_h - STATUS_H - STRIP_H;
    sc.fill_rect(RAIL_W, strip_y, vw, STRIP_H, accent.bg_sidebar, 255);
    sc.fill_rect(RAIL_W, strip_y, vw, 1, accent.border_hairline, 255);
    if app.captures.is_empty() {
        sc.draw_text(fonts, "Session captures appear here", RAIL_W + 14, strip_y + 32, 11.5, accent.text_muted);
    } else {
        let mut sx = RAIL_W + 10;
        for (i, item) in app.captures.iter().enumerate() {
            if sx + 124 > win_w - 8 {
                break;
            }
            let act = app.active_idx == i;
            let hov = app.hover == HoverZone::StripItem(i);
            sc.fill_rounded_rect(
                sx,
                strip_y + 10,
                124,
                34,
                14,
                if act { accent.soft_bg } else if hov { accent.surface_active } else { accent.surface },
                255,
            );
            let t = sc.truncate_text_w(fonts, &item.label, 10.5, 104, act);
            sc.draw_text_w(fonts, &t, sx + 10, strip_y + 24, 10.5, if act { accent.soft_fg } else { accent.text_primary }, act);
            let sub = format!("{} × {}", item.base.width, item.base.height);
            sc.draw_text(fonts, &sub, sx + 10, strip_y + 37, 10.5, accent.text_secondary);
            sx += 132;
        }
    }

    // Status bar
    let left = if let Some(ref msg) = app.status_msg {
        msg.clone()
    } else if let Some(ref img) = app.composited {
        let preset_name = app
            .current()
            .filter(|c| c.beautify.enabled)
            .map(|c| format!(" · Frame: {}", BEAUTIFY_PRESETS[c.beautify.preset % BEAUTIFY_PRESETS.len()].0))
            .unwrap_or_default();
        format!(
            "{} × {} ({} raw){} · Picked Color: {}",
            img.width,
            img.height,
            fmt_bytes(img.rgba.len() as u64),
            preset_name,
            app.last_hex
        )
    } else {
        "Ready — Choose a capture mode or open an image".into()
    };
    let zoom_pct = app
        .image_display_rect(win_w, win_h)
        .map(|(_, _, _, _, s)| format!("Zoom: {}%", (s * 100.0).round() as i32))
        .unwrap_or_else(|| "RustX Shot".into());
    draw_status_bar(sc, fonts, win_w, win_h, STATUS_H, &left, &zoom_pct, accent);

    if let Some((ref dlg, _)) = app.dialog {
        dlg.draw(sc, fonts, win_w, win_h, accent);
    } else if let Some((x, y, label)) = tooltip {
        draw_toolbar_tooltip(sc, fonts, x, y, win_w, &label, accent);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut mode: Option<&'static str> = None;
    let mut delay: u64 = 0;
    let mut include_cursor = false;
    let mut save_path: Option<PathBuf> = None;
    let mut open_path: Option<PathBuf> = None;
    let mut quick_full = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--full" => mode = Some("full"),
            "--quick-full" => quick_full = true,
            "--region" => mode = Some("region"),
            "--window" => mode = Some("window"),
            "--cursor" => include_cursor = true,
            "--no-cursor" => include_cursor = false,
            "--delay" => {
                if let Some(v) = args.get(i + 1) {
                    delay = v.parse::<u64>().unwrap_or(0).min(60);
                    i += 1;
                }
            }
            "--save" | "--output" | "-o" => {
                if let Some(v) = args.get(i + 1) {
                    save_path = Some(PathBuf::from(v));
                    i += 1;
                }
            }
            "--clipboard" => {}
            "-h" | "--help" => {
                println!("Usage: rustx-shot [--full|--region|--window|--quick-full] [--delay SECS] [--cursor|--no-cursor] [--save PATH] [IMAGE]");
                return;
            }
            s if !s.starts_with('-') => open_path = Some(PathBuf::from(s)),
            _ => {}
        }
        i += 1;
    }

    if quick_full {
        let result = capture_with_mode("full", 0, include_cursor, rustx_common::theme::load_active_theme(None))
            .and_then(|capture| {
                let (_, image, _) = capture.ok_or("Fullscreen capture unavailable")?;
                quick_save_screenshot(&image)
            });
        match result {
            Ok(path) => println!("{}", path.display()),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return;
    }

    // Headless save shortcut
    if let Some(ref dest) = save_path {
        let cap_mode = mode.unwrap_or("full");
        match capture_with_mode(cap_mode, delay, include_cursor, rustx_common::theme::load_active_theme(None)) {
            Ok(Some((_, img, _))) => {
                if let Some(parent) = dest.parent() {
                    if !parent.as_os_str().is_empty() {
                        let _ = fs::create_dir_all(parent);
                    }
                }
                if let Err(e) = save_rgba_encoded(dest, &img) {
                    eprintln!("{}", e);
                    std::process::exit(1);
                }
                println!("Saved {} ({}x{})", dest.display(), img.width, img.height);
                return;
            }
            Ok(None) => return,
            Err(e) => {
                eprintln!("{}", e);
                std::process::exit(1);
            }
        }
    }

    let mut initial_img: Option<(String, DecodedImage)> = None;
    let mut initial_notice: Option<String> = None;

    if let Some(ref p) = open_path {
        match decode_image_file(p, 1600) {
            Ok(img) => {
                let lbl = p.file_name().and_then(|s| s.to_str()).unwrap_or("Image").to_string();
                initial_img = Some((lbl, img));
            }
            Err(e) => initial_notice = Some(e),
        }
    } else if let Some(cap_mode) = mode {
        match capture_with_mode(cap_mode, delay, include_cursor, rustx_common::theme::load_active_theme(None)) {
            Ok(Some((lbl, img, Some(RegionOutcome::Save(_, _, _, _))))) => {
                match quick_save_screenshot(&img) {
                    Ok(p) => {
                        initial_notice = Some(format!("Saved {}", p.display()));
                        initial_img = Some((lbl, img));
                    }
                    Err(e) => initial_notice = Some(e),
                }
            }
            Ok(Some((lbl, img, _))) => initial_img = Some((lbl, img)),
            Ok(None) => return,
            Err(e) => initial_notice = Some(e),
        }
    }

    let mut win = match AppWindow::new("RustX Shot", "rustx-shot", 1080, 720) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };

    let mut fonts = FontCache::new();
    let mut canvas = win.init_canvas();
    let pipe = SelfPipe::new().expect("self-pipe");
    let mut app = ShotApp::new(initial_img);
    app.include_cursor = include_cursor;
    app.status_msg = initial_notice;

    let mut dirty = true;
    let mut expose_rect: Option<(i32, i32, i32, i32)> = None;
    let mut running = true;

    while running {
        let (lw, lh) = win.logical_size(&canvas);
        if dirty {
            {
                let mut sc = ScaledCanvas::new(&mut canvas, win.win_scale);
                draw_studio(&mut sc, &mut fonts, &mut app, lw, lh, win.accent);
            }
            win.present(&canvas, true, None);
            dirty = false;
            expose_rect = None;
        } else if expose_rect.is_some() {
            win.present(&canvas, false, expose_rect);
            expose_rect = None;
        }

        let (x_in, _, x_err) = wait_x11_or_pipe(win.x11_fd, pipe.fd(), 150);
        if x_err {
            break;
        }
        if x_in || win.conn.poll_for_event().ok().flatten().is_some() {
            while let Ok(Some(ev)) = win.conn.poll_for_event() {
                match ev {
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
                        let nw = (e.width as u32).max(360);
                        let nh = (e.height as u32).max(260);
                        if canvas.width != nw || canvas.height != nh {
                            canvas.resize(nw, nh);
                            dirty = true;
                        }
                    }
                    Event::PropertyNotify(e) => {
                        if e.window == win.screen.root && win.refresh_scale_and_accent() {
                            dirty = true;
                        }
                    }
                    Event::SelectionRequest(req) => win.handle_selection_request(&req),
                    Event::ClientMessage(cm) => {
                        if win.is_close_msg(&cm) {
                            running = false;
                        }
                    }
                    Event::MotionNotify(e) => {
                        let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                        if let Some((ref mut dlg, _)) = app.dialog {
                            if dlg.handle_motion(lx, ly, lw, lh) {
                                dirty = true;
                            }
                            continue;
                        }
                        if app.dragging_pan {
                            app.pan_x += (lx - app.pan_last.0) as f32;
                            app.pan_y += (ly - app.pan_last.1) as f32;
                            app.pan_last = (lx, ly);
                            dirty = true;
                            continue;
                        }
                        if app.drawing {
                            if let Some((bx, by)) = app.logical_to_base_px(lx, ly, lw, lh) {
                                app.drag_cur = (bx, by);
                                if app.tool == Tool::Pen || app.tool == Tool::Highlight {
                                    app.pen_pts.push((bx, by));
                                }
                                dirty = true;
                            }
                            continue;
                        }
                        let next = hit_test_studio(&app, lx, ly, lw, lh);
                        let cur = match next {
                            HoverZone::Canvas if app.tool == Tool::Pan => AppCursor::Grab,
                            HoverZone::Canvas if app.tool == Tool::Text => AppCursor::Text,
                            HoverZone::Canvas if !app.captures.is_empty() => AppCursor::Crosshair,
                            HoverZone::None | HoverZone::Canvas => AppCursor::Default,
                            _ => AppCursor::Pointer,
                        };
                        win.set_cursor(cur);
                        if next != app.hover {
                            app.hover = next;
                            dirty = true;
                        }
                    }
                    Event::LeaveNotify(_) if app.hover != HoverZone::None => {
                        app.hover = HoverZone::None;
                        dirty = true;
                    }
                    Event::ButtonPress(e) => {
                        let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                        if let Some((ref mut dlg, purpose)) = app.dialog {
                            if e.detail == 4 || e.detail == 5 {
                                if dlg.handle_wheel(if e.detail == 4 { -1 } else { 1 }, lh) {
                                    dirty = true;
                                }
                                continue;
                            }
                            if e.detail == 1 {
                                match dlg.handle_click(lx, ly, lw, lh) {
                                    FileDialogOutcome::Cancelled => {
                                        app.dialog = None;
                                        dirty = true;
                                    }
                                    FileDialogOutcome::Confirmed(p) => {
                                        app.dialog = None;
                                        match purpose {
                                            DialogPurpose::OpenImage => match decode_image_file(&p, 1600) {
                                                Ok(img) => {
                                                    let lbl = p.file_name().and_then(|s| s.to_str()).unwrap_or("Image").to_string();
                                                    app.add_capture(lbl, img);
                                                }
                                                Err(err) => app.status_msg = Some(err),
                                            },
                                            DialogPurpose::SaveAs => {
                                                app.ensure_composited(&mut fonts);
                                                if let Some(ref img) = app.composited {
                                                    match save_rgba_encoded(&p, img) {
                                                        Ok(fmt) => {
                                                            let msg = format!("Saved {} as {}", p.display(), fmt);
                                                            app.status_msg = Some(msg.clone());
                                                            send_toast("RustX Shot", "rustx-shot", "Screenshot Saved", &msg, 2600);
                                                        }
                                                        Err(err) => app.status_msg = Some(err),
                                                    }
                                                }
                                            }
                                        }
                                        dirty = true;
                                    }
                                    FileDialogOutcome::None => dirty = true,
                                }
                            }
                            continue;
                        }

                        if e.detail == 4 || e.detail == 5 {
                            if app.hover == HoverZone::Canvas && app.composited.is_some() {
                                let factor = if e.detail == 4 { 1.15 } else { 1.0 / 1.15 };
                                let cur_z = app.image_display_rect(lw, lh).map(|r| r.4).unwrap_or(1.0);
                                app.fit_mode = false;
                                app.zoom = (cur_z * factor).clamp(0.1, 8.0);
                                dirty = true;
                            }
                            continue;
                        }

                        if e.detail == 1 {
                            app.status_msg = None;
                            let hit = hit_test_studio(&app, lx, ly, lw, lh);
                            match hit {
                                HoverZone::TopBtn(id) => match id {
                                    0 => perform_capture_from_studio(&win, &mut app, "full"),
                                    1 => perform_capture_from_studio(&win, &mut app, "region"),
                                    2 => perform_capture_from_studio(&win, &mut app, "window"),
                                    3 => app.delay_idx = (app.delay_idx + 1) % DELAYS.len(),
                                    4 => app.include_cursor = !app.include_cursor,
                                    5 => {
                                        let dir = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()));
                                        app.dialog = Some((
                                            FileDialog::open(
                                                FileDialogMode::OpenFile,
                                                "Open Screenshot / Image",
                                                &dir,
                                                "",
                                                &["png", "jpg", "jpeg", "webp", "bmp", "gif", "svg"],
                                            ),
                                            DialogPurpose::OpenImage,
                                        ));
                                    }
                                    6 => {
                                        app.ensure_composited(&mut fonts);
                                        if let Some(ref img) = app.composited {
                                            match quick_save_screenshot(img) {
                                                Ok(p) => {
                                                    let msg = format!("Saved {}", p.display());
                                                    app.status_msg = Some(msg.clone());
                                                    send_toast("RustX Shot", "rustx-shot", "Screenshot Saved", &msg, 2600);
                                                }
                                                Err(e) => app.status_msg = Some(e),
                                            }
                                        }
                                    }
                                    7 => {
                                        let dir = default_screenshots_dir();
                                        let _ = fs::create_dir_all(&dir);
                                        app.dialog = Some((
                                            FileDialog::open(
                                                FileDialogMode::SaveFile,
                                                "Save Screenshot As",
                                                &dir,
                                                &default_screenshot_filename("png"),
                                                &[],
                                            ),
                                            DialogPurpose::SaveAs,
                                        ));
                                    }
                                    8 => {
                                        app.ensure_composited(&mut fonts);
                                        if let Some(ref img) = app.composited {
                                            match encode_rgba_to_png_bytes(img) {
                                                Ok(png) => {
                                                    let sz = png.len();
                                                    win.copy_png_to_clipboard(png, format!("Screenshot {}x{}", img.width, img.height));
                                                    app.status_msg = Some(format!("Copied PNG ({}) to X11 clipboard", fmt_bytes(sz as u64)));
                                                    send_toast("RustX Shot", "rustx-shot", "Copied Image", "image/png ready in clipboard", 2400);
                                                }
                                                Err(e) => app.status_msg = Some(e),
                                            }
                                        }
                                    }
                                    9 => {
                                        app.ensure_composited(&mut fonts);
                                        if let Some(ref img) = app.composited {
                                            let wp = default_screenshots_dir().join("rustx-shot-wallpaper.png");
                                            let _ = fs::create_dir_all(wp.parent().unwrap_or(Path::new("/tmp")));
                                            if save_rgba_png(&wp, img).and_then(|_| write_custom_wallpaper_setting(&wp)).is_ok() {
                                                app.status_msg = Some("Wallpaper applied to desktop".into());
                                                send_toast("RustX Shot", "rustx-shot", "Wallpaper Set", "Applied to desktop", 2600);
                                            }
                                        }
                                    }
                                    10 => {
                                        app.ensure_composited(&mut fonts);
                                        if let Some(ref img) = app.composited {
                                            if let Ok(p) = quick_save_screenshot(img) {
                                                launch_app_with_args("rustx-photo", &[&p]);
                                            }
                                        }
                                    }
                                    _ => {}
                                },
                                HoverZone::ToolBtn(i) => {
                                    if let Some(&(t, _, _)) = TOOLS.get(i) {
                                        app.tool = t;
                                        app.text_edit = None;
                                    }
                                }
                                HoverZone::Swatch(i) => {
                                    app.color_idx = i;
                                    app.custom_color = None;
                                }
                                HoverZone::StrokeBtn(i) => app.stroke_idx = i,
                                HoverZone::StyleAction(id) => match id {
                                    0 => {
                                        if let Some(item) = app.current_mut() {
                                            item.beautify.enabled = !item.beautify.enabled;
                                            app.comp_dirty = true;
                                        }
                                    }
                                    1 => {
                                        if let Some(item) = app.current_mut() {
                                            item.beautify.enabled = true;
                                            item.beautify.preset = (item.beautify.preset + 1) % BEAUTIFY_PRESETS.len();
                                            app.comp_dirty = true;
                                        }
                                    }
                                    2 => app.undo(),
                                    3 => app.redo(),
                                    4 => {
                                        app.push_undo();
                                        if let Some(item) = app.current_mut() {
                                            item.annotations.clear();
                                            item.step_counter = 1;
                                            app.comp_dirty = true;
                                        }
                                    }
                                    5 => {
                                        if let Some(item) = app.current_mut() {
                                            item.crop = None;
                                            app.comp_dirty = true;
                                        }
                                    }
                                    6 => {
                                        app.fit_mode = true;
                                        app.pan_x = 0.0;
                                        app.pan_y = 0.0;
                                    }
                                    7 => {
                                        app.fit_mode = false;
                                        app.zoom = 1.0;
                                        app.pan_x = 0.0;
                                        app.pan_y = 0.0;
                                    }
                                    8 => {
                                        if let Some(item) = app.current_mut() {
                                            item.step_counter = 1;
                                            app.status_msg = Some("Step counter reset to #1".into());
                                        }
                                    }
                                    _ => {}
                                },
                                HoverZone::StripItem(i) => {
                                    if i < app.captures.len() {
                                        app.active_idx = i;
                                        app.fit_mode = true;
                                        app.pan_x = 0.0;
                                        app.pan_y = 0.0;
                                        app.comp_dirty = true;
                                    }
                                }
                                HoverZone::Canvas => {
                                    if app.tool == Tool::Pan {
                                        app.dragging_pan = true;
                                        app.pan_last = (lx, ly);
                                        win.set_cursor(AppCursor::Grabbing);
                                    } else if let Some((bx, by)) = app.logical_to_base_px(lx, ly, lw, lh) {
                                        match app.tool {
                                            Tool::StepBadge => {
                                                app.push_undo();
                                                let color = app.active_color();
                                                let rad = 12.0 + app.active_stroke();
                                                if let Some(item) = app.current_mut() {
                                                    let n = item.step_counter;
                                                    item.step_counter += 1;
                                                    item.annotations.push(Annotation::StepBadge {
                                                        x: bx,
                                                        y: by,
                                                        number: n,
                                                        color,
                                                        radius: rad,
                                                    });
                                                    app.comp_dirty = true;
                                                }
                                            }
                                            Tool::Text => {
                                                app.text_edit = Some((bx, by, String::new()));
                                            }
                                            Tool::Eyedropper => {
                                                app.ensure_composited(&mut fonts);
                                                if let Some(item) = app.current() {
                                                    let (r, g, b, hex) = sample_pixel_hex(
                                                        &item.base,
                                                        (bx as u32).min(item.base.width.saturating_sub(1)),
                                                        (by as u32).min(item.base.height.saturating_sub(1)),
                                                    );
                                                    let col = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
                                                    app.custom_color = Some(col);
                                                    app.last_hex = hex.clone();
                                                    win.copy_to_clipboard(hex.clone());
                                                    app.status_msg = Some(format!("Picked & copied color {}", hex));
                                                }
                                            }
                                            _ => {
                                                app.drawing = true;
                                                app.drag_start = (bx, by);
                                                app.drag_cur = (bx, by);
                                                app.pen_pts = vec![(bx, by)];
                                            }
                                        }
                                    }
                                }
                                HoverZone::None => {}
                            }
                            dirty = true;
                        }
                    }
                    Event::ButtonRelease(e) => {
                        if e.detail == 1 && app.dragging_pan {
                            app.dragging_pan = false;
                            win.set_cursor(AppCursor::Default);
                            dirty = true;
                        }
                        if e.detail == 1 && app.drawing {
                            app.drawing = false;
                            let dx = (app.drag_cur.0 - app.drag_start.0).abs();
                            let dy = (app.drag_cur.1 - app.drag_start.1).abs();
                            if app.tool == Tool::Crop {
                                if dx >= 8.0 && dy >= 8.0 {
                                    let cx = app.drag_start.0.min(app.drag_cur.0).max(0.0) as u32;
                                    let cy = app.drag_start.1.min(app.drag_cur.1).max(0.0) as u32;
                                    let cw = dx.round().max(8.0) as u32;
                                    let ch = dy.round().max(8.0) as u32;
                                    if let Some(item) = app.current_mut() {
                                        item.crop = Some(CropRect {
                                            x: cx.min(item.base.width.saturating_sub(1)),
                                            y: cy.min(item.base.height.saturating_sub(1)),
                                            w: cw.min(item.base.width.saturating_sub(cx)).max(1),
                                            h: ch.min(item.base.height.saturating_sub(cy)).max(1),
                                        });
                                        app.comp_dirty = true;
                                    }
                                }
                            } else if dx >= 3.0 || dy >= 3.0 || app.tool == Tool::Pen || app.tool == Tool::Highlight {
                                if let Some(ann) = app.build_drag_annotation() {
                                    app.push_undo();
                                    if let Some(item) = app.current_mut() {
                                        item.annotations.push(ann);
                                        app.comp_dirty = true;
                                    }
                                }
                            }
                            app.pen_pts.clear();
                            dirty = true;
                        }
                    }
                    Event::KeyPress(e) => {
                        let shift = e.state.contains(KeyButMask::SHIFT);
                        let (sym, ch) = win.keymap.keycode_to_key(e.detail, shift);
                        if let Some((ref mut dlg, purpose)) = app.dialog {
                            match dlg.handle_key(sym, ch) {
                                FileDialogOutcome::Cancelled => app.dialog = None,
                                FileDialogOutcome::Confirmed(p) => {
                                    app.dialog = None;
                                    if purpose == DialogPurpose::OpenImage {
                                        if let Ok(img) = decode_image_file(&p, 1600) {
                                            app.add_capture("Opened".into(), img);
                                        }
                                    } else {
                                        app.ensure_composited(&mut fonts);
                                        if let Some(ref img) = app.composited {
                                            let _ = save_rgba_encoded(&p, img);
                                        }
                                    }
                                }
                                FileDialogOutcome::None => {}
                            }
                            dirty = true;
                            continue;
                        }
                        if let Some((bx, by, mut buf)) = app.text_edit.take() {
                            if sym == KEY_ESCAPE {
                                // cancelled
                            } else if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                                if !buf.trim().is_empty() {
                                    let col = app.active_color();
                                    let sz = 16.0 + app.active_stroke();
                                    app.push_undo();
                                    if let Some(item) = app.current_mut() {
                                        item.annotations.push(Annotation::Text {
                                            x: bx,
                                            y: by,
                                            text: buf,
                                            color: col,
                                            size: sz,
                                            backdrop: true,
                                        });
                                        app.comp_dirty = true;
                                    }
                                }
                            } else {
                                if sym == KEY_BACKSPACE {
                                    buf.pop();
                                } else if let Some(c) = ch {
                                    if !c.is_control() {
                                        buf.push(c);
                                    }
                                }
                                app.text_edit = Some((bx, by, buf));
                            }
                            dirty = true;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}
