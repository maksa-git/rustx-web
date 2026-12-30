mod grid;
mod pty;

use fontdue::{Font, FontSettings};
use grid::{TermGrid, DEFAULT_BG, DEFAULT_FG, FLAG_BOLD, FLAG_DIM, FLAG_INVERSE, FLAG_UNDERLINE};
use pty::Pty;
use rustx_common::app::{next_poll_timeout_ms, read_ui_scale, KeymapCache};
use rustx_common::gfx::{Canvas, ScaledCanvas};
use rustx_common::icons::{draw_symbol, Symbol};
use rustx_common::motion::{load_reduced_motion, SpringPool, PRESS, SETTLE, SNAPPY};
use rustx_common::theme::{
    adwaita, load_saved_accent, load_saved_theme_seed, read_x11_theme_seed, state_layer,
    AccentPalette, ColorScheme, DANGER_TEXT,
};
use std::collections::HashMap;
use std::os::unix::io::AsRawFd;
use std::time::{Duration, Instant};
use vte::Parser;
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::ConnectionExt as XFixesExt;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

const FONT_REG: &[u8] = include_bytes!("../assets/mono.ttf");
const FONT_BOLD: &[u8] = include_bytes!("../assets/mono-bold.ttf");

const PAD_X: i32 = 12;
const PAD_Y: i32 = 10;
const SCROLLBAR_W: i32 = 5;

const S_MENU: u64 = 1;
const S_DIALOG: u64 = 2;
const S_SCROLLBAR: u64 = 3;
const S_FLASH: u64 = 4;

fn paste_input(text: &str, bracketed: bool) -> Vec<u8> {
    let mut input = Vec::with_capacity(text.len() + 12);
    if bracketed {
        input.extend_from_slice(b"\x1b[200~");
    }
    // Keep text and whitespace, never inject terminal escapes or control keys.
    for ch in text.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t')) {
        input.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
    }
    if bracketed {
        input.extend_from_slice(b"\x1b[201~");
    }
    input
}

struct FontAtlas {
    reg: Font,
    bold: Font,
    px: f32,
    cell_w: i32,
    cell_h: i32,
    baseline: i32,
    glyphs: HashMap<(u16, bool), (fontdue::Metrics, Vec<u8>)>,
}

impl FontAtlas {
    fn new(px: f32) -> Self {
        let reg = Font::from_bytes(FONT_REG, FontSettings::default()).expect("mono.ttf invalid");
        let bold = Font::from_bytes(FONT_BOLD, FontSettings::default()).expect("mono-bold.ttf invalid");
        let mut s = Self {
            reg,
            bold,
            px,
            cell_w: 8,
            cell_h: 18,
            baseline: 14,
            glyphs: HashMap::new(),
        };
        s.set_size(px);
        s
    }

    fn set_size(&mut self, px: f32) {
        self.px = px.clamp(10.0, 42.0);
        self.glyphs.clear();
        let (m, _) = self.reg.rasterize('M', self.px);
        let lm = self.reg.horizontal_line_metrics(self.px);
        let cw = m.advance_width.round().max(5.0) as i32;
        let (asc, line_h) = if let Some(lm) = lm {
            (lm.ascent.ceil() as i32, (lm.ascent - lm.descent + lm.line_gap).ceil() as i32)
        } else {
            ((self.px * 0.85).ceil() as i32, (self.px * 1.32).ceil() as i32)
        };
        self.cell_w = cw;
        self.cell_h = line_h.max(asc + 4);
        self.baseline = asc + 1;
    }

    fn get(&mut self, ch: char, bold: bool) -> &(fontdue::Metrics, Vec<u8>) {
        let px = self.px;
        let font = if bold { &self.bold } else { &self.reg };
        // Unsupported code points share the font's missing-glyph bitmap.
        let index = font.lookup_glyph_index(ch);
        self.glyphs.entry((index, bold)).or_insert_with(|| font.rasterize_indexed(index, px))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TermMenuAction {
    Copy,
    Paste,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    Clear,
}

const TERM_MENU_ITEMS: [(&str, TermMenuAction); 6] = [
    ("Copy Selection", TermMenuAction::Copy),
    ("Paste Clipboard", TermMenuAction::Paste),
    ("Zoom In", TermMenuAction::ZoomIn),
    ("Zoom Out", TermMenuAction::ZoomOut),
    ("Reset Zoom", TermMenuAction::ResetZoom),
    ("Clear Screen", TermMenuAction::Clear),
];

struct TermMenu {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    row_h: i32,
    pad: i32,
    hover: Option<usize>,
    buf: Vec<u8>,
}

impl TermMenu {
    fn open(rx: i32, ry: i32, win_w: i32, win_h: i32, scale: f32) -> Self {
        let w = ((164.0 * scale).round() as i32).min((win_w - 8).max(1));
        let row_h = (28.0 * scale).round() as i32;
        let pad = (6.0 * scale).round() as i32;
        let h = (row_h * TERM_MENU_ITEMS.len() as i32 + pad * 2).min((win_h - 8).max(1));
        let x = rx.min((win_w - w - 4).max(4)).max(4);
        let y = ry.min((win_h - h - 4).max(4)).max(4);
        Self {
            x,
            y,
            w,
            h,
            row_h,
            pad,
            hover: None,
            buf: Vec::new(),
        }
    }

    fn hit(&self, mx: i32, my: i32) -> Option<usize> {
        if mx < self.x || mx >= self.x + self.w || my < self.y + self.pad || my >= self.y + self.h - self.pad {
            return None;
        }
        let idx = ((my - (self.y + self.pad)) / self.row_h) as usize;
        if idx < TERM_MENU_ITEMS.len() {
            Some(idx)
        } else {
            None
        }
    }

    fn render(
        &mut self,
        conn: &RustConnection,
        win: Window,
        gc: Gcontext,
        depth: u8,
        atlas: &mut FontAtlas,
        scale: f32,
        has_selection: bool,
        accent: AccentPalette,
        pop_t: f32,
    ) {
        let w = self.w.max(1) as usize;
        let h = self.h.max(1) as usize;
        if self.buf.len() != w * h * 4 {
            self.buf.resize(w * h * 4, 0);
        }
        // Clear to terminal bg_deep so rounded Adwaita popover corners blend cleanly
        TermRenderer::fill_strip(&mut self.buf, w, 0, w, 0, h, accent.bg_deep);
        {
            let mut canvas = Canvas { width: w as u32, height: h as u32, data: std::mem::take(&mut self.buf) };
            let mut sc = ScaledCanvas::new(&mut canvas, 1.0);
            let r_md = (adwaita::RADIUS_MD as f32 * scale).round().max(4.0) as i32;
            let pop_bg = if accent.is_light() { accent.surface } else { 0x2A2A2E };
            sc.fill_rounded_rect(0, 0, w as i32, h as i32, r_md, pop_bg, 255);
            sc.stroke_rounded_rect(0, 0, w as i32, h as i32, r_md, 0xFFFFFF, if accent.is_light() { 0 } else { 22 });
            self.buf = canvas.data;
        }

        let font_px = (12.5 * scale).clamp(11.0, 26.0);
        let lm = atlas.reg.horizontal_line_metrics(font_px);
        let asc = lm.map(|m| m.ascent).unwrap_or(font_px * 0.8);
        let desc = lm.map(|m| m.descent).unwrap_or(-font_px * 0.2);
        let pad_x = (12.0 * scale).round() as i32;
        let r_sm = (adwaita::RADIUS_SM as f32 * scale).round().max(3.0) as i32;
        let row_mx = (5.0 * scale).round().max(3.0) as i32;

        for (i, (label, act)) in TERM_MENU_ITEMS.iter().enumerate() {
            let ry0 = self.pad + (i as i32) * self.row_h;
            let is_hov = self.hover == Some(i);
            let disabled = *act == TermMenuAction::Copy && !has_selection;
            if is_hov && !disabled {
                let mut canvas = Canvas { width: w as u32, height: h as u32, data: std::mem::take(&mut self.buf) };
                let mut sc = ScaledCanvas::new(&mut canvas, 1.0);
                sc.fill_rounded_rect(
                    row_mx,
                    ry0 + 1,
                    (w as i32 - row_mx * 2).max(1),
                    (self.row_h - 2).max(1),
                    r_sm,
                    0xFFFFFF,
                    if accent.is_light() { 18 } else { 26 },
                );
                self.buf = canvas.data;
            }
            let fg = if disabled {
                accent.text_muted
            } else {
                accent.text_primary
            };
            let baseline = ry0 as f32 + (self.row_h as f32 - (asc - desc)) * 0.5 + asc;
            let symbol = match act {
                TermMenuAction::Copy => Symbol::Copy,
                TermMenuAction::Paste => Symbol::FileText,
                TermMenuAction::ZoomIn => Symbol::ZoomIn,
                TermMenuAction::ZoomOut => Symbol::ZoomOut,
                TermMenuAction::ResetZoom => Symbol::ActualSize,
                TermMenuAction::Clear => Symbol::Delete,
            };
            let mut canvas = Canvas { width: w as u32, height: h as u32, data: std::mem::take(&mut self.buf) };
            let mut sc = ScaledCanvas::new(&mut canvas, 1.0);
            draw_symbol(&mut sc, symbol, pad_x + (7.0 * scale) as i32, ry0 + self.row_h / 2, (14.0 * scale).round().max(1.0) as u32, fg);
            self.buf = canvas.data;
            let mut pen_x = (pad_x + (21.0 * scale).round() as i32) as f32;
            for ch in label.chars() {
                let (m, bmp) = atlas.reg.rasterize(ch, font_px);
                let gx = pen_x.round() as i32 + m.xmin;
                let gy = baseline.round() as i32 - m.height as i32 - m.ymin;
                for gr in 0..m.height {
                    let py = gy + gr as i32;
                    if py < 1 || py >= h as i32 - 1 {
                        continue;
                    }
                    for gcx in 0..m.width {
                        let px = gx + gcx as i32;
                        if px < 1 || px >= w as i32 - 1 {
                            continue;
                        }
                        let a = bmp[gr * m.width + gcx];
                        if a > 0 {
                            TermRenderer::blend_strip_px(&mut self.buf, w, px as usize, py as usize, fg, a);
                        }
                    }
                }
                pen_x += m.advance_width;
            }
        }
        let dy = ((1.0 - pop_t.clamp(0.0, 1.0)) * 5.0 * scale).round() as i32;
        let _ = conn.put_image(
            ImageFormat::Z_PIXMAP,
            win,
            gc,
            self.w as u16,
            self.h as u16,
            self.x as i16,
            (self.y + dy) as i16,
            0,
            depth,
            &self.buf,
        );
    }
}

struct CloseConfirmDialog {
    proc_name: String,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    cancel_rect: (i32, i32, i32, i32),
    exit_rect: (i32, i32, i32, i32),
    hover: Option<u8>,
    buf: Vec<u8>,
}

impl CloseConfirmDialog {
    fn open(proc_name: String, win_w: i32, win_h: i32, scale: f32) -> Self {
        let mut d = Self {
            proc_name,
            x: 0,
            y: 0,
            w: 1,
            h: 1,
            cancel_rect: (0, 0, 0, 0),
            exit_rect: (0, 0, 0, 0),
            hover: None,
            buf: Vec::new(),
        };
        d.recenter(win_w, win_h, scale);
        d
    }

    fn recenter(&mut self, win_w: i32, win_h: i32, scale: f32) {
        let w = (376.0 * scale).round() as i32;
        let h = (146.0 * scale).round() as i32;
        self.w = w.min((win_w - 16).max(160));
        self.h = h.min((win_h - 16).max(116));
        self.x = ((win_w - self.w) / 2).max(4);
        self.y = ((win_h - self.h) / 2).max(4);

        let pad = (18.0 * scale).round() as i32;
        let btn_h = (32.0 * scale).round() as i32;
        let btn_gap = (10.0 * scale).round() as i32;
        let cancel_w = (88.0 * scale).round() as i32;
        let exit_w = (88.0 * scale).round() as i32;
        let by = self.y + self.h - pad - btn_h;
        let exit_x = self.x + self.w - pad - exit_w;
        let cancel_x = exit_x - btn_gap - cancel_w;
        self.cancel_rect = (cancel_x, by, cancel_w, btn_h);
        self.exit_rect = (exit_x, by, exit_w, btn_h);
    }

    fn hit(&self, mx: i32, my: i32) -> Option<u8> {
        let in_rect = |r: (i32, i32, i32, i32)| mx >= r.0 && mx < r.0 + r.2 && my >= r.1 && my < r.1 + r.3;
        if in_rect(self.cancel_rect) {
            Some(0)
        } else if in_rect(self.exit_rect) {
            Some(1)
        } else {
            None
        }
    }

    fn draw_str(
        buf: &mut [u8],
        buf_w: usize,
        buf_h: usize,
        font: &Font,
        font_px: f32,
        text: &str,
        start_x: f32,
        baseline_y: f32,
        fg: u32,
    ) {
        let mut pen_x = start_x;
        for ch in text.chars() {
            let (m, bmp) = font.rasterize(ch, font_px);
            let gx = pen_x.round() as i32 + m.xmin;
            let gy = baseline_y.round() as i32 - m.height as i32 - m.ymin;
            for gr in 0..m.height {
                let py = gy + gr as i32;
                if py < 1 || py >= buf_h as i32 - 1 {
                    continue;
                }
                for gcx in 0..m.width {
                    let px = gx + gcx as i32;
                    if px < 1 || px >= buf_w as i32 - 1 {
                        continue;
                    }
                    let a = bmp[gr * m.width + gcx];
                    if a > 0 {
                        TermRenderer::blend_strip_px(buf, buf_w, px as usize, py as usize, fg, a);
                    }
                }
            }
            pen_x += m.advance_width;
        }
    }

    fn measure_str(font: &Font, font_px: f32, text: &str) -> f32 {
        let mut w = 0.0f32;
        for ch in text.chars() {
            let (m, _) = font.rasterize(ch, font_px);
            w += m.advance_width;
        }
        w
    }

    fn render(
        &mut self,
        conn: &RustConnection,
        win: Window,
        gc: Gcontext,
        depth: u8,
        atlas: &mut FontAtlas,
        scale: f32,
        accent: AccentPalette,
        pop_t: f32,
    ) {
        let w = self.w.max(1) as usize;
        let h = self.h.max(1) as usize;
        if self.buf.len() != w * h * 4 {
            self.buf.resize(w * h * 4, 0);
        }
        // Clear to terminal bg_deep so 15px AdwAlertDialog corners blend cleanly
        TermRenderer::fill_strip(&mut self.buf, w, 0, w, 0, h, accent.bg_deep);
        let r_lg = (adwaita::RADIUS_LG as f32 * scale).round().max(6.0) as i32;
        let r_sm = (adwaita::RADIUS_SM as f32 * scale).round().max(3.0) as i32;
        {
            let mut canvas = Canvas { width: w as u32, height: h as u32, data: std::mem::take(&mut self.buf) };
            let mut sc = ScaledCanvas::new(&mut canvas, 1.0);
            let dlg_bg = if accent.is_light() { accent.surface } else { 0x2A2A2E };
            sc.fill_rounded_rect(0, 0, w as i32, h as i32, r_lg, dlg_bg, 255);
            sc.stroke_rounded_rect(0, 0, w as i32, h as i32, r_lg, 0xFFFFFF, if accent.is_light() { 0 } else { 22 });
            self.buf = canvas.data;
        }

        let pad = (18.0 * scale).round() as f32;
        let title_px = (14.5 * scale).clamp(12.0, 28.0);
        let body_px = (12.5 * scale).clamp(11.0, 24.0);

        let title_lm = atlas.bold.horizontal_line_metrics(title_px);
        let title_asc = title_lm.map(|m| m.ascent).unwrap_or(title_px * 0.8);
        Self::draw_str(
            &mut self.buf,
            w,
            h,
            &atlas.bold,
            title_px,
            "Close Terminal?",
            pad,
            pad + title_asc,
            accent.text_primary,
        );

        let body_lm = atlas.reg.horizontal_line_metrics(body_px);
        let body_asc = body_lm.map(|m| m.ascent).unwrap_or(body_px * 0.8);
        let line1_y = pad + title_px + (12.0 * scale) + body_asc;
        let prefix = "Still running: ";
        Self::draw_str(&mut self.buf, w, h, &atlas.reg, body_px, prefix, pad, line1_y, accent.text_secondary);
        let pref_w = Self::measure_str(&atlas.reg, body_px, prefix);
        let pname: String = self.proc_name.chars().take(24).collect();
        Self::draw_str(&mut self.buf, w, h, &atlas.bold, body_px, &pname, pad + pref_w, line1_y, accent.soft_fg);

        let line2_y = line1_y + body_px + (6.0 * scale);
        Self::draw_str(
            &mut self.buf,
            w,
            h,
            &atlas.reg,
            body_px,
            "Closing will kill the running process.",
            pad,
            line2_y,
            accent.text_secondary,
        );

        let draw_btn = |buf: &mut Vec<u8>, rect: (i32, i32, i32, i32), bg: u32, border: Option<u32>, label: &str, font: &Font, fg: u32| {
            let bx0 = (rect.0 - self.x).clamp(0, w as i32);
            let by0 = (rect.1 - self.y).clamp(0, h as i32);
            let bx1 = (rect.0 - self.x + rect.2).clamp(0, w as i32);
            let by1 = (rect.1 - self.y + rect.3).clamp(0, h as i32);
            if bx1 <= bx0 + 2 || by1 <= by0 + 2 {
                return;
            }
            {
                let mut canvas = Canvas { width: w as u32, height: h as u32, data: std::mem::take(buf) };
                let mut sc = ScaledCanvas::new(&mut canvas, 1.0);
                sc.fill_rounded_rect(bx0, by0, bx1 - bx0, by1 - by0, r_sm, bg, 255);
                if let Some(bc) = border {
                    sc.stroke_rounded_rect(bx0, by0, bx1 - bx0, by1 - by0, r_sm, bc, 220);
                }
                *buf = canvas.data;
            }
            let tw = Self::measure_str(font, body_px, label);
            let lm = font.horizontal_line_metrics(body_px);
            let asc = lm.map(|m| m.ascent).unwrap_or(body_px * 0.8);
            let desc = lm.map(|m| m.descent).unwrap_or(-body_px * 0.2);
            let tx = bx0 as f32 + ((bx1 - bx0) as f32 - tw) * 0.5;
            let ty = by0 as f32 + ((by1 - by0) as f32 - (asc - desc)) * 0.5 + asc;
            Self::draw_str(buf, w, h, font, body_px, label, tx, ty, fg);
        };

        let cancel_base = if accent.is_light() { accent.surface_elevated } else { 0x3A3A3E };
        let cancel_bg = if self.hover == Some(0) {
            state_layer(cancel_base, accent.text_primary, 10)
        } else {
            cancel_base
        };
        let exit_bg = if self.hover == Some(1) {
            state_layer(accent.danger_solid, DANGER_TEXT, 10)
        } else {
            accent.danger_solid
        };
        let exit_fg = DANGER_TEXT;
        draw_btn(&mut self.buf, self.cancel_rect, cancel_bg, None, "Cancel", &atlas.reg, accent.text_primary);
        draw_btn(&mut self.buf, self.exit_rect, exit_bg, None, "Exit", &atlas.bold, exit_fg);

        let dy = ((1.0 - pop_t.clamp(0.0, 1.0)) * 7.0 * scale).round() as i32;
        let _ = conn.put_image(
            ImageFormat::Z_PIXMAP,
            win,
            gc,
            self.w as u16,
            self.h as u16,
            self.x as i16,
            (self.y + dy) as i16,
            0,
            depth,
            &self.buf,
        );
    }
}

struct TermRenderer {
    win_w: i32,
    win_h: i32,
    row_buf: Vec<u8>,
}

impl TermRenderer {
    fn new(win_w: i32, win_h: i32) -> Self {
        Self {
            win_w,
            win_h,
            row_buf: Vec::new(),
        }
    }

    #[inline]
    fn fill_strip(buf: &mut [u8], w: usize, x0: usize, x1: usize, y0: usize, y1: usize, rgb: u32) {
        let r = ((rgb >> 16) & 0xFF) as u8;
        let g = ((rgb >> 8) & 0xFF) as u8;
        let b = (rgb & 0xFF) as u8;
        for py in y0..y1 {
            let row_off = py * w * 4;
            for px in x0..x1 {
                let i = row_off + px * 4;
                buf[i] = b;
                buf[i + 1] = g;
                buf[i + 2] = r;
                buf[i + 3] = 255;
            }
        }
    }

    #[inline]
    fn blend_strip_px(buf: &mut [u8], w: usize, px: usize, py: usize, fg: u32, alpha: u8) {
        let idx = (py * w + px) * 4;
        if idx + 3 >= buf.len() {
            return;
        }
        let r = ((fg >> 16) & 0xFF) as u32;
        let g = ((fg >> 8) & 0xFF) as u32;
        let b = (fg & 0xFF) as u32;
        if alpha == 255 {
            buf[idx] = b as u8;
            buf[idx + 1] = g as u8;
            buf[idx + 2] = r as u8;
        } else {
            let af = alpha as u32;
            let inv = 255 - af;
            buf[idx] = ((b * af + buf[idx] as u32 * inv) / 255) as u8;
            buf[idx + 1] = ((g * af + buf[idx + 1] as u32 * inv) / 255) as u8;
            buf[idx + 2] = ((r * af + buf[idx + 2] as u32 * inv) / 255) as u8;
        }
        buf[idx + 3] = 255;
    }

    fn draw_box_drawing(buf: &mut [u8], w: usize, x0: usize, cw: usize, ch: usize, c: char, fg: u32) -> bool {
        let t = ((cw as f32) / 8.0).round().clamp(1.0, 3.0) as usize;
        let ht = (t * 2).min(cw / 2).max(2);

        if matches!(c, '\u{256D}'..='\u{2570}') {
            let cx0 = x0 + (cw.saturating_sub(t)) / 2;
            let cx1 = (cx0 + t).min(x0 + cw);
            let cy0 = (ch.saturating_sub(t)) / 2;
            let cy1 = (cy0 + t).min(ch);
            let cx_f = cx0 as f32 + t as f32 * 0.5;
            let cy_f = cy0 as f32 + t as f32 * 0.5;
            let rf = (cw as f32 * 0.45).min(ch as f32 * 0.45).clamp(2.0, 5.0);

            let (go_right, go_down) = match c {
                '\u{256D}' => (true, true),   // ╭
                '\u{256E}' => (false, true),  // ╮
                '\u{256F}' => (false, false), // ╯
                _ => (true, false),           // ╰
            };
            let ax_f = if go_right { cx_f + rf } else { cx_f - rf };
            let ay_f = if go_down { cy_f + rf } else { cy_f - rf };
            let ax_i = (ax_f.round().clamp(x0 as f32, (x0 + cw) as f32)) as usize;
            let ay_i = (ay_f.round().clamp(0.0, ch as f32)) as usize;

            if go_right {
                Self::fill_strip(buf, w, ax_i, x0 + cw, cy0, cy1, fg);
            } else {
                Self::fill_strip(buf, w, x0, ax_i, cy0, cy1, fg);
            }
            if go_down {
                Self::fill_strip(buf, w, cx0, cx1, ay_i, ch, fg);
            } else {
                Self::fill_strip(buf, w, cx0, cx1, 0, ay_i, fg);
            }

            let half_t = t as f32 * 0.5;
            let px_start = if go_right { x0 } else { ax_i };
            let px_end = if go_right { ax_i } else { x0 + cw };
            let py_start = if go_down { 0 } else { ay_i };
            let py_end = if go_down { ay_i } else { ch };
            for py in py_start..py_end {
                for px in px_start..px_end {
                    let dx = (px as f32 + 0.5) - ax_f;
                    let dy = (py as f32 + 0.5) - ay_f;
                    let dist = (dx.hypot(dy) - rf).abs();
                    let cov = (half_t + 0.55 - dist).clamp(0.0, 1.0);
                    let a = (cov * 255.0).round() as u8;
                    if a > 0 {
                        Self::blend_strip_px(buf, w, px, py, fg, a);
                    }
                }
            }
            return true;
        }

        if let Some((up, right, down, left)) = match c {
            '\u{2550}' => Some((false, true, false, true)),
            '\u{2551}' => Some((true, false, true, false)),
            '\u{2554}' => Some((false, true, true, false)),
            '\u{2557}' => Some((false, false, true, true)),
            '\u{255A}' => Some((true, true, false, false)),
            '\u{255D}' => Some((true, false, false, true)),
            '\u{2560}' => Some((true, true, true, false)),
            '\u{2563}' => Some((true, false, true, true)),
            '\u{2566}' => Some((false, true, true, true)),
            '\u{2569}' => Some((true, true, false, true)),
            '\u{256C}' => Some((true, true, true, true)),
            _ => None,
        } {
            let gap = t.max(2);
            let tot = (2 * t + gap).min(cw.max(1)).min(ch.max(1));
            let vx0 = x0 + cw.saturating_sub(tot) / 2;
            let vx1 = (vx0 + t).min(x0 + cw);
            let vx2 = (vx0 + tot).saturating_sub(t).max(vx1).min(x0 + cw);
            let vx3 = (vx2 + t).min(x0 + cw);
            let hy0 = ch.saturating_sub(tot) / 2;
            let hy1 = (hy0 + t).min(ch);
            let hy2 = (hy0 + tot).saturating_sub(t).max(hy1).min(ch);
            let hy3 = (hy2 + t).min(ch);

            if up {
                Self::fill_strip(buf, w, vx0, vx1, 0, if left { hy1 } else { hy3 }, fg);
                Self::fill_strip(buf, w, vx2, vx3, 0, if right { hy1 } else { hy3 }, fg);
            }
            if down {
                Self::fill_strip(buf, w, vx0, vx1, if left { hy2 } else { hy0 }, ch, fg);
                Self::fill_strip(buf, w, vx2, vx3, if right { hy2 } else { hy0 }, ch, fg);
            }
            if left {
                Self::fill_strip(buf, w, x0, if up { vx1 } else { vx3 }, hy0, hy1, fg);
                Self::fill_strip(buf, w, x0, if down { vx1 } else { vx3 }, hy2, hy3, fg);
            }
            if right {
                Self::fill_strip(buf, w, if up { vx2 } else { vx0 }, x0 + cw, hy0, hy1, fg);
                Self::fill_strip(buf, w, if down { vx2 } else { vx0 }, x0 + cw, hy2, hy3, fg);
            }
            return true;
        }

        let arms: Option<(u8, u8, u8, u8)> = match c {
            '\u{2500}' => Some((0, 1, 0, 1)),
            '\u{2501}' => Some((0, 2, 0, 2)),
            '\u{2502}' => Some((1, 0, 1, 0)),
            '\u{2503}' => Some((2, 0, 2, 0)),
            '\u{250C}' => Some((0, 1, 1, 0)),
            '\u{250D}' => Some((0, 2, 1, 0)),
            '\u{250E}' => Some((0, 1, 2, 0)),
            '\u{250F}' => Some((0, 2, 2, 0)),
            '\u{2510}' => Some((0, 0, 1, 1)),
            '\u{2511}' => Some((0, 0, 1, 2)),
            '\u{2512}' => Some((0, 0, 2, 1)),
            '\u{2513}' => Some((0, 0, 2, 2)),
            '\u{2514}' => Some((1, 1, 0, 0)),
            '\u{2515}' => Some((1, 2, 0, 0)),
            '\u{2516}' => Some((2, 1, 0, 0)),
            '\u{2517}' => Some((2, 2, 0, 0)),
            '\u{2518}' => Some((1, 0, 0, 1)),
            '\u{2519}' => Some((1, 0, 0, 2)),
            '\u{251A}' => Some((2, 0, 0, 1)),
            '\u{251B}' => Some((2, 0, 0, 2)),
            '\u{251C}' => Some((1, 1, 1, 0)),
            '\u{251D}' => Some((1, 2, 1, 0)),
            '\u{251E}' => Some((2, 1, 1, 0)),
            '\u{251F}' => Some((1, 1, 2, 0)),
            '\u{2520}' => Some((2, 1, 2, 0)),
            '\u{2521}' => Some((2, 2, 1, 0)),
            '\u{2522}' => Some((1, 2, 2, 0)),
            '\u{2523}' => Some((2, 2, 2, 0)),
            '\u{2524}' => Some((1, 0, 1, 1)),
            '\u{2525}' => Some((1, 0, 1, 2)),
            '\u{2526}' => Some((2, 0, 1, 1)),
            '\u{2527}' => Some((1, 0, 2, 1)),
            '\u{2528}' => Some((2, 0, 2, 1)),
            '\u{2529}' => Some((2, 0, 1, 2)),
            '\u{252A}' => Some((1, 0, 2, 2)),
            '\u{252B}' => Some((2, 0, 2, 2)),
            '\u{252C}' => Some((0, 1, 1, 1)),
            '\u{252D}' => Some((0, 1, 1, 2)),
            '\u{252E}' => Some((0, 2, 1, 1)),
            '\u{252F}' => Some((0, 2, 1, 2)),
            '\u{2530}' => Some((0, 1, 2, 1)),
            '\u{2531}' => Some((0, 1, 2, 2)),
            '\u{2532}' => Some((0, 2, 2, 1)),
            '\u{2533}' => Some((0, 2, 2, 2)),
            '\u{2534}' => Some((1, 1, 0, 1)),
            '\u{2535}' => Some((1, 1, 0, 2)),
            '\u{2536}' => Some((1, 2, 0, 1)),
            '\u{2537}' => Some((1, 2, 0, 2)),
            '\u{2538}' => Some((2, 1, 0, 1)),
            '\u{2539}' => Some((2, 1, 0, 2)),
            '\u{253A}' => Some((2, 2, 0, 1)),
            '\u{253B}' => Some((2, 2, 0, 2)),
            '\u{253C}' => Some((1, 1, 1, 1)),
            '\u{253D}' => Some((1, 1, 1, 2)),
            '\u{253E}' => Some((1, 2, 1, 1)),
            '\u{253F}' => Some((1, 2, 1, 2)),
            '\u{2540}' => Some((2, 1, 1, 1)),
            '\u{2541}' => Some((1, 1, 2, 1)),
            '\u{2542}' => Some((2, 1, 2, 1)),
            '\u{2543}' => Some((2, 1, 1, 2)),
            '\u{2544}' => Some((2, 2, 1, 1)),
            '\u{2545}' => Some((1, 1, 2, 2)),
            '\u{2546}' => Some((1, 2, 2, 1)),
            '\u{2547}' => Some((2, 2, 1, 2)),
            '\u{2548}' => Some((1, 2, 2, 2)),
            '\u{2549}' => Some((2, 1, 2, 2)),
            '\u{254A}' => Some((2, 2, 2, 1)),
            '\u{254B}' => Some((2, 2, 2, 2)),
            '\u{2574}' => Some((0, 0, 0, 1)),
            '\u{2575}' => Some((1, 0, 0, 0)),
            '\u{2576}' => Some((0, 1, 0, 0)),
            '\u{2577}' => Some((0, 0, 1, 0)),
            '\u{2578}' => Some((0, 0, 0, 2)),
            '\u{2579}' => Some((2, 0, 0, 0)),
            '\u{257A}' => Some((0, 2, 0, 0)),
            '\u{257B}' => Some((0, 0, 2, 0)),
            '\u{257C}' => Some((0, 2, 0, 1)),
            '\u{257D}' => Some((1, 0, 2, 0)),
            '\u{257E}' => Some((0, 1, 0, 2)),
            '\u{257F}' => Some((2, 0, 1, 0)),
            _ => None,
        };
        let Some((up, right, down, left)) = arms else {
            return false;
        };

        let max_vw = if up == 2 || down == 2 { ht } else { t };
        let max_hh = if left == 2 || right == 2 { ht } else { t };
        let vx_mid0 = x0 + cw.saturating_sub(max_vw) / 2;
        let vx_mid1 = (vx_mid0 + max_vw).min(x0 + cw);
        let hy_mid0 = ch.saturating_sub(max_hh) / 2;
        let hy_mid1 = (hy_mid0 + max_hh).min(ch);

        let v_span = |weight: u8| -> (usize, usize) {
            let sw = if weight == 2 { ht } else { t };
            let a = x0 + cw.saturating_sub(sw) / 2;
            (a, (a + sw).min(x0 + cw))
        };
        let h_span = |weight: u8| -> (usize, usize) {
            let sh = if weight == 2 { ht } else { t };
            let a = ch.saturating_sub(sh) / 2;
            (a, (a + sh).min(ch))
        };

        if up > 0 {
            let (vx0, vx1) = v_span(up);
            Self::fill_strip(buf, w, vx0, vx1, 0, hy_mid1, fg);
        }
        if down > 0 {
            let (vx0, vx1) = v_span(down);
            Self::fill_strip(buf, w, vx0, vx1, hy_mid0, ch, fg);
        }
        if left > 0 {
            let (hy0, hy1) = h_span(left);
            Self::fill_strip(buf, w, x0, vx_mid1, hy0, hy1, fg);
        }
        if right > 0 {
            let (hy0, hy1) = h_span(right);
            Self::fill_strip(buf, w, vx_mid0, x0 + cw, hy0, hy1, fg);
        }
        true
    }

    fn draw_procedural_glyph(buf: &mut [u8], w: usize, x0: usize, cw: usize, ch: usize, c: char, fg: u32) -> bool {
        if ('\u{2800}'..='\u{28FF}').contains(&c) {
            let bits = (c as u32 - 0x2800) as u8;
            if bits == 0 {
                return true;
            }
            const DOT_BITS: [[u8; 4]; 2] = [
                [0x01, 0x02, 0x04, 0x40],
                [0x08, 0x10, 0x20, 0x80],
            ];
            for (col, col_bits) in DOT_BITS.iter().enumerate() {
                let dx0 = x0 + (col * cw) / 2;
                let dx1_raw = x0 + ((col + 1) * cw) / 2;
                let dx1 = if dx1_raw - dx0 >= 3 { dx1_raw - 1 } else { dx1_raw }.max(dx0 + 1);
                for (row, &bit) in col_bits.iter().enumerate() {
                    if bits & bit != 0 {
                        let dy0 = (row * ch) / 4;
                        let dy1_raw = ((row + 1) * ch) / 4;
                        let dy1 = if dy1_raw - dy0 >= 3 { dy1_raw - 1 } else { dy1_raw }.max(dy0 + 1);
                        Self::fill_strip(buf, w, dx0, dx1, dy0, dy1, fg);
                    }
                }
            }
            return true;
        }

        if ('\u{2580}'..='\u{259F}').contains(&c) {
            let cp = c as u32;
            match cp {
                0x2580 => Self::fill_strip(buf, w, x0, x0 + cw, 0, ch / 2, fg),
                0x2581..=0x2587 => {
                    let k = (cp - 0x2580) as usize;
                    let h = ((ch * k + 4) / 8).max(1).min(ch);
                    Self::fill_strip(buf, w, x0, x0 + cw, ch - h, ch, fg);
                }
                0x2588 => Self::fill_strip(buf, w, x0, x0 + cw, 0, ch, fg),
                0x2589..=0x258F => {
                    let k = (0x2590 - cp) as usize;
                    let xw = ((cw * k + 4) / 8).max(1).min(cw);
                    Self::fill_strip(buf, w, x0, x0 + xw, 0, ch, fg);
                }
                0x2590 => Self::fill_strip(buf, w, x0 + cw / 2, x0 + cw, 0, ch, fg),
                0x2591..=0x2593 => {
                    let alpha = match cp {
                        0x2591 => 64u8,
                        0x2592 => 128u8,
                        _ => 192u8,
                    };
                    for py in 0..ch {
                        for px in x0..(x0 + cw) {
                            Self::blend_strip_px(buf, w, px, py, fg, alpha);
                        }
                    }
                }
                0x2594 => {
                    let yh = ((ch + 4) / 8).max(1).min(ch);
                    Self::fill_strip(buf, w, x0, x0 + cw, 0, yh, fg);
                }
                0x2595 => {
                    let xw = ((cw + 4) / 8).max(1).min(cw);
                    Self::fill_strip(buf, w, x0 + cw - xw, x0 + cw, 0, ch, fg);
                }
                0x2596..=0x259F => {
                    // Bits: 0=UL, 1=UR, 2=LL, 3=LR
                    let mask: u8 = match cp {
                        0x2596 => 0b0100,
                        0x2597 => 0b1000,
                        0x2598 => 0b0001,
                        0x2599 => 0b1101,
                        0x259A => 0b1001,
                        0x259B => 0b0111,
                        0x259C => 0b1011,
                        0x259D => 0b0010,
                        0x259E => 0b0110,
                        _ => 0b1110,
                    };
                    let hx = x0 + cw / 2;
                    let hy = ch / 2;
                    if mask & 1 != 0 { Self::fill_strip(buf, w, x0, hx, 0, hy, fg); }
                    if mask & 2 != 0 { Self::fill_strip(buf, w, hx, x0 + cw, 0, hy, fg); }
                    if mask & 4 != 0 { Self::fill_strip(buf, w, x0, hx, hy, ch, fg); }
                    if mask & 8 != 0 { Self::fill_strip(buf, w, hx, x0 + cw, hy, ch, fg); }
                }
                _ => {}
            }
            return true;
        }

        if ('\u{2500}'..='\u{257F}').contains(&c) {
            return Self::draw_box_drawing(buf, w, x0, cw, ch, c, fg);
        }

        false
    }

    fn put_chunked(conn: &RustConnection, win: Window, gc: Gcontext, depth: u8, w: u16, y_off: i16, h: u16, data: &[u8]) {
        let row_bytes = (w as usize) * 4;
        if row_bytes == 0 || h == 0 {
            return;
        }
        let max_rows = (131_072 / row_bytes).max(1) as u16;
        let mut dy = 0u16;
        while dy < h {
            let ch = (h - dy).min(max_rows);
            let s = (dy as usize) * row_bytes;
            let e = ((dy + ch) as usize) * row_bytes;
            let _ = conn.put_image(ImageFormat::Z_PIXMAP, win, gc, w, ch, 0, y_off + dy as i16, 0, depth, &data[s..e]);
            dy += ch;
        }
    }

    fn render_dirty(
        &mut self,
        conn: &RustConnection,
        win: Window,
        gc: Gcontext,
        depth: u8,
        grid: &mut TermGrid,
        atlas: &mut FontAtlas,
        focused: bool,
        sel: Option<((usize, usize), (usize, usize))>,
        accent: AccentPalette,
        sb_alpha: f32,
        sb_hover: bool,
    ) -> bool {
        if self.win_w <= 0 || self.win_h <= 0 {
            return false;
        }
        let w = self.win_w as usize;
        let ch = atlas.cell_h as usize;
        let cw = atlas.cell_w as usize;
        let mut drew_any = false;

        if grid.full_redraw {
            let _ = conn.change_gc(gc, &ChangeGCAux::new().foreground(accent.bg_deep));
            let _ = conn.poly_fill_rectangle(
                win,
                gc,
                &[Rectangle {
                    x: 0,
                    y: 0,
                    width: self.win_w as u16,
                    height: self.win_h as u16,
                }],
            );
            grid.dirty_rows.fill(true);
            grid.full_redraw = false;
            drew_any = true;
        }

        let needed = w * ch * 4;
        if self.row_buf.len() != needed {
            self.row_buf.resize(needed, 0);
        }

        let norm_sel = sel.map(|(a, b)| if a <= b { (a, b) } else { (b, a) });
        let sb_len = grid.total_scrollback_len();
        let total_lines = sb_len + grid.rows;
        let sb_thumb = if !grid.using_alt && sb_len > 0 && grid.scroll_offset > 0 {
            let track_h = grid.rows * ch;
            let thumb_h = ((grid.rows * track_h) / total_lines).max(16).min(track_h);
            let max_off = sb_len.max(1);
            let frac = (max_off - grid.scroll_offset.min(max_off)) as f32 / max_off as f32;
            let thumb_y = ((track_h - thumb_h) as f32 * frac) as usize;
            Some((thumb_y, thumb_y + thumb_h))
        } else {
            None
        };

        for r in 0..grid.rows {
            if !grid.dirty_rows[r] {
                continue;
            }
            grid.dirty_rows[r] = false;
            Self::fill_strip(&mut self.row_buf, w, 0, w, 0, ch, accent.bg_deep);

            let Some(row_cells) = grid.visible_row(r) else {
                continue;
            };

            for (c, cell) in row_cells.iter().enumerate() {
                let x0 = PAD_X as usize + c * cw;
                if x0 + cw > w {
                    break;
                }
                let is_sel = norm_sel.map_or(false, |((r0, c0), (r1, c1))| {
                    (r > r0 && r < r1)
                        || (r == r0 && r == r1 && c >= c0 && c <= c1)
                        || (r == r0 && r < r1 && c >= c0)
                        || (r == r1 && r > r0 && c <= c1)
                });
                let is_cursor = grid.cursor_visible && grid.scroll_offset == 0 && r == grid.cur_row && c == grid.cur_col;

                let (mut fg, mut bg) = if cell.flags & FLAG_INVERSE != 0 {
                    (cell.bg, cell.fg)
                } else {
                    (cell.fg, cell.bg)
                };
                if fg == DEFAULT_FG {
                    fg = accent.text_primary;
                } else if fg == DEFAULT_BG {
                    fg = accent.bg_deep;
                }
                if bg == DEFAULT_BG {
                    bg = accent.bg_deep;
                } else if bg == DEFAULT_FG {
                    bg = accent.text_primary;
                }
                if cell.flags & FLAG_DIM != 0 {
                    fg = dim_color(fg);
                }
                if is_sel {
                    bg = accent.soft_bg;
                }
                if is_cursor && focused {
                    bg = accent.primary;
                    fg = accent.on_primary;
                }

                if bg != accent.bg_deep {
                    Self::fill_strip(&mut self.row_buf, w, x0, x0 + cw, 0, ch, bg);
                }

                if cell.ch != ' ' && cell.ch != '\0' {
                    if !Self::draw_procedural_glyph(&mut self.row_buf, w, x0, cw, ch, cell.ch, fg) {
                        let is_bold = cell.flags & FLAG_BOLD != 0;
                        let baseline = atlas.baseline;
                        let (metrics, bitmap) = {
                            let entry = atlas.get(cell.ch, is_bold);
                            (entry.0, &entry.1)
                        };
                        let gx = (x0 as i32) + metrics.xmin;
                        let gy = baseline - metrics.height as i32 - metrics.ymin;
                        for gr in 0..metrics.height {
                            let py = gy + gr as i32;
                            if py < 0 || py >= ch as i32 {
                                continue;
                            }
                            for gc_x in 0..metrics.width {
                                let px = gx + gc_x as i32;
                                if px < 0 || px >= w as i32 {
                                    continue;
                                }
                                let a = bitmap[gr * metrics.width + gc_x];
                                if a > 0 {
                                    Self::blend_strip_px(&mut self.row_buf, w, px as usize, py as usize, fg, a);
                                }
                            }
                        }
                    }
                }

                if cell.flags & FLAG_UNDERLINE != 0 {
                    let uy = (atlas.baseline + 2).clamp(0, ch as i32 - 1) as usize;
                    Self::fill_strip(&mut self.row_buf, w, x0, x0 + cw, uy, uy + 1, fg);
                }

                if is_cursor && !focused {
                    // Crisp hollow cursor box when unfocused
                    Self::fill_strip(&mut self.row_buf, w, x0, x0 + cw, 0, 1, accent.primary);
                    Self::fill_strip(&mut self.row_buf, w, x0, x0 + cw, ch - 1, ch, accent.primary);
                    Self::fill_strip(&mut self.row_buf, w, x0, x0 + 1, 0, ch, accent.primary);
                    Self::fill_strip(&mut self.row_buf, w, x0 + cw - 1, x0 + cw, 0, ch, accent.primary);
                }
            }

            if let Some((ty0, ty1)) = sb_thumb {
                let sb_pct = (sb_alpha.clamp(0.0, 1.0) * if sb_hover { 80.0 } else { 52.0 }).round() as u32;
                if sb_pct > 1 {
                    let row_top = r * ch;
                    let row_bot = row_top + ch;
                    let ov0 = ty0.max(row_top);
                    let ov1 = ty1.min(row_bot);
                    if ov0 < ov1 && w > SCROLLBAR_W as usize + 4 {
                        let sx0 = w - SCROLLBAR_W as usize - 3;
                        let thumb_base = if sb_hover { accent.text_secondary } else { accent.text_muted };
                        let thumb_col = state_layer(accent.bg_deep, thumb_base, sb_pct);
                        for py in ov0..ov1 {
                            // Subtle rounded pill caps at top & bottom of thumb
                            let inset = if py == ty0 || py + 1 == ty1 { 1 } else { 0 };
                            let ly = py - row_top;
                            Self::fill_strip(
                                &mut self.row_buf,
                                w,
                                sx0 + inset,
                                sx0 + SCROLLBAR_W as usize - inset,
                                ly,
                                ly + 1,
                                thumb_col,
                            );
                        }
                    }
                }
            }

            let y_off = (PAD_Y + (r as i32) * atlas.cell_h) as i16;
            Self::put_chunked(conn, win, gc, depth, self.win_w as u16, y_off, atlas.cell_h as u16, &self.row_buf);
            drew_any = true;
        }
        drew_any
    }
}

#[inline]
fn dim_color(col: u32) -> u32 {
    let r = (((col >> 16) & 0xFF) * 65 / 100) as u32;
    let g = (((col >> 8) & 0xFF) * 65 / 100) as u32;
    let b = ((col & 0xFF) * 65 / 100) as u32;
    (r << 16) | (g << 8) | b
}

fn calc_dims(win_w: i32, win_h: i32, atlas: &FontAtlas) -> (usize, usize) {
    let cols = ((win_w - PAD_X * 2 - 8).max(atlas.cell_w * 2) / atlas.cell_w) as usize;
    let rows = ((win_h - PAD_Y * 2).max(atlas.cell_h * 2) / atlas.cell_h) as usize;
    (cols.max(2), rows.max(2))
}

fn encode_key(sym: u32, state: u16, app_cursor: bool) -> Vec<u8> {
    let ctrl = state & u16::from(KeyButMask::CONTROL) != 0;
    let alt = state & u16::from(KeyButMask::MOD1) != 0;
    let shift = state & u16::from(KeyButMask::SHIFT) != 0;
    let mod_code = 1 + (shift as u8) + (alt as u8) * 2 + (ctrl as u8) * 4;

    if let Some((prefix, final_ch)) = match sym {
        0xFF51 => Some(('O', 'D')), // Left
        0xFF52 => Some(('O', 'A')), // Up
        0xFF53 => Some(('O', 'C')), // Right
        0xFF54 => Some(('O', 'B')), // Down
        0xFF50 => Some(('[', 'H')), // Home
        0xFF57 => Some(('[', 'F')), // End
        _ => None,
    } {
        if mod_code > 1 {
            return format!("\x1b[1;{}{}", mod_code, final_ch).into_bytes();
        }
        let lead = if app_cursor && prefix == 'O' { 'O' } else { '[' };
        return format!("\x1b{}{}", lead, final_ch).into_bytes();
    }

    if let Some(tilde_num) = match sym {
        0xFF63 => Some(2),  // Insert
        0xFFFF => Some(3),  // Delete
        0xFF55 => Some(5),  // PageUp
        0xFF56 => Some(6),  // PageDown
        _ => None,
    } {
        if mod_code > 1 {
            return format!("\x1b[{};{}~", tilde_num, mod_code).into_bytes();
        }
        return format!("\x1b[{}~", tilde_num).into_bytes();
    }

    let mut out = Vec::new();
    match sym {
        0xFF0D | 0xFF8D => out.push(b'\r'),
        0xFF08 => out.push(0x7F),
        0xFF09 => out.push(b'\t'),
        0xFE20 => out.extend_from_slice(b"\x1b[Z"), // ISO_Left_Tab
        0xFF1B => out.push(0x1B),
        0xFFBE => out.extend_from_slice(b"\x1bOP"),   // F1
        0xFFBF => out.extend_from_slice(b"\x1bOQ"),   // F2
        0xFFC0 => out.extend_from_slice(b"\x1bOR"),   // F3
        0xFFC1 => out.extend_from_slice(b"\x1bOS"),   // F4
        0xFFC2 => out.extend_from_slice(b"\x1b[15~"), // F5
        0xFFC3 => out.extend_from_slice(b"\x1b[17~"), // F6
        0xFFC4 => out.extend_from_slice(b"\x1b[18~"), // F7
        0xFFC5 => out.extend_from_slice(b"\x1b[19~"), // F8
        0xFFC6 => out.extend_from_slice(b"\x1b[20~"), // F9
        0xFFC7 => out.extend_from_slice(b"\x1b[21~"), // F10
        0xFFC8 => out.extend_from_slice(b"\x1b[23~"), // F11
        0xFFC9 => out.extend_from_slice(b"\x1b[24~"), // F12
        _ => {
            if ctrl {
                let lower = if (0x41..=0x5A).contains(&sym) {
                    sym + 32
                } else {
                    sym
                };
                match lower {
                    0x60..=0x7A => out.push((lower - 0x60) as u8), // Ctrl+@, Ctrl+A..Z
                    0x20 => out.push(0x00),                        // Ctrl+Space
                    0x5B | 0x33 => out.push(0x1B),                 // Ctrl+[
                    0x5C | 0x34 => out.push(0x1C),                 // Ctrl+\
                    0x5D | 0x35 => out.push(0x1D),                 // Ctrl+]
                    0x5E | 0x36 => out.push(0x1E),                 // Ctrl+^
                    0x5F | 0x37 => out.push(0x1F),                 // Ctrl+_
                    _ => {}
                }
            } else if let Some(ch) = keysym_to_char(sym, shift) {
                let mut buf = [0u8; 4];
                let s = ch.encode_utf8(&mut buf);
                out.extend_from_slice(s.as_bytes());
            }
        }
    }

    if alt && !out.is_empty() && sym != 0xFF1B {
        let mut prefixed = Vec::with_capacity(out.len() + 1);
        prefixed.push(0x1B);
        prefixed.extend_from_slice(&out);
        return prefixed;
    }
    out
}

fn keysym_to_char(sym: u32, _shift: bool) -> Option<char> {
    if (0x0020..=0x00FF).contains(&sym) {
        char::from_u32(sym)
    } else if (0x0100_0100..=0x0110_FFFF).contains(&sym) {
        char::from_u32(sym - 0x0100_0000)
    } else {
        None
    }
}

fn set_window_title(conn: &RustConnection, win: Window, net_wm_name: Atom, utf8: Atom, title: &str) {
    let _ = conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes());
    let _ = conn.change_property8(PropMode::REPLACE, win, net_wm_name, utf8, title.as_bytes());
}

fn encode_mouse(btn_code: u8, col: usize, row: usize, press: bool, sgr: bool) -> Vec<u8> {
    if sgr {
        format!(
            "\x1b[<{};{};{}{}",
            btn_code,
            col + 1,
            row + 1,
            if press { 'M' } else { 'm' }
        )
        .into_bytes()
    } else {
        let cb = if press { btn_code } else { 3 };
        let x = col.min(222) as u8;
        let y = row.min(222) as u8;
        vec![0x1B, b'[', b'M', 32u8.saturating_add(cb), 33 + x, 33 + y]
    }
}

fn wait_fds(x11_fd: i32, pty: &Pty, timeout_ms: i32) -> bool {
    let mut fds = [
        libc::pollfd { fd: x11_fd, events: libc::POLLIN, revents: 0 },
        pty.poll_fd(),
    ];
    let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout_ms) };
    if rc < 0 {
        return std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted;
    }
    fds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) == 0
        && fds[1].revents & libc::POLLNVAL == 0
}

fn load_term_accent(conn: &RustConnection, root: Window) -> AccentPalette {
    // Keep terminal intentionally on ColorScheme::Dark for ANSI 16/256 readability
    // while tracking X11 / saved accent seeds.
    if let Some(seed) = read_x11_theme_seed(conn, root) {
        return AccentPalette::from_seed_with_scheme(seed, "Auto", ColorScheme::Dark);
    }
    let idx = load_saved_accent();
    if idx == 0 {
        if let Some(seed) = load_saved_theme_seed() {
            return AccentPalette::from_seed_with_scheme(seed, "Auto", ColorScheme::Dark);
        }
    }
    AccentPalette::adwaita(ColorScheme::Dark, idx)
}

fn pixel_to_cell(px: i16, py: i16, atlas: &FontAtlas, grid: &TermGrid) -> (usize, usize) {
    let c = ((px as i32 - PAD_X).max(0) / atlas.cell_w) as usize;
    let r = ((py as i32 - PAD_Y).max(0) / atlas.cell_h) as usize;
    (r.min(grid.rows - 1), c.min(grid.cols - 1))
}

fn main() {
    let raw_args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut custom_title: Option<String> = None;
    let mut exec_args = None;
    let mut i = 0;
    while i < raw_args.len() {
        match raw_args[i].to_str() {
            Some("-e" | "--") => {
                if i + 1 < raw_args.len() {
                    exec_args = Some(&raw_args[i + 1..]);
                } else if raw_args[i] == "-e" {
                    eprintln!("rustx-terminal: -e requires a command");
                    std::process::exit(2);
                }
                break;
            }
            Some("-T" | "--title") => {
                if i + 1 < raw_args.len() {
                    custom_title = Some(raw_args[i + 1].to_string_lossy().into_owned());
                    i += 2;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }

    let (conn, screen_num) = match x11rb::connect(None) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("rustx-terminal: failed to connect to X11: {}", e);
            std::process::exit(1);
        }
    };
    let screen = conn.setup().roots[screen_num].clone();
    let depth = screen.root_depth;
    let x11_fd = conn.stream().as_raw_fd();

    let mut ui_scale = read_ui_scale(&conn, screen.root);
    let mut accent = load_term_accent(&conn, screen.root);
    let _ = conn.change_window_attributes(
        screen.root,
        &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    );

    let init_w: i32 = ((900.0 * ui_scale).round() as i32)
        .min((screen.width_in_pixels as i32) - 48)
        .max(320);
    let init_h: i32 = ((560.0 * ui_scale).round() as i32)
        .min((screen.height_in_pixels as i32) - 120)
        .max(200);
    let mut atlas = FontAtlas::new(14.5 * ui_scale);
    let (init_cols, init_rows) = calc_dims(init_w, init_h, &atlas);

    let mut pty = match Pty::spawn(init_cols as u16, init_rows as u16, exec_args) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("rustx-terminal: PTY spawn failed: {}", e);
            std::process::exit(1);
        }
    };

    let intern = |name: &[u8]| -> Atom {
        conn.intern_atom(false, name)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.atom)
            .unwrap_or(0)
    };
    let wm_protocols = intern(b"WM_PROTOCOLS");
    let wm_delete_window = intern(b"WM_DELETE_WINDOW");
    let net_wm_name = intern(b"_NET_WM_NAME");
    let utf8_string = intern(b"UTF8_STRING");
    let clipboard_atom = intern(b"CLIPBOARD");
    let targets_atom = intern(b"TARGETS");
    let rx_sel_prop = intern(b"RUSTX_TERM_CLIP");

    let _ = conn.xfixes_query_version(4, 0);
    let cursor_font = conn.generate_id().unwrap();
    let _ = conn.open_font(cursor_font, b"cursor");
    let ibeam_cur = conn.generate_id().unwrap();
    let _ = conn.create_glyph_cursor(ibeam_cur, cursor_font, cursor_font, 152, 153, 65535, 65535, 65535, 0, 0, 0);
    let _ = conn.xfixes_set_cursor_name(ibeam_cur, b"text");

    let win = conn.generate_id().unwrap();
    let _ = conn.create_window(
        depth,
        win,
        screen.root,
        0,
        0,
        init_w as u16,
        init_h as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(accent.bg_deep)
            .bit_gravity(Gravity::NORTH_WEST)
            .cursor(ibeam_cur)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::KEY_PRESS
                    | EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::POINTER_MOTION
                    | EventMask::STRUCTURE_NOTIFY
                    | EventMask::FOCUS_CHANGE,
            ),
    );

    let title_str = custom_title.clone().unwrap_or_else(|| "RustX Terminal".to_string());
    set_window_title(&conn, win, net_wm_name, utf8_string, &title_str);
    let _ = conn.change_property8(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_CLASS,
        AtomEnum::STRING,
        b"rustx-terminal\0RustX-Terminal\0",
    );
    let _ = conn.change_property32(PropMode::REPLACE, win, wm_protocols, AtomEnum::ATOM, &[wm_delete_window]);
    let _ = conn.map_window(win);

    let gc = conn.generate_id().unwrap();
    let _ = conn.create_gc(gc, win, &CreateGCAux::new());
    let _ = conn.flush();

    let mut keymap = KeymapCache::load(&conn);
    let mut grid = TermGrid::new(init_cols, init_rows);
    grid.title = title_str;
    let mut parser = Parser::new();
    let mut renderer = TermRenderer::new(init_w, init_h);

    let mut focused = true;
    let mut clipboard_text = String::new();
    let mut sel_active = false;
    let mut sel_start: Option<(usize, usize)> = None;
    let mut sel_end: Option<(usize, usize)> = None;
    let mut mouse_btn_down: Option<u8> = None;
    let mut last_mouse_cell: Option<(usize, usize)> = None;
    let mut last_click_time: Option<Instant> = None;
    let mut last_click_pos: (usize, usize) = (0, 0);
    let mut sync_start: Option<Instant> = None;
    let mut term_menu: Option<TermMenu> = None;
    let mut menu_dirty = false;
    let mut close_dialog: Option<CloseConfirmDialog> = None;
    let mut dialog_dirty = false;
    let mut paste_selection = None;
    let mut pty_buf = [0u8; 65536];
    let mut carry_over: Option<Event> = None;
    let mut expose_bg_rects: Vec<Rectangle> = Vec::new();
    let mut springs = SpringPool::with_reduced_motion(load_reduced_motion());
    springs.snap(S_MENU, 0.0);
    springs.snap(S_DIALOG, 0.0);
    springs.snap(S_SCROLLBAR, 0.0);
    springs.snap(S_FLASH, 0.0);
    let mut sb_hide_at: Option<Instant> = None;
    let mut sb_hover = false;
    let mut prev_flash_active = false;
    let mut prev_sb_t = 0.0f32;

    loop {
        // 1. Drain X11 events
        let mut x11_broken = false;
        let mut should_exit = false;
        for _ in 0..256 {
            let ev = if let Some(c) = carry_over.take() {
                Some(c)
            } else {
                match conn.poll_for_event() {
                    Ok(v) => v,
                    Err(_) => {
                        x11_broken = true;
                        break;
                    }
                }
            };
            let Some(event) = ev else { break };
            match event {
                Event::Expose(e) => {
                    let ch = atlas.cell_h.max(1);
                    let ey0 = e.y as i32;
                    let ey1 = ey0 + e.height as i32;
                    let grid_top = PAD_Y;
                    let grid_bot = PAD_Y + (grid.rows as i32) * ch;
                    if ey0 < grid_top && e.width > 0 {
                        let th = (grid_top - ey0).min(e.height as i32).max(0) as u16;
                        if th > 0 {
                            expose_bg_rects.push(Rectangle {
                                x: e.x as i16,
                                y: e.y as i16,
                                width: e.width,
                                height: th,
                            });
                        }
                    }
                    if ey1 > grid_bot && e.width > 0 {
                        let by = ey0.max(grid_bot);
                        let bh = (ey1 - by).max(0) as u16;
                        if bh > 0 {
                            expose_bg_rects.push(Rectangle {
                                x: e.x as i16,
                                y: by as i16,
                                width: e.width,
                                height: bh,
                            });
                        }
                    }
                    if ey1 > grid_top && ey0 < grid_bot && grid.rows > 0 {
                        let r0 = ((ey0 - grid_top).max(0) / ch) as usize;
                        let r1 = (((ey1 - 1 - grid_top).max(0)) / ch) as usize;
                        for r in r0..=r1.min(grid.rows - 1) {
                            grid.dirty_rows[r] = true;
                        }
                    }
                    if let Some(ref menu) = term_menu {
                        let ex0 = e.x as i32;
                        let ex1 = ex0 + e.width as i32;
                        if ex1 > menu.x && ex0 < menu.x + menu.w && ey1 > menu.y && ey0 < menu.y + menu.h {
                            menu_dirty = true;
                        }
                    }
                    if let Some(ref dlg) = close_dialog {
                        let ex0 = e.x as i32;
                        let ex1 = ex0 + e.width as i32;
                        if ex1 > dlg.x && ex0 < dlg.x + dlg.w && ey1 > dlg.y && ey0 < dlg.y + dlg.h {
                            dialog_dirty = true;
                        }
                    }
                }
                Event::ConfigureNotify(e) => {
                    let nw = e.width as i32;
                    let nh = e.height as i32;
                    if nw != renderer.win_w || nh != renderer.win_h {
                        renderer.win_w = nw;
                        renderer.win_h = nh;
                        let (nc, nr) = calc_dims(nw, nh, &atlas);
                        if nc != grid.cols || nr != grid.rows {
                            grid.resize(nc, nr);
                            pty.resize(nc as u16, nr as u16);
                            sel_start = None;
                            sel_end = None;
                        } else {
                            grid.mark_all_dirty();
                        }
                        if let Some(ref mut dlg) = close_dialog {
                            dlg.recenter(nw, nh, ui_scale);
                            dialog_dirty = true;
                        }
                    }
                }
                Event::FocusIn(_) => {
                    focused = true;
                    grid.dirty_rows[grid.cur_row] = true;
                }
                Event::FocusOut(_) => {
                    focused = false;
                    grid.dirty_rows[grid.cur_row] = true;
                }
                Event::MappingNotify(_) => {
                    keymap = KeymapCache::load(&conn);
                }
                Event::ClientMessage(e) => {
                    if e.type_ == wm_protocols && e.data.as_data32()[0] == wm_delete_window {
                        if close_dialog.is_none() {
                            if let Some(proc_name) = pty.active_child_process() {
                                term_menu = None;
                                menu_dirty = false;
                                close_dialog = Some(CloseConfirmDialog::open(
                                    proc_name,
                                    renderer.win_w,
                                    renderer.win_h,
                                    ui_scale,
                                ));
                                springs.snap(S_DIALOG, 0.0);
                                springs.set_target(S_DIALOG, 1.0, SNAPPY);
                                dialog_dirty = true;
                            } else {
                                should_exit = true;
                                break;
                            }
                        }
                    }
                }
                Event::PropertyNotify(e)
                    if e.window == screen.root && e.atom == AtomEnum::RESOURCE_MANAGER.into() =>
                {
                    let new_scale = read_ui_scale(&conn, screen.root);
                    if (new_scale - ui_scale).abs() > 0.01 {
                        ui_scale = new_scale;
                        atlas.set_size(14.5 * ui_scale);
                        let (nc, nr) = calc_dims(renderer.win_w, renderer.win_h, &atlas);
                        grid.resize(nc, nr);
                        pty.resize(nc as u16, nr as u16);
                        grid.mark_all_dirty();
                    }
                    let new_accent = load_term_accent(&conn, screen.root);
                    if new_accent != accent {
                        accent = new_accent;
                        let _ = conn.change_window_attributes(
                            win,
                            &ChangeWindowAttributesAux::new().background_pixel(accent.bg_deep),
                        );
                        grid.mark_all_dirty();
                        menu_dirty = true;
                        dialog_dirty = true;
                    }
                    springs.set_reduced_motion(load_reduced_motion());
                }
                Event::DestroyNotify(e) if e.window == win => {
                    should_exit = true;
                    break;
                }
                Event::SelectionRequest(e) if e.owner == win
                    && (e.selection == clipboard_atom || e.selection == AtomEnum::PRIMARY.into()) => {
                    let property = if e.property == x11rb::NONE { e.target } else { e.property };
                    let mut prop = x11rb::NONE;
                    if e.target == targets_atom {
                        let targets = [targets_atom, utf8_string, AtomEnum::STRING.into()];
                        if conn.change_property32(PropMode::REPLACE, e.requestor, property, AtomEnum::ATOM, &targets).is_ok() {
                            prop = property;
                        }
                    } else if e.target == utf8_string || e.target == AtomEnum::STRING.into() {
                        if conn.change_property8(
                            PropMode::REPLACE,
                            e.requestor,
                            property,
                            e.target,
                            clipboard_text.as_bytes(),
                        ).is_ok() {
                            prop = property;
                        }
                    }
                    let ev = SelectionNotifyEvent {
                        response_type: SELECTION_NOTIFY_EVENT,
                        sequence: 0,
                        time: e.time,
                        requestor: e.requestor,
                        selection: e.selection,
                        target: e.target,
                        property: prop,
                    };
                    let _ = conn.send_event(false, e.requestor, EventMask::NO_EVENT, ev);
                }
                Event::SelectionNotify(e) if e.requestor == win && e.target == utf8_string
                    && paste_selection == Some(e.selection) => {
                    paste_selection = None;
                    if e.property == rx_sel_prop {
                        if let Ok(c) = conn.get_property(true, win, rx_sel_prop, utf8_string, 0, 1024 * 64) {
                            if let Ok(rep) = c.reply() {
                                if rep.type_ == utf8_string && rep.format == 8 && rep.bytes_after == 0 && !rep.value.is_empty() {
                                    if let Ok(text) = std::str::from_utf8(&rep.value) {
                                        if grid.scroll_offset != 0 {
                                            grid.scroll_offset = 0;
                                            grid.mark_all_dirty();
                                        }
                                        pty.queue(&paste_input(text, grid.bracketed_paste));
                                    }
                                } else {
                                    let _ = conn.delete_property(win, rx_sel_prop);
                                }
                            }
                        }
                    } else if e.property == x11rb::NONE && e.selection == clipboard_atom {
                        paste_selection = Some(AtomEnum::PRIMARY.into());
                        let _ = conn.convert_selection(win, AtomEnum::PRIMARY.into(), utf8_string, rx_sel_prop, e.time);
                    }
                }
                Event::ButtonPress(e) => {
                    if let Some(dlg) = close_dialog.as_ref() {
                        if e.detail == 1 {
                            match dlg.hit(e.event_x as i32, e.event_y as i32) {
                                Some(0) => {
                                    close_dialog = None;
                                    dialog_dirty = false;
                                    springs.snap(S_DIALOG, 0.0);
                                    grid.mark_all_dirty();
                                }
                                Some(1) => {
                                    should_exit = true;
                                    break;
                                }
                                _ => {}
                            }
                        }
                        continue;
                    }
                    let state = u16::from(e.state);
                    let shift = (state & u16::from(KeyButMask::SHIFT)) != 0;

                    if let Some(menu) = term_menu.as_ref() {
                        if e.detail == 1 {
                            if let Some(idx) = menu.hit(e.event_x as i32, e.event_y as i32) {
                                let act = TERM_MENU_ITEMS[idx].1;
                                term_menu = None;
                                menu_dirty = false;
                                match act {
                                    TermMenuAction::Copy => {
                                        if let (Some(a), Some(b)) = (sel_start, sel_end) {
                                            if a != b {
                                                clipboard_text = grid.extract_selection(a, b);
                                                let _ = conn.set_selection_owner(win, clipboard_atom, e.time);
                                                let _ = conn.set_selection_owner(win, AtomEnum::PRIMARY.into(), e.time);
                                            }
                                        }
                                    }
                                    TermMenuAction::Paste => {
                                        paste_selection = Some(clipboard_atom);
                                        let _ = conn.convert_selection(win, clipboard_atom, utf8_string, rx_sel_prop, e.time);
                                    }
                                    TermMenuAction::ZoomIn => {
                                        atlas.set_size(atlas.px + 1.5);
                                        let (nc, nr) = calc_dims(renderer.win_w, renderer.win_h, &atlas);
                                        grid.resize(nc, nr);
                                        pty.resize(nc as u16, nr as u16);
                                        springs.snap(S_FLASH, 1.0);
                                        springs.set_target(S_FLASH, 0.0, PRESS);
                                    }
                                    TermMenuAction::ZoomOut => {
                                        atlas.set_size(atlas.px - 1.5);
                                        let (nc, nr) = calc_dims(renderer.win_w, renderer.win_h, &atlas);
                                        grid.resize(nc, nr);
                                        pty.resize(nc as u16, nr as u16);
                                        springs.snap(S_FLASH, 1.0);
                                        springs.set_target(S_FLASH, 0.0, PRESS);
                                    }
                                    TermMenuAction::ResetZoom => {
                                        atlas.set_size(14.5 * ui_scale);
                                        let (nc, nr) = calc_dims(renderer.win_w, renderer.win_h, &atlas);
                                        grid.resize(nc, nr);
                                        pty.resize(nc as u16, nr as u16);
                                        springs.snap(S_FLASH, 1.0);
                                        springs.set_target(S_FLASH, 0.0, PRESS);
                                    }
                                    TermMenuAction::Clear => {
                                        grid.clear_scrollback();
                                        grid.scroll_offset = 0;
                                        pty.queue(b"\x0c");
                                    }
                                }
                                grid.mark_all_dirty();
                                continue;
                            }
                        }
                        term_menu = None;
                        menu_dirty = false;
                        springs.snap(S_MENU, 0.0);
                        grid.mark_all_dirty();
                        if e.detail == 1 {
                            continue;
                        }
                    }

                    let pos = pixel_to_cell(e.event_x, e.event_y, &atlas, &grid);

                    if grid.mouse_mode != 0 && !shift {
                        if let Some(mut cb) = match e.detail {
                            1 => Some(0u8),
                            2 => Some(1u8),
                            3 => Some(2u8),
                            4 => Some(64u8),
                            5 => Some(65u8),
                            _ => None,
                        } {
                            if (state & u16::from(KeyButMask::MOD1)) != 0 {
                                cb |= 8;
                            }
                            if (state & u16::from(KeyButMask::CONTROL)) != 0 {
                                cb |= 16;
                            }
                            let seq = encode_mouse(cb, pos.1, pos.0, true, grid.mouse_sgr);
                            if !seq.is_empty() {
                                pty.queue(&seq);
                            }
                            if e.detail <= 3 {
                                mouse_btn_down = Some(cb & 3);
                                last_mouse_cell = Some(pos);
                            }
                        }
                    } else if e.detail == 1 {
                        if last_click_time.is_some_and(|t| t.elapsed() < Duration::from_millis(350))
                            && last_click_pos == pos
                        {
                            if let Some((a, b)) = grid.word_bounds_at(pos.0, pos.1) {
                                sel_start = Some(a);
                                sel_end = Some(b);
                                sel_active = false;
                                clipboard_text = grid.extract_selection(a, b);
                                let _ = conn.set_selection_owner(win, clipboard_atom, e.time);
                                let _ = conn.set_selection_owner(win, AtomEnum::PRIMARY.into(), e.time);
                                grid.mark_all_dirty();
                            }
                            last_click_time = None;
                        } else {
                            sel_active = true;
                            sel_start = Some(pos);
                            sel_end = Some(pos);
                            last_click_time = Some(Instant::now());
                            last_click_pos = pos;
                            grid.mark_all_dirty();
                        }
                    } else if e.detail == 2 {
                        paste_selection = Some(clipboard_atom);
                        let _ = conn.convert_selection(win, clipboard_atom, utf8_string, rx_sel_prop, e.time);
                    } else if e.detail == 3 {
                        term_menu = Some(TermMenu::open(
                            e.event_x as i32,
                            e.event_y as i32,
                            renderer.win_w,
                            renderer.win_h,
                            ui_scale,
                        ));
                        springs.snap(S_MENU, 0.0);
                        springs.set_target(S_MENU, 1.0, SNAPPY);
                        menu_dirty = true;
                    } else if e.detail == 4 {
                        if grid.using_alt {
                            pty.queue(b"\x1b[A\x1b[A\x1b[A");
                        } else {
                            let max_off = grid.total_scrollback_len();
                            let next = (grid.scroll_offset + 3).min(max_off);
                            if next != grid.scroll_offset {
                                grid.scroll_offset = next;
                                grid.mark_all_dirty();
                                springs.set_target(S_SCROLLBAR, 1.0, SNAPPY);
                                sb_hide_at = Some(Instant::now() + Duration::from_millis(1200));
                            }
                        }
                    } else if e.detail == 5 {
                        if grid.using_alt {
                            pty.queue(b"\x1b[B\x1b[B\x1b[B");
                        } else if grid.scroll_offset > 0 {
                            grid.scroll_offset = grid.scroll_offset.saturating_sub(3);
                            grid.mark_all_dirty();
                            springs.set_target(S_SCROLLBAR, 1.0, SNAPPY);
                            sb_hide_at = Some(Instant::now() + Duration::from_millis(1200));
                        }
                    }
                }
                Event::MotionNotify(e) => {
                    let near_sb = e.event_x as i32 >= renderer.win_w - 18 && grid.scroll_offset > 0 && !grid.using_alt;
                    if near_sb {
                        if !sb_hover {
                            sb_hover = true;
                            grid.mark_all_dirty();
                        }
                        springs.set_target(S_SCROLLBAR, 1.0, SNAPPY);
                        sb_hide_at = Some(Instant::now() + Duration::from_millis(1200));
                    } else if sb_hover {
                        sb_hover = false;
                        grid.mark_all_dirty();
                    }
                    if let Some(dlg) = close_dialog.as_mut() {
                        let new_hov = dlg.hit(e.event_x as i32, e.event_y as i32);
                        if new_hov != dlg.hover {
                            dlg.hover = new_hov;
                            dialog_dirty = true;
                        }
                    } else if let Some(menu) = term_menu.as_mut() {
                        let new_hov = menu.hit(e.event_x as i32, e.event_y as i32);
                        if new_hov != menu.hover {
                            menu.hover = new_hov;
                            menu_dirty = true;
                        }
                    } else if sel_active {
                        let pos = pixel_to_cell(e.event_x, e.event_y, &atlas, &grid);
                        if sel_end != Some(pos) {
                            sel_end = Some(pos);
                            grid.mark_all_dirty();
                        }
                    } else if grid.mouse_mode == 1003
                        || (grid.mouse_mode == 1002 && mouse_btn_down.is_some())
                    {
                        let pos = pixel_to_cell(e.event_x, e.event_y, &atlas, &grid);
                        if last_mouse_cell != Some(pos) {
                            last_mouse_cell = Some(pos);
                            let base = mouse_btn_down.unwrap_or(3);
                            let seq = encode_mouse(base + 32, pos.1, pos.0, true, grid.mouse_sgr);
                            if !seq.is_empty() {
                                pty.queue(&seq);
                            }
                        }
                    }
                }
                Event::ButtonRelease(e) => {
                    if e.detail <= 3 && mouse_btn_down.is_some() && grid.mouse_mode != 0 {
                        let pos = pixel_to_cell(e.event_x, e.event_y, &atlas, &grid);
                        let btn = mouse_btn_down.take().unwrap();
                        last_mouse_cell = None;
                        let seq = encode_mouse(btn, pos.1, pos.0, false, grid.mouse_sgr);
                        if !seq.is_empty() {
                            pty.queue(&seq);
                        }
                    } else if e.detail == 1 && sel_active {
                        sel_active = false;
                        if let (Some(a), Some(b)) = (sel_start, sel_end) {
                            if a != b {
                                clipboard_text = grid.extract_selection(a, b);
                                let _ = conn.set_selection_owner(win, clipboard_atom, e.time);
                                let _ = conn.set_selection_owner(win, AtomEnum::PRIMARY.into(), e.time);
                            } else {
                                sel_start = None;
                                sel_end = None;
                                grid.mark_all_dirty();
                            }
                        }
                    }
                }
                Event::KeyPress(e) => {
                    let state = u16::from(e.state);
                    let shift = (state & u16::from(KeyButMask::SHIFT)) != 0;
                    let sym = keymap.lookup(e.detail, shift);

                    if close_dialog.is_some() {
                        if sym == 0xFF1B {
                            close_dialog = None;
                            dialog_dirty = false;
                            springs.snap(S_DIALOG, 0.0);
                            grid.mark_all_dirty();
                        } else if sym == 0xFF0D || sym == 0xFF8D {
                            should_exit = true;
                            break;
                        }
                        continue;
                    }
                    if term_menu.take().is_some() {
                        menu_dirty = false;
                        springs.snap(S_MENU, 0.0);
                        grid.mark_all_dirty();
                    }

                    let bytes = encode_key(sym, state, grid.app_cursor_keys);
                    if !bytes.is_empty() {
                        if sel_start.is_some() || grid.scroll_offset != 0 {
                            sel_start = None;
                            sel_end = None;
                            grid.mark_all_dirty();
                        }
                        grid.scroll_offset = 0;
                        pty.queue(&bytes);
                    }
                }
                _ => {}
            }
        }
        if x11_broken || should_exit {
            break;
        }

        // 2. Drain available PTY bytes into VTE state machine
        let mut pty_closed = false;
        for _ in 0..8 {
            match pty.read_nonblock(&mut pty_buf) {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Ok(0) | Err(_) => {
                    pty_closed = true;
                    break;
                }
                Ok(n) => parser.advance(&mut grid, &pty_buf[..n]),
            }
        }
        if !grid.pending_reply.is_empty() {
            let reply = std::mem::take(&mut grid.pending_reply);
            pty.queue(&reply);
        }
        if pty_closed || pty.flush_pending().is_err() {
            break;
        }

        if grid.title_changed && custom_title.is_none() {
            set_window_title(&conn, win, net_wm_name, utf8_string, &grid.title);
            grid.title_changed = false;
        }
        if grid.alt_switched {
            sel_active = false;
            sel_start = None;
            sel_end = None;
            mouse_btn_down = None;
            last_mouse_cell = None;
            grid.alt_switched = false;
        }

        if grid.bell_pending {
            grid.bell_pending = false;
            springs.snap(S_FLASH, 1.0);
            springs.set_target(S_FLASH, 0.0, PRESS);
        }

        let sb_idle_ms = if let Some(deadline) = sb_hide_at {
            let now = Instant::now();
            if now >= deadline {
                sb_hide_at = None;
                springs.set_target(S_SCROLLBAR, 0.0, SETTLE);
                -1
            } else {
                deadline.duration_since(now).as_millis().clamp(1, 5000) as i32
            }
        } else {
            -1
        };

        let _springs_active = springs.tick();
        let menu_t = springs.get(S_MENU);
        let dialog_t = springs.get(S_DIALOG);
        let sb_t = springs.get(S_SCROLLBAR);
        let flash_t = springs.get(S_FLASH);
        if (sb_t - prev_sb_t).abs() > 0.005 || ((sb_t == 0.0 || sb_t == 1.0) && prev_sb_t != sb_t) {
            prev_sb_t = sb_t;
            let sb_len = grid.total_scrollback_len();
            if grid.scroll_offset > 0 && !grid.using_alt && sb_len > 0 {
                // Only dirty rows covered by the scrollbar thumb for minimal repaint cost
                let ch = atlas.cell_h.max(1) as usize;
                let track_h = grid.rows * ch;
                let total_lines = sb_len + grid.rows;
                let thumb_h = ((grid.rows * track_h) / total_lines).max(16).min(track_h);
                let max_off = sb_len.max(1);
                let frac = (max_off - grid.scroll_offset.min(max_off)) as f32 / max_off as f32;
                let ty0 = ((track_h - thumb_h) as f32 * frac) as usize;
                let ty1 = ty0 + thumb_h;
                let r0 = (ty0 / ch).min(grid.rows.saturating_sub(1));
                let r1 = (ty1.saturating_sub(1) / ch).min(grid.rows.saturating_sub(1));
                for r in r0..=r1 {
                    grid.dirty_rows[r] = true;
                }
            }
        }
        if term_menu.is_some() && (menu_t - 1.0).abs() > 0.004 {
            menu_dirty = true;
            // Clear rows behind animating popover so no vertical trail remains
            if let Some(ref menu) = term_menu {
                let ch = atlas.cell_h.max(1);
                let ov = (2.0 * ui_scale).ceil() as i32;
                let top = (menu.y - ov - PAD_Y).max(0) / ch;
                let bot = (menu.y + menu.h + (7.0 * ui_scale) as i32 - PAD_Y).max(0) / ch;
                for r in (top as usize)..=(bot as usize).min(grid.rows.saturating_sub(1)) {
                    grid.dirty_rows[r] = true;
                }
            }
        }
        if close_dialog.is_some() && (dialog_t - 1.0).abs() > 0.004 {
            dialog_dirty = true;
            if let Some(ref dlg) = close_dialog {
                let ch = atlas.cell_h.max(1);
                let ov = (2.0 * ui_scale).ceil() as i32;
                let top = (dlg.y - ov - PAD_Y).max(0) / ch;
                let bot = (dlg.y + dlg.h + (9.0 * ui_scale) as i32 - PAD_Y).max(0) / ch;
                for r in (top as usize)..=(bot as usize).min(grid.rows.saturating_sub(1)) {
                    grid.dirty_rows[r] = true;
                }
            }
        }

        // 3. Incrementally repaint dirty rows and flush X11
        let should_render = if grid.sync_output {
            let started = sync_start.get_or_insert_with(Instant::now);
            started.elapsed() >= Duration::from_millis(80)
        } else {
            sync_start = None;
            true
        };
        if should_render {
            if !expose_bg_rects.is_empty() {
                if !grid.full_redraw {
                    let _ = conn.change_gc(gc, &ChangeGCAux::new().foreground(accent.bg_deep));
                    let _ = conn.poly_fill_rectangle(win, gc, &expose_bg_rects);
                }
                expose_bg_rects.clear();
            }
            let sel = match (sel_start, sel_end) {
                (Some(a), Some(b)) if a != b => Some((a, b)),
                _ => None,
            };
            let drew_rows = renderer.render_dirty(
                &conn, win, gc, depth, &mut grid, &mut atlas, focused, sel, accent, sb_t, sb_hover,
            );
            let flash_active = flash_t > 0.01;
            if flash_active || prev_flash_active {
                let edge_col = if flash_active {
                    let pct = (flash_t.clamp(0.0, 1.0) * 55.0).round() as u32;
                    state_layer(accent.bg_deep, accent.primary, pct)
                } else {
                    accent.bg_deep
                };
                let ww = renderer.win_w.max(2) as u16;
                let wh = renderer.win_h.max(2) as u16;
                let _ = conn.change_gc(gc, &ChangeGCAux::new().foreground(edge_col));
                let _ = conn.poly_fill_rectangle(
                    win,
                    gc,
                    &[
                        Rectangle { x: 0, y: 0, width: ww, height: 2 },
                        Rectangle { x: 0, y: (wh as i16) - 2, width: ww, height: 2 },
                        Rectangle { x: 0, y: 0, width: 2, height: wh },
                        Rectangle { x: (ww as i16) - 2, y: 0, width: 2, height: wh },
                    ],
                );
                prev_flash_active = flash_active;
            }
            if let Some(menu) = term_menu.as_mut() {
                if menu_dirty || drew_rows {
                    let has_sel = sel.is_some();
                    menu.render(&conn, win, gc, depth, &mut atlas, ui_scale, has_sel, accent, menu_t);
                    menu_dirty = false;
                }
            }
            if let Some(dlg) = close_dialog.as_mut() {
                if dialog_dirty || drew_rows {
                    dlg.render(&conn, win, gc, depth, &mut atlas, ui_scale, accent, dialog_t);
                    dialog_dirty = false;
                }
            }
            let _ = conn.flush();
        } else if term_menu.is_some() || close_dialog.is_some() {
            let mut need_flush = false;
            if let Some(menu) = term_menu.as_mut() {
                if menu_dirty {
                    let has_sel = matches!((sel_start, sel_end), (Some(a), Some(b)) if a != b);
                    menu.render(&conn, win, gc, depth, &mut atlas, ui_scale, has_sel, accent, menu_t);
                    menu_dirty = false;
                    need_flush = true;
                }
            }
            if let Some(dlg) = close_dialog.as_mut() {
                if dialog_dirty {
                    dlg.render(&conn, win, gc, depth, &mut atlas, ui_scale, accent, dialog_t);
                    dialog_dirty = false;
                    need_flush = true;
                }
            }
            if need_flush {
                let _ = conn.flush();
            }
        }

        // Check carry-over buffered X11 events before blocking on poll()
        match conn.poll_for_event() {
            Ok(Some(ev)) => {
                carry_over = Some(ev);
                continue;
            }
            Ok(None) => {}
            Err(_) => break,
        }

        let poll_timeout = next_poll_timeout_ms(
            springs.any_active(),
            if !should_render { 20 } else { sb_idle_ms },
        );
        if !wait_fds(x11_fd, &pty, poll_timeout) {
            break;
        }
    }
}

#[test]
fn pasted_controls_cannot_end_bracketed_paste() {
    assert_eq!(paste_input("a\x1b[201~\x03\nβ", true), "\x1b[200~a[201~\nβ\x1b[201~".as_bytes());
    assert_eq!(paste_input("a\tb\0", false), b"a\tb");
}

#[test]
fn encode_mouse_clamps_x10_coords_without_dropping() {
    assert_eq!(encode_mouse(0, 10, 20, true, false), vec![0x1B, b'[', b'M', 32, 43, 53]);
    assert_eq!(encode_mouse(0, 222, 222, true, false), vec![0x1B, b'[', b'M', 32, 255, 255]);
    assert_eq!(encode_mouse(0, 500, 999, true, false), vec![0x1B, b'[', b'M', 32, 255, 255]);
    assert_eq!(encode_mouse(0, 500, 999, false, false), vec![0x1B, b'[', b'M', 35, 255, 255]);
    assert_eq!(encode_mouse(250, 300, 300, true, false), vec![0x1B, b'[', b'M', 255, 255, 255]);
    assert_eq!(encode_mouse(0, 500, 999, true, true), b"\x1b[<0;501;1000M");
}
