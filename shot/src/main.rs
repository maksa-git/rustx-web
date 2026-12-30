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
    fmt_bytes, next_poll_timeout_ms, AppCursor, AppFrame, AppWindow, WindowEvent, KEY_BACKSPACE,
    KEY_ESCAPE, KEY_KP_ENTER, KEY_RETURN,
};
use rustx_common::gfx::{FontCache, ScaledCanvas};
use rustx_common::icons::{draw_symbol, draw_symbol_state, Symbol};
use rustx_common::motion::{load_reduced_motion, SpringPool, PRESS, SNAPPY};
use rustx_common::notify::{send_toast, write_custom_wallpaper_setting};
use rustx_common::theme::{adwaita, state_layer, AccentPalette};
use rustx_common::ui::{
    draw_input, draw_status_bar, draw_toolbar_tooltip, toolbar_hit, FileDialog, FileDialogMode,
    FileDialogOutcome, Rect, ToolbarButton,
};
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

const TOP_H: i32 = 46;
const STYLE_H: i32 = 38;
const RAIL_W: i32 = 102;
const TOOL_SIZE: i32 = 28;
const TOOL_STEP: i32 = 32;
const STRIP_H: i32 = 54;
const STATUS_H: i32 = 24;

const SP_TOOL_X: u64 = 1;
const SP_TOOL_Y: u64 = 2;
const SP_STROKE_IND: u64 = 3;
const SP_STRIP_X: u64 = 4;
const SP_BTN_PRESS: u64 = 5;
const SP_FLASH: u64 = 6;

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
    0xE01B24, // Adwaita Red
    0xFF7800, // Adwaita Orange
    0xF6D32D, // Adwaita Yellow
    0x2EC27E, // Adwaita Green
    0x3584E4, // Adwaita Blue
    0x9141AC, // Adwaita Purple
    0xFFFFFF, // White
    0x1D1D20, // Adwaita Dark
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

struct EditSnapshot {
    annotations: Vec<Annotation>,
    crop: Option<CropRect>,
    beautify: BeautifyOpts,
    step_counter: u32,
}

struct CaptureItem {
    label: String,
    unsaved: bool,
    base: DecodedImage,
    annotations: Vec<Annotation>,
    undo: Vec<EditSnapshot>,
    redo: Vec<EditSnapshot>,
    crop: Option<CropRect>,
    beautify: BeautifyOpts,
    step_counter: u32,
}

impl CaptureItem {
    fn swap_edits(&mut self, mut snapshot: EditSnapshot) -> EditSnapshot {
        std::mem::swap(&mut self.annotations, &mut snapshot.annotations);
        std::mem::swap(&mut self.crop, &mut snapshot.crop);
        std::mem::swap(&mut self.beautify, &mut snapshot.beautify);
        std::mem::swap(&mut self.step_counter, &mut snapshot.step_counter);
        snapshot
    }
}

struct ShotApp {
    captures: Vec<CaptureItem>,
    active_idx: usize,
    strip_start: usize,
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
    springs: SpringPool,
}

impl ShotApp {
    fn new(initial: Option<(String, DecodedImage)>) -> Self {
        let mut captures = Vec::new();
        if let Some((lbl, img)) = initial {
            captures.push(CaptureItem {
                label: lbl,
                unsaved: false,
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
            strip_start: 0,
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
            last_hex: "#3584E4".into(),
            status_msg: None,
            hover: HoverZone::None,
            dialog: None,
            springs: SpringPool::with_reduced_motion(load_reduced_motion()),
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

    fn strip_limit(&self, width: i32) -> usize {
        let visible = ((width - RAIL_W - 10) / 132).max(1) as usize;
        self.captures.len().saturating_sub(visible)
    }

    fn add_capture(&mut self, label: String, img: DecodedImage, unsaved: bool) -> Result<(), String> {
        const MAX_BYTES: usize = 256 * 1024 * 1024;
        // Plan eviction first. A failed open must leave the current session intact.
        let mut bytes = img.rgba.len();
        let mut count = 1;
        for item in self.captures.iter().filter(|item| item.unsaved) {
            bytes += item.base.rgba.len();
            count += 1;
        }
        if count > 12 || (count > 1 && bytes > MAX_BYTES) {
            return Err("Session full. Save a capture before adding another.".into());
        }
        self.captures.retain(|item| {
            if item.unsaved { return true; }
            if count == 12 || bytes + item.base.rgba.len() > MAX_BYTES { return false; }
            bytes += item.base.rgba.len();
            count += 1;
            true
        });
        self.captures.insert(
            0,
            CaptureItem {
                label,
                unsaved,
                base: img,
                annotations: Vec::new(),
                undo: Vec::new(),
                redo: Vec::new(),
                crop: None,
                beautify: BeautifyOpts::default(),
                step_counter: 1,
            },
        );
        self.strip_start = 0;
        self.active_idx = 0;
        self.fit_mode = true;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        self.text_edit = None;
        self.comp_dirty = true;
        self.springs.snap(SP_FLASH, 1.0);
        self.springs.set_target(SP_FLASH, 0.0, PRESS);
        Ok(())
    }

    fn push_undo(&mut self) {
        if let Some(item) = self.current_mut() {
            item.unsaved = true;
            if item.undo.len() == 40 { item.undo.remove(0); }
            item.undo.push(EditSnapshot {
                annotations: item.annotations.clone(),
                crop: item.crop,
                beautify: item.beautify,
                step_counter: item.step_counter,
            });
            item.redo.clear();
        }
    }

    fn undo(&mut self) {
        if let Some(item) = self.current_mut() {
            if let Some(prev) = item.undo.pop() {
                item.unsaved = true;
                let next = item.swap_edits(prev);
                item.redo.push(next);
                self.comp_dirty = true;
            }
        }
    }

    fn redo(&mut self) {
        if let Some(item) = self.current_mut() {
            if let Some(next) = item.redo.pop() {
                item.unsaved = true;
                let prev = item.swap_edits(next);
                item.undo.push(prev);
                self.comp_dirty = true;
            }
        }
    }

    fn confirm_file(&mut self, purpose: DialogPurpose, p: PathBuf, fonts: &mut FontCache) {
        self.dialog = None;
        match purpose {
            DialogPurpose::OpenImage => match decode_image_file(&p, 1600) {
                Ok(img) => {
                    let label = p.file_name().and_then(|s| s.to_str()).unwrap_or("Image");
                    self.status_msg = self.add_capture(label.into(), img, false).err();
                }
                Err(err) => self.status_msg = Some(err),
            },
            DialogPurpose::SaveAs => {
                self.ensure_composited(fonts);
                if let Some(ref img) = self.composited {
                    self.status_msg = Some(match save_rgba_encoded(&p, img) {
                        Ok(fmt) => {
                            self.captures[self.active_idx].unsaved = false;
                            let msg = format!("Saved {} as {}", p.display(), fmt);
                            send_toast("RustX Shot", "rustx-shot", "Screenshot Saved", &msg, 2600);
                            msg
                        }
                        Err(err) => err,
                    });
                }
            }
        }
    }

    fn quick_save(&mut self, fonts: &mut FontCache) {
        self.ensure_composited(fonts);
        let Some(img) = &self.composited else { return };
        self.status_msg = Some(match quick_save_screenshot(img) {
            Ok(p) => {
                self.captures[self.active_idx].unsaved = false;
                let msg = format!("Saved {}", p.display());
                send_toast("RustX Shot", "rustx-shot", "Screenshot Saved", &msg, 2600);
                self.springs.snap(SP_FLASH, 1.0);
                self.springs.set_target(SP_FLASH, 0.0, PRESS);
                msg
            }
            Err(e) => e,
        });
    }

    fn copy_image(&mut self, win: &mut AppWindow, fonts: &mut FontCache) {
        self.ensure_composited(fonts);
        let Some(img) = &self.composited else { return };
        self.status_msg = Some(match encode_rgba_to_png_bytes(img) {
            Ok(png) => {
                let size = fmt_bytes(png.len() as u64);
                win.copy_png_to_clipboard(png, format!("Screenshot {}x{}", img.width, img.height));
                send_toast("RustX Shot", "rustx-shot", "Copied Image", "image/png ready in clipboard", 2400);
                self.springs.snap(SP_FLASH, 1.0);
                self.springs.set_target(SP_FLASH, 0.0, PRESS);
                format!("Copied PNG ({size}) to X11 clipboard")
            }
            Err(err) => err,
        });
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
                color: 0x1D1D20,
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_limit_preserves_unsaved_work_and_reuses_saved_slots() {
        let image = || DecodedImage {
            width: 1, height: 1, rgba: vec![0; 4], format: "PNG".into(), file_bytes: 0,
        };
        let mut app = ShotApp::new(None);
        for i in 0..12 {
            app.add_capture(i.to_string(), image(), true).unwrap();
        }
        assert!(app.add_capture("full".into(), image(), false).is_err());
        assert_eq!(app.current().unwrap().label, "11");
        app.captures[4].unsaved = false;
        app.add_capture("new".into(), image(), false).unwrap();
        assert_eq!(app.captures.len(), 12);
        assert_eq!(app.captures.last().unwrap().label, "0");
        assert!(!app.captures.iter().any(|i| i.label == "7"));
        app.push_undo();
        assert!(app.current().unwrap().unsaved);
    }

    #[test]
    fn undo_keeps_recent_edits_and_restores_crop_and_badges() {
        let image = DecodedImage {
            width: 1, height: 1, rgba: vec![0; 4], format: "PNG".into(), file_bytes: 0,
        };
        let mut app = ShotApp::new(Some(("test".into(), image)));
        for n in 2..=50 {
            app.push_undo();
            app.current_mut().unwrap().step_counter = n;
        }
        app.push_undo();
        let crop = Some(CropRect { x: 0, y: 0, w: 1, h: 1 });
        app.current_mut().unwrap().crop = crop;
        app.undo();
        assert_eq!(app.current().unwrap().crop, None);
        app.undo();
        assert_eq!(app.current().unwrap().step_counter, 49);
        app.redo();
        app.redo();
        assert_eq!(app.current().unwrap().crop, crop);
        assert_eq!(app.current().unwrap().undo.len(), 40);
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
    if !std::env::var_os("HOME").is_some_and(|home| Path::new(&home).is_absolute()) {
        return Err("No home directory. Use Save As to choose a folder.".into());
    }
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

fn perform_capture_from_studio(win: &mut AppWindow, app: &mut ShotApp, fonts: &mut FontCache, mode: &str) {
    let delay = DELAYS[app.delay_idx % DELAYS.len()];
    let _ = win.conn.unmap_window(win.win);
    let _ = win.conn.flush();
    thread::sleep(Duration::from_millis(180));

    let res = capture_with_mode(mode, delay, app.include_cursor, win.accent);

    let _ = win.conn.map_window(win.win);
    let _ = win.conn.flush();

    match res {
        Ok(Some((lbl, img, region_out))) => {
            let size = format!("Captured {}x{}", img.width, img.height);
            if let Err(msg) = app.add_capture(lbl, img, true) {
                app.status_msg = Some(msg);
                return;
            }
            match region_out {
                Some(RegionOutcome::Save(..)) => app.quick_save(fonts),
                Some(RegionOutcome::Copy(..)) => app.copy_image(win, fonts),
                _ => app.status_msg = Some(size),
            }
        }
        Ok(None) => app.status_msg = Some("Capture cancelled".into()),
        Err(e) => app.status_msg = Some(e),
    }
}

fn top_buttons(has_img: bool, delay: u64, cursor: bool, win_w: i32) -> Vec<ToolbarButton<usize, String>> {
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
    let right = win_w - 10;
    let mut buttons = Vec::new();
    for (label, width, id, enabled) in defs {
        if !enabled {
            continue;
        }
        if x + width > right {
            break;
        }
        buttons.push(ToolbarButton::new(id, Rect::new(x, 10, width, 26), label));
        x += width + if id < 2 { 0 } else { 5 };
    }
    buttons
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
        return toolbar_hit(&top_buttons(has_img, delay, app.include_cursor, win_w), lx, ly)
            .map_or(HoverZone::None, HoverZone::TopBtn);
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
        for (i, _) in app.captures.iter().enumerate().skip(app.strip_start) {
            let sw = 124;
            if sx + sw > win_w - 8 { break; }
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

    // Seamless flat AdwHeaderBar (#222226 dark, no bottom divider line)
    let is_light = accent.is_light();
    let seg_track = if is_light { accent.surface_elevated } else { 0x3A3A3E };
    let seg_active = if is_light { state_layer(accent.bg_base, 0x000000, 14) } else { 0x555559 };
    let card_bg = if is_light { accent.surface_elevated } else { 0x303034 };
    let split_line = 0x000000;
    let split_alpha = if is_light { 36 } else { 115 };
    let inner_div = if is_light { 0x000000 } else { 0xFFFFFF };

    sc.fill_rect(0, 0, win_w, TOP_H, accent.bg_base, 255);
    let press_dy = (app.springs.get(SP_BTN_PRESS).clamp(0.0, 1.0) * 1.5).round() as i32;
    let delay = DELAYS[app.delay_idx % DELAYS.len()];
    for button in top_buttons(!app.captures.is_empty(), delay, app.include_cursor, win_w) {
        let id = button.action;
        let Rect { x: bx, y: by, width: bw, height: bh } = button.bounds;
        let hov = app.hover == HoverZone::TopBtn(id);
        let active = (id == 4 && app.include_cursor) || (id == 3 && delay > 0);
        if id <= 2 {
            let lr = if id == 0 { adwaita::RADIUS_SM } else { 0 };
            let rr = if id == 2 { adwaita::RADIUS_SM } else { 0 };
            let draw_y = if hov { by + press_dy } else { by };
            let is_seg_active = id == 1 && app.captures.is_empty();
            // Neutral segmented group (no blue fill on segmented toggles per GNOME 47/48)
            let bg = if is_seg_active {
                if hov { state_layer(seg_active, accent.text_primary, 8) } else { seg_active }
            } else if hov {
                state_layer(seg_track, accent.text_primary, 8)
            } else {
                seg_track
            };
            sc.fill_rounded_rect_corners(bx, draw_y, bw, bh, lr, rr, rr, lr, bg, 255);
            if id < 2 {
                sc.fill_rect(bx + bw - 1, draw_y + 4, 1, (bh - 8).max(4), inner_div, 20);
            }
            let tw = sc.measure_text_bold(fonts, &button.label, 11.5);
            sc.draw_text_bold(fonts, &button.label, bx + (bw - tw) / 2, draw_y + (bh + 9) / 2, 11.5, accent.text_primary);
        } else {
            let draw_y = if hov { by + press_dy } else { by };
            let (bg, fg) = if id == 6 {
                (if hov { accent.hover } else { accent.primary }, accent.on_primary)
            } else if active {
                (if hov { state_layer(seg_active, accent.text_primary, 8) } else { seg_active }, accent.text_primary)
            } else {
                (if hov { state_layer(seg_track, accent.text_primary, 8) } else { seg_track }, accent.secondary_fg)
            };
            sc.fill_rounded_rect(bx, draw_y, bw, bh, adwaita::RADIUS_SM, bg, 255);
            let cx = if id == 3 { bx + 14 } else { bx + bw / 2 };
            draw_symbol(sc, CAPTURE_SYMBOLS[id - 3], cx, draw_y + bh / 2, 16, fg);
            if id == 3 {
                sc.draw_text_bold(fonts, &format!("{delay}s"), bx + 25, draw_y + 17, 11.0, fg);
            }
            if hov {
                tooltip = Some((bx, TOP_H + STYLE_H + 4, button.label));
            }
        }
    }

    // Secondary Style Bar (#2e2e32 sidebar surface, subtle hairline)
    sc.fill_rect(0, TOP_H, win_w, STYLE_H, accent.bg_sidebar, 255);
    sc.fill_rect(0, TOP_H + STYLE_H - 1, win_w, 1, split_line, split_alpha);
    for (i, &col) in PALETTE_SWATCHES.iter().enumerate() {
        let sx = 12 + (i as i32) * 23;
        let sy = TOP_H + 9;
        sc.fill_rounded_rect(sx, sy, 20, 20, 10, col, 255);
        let sel = app.custom_color.is_none() && app.color_idx == i;
        if sel {
            sc.stroke_rounded_rect(sx - 1, sy - 1, 22, 22, 11, accent.text_primary, 255);
        } else {
            sc.stroke_rounded_rect(sx, sy, 20, 20, 10, inner_div, 28);
        }
    }
    let stroke_x = 12 + 8 * 23 + 8;
    let stroke_group_w = STROKE_SIZES.len() as i32 * 33 - 3;
    sc.fill_rounded_rect(stroke_x, TOP_H + 7, stroke_group_w, 24, adwaita::RADIUS_SM, seg_track, 255);
    let st_ind_x = stroke_x + (app.springs.get(SP_STROKE_IND) * 33.0).round() as i32;
    let clamped_st_x = st_ind_x.clamp(stroke_x + 1, stroke_x + stroke_group_w - 31);
    sc.fill_rounded_rect(clamped_st_x, TOP_H + 8, 30, 22, 7, seg_active, 255);
    for (i, &sz) in STROKE_SIZES.iter().enumerate() {
        let bx = stroke_x + (i as i32) * 33;
        let active = app.stroke_idx == i;
        let hot = app.hover == HoverZone::StrokeBtn(i);
        if !active && hot {
            sc.fill_rounded_rect(bx + 1, TOP_H + 8, 30, 22, 7, inner_div, 18);
        }
        if i > 0 {
            sc.fill_rect(bx - 2, TOP_H + 11, 1, 16, inner_div, 20);
        }
        let fg = if active { accent.text_primary } else { accent.text_secondary };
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
            (if hot { state_layer(seg_active, accent.text_primary, 8) } else { seg_active }, accent.text_primary)
        } else {
            (if hot { state_layer(seg_track, accent.text_primary, 8) } else { seg_track }, accent.secondary_fg)
        };
        sc.fill_rounded_rect(bx, TOP_H + 6, 26, 26, adwaita::RADIUS_SM, bg, 255);
        draw_symbol_state(sc, symbol, active, bx + 13, TOP_H + 19, 16, fg);
        if hot {
            tooltip = Some((bx, TOP_H + STYLE_H + 4, label.into()));
        }
    }

    // Left Tool Rail (#2e2e32, crisp dark vertical hairline, borderless neutral active pill)
    let body_y = TOP_H + STYLE_H;
    let body_h = win_h - STATUS_H - body_y;
    sc.fill_rect(0, body_y, RAIL_W, body_h, accent.bg_sidebar, 255);
    sc.fill_rect(RAIL_W - 1, body_y, 1, body_h, split_line, split_alpha);
    let hl_x = app.springs.get(SP_TOOL_X).round() as i32;
    let hl_y = app.springs.get(SP_TOOL_Y).round() as i32;
    if hl_y + TOOL_SIZE <= win_h - STATUS_H {
        sc.fill_rounded_rect(
            hl_x, hl_y, TOOL_SIZE, TOOL_SIZE, adwaita::RADIUS_SM,
            inner_div, if is_light { 24 } else { 30 },
        );
    }
    for (i, &(tool, label, symbol)) in TOOLS.iter().enumerate() {
        let (x, y) = tool_rect(i, win_h);
        if y + TOOL_SIZE > win_h - STATUS_H {
            break;
        }
        let hot = app.hover == HoverZone::ToolBtn(i);
        let active = tool == app.tool;
        if !active && hot {
            sc.fill_rounded_rect(x, y, TOOL_SIZE, TOOL_SIZE, adwaita::RADIUS_SM, inner_div, 16);
        }
        let fg = if active || hot { accent.text_primary } else { accent.secondary_fg };
        draw_symbol_state(sc, symbol, active, x + TOOL_SIZE / 2, y + TOOL_SIZE / 2, 18, fg);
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
                    let col = if app.tool == Tool::Crop { accent.primary } else { app.active_color() };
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
        let cw = 440.min((vw - 24).max(160));
        let ch = 144.min((vh - 12).max(48));
        let cx = vx + (vw - cw) / 2;
        let cy = vy + (vh - ch) / 2;
        sc.fill_rounded_rect(cx, cy, cw, ch, adwaita::RADIUS_MD, card_bg, 255);
        let title = sc.truncate_text_bold(fonts, "RustX Shot Studio", 17.0, (cw - 40).max(60));
        sc.draw_text_bold(fonts, &title, cx + 20, cy + 32, 17.0, accent.text_primary);
        if ch >= 72 {
            let line1 = sc.truncate_text(
                fonts,
                "Capture Fullscreen, Region (4x Loupe) or Window, or Open an image.",
                12.0,
                (cw - 40).max(60),
            );
            sc.draw_text(fonts, &line1, cx + 20, cy + 62, 12.0, accent.text_secondary);
        }
        if ch >= 100 {
            let line2 = sc.truncate_text(
                fonts,
                "Annotate with Arrows, Steps #1-#N, Highlighter, Text, Pixelate & Redact.",
                11.5,
                (cw - 40).max(60),
            );
            sc.draw_text(fonts, &line2, cx + 20, cy + 88, 11.5, accent.soft_fg);
        }
    }

    // Subtle 2-4 frame capture/copy/save feedback border flash
    let flash_t = app.springs.get(SP_FLASH).clamp(0.0, 1.0);
    if flash_t > 0.01 {
        let a = (flash_t * 140.0).round() as u8;
        sc.stroke_rounded_rect(vx + 1, vy + 1, (vw - 2).max(2), (vh - 2).max(2), 2, accent.primary, a);
        sc.stroke_rounded_rect(vx + 2, vy + 2, (vw - 4).max(2), (vh - 4).max(2), 2, 0xFFFFFF, (flash_t * 75.0).round() as u8);
    }

    // Bottom Session Captures Strip (#2e2e32 surface, borderless tonal 12px cards)
    let strip_y = win_h - STATUS_H - STRIP_H;
    sc.fill_rect(RAIL_W, strip_y, vw, STRIP_H, accent.bg_sidebar, 255);
    sc.fill_rect(RAIL_W, strip_y, vw, 1, split_line, split_alpha);
    if app.captures.is_empty() {
        sc.draw_text(fonts, "Session captures appear here", RAIL_W + 14, strip_y + 32, 11.5, accent.text_muted);
    } else {
        let mut sx = RAIL_W + 10;
        let mut active_vis = false;
        for (i, item) in app.captures.iter().enumerate().skip(app.strip_start) {
            if sx + 124 > win_w - 8 {
                break;
            }
            let act = app.active_idx == i;
            if act {
                active_vis = true;
            }
            let hov = app.hover == HoverZone::StripItem(i);
            sc.fill_rounded_rect(
                sx,
                strip_y + 10,
                124,
                34,
                adwaita::RADIUS_MD,
                if act { seg_active } else if hov { state_layer(card_bg, accent.text_primary, 8) } else { card_bg },
                255,
            );
            let t = sc.truncate_text_w(fonts, &item.label, 10.5, 104, act);
            sc.draw_text_w(fonts, &t, sx + 10, strip_y + 24, 10.5, accent.text_primary, act);
            let mark = if item.unsaved { "* " } else { "" };
            let sub = format!("{mark}{} × {}", item.base.width, item.base.height);
            sc.draw_text(fonts, &sub, sx + 10, strip_y + 37, 10.5, accent.text_secondary);
            sx += 132;
        }
        if active_vis {
            let rx = app.springs.get(SP_STRIP_X).round() as i32;
            let clamped_rx = rx.clamp(RAIL_W + 10, (win_w - 132).max(RAIL_W + 10));
            sc.stroke_rounded_rect(clamped_rx, strip_y + 10, 124, 34, adwaita::RADIUS_MD, accent.primary, 255);
            sc.stroke_rounded_rect(clamped_rx + 1, strip_y + 11, 122, 32, adwaita::RADIUS_MD - 1, accent.primary, 255);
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

fn usage_error(msg: &str) -> ! {
    eprintln!("rustx-shot: {msg}. See --help for usage.");
    std::process::exit(2)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut mode: Option<&'static str> = None;
    let mut delay: u64 = 0;
    let mut include_cursor = false;
    let mut save_path: Option<PathBuf> = None;
    let mut open_path: Option<PathBuf> = None;
    let mut quick_full = false;
    let mut clipboard = false;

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
                delay = args.get(i + 1).and_then(|s| s.parse::<u64>().ok())
                    .filter(|&v| v <= 60).unwrap_or_else(|| usage_error("Expected delay in seconds (0–60)"));
                i += 1;
            }
            "--save" | "--output" | "-o" => {
                let dest = args.get(i + 1).filter(|s| !s.is_empty() && !s.starts_with('-'))
                    .unwrap_or_else(|| usage_error("Missing output path"));
                save_path = Some(PathBuf::from(dest));
                i += 1;
            }
            "--clipboard" => clipboard = true,
            "-h" | "--help" => {
                println!("Usage: rustx-shot [--full|--region|--window|IMAGE] [--delay SECS] [--cursor|--no-cursor] [--save PATH|--clipboard]\n       rustx-shot --quick-full [--delay SECS] [--cursor]\n--clipboard keeps the studio open to serve the X11 clipboard.");
                return;
            }
            s if !s.starts_with('-') && open_path.is_none() => open_path = Some(PathBuf::from(s)),
            _ => usage_error("Unexpected argument"),
        }
        i += 1;
    }

    if quick_full && (mode.is_some() || open_path.is_some() || clipboard || save_path.is_some()) {
        usage_error("--quick-full cannot be combined with another input or output");
    }
    if open_path.is_some() && mode.is_some() { usage_error("Choose a capture mode or an image"); }
    if clipboard && save_path.is_some() { usage_error("Choose --clipboard or --save"); }
    if quick_full {
        let result = capture_with_mode("full", delay, include_cursor, rustx_common::theme::load_active_theme(None))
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
        let source = if let Some(path) = &open_path {
            decode_image_file(path, 1600).map(|img| Some((String::new(), img, None)))
        } else {
            capture_with_mode(mode.unwrap_or("full"), delay, include_cursor, rustx_common::theme::load_active_theme(None))
        };
        match source {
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
    let mut unsaved = open_path.is_none();

    if let Some(ref p) = open_path {
        match decode_image_file(p, 1600) {
            Ok(img) => {
                let lbl = p.file_name().and_then(|s| s.to_str()).unwrap_or("Image").to_string();
                initial_img = Some((lbl, img));
            }
            Err(e) => initial_notice = Some(e),
        }
    } else if let Some(cap_mode) = mode.or(clipboard.then_some("full")) {
        match capture_with_mode(cap_mode, delay, include_cursor, rustx_common::theme::load_active_theme(None)) {
            Ok(Some((lbl, img, Some(RegionOutcome::Save(_, _, _, _))))) => {
                match quick_save_screenshot(&img) {
                    Ok(p) => {
                        initial_notice = Some(format!("Saved {}", p.display()));
                        unsaved = false;
                    }
                    Err(e) => initial_notice = Some(e),
                }
                initial_img = Some((lbl, img));
            }
            Ok(Some((lbl, img, Some(RegionOutcome::Copy(..))))) => {
                clipboard = true;
                initial_img = Some((lbl, img));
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
    let mut app = ShotApp::new(initial_img);
    if let Some(item) = app.current_mut() { item.unsaved = unsaved; }
    app.include_cursor = include_cursor;
    app.status_msg = initial_notice;
    if clipboard { app.copy_image(&mut win, &mut fonts); }

    let mut frame = AppFrame::with_minimum_size(360, 260);
    {
        let (_lw, lh) = win.logical_size(&canvas);
        let t_idx = TOOLS.iter().position(|(t, _, _)| *t == app.tool).unwrap_or(0);
        let (tx, ty) = tool_rect(t_idx, lh);
        app.springs.snap(SP_TOOL_X, tx as f32);
        app.springs.snap(SP_TOOL_Y, ty as f32);
        app.springs.snap(SP_STROKE_IND, app.stroke_idx as f32);
        let strip_x = RAIL_W + 10 + (app.active_idx.saturating_sub(app.strip_start) as i32) * 132;
        app.springs.snap(SP_STRIP_X, strip_x as f32);
        app.springs.snap(SP_BTN_PRESS, 0.0);
        app.springs.snap(SP_FLASH, 0.0);
    }

    'app: loop {
        let (lw, lh) = win.logical_size(&canvas);
        app.strip_start = app.strip_start.min(app.strip_limit(lw));
        let was_anim = app.springs.any_active();
        let still_anim = app.springs.tick();
        if was_anim || still_anim {
            frame.invalidate();
        }
        frame.present(&win, &mut canvas, |canvas| {
            let mut sc = ScaledCanvas::new(canvas, win.win_scale);
            draw_studio(&mut sc, &mut fonts, &mut app, lw, lh, win.accent);
        });

        let wait = next_poll_timeout_ms(app.springs.any_active(), -1);
        if win.wait_for_work(None, wait).is_none() {
            break;
        }
        while let Ok(Some(event)) = win.poll_event() {
            match frame.handle_event(&mut win, &mut canvas, &event) {
                WindowEvent::CloseRequested | WindowEvent::Destroyed => break 'app,
                WindowEvent::SettingsChanged => {
                    app.springs.set_reduced_motion(load_reduced_motion());
                    frame.invalidate();
                    continue;
                }
                WindowEvent::Resized => {
                    let (_rw, rh) = win.logical_size(&canvas);
                    let t_idx = TOOLS.iter().position(|(t, _, _)| *t == app.tool).unwrap_or(0);
                    let (tx, ty) = tool_rect(t_idx, rh);
                    app.springs.snap(SP_TOOL_X, tx as f32);
                    app.springs.snap(SP_TOOL_Y, ty as f32);
                    let strip_x = RAIL_W + 10 + (app.active_idx.saturating_sub(app.strip_start) as i32) * 132;
                    app.springs.snap(SP_STRIP_X, strip_x as f32);
                    frame.invalidate();
                    continue;
                }
                WindowEvent::Unhandled => {}
                _ => continue,
            }
            let (lw, lh) = win.logical_size(&canvas);
            match event {
                Event::MotionNotify(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    if let Some((ref mut dlg, _)) = app.dialog {
                        if dlg.handle_motion(lx, ly, lw, lh) {
                            frame.invalidate();
                        }
                        continue;
                    }
                    if app.dragging_pan {
                        app.pan_x += (lx - app.pan_last.0) as f32;
                        app.pan_y += (ly - app.pan_last.1) as f32;
                        app.pan_last = (lx, ly);
                        frame.invalidate();
                        continue;
                    }
                    if app.drawing {
                        if let Some((bx, by)) = app.logical_to_base_px(lx, ly, lw, lh) {
                            app.drag_cur = (bx, by);
                            if app.tool == Tool::Pen || app.tool == Tool::Highlight {
                                app.pen_pts.push((bx, by));
                            }
                            frame.invalidate();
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
                        frame.invalidate();
                    }
                }
                Event::LeaveNotify(_) if app.hover != HoverZone::None => {
                    app.hover = HoverZone::None;
                    frame.invalidate();
                }
                Event::ButtonPress(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    if let Some((ref mut dlg, purpose)) = app.dialog {
                        if e.detail == 4 || e.detail == 5 {
                            if dlg.handle_wheel(if e.detail == 4 { -1 } else { 1 }, lh) {
                                frame.invalidate();
                            }
                            continue;
                        }
                        if e.detail == 1 {
                            match dlg.handle_click(lx, ly, lw, lh) {
                                FileDialogOutcome::Cancelled => {
                                    app.dialog = None;
                                    frame.invalidate();
                                }
                                FileDialogOutcome::Confirmed(p) => {
                                    app.confirm_file(purpose, p, &mut fonts);
                                    frame.invalidate();
                                }
                                FileDialogOutcome::None => frame.invalidate(),
                            }
                        }
                        continue;
                    }

                    if e.detail == 4 || e.detail == 5 {
                        if lx >= RAIL_W && (lh - STATUS_H - STRIP_H..lh - STATUS_H).contains(&ly) {
                            app.strip_start = if e.detail == 4 {
                                app.strip_start.saturating_sub(1)
                            } else {
                                (app.strip_start + 1).min(app.strip_limit(lw))
                            };
                            let strip_x = RAIL_W + 10 + (app.active_idx.saturating_sub(app.strip_start) as i32) * 132;
                            app.springs.snap(SP_STRIP_X, strip_x as f32);
                            app.hover = hit_test_studio(&app, lx, ly, lw, lh);
                            frame.invalidate();
                        } else if app.hover == HoverZone::Canvas && app.composited.is_some() {
                            let factor = if e.detail == 4 { 1.15 } else { 1.0 / 1.15 };
                            let cur_z = app.image_display_rect(lw, lh).map(|r| r.4).unwrap_or(1.0);
                            app.fit_mode = false;
                            app.zoom = (cur_z * factor).clamp(0.1, 8.0);
                            frame.invalidate();
                        }
                        continue;
                    }

                    if e.detail == 1 {
                        app.status_msg = None;
                        let hit = hit_test_studio(&app, lx, ly, lw, lh);
                        match hit {
                            HoverZone::TopBtn(id) => {
                                app.springs.snap(SP_BTN_PRESS, 1.0);
                                app.springs.set_target(SP_BTN_PRESS, 0.0, PRESS);
                                match id {
                                0..=2 => {
                                    perform_capture_from_studio(&mut win, &mut app, &mut fonts, ["full", "region", "window"][id]);
                                    let strip_x = RAIL_W + 10 + (app.active_idx.saturating_sub(app.strip_start) as i32) * 132;
                                    app.springs.snap(SP_STRIP_X, strip_x as f32);
                                }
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
                                6 => app.quick_save(&mut fonts),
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
                                8 => app.copy_image(&mut win, &mut fonts),
                                9 => {
                                    app.ensure_composited(&mut fonts);
                                    if let Some(ref img) = app.composited {
                                        let Some(home) = std::env::var_os("HOME") else {
                                            app.status_msg = Some("No home directory".into());
                                            frame.invalidate();
                                            continue;
                                        };
                                        let wp = PathBuf::from(home).join(".local/share/rustx-shot/wallpaper.png");
                                        let _ = fs::create_dir_all(wp.parent().unwrap_or(Path::new("/tmp")));
                                        if let Err(err) = save_rgba_png(&wp, img).and_then(|_| write_custom_wallpaper_setting(&wp)) {
                                            app.status_msg = Some(err);
                                        } else {
                                            app.status_msg = Some("Wallpaper applied to desktop".into());
                                            send_toast("RustX Shot", "rustx-shot", "Wallpaper Set", "Applied to desktop", 2600);
                                        }
                                    }
                                }
                                10 => {
                                    app.ensure_composited(&mut fonts);
                                    if let Some(ref img) = app.composited {
                                        match quick_save_screenshot(img) {
                                            Ok(p) => {
                                                app.captures[app.active_idx].unsaved = false;
                                                launch_app_with_args("rustx-photo", &[&p]);
                                            }
                                            Err(err) => app.status_msg = Some(err),
                                        }
                                    }
                                }
                                _ => {}
                            }
                            }
                            HoverZone::ToolBtn(i) => {
                                if let Some(&(t, _, _)) = TOOLS.get(i) {
                                    app.tool = t;
                                    app.text_edit = None;
                                    let (tx, ty) = tool_rect(i, lh);
                                    app.springs.set_target(SP_TOOL_X, tx as f32, SNAPPY);
                                    app.springs.set_target(SP_TOOL_Y, ty as f32, SNAPPY);
                                }
                            }
                            HoverZone::Swatch(i) => {
                                app.color_idx = i;
                                app.custom_color = None;
                            }
                            HoverZone::StrokeBtn(i) => {
                                app.stroke_idx = i;
                                app.springs.set_target(SP_STROKE_IND, i as f32, SNAPPY);
                            }
                            HoverZone::StyleAction(id) => match id {
                                0 => {
                                    app.push_undo();
                                    if let Some(item) = app.current_mut() {
                                        item.beautify.enabled = !item.beautify.enabled;
                                        app.comp_dirty = true;
                                    }
                                }
                                1 => {
                                    app.push_undo();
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
                                    app.push_undo();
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
                                    app.push_undo();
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
                                    app.text_edit = None;
                                    app.drawing = false;
                                    app.pen_pts.clear();
                                    app.fit_mode = true;
                                    app.pan_x = 0.0;
                                    app.pan_y = 0.0;
                                    app.comp_dirty = true;
                                    let strip_x = RAIL_W + 10 + (i.saturating_sub(app.strip_start) as i32) * 132;
                                    app.springs.set_target(SP_STRIP_X, strip_x as f32, SNAPPY);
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
                        frame.invalidate();
                    }
                }
                Event::ButtonRelease(e) => {
                    if e.detail == 1 && app.dragging_pan {
                        app.dragging_pan = false;
                        win.set_cursor(AppCursor::Default);
                        frame.invalidate();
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
                                app.push_undo();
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
                        frame.invalidate();
                    }
                }
                Event::KeyPress(e) => {
                    let shift = e.state.contains(KeyButMask::SHIFT);
                    let (sym, ch) = win.keymap.keycode_to_key(e.detail, shift);
                    if let Some((ref mut dlg, purpose)) = app.dialog {
                        match dlg.handle_key(sym, ch) {
                            FileDialogOutcome::Cancelled => app.dialog = None,
                            FileDialogOutcome::Confirmed(p) => {
                                app.confirm_file(purpose, p, &mut fonts);
                            }
                            FileDialogOutcome::None => {}
                        }
                        frame.invalidate();
                        continue;
                    }
                    if e.state.contains(KeyButMask::CONTROL) && app.text_edit.is_none() {
                        match ch.map(|c| c.to_ascii_lowercase()) {
                            Some('s') => app.quick_save(&mut fonts),
                            Some('c') => app.copy_image(&mut win, &mut fonts),
                            Some('z') if !shift => app.undo(),
                            Some('y' | 'z') => app.redo(),
                            _ => continue,
                        }
                        frame.invalidate();
                    } else if let Some((bx, by, mut buf)) = app.text_edit.take() {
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
                        frame.invalidate();
                    }
                }
                _ => {}
            }
        }
    }
}
