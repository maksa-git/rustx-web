mod buffer;

use buffer::{tokenize_line, TextBuffer};
use rustx_common::app::{
    draw_btn, draw_danger_btn, draw_input, draw_primary_btn, draw_status_bar, draw_vscrollbar,
    wait_x11_or_pipe, AppCursor, AppWindow, ContextMenu, FileDialog, FileDialogMode,
    FileDialogOutcome, KEY_BACKSPACE, KEY_DELETE, KEY_DOWN, KEY_END, KEY_ESCAPE, KEY_HOME,
    KEY_KP_ENTER, KEY_LEFT, KEY_PAGE_DOWN, KEY_PAGE_UP, KEY_RETURN, KEY_RIGHT, KEY_TAB, KEY_UP,
};
use rustx_common::gfx::{scale_i32, union_expose_rect, Canvas, FontCache, MonoFontCache, ScaledCanvas};
use rustx_common::icons::{draw_symbol, Symbol};
use rustx_common::notify::send_toast;
use rustx_common::theme::{self as th, AccentPalette};
use std::path::PathBuf;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

const TOOLBAR_H: i32 = 38;
const TABBAR_H: i32 = 30;
const FINDBAR_H: i32 = 34;
const STATUS_H: i32 = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverZone {
    None,
    ToolBtn(usize),
    Tab(usize),
    TabClose(usize),
    NewTab,
    FindInput,
    ReplaceInput,
    FindAction(usize),
    Editor,
    ModalCancel,
    ModalDiscard,
    ModalSave,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CloseIntent {
    Tab(usize),
    Window,
}

struct NotepadApp {
    tabs: Vec<TextBuffer>,
    active_tab: usize,
    font_px: f32,
    wrap: bool,
    find_open: bool,
    find_query: String,
    replace_query: String,
    find_focus: u8, // 0=editor, 1=find, 2=replace
    find_hit_idx: usize,
    status_flash: Option<String>,
    hover: HoverZone,
    dragging_sel: bool,
    last_click: Option<((usize, usize), std::time::Instant)>,
    ctx_menu: Option<ContextMenu>,
    dialog: Option<FileDialog>,
    dialog_save_tab: Option<usize>,
    close_confirm: Option<CloseIntent>,
}

impl NotepadApp {
    fn cur(&self) -> &TextBuffer {
        &self.tabs[self.active_tab]
    }

    fn cur_mut(&mut self) -> &mut TextBuffer {
        &mut self.tabs[self.active_tab]
    }

    fn tab_rect(idx: usize) -> (i32, i32, i32, i32) {
        let w = 152;
        (8 + (idx as i32) * (w + 4), TOOLBAR_H + 3, w, TABBAR_H - 6)
    }

    fn editor_top(&self) -> i32 {
        TOOLBAR_H + TABBAR_H + if self.find_open { FINDBAR_H } else { 0 }
    }

    fn gutter_w(&self) -> i32 {
        let digits = self.cur().lines.len().max(10).to_string().len() as i32;
        (digits * 9 + 22).max(46)
    }

    fn ensure_cursor_visible(&mut self, win_w: i32, win_h: i32, mono: &mut MonoFontCache, scale: f32) {
        let ed_top = self.editor_top();
        let ed_h = (win_h - ed_top - STATUS_H).max(20);
        let phys_px = self.font_px * scale;
        let (_, phys_lh) = mono.line_metrics(phys_px);
        let lh = ((phys_lh as f32) / scale).round().max(12.0) as i32;
        let vis_lines = (ed_h / lh).max(1) as usize;
        let cw = ((mono.cell_w(phys_px) as f32) / scale).max(6.0);
        let ed_w = (win_w - self.gutter_w() - 18).max(40);
        let vis_cols = ((ed_w as f32) / cw).floor().max(8.0) as usize;

        let wrap = self.wrap;
        let buf = self.cur_mut();
        if buf.cursor.0 < buf.scroll_line {
            buf.scroll_line = buf.cursor.0;
        } else if buf.cursor.0 >= buf.scroll_line + vis_lines {
            buf.scroll_line = buf.cursor.0 + 1 - vis_lines;
        }
        if !wrap {
            if buf.cursor.1 < buf.scroll_col {
                buf.scroll_col = buf.cursor.1;
            } else if buf.cursor.1 >= buf.scroll_col + vis_cols {
                buf.scroll_col = buf.cursor.1 + 1 - vis_cols;
            }
        } else {
            buf.scroll_col = 0;
        }
    }

    fn pos_from_point(
        &self,
        lx: i32,
        ly: i32,
        mono: &mut MonoFontCache,
        scale: f32,
    ) -> (usize, usize) {
        let ed_top = self.editor_top();
        let gw = self.gutter_w();
        let phys_px = self.font_px * scale;
        let (_, phys_lh) = mono.line_metrics(phys_px);
        let lh = ((phys_lh as f32) / scale).round().max(12.0) as i32;
        let cw = ((mono.cell_w(phys_px) as f32) / scale).max(5.0);

        let buf = self.cur();
        let rel_y = (ly - ed_top - 4).max(0);
        let line = (buf.scroll_line + (rel_y / lh) as usize).min(buf.lines.len().saturating_sub(1));
        let rel_x = (lx - gw - 8).max(0) as f32;
        let col = (buf.scroll_col + (rel_x / cw).round() as usize).min(buf.line_len(line));
        (line, col)
    }

    fn close_tab_or_confirm(&mut self, idx: usize) {
        if self.tabs.get(idx).is_some_and(|t| t.dirty) {
            self.close_confirm = Some(CloseIntent::Tab(idx));
            return;
        }
        self.force_close_tab(idx);
    }

    fn force_close_tab(&mut self, idx: usize) {
        if self.tabs.len() <= 1 {
            self.tabs[0] = TextBuffer::new_empty();
            self.active_tab = 0;
        } else {
            self.tabs.remove(idx);
            if self.active_tab >= self.tabs.len() {
                self.active_tab = self.tabs.len() - 1;
            }
        }
    }

    fn hit_test(&self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> HoverZone {
        if self.close_confirm.is_some() {
            let bw = 360;
            let bh = 152;
            let bx = (win_w - bw) / 2;
            let by = (win_h - bh) / 2;
            let y0 = by + bh - 46;
            if ly >= y0 && ly <= y0 + 30 {
                if lx >= bx + bw - 92 && lx <= bx + bw - 16 {
                    return HoverZone::ModalSave;
                }
                if lx >= bx + bw - 180 && lx <= bx + bw - 102 {
                    return HoverZone::ModalDiscard;
                }
                if lx >= bx + bw - 266 && lx <= bx + bw - 190 {
                    return HoverZone::ModalCancel;
                }
            }
            return HoverZone::None;
        }

        if ly < TOOLBAR_H {
            let btns = tool_buttons(win_w);
            for (i, (bx, by, bw, bh, _)) in btns.iter().enumerate() {
                if lx >= *bx && lx <= *bx + *bw && ly >= *by && ly <= *by + *bh {
                    return HoverZone::ToolBtn(i);
                }
            }
            return HoverZone::None;
        }

        if ly < TOOLBAR_H + TABBAR_H {
            for i in 0..self.tabs.len() {
                let (tx, ty, tw, th) = Self::tab_rect(i);
                if tx + tw > win_w - 36 {
                    break;
                }
                if lx >= tx && lx <= tx + tw && ly >= ty && ly <= ty + th {
                    if lx >= tx + tw - 22 {
                        return HoverZone::TabClose(i);
                    }
                    return HoverZone::Tab(i);
                }
            }
            let (nx, ny, nw, nh) = new_tab_rect(self.tabs.len(), win_w);
            if lx >= nx && lx <= nx + nw && ly >= ny && ly <= ny + nh {
                return HoverZone::NewTab;
            }
            return HoverZone::None;
        }

        if self.find_open && ly < TOOLBAR_H + TABBAR_H + FINDBAR_H {
            let fy = TOOLBAR_H + TABBAR_H + 4;
            let fw = ((win_w - 320) / 2).clamp(110, 220);
            if lx >= 10 && lx <= 10 + fw && ly >= fy && ly <= fy + 26 {
                return HoverZone::FindInput;
            }
            let rx = 18 + fw;
            if lx >= rx && lx <= rx + fw && ly >= fy && ly <= fy + 26 {
                return HoverZone::ReplaceInput;
            }
            let mut ax = rx + fw + 8;
            for (i, (_, w)) in FIND_ACTIONS.iter().enumerate() {
                if lx >= ax && lx <= ax + *w && ly >= fy && ly <= fy + 26 {
                    return HoverZone::FindAction(i);
                }
                ax += *w + 5;
            }
            return HoverZone::None;
        }

        if ly < win_h - STATUS_H {
            return HoverZone::Editor;
        }
        HoverZone::None
    }
}

const TOOL_LABELS: [&str; 10] = ["New", "Open", "Save", "Save As", "Undo", "Redo", "Find", "Wrap", "A-", "A+"];
const TOOL_SYMBOLS: [Option<Symbol>; 10] = [
    Some(Symbol::New), Some(Symbol::Folder), Some(Symbol::Save), None,
    Some(Symbol::Undo), Some(Symbol::Redo), Some(Symbol::Search), None, None, None,
];
const TOOL_GROUP_STARTS: [usize; 4] = [0, 4, 6, 8];
const FIND_ACTIONS: [(&str, i32); 5] = [("Prev", 44), ("Next", 44), ("Replace", 62), ("All", 38), ("x", 26)];

fn tool_buttons(win_w: i32) -> Vec<(i32, i32, i32, i32, &'static str)> {
    let mut x = 10;
    let mut out = Vec::new();
    for (i, &lbl) in TOOL_LABELS.iter().enumerate() {
        if i != 0 {
            x += if TOOL_GROUP_STARTS.contains(&i) { 10 } else { 2 };
        }
        let w = match lbl {
            "Save As" => 66,
            "A-" | "A+" => 34,
            "Wrap" => 50,
            _ => 62,
        };
        if x + w > win_w - 8 {
            break;
        }
        out.push((x, 6, w, 26, lbl));
        x += w;
    }
    out
}

fn new_tab_rect(tab_count: usize, win_w: i32) -> (i32, i32, i32, i32) {
    let x = (8 + (tab_count as i32) * 156).min(win_w - 36);
    (x, TOOLBAR_H + 3, 28, TABBAR_H - 6)
}

fn draw_app(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    mono: &mut MonoFontCache,
    app: &NotepadApp,
    win_w: i32,
    win_h: i32,
    scale: f32,
    accent: AccentPalette,
) {
    canvas.clear(accent.input_bg);
    let mut sc = ScaledCanvas::new(canvas, scale);

    // Toolbar
    sc.fill_rect(0, 0, win_w, TOOLBAR_H, accent.bg_header, 255);
    sc.fill_rect(0, TOOLBAR_H - 1, win_w, 1, accent.border_hairline, 255);
    let buttons = tool_buttons(win_w);
    for (i, &(bx, by, bw, bh, lbl)) in buttons.iter().enumerate() {
        let hov = app.hover == HoverZone::ToolBtn(i);
        let active = (lbl == "Find" && app.find_open)
            || (lbl == "Wrap" && app.wrap)
            || (lbl == "Save" && app.cur().dirty);
        let (fill, text) = if active {
            (accent.primary, accent.on_primary)
        } else {
            (accent.secondary_bg, accent.secondary_fg)
        };
        let fill = if hov { th::state_layer(fill, text, 8) } else { fill };
        let left = if TOOL_GROUP_STARTS.contains(&i) { bh / 2 } else { 4 };
        let right = if i + 1 == buttons.len() || TOOL_GROUP_STARTS.contains(&(i + 1)) { bh / 2 } else { 4 };
        sc.fill_rounded_rect_corners(bx, by, bw, bh, left, right, right, left, fill, 255);
        let tw = sc.measure_text_bold(fonts, lbl, 11.5);
        let tx = if let Some(symbol) = TOOL_SYMBOLS[i] {
            let start = bx + (bw - tw - 17) / 2;
            draw_symbol(&mut sc, symbol, start + 6, by + bh / 2, 14, text);
            start + 17
        } else {
            bx + (bw - tw) / 2
        };
        sc.draw_text_bold(fonts, lbl, tx, by + (bh + 9) / 2, 11.5, text);
    }

    // Tab Bar (M3 full-pill tabs)
    sc.fill_rect(0, TOOLBAR_H, win_w, TABBAR_H, accent.bg_sidebar, 255);
    sc.fill_rect(0, TOOLBAR_H + TABBAR_H - 1, win_w, 1, accent.border_hairline, 255);
    for (i, tab) in app.tabs.iter().enumerate() {
        let (tx, ty, tw, th_h) = NotepadApp::tab_rect(i);
        if tx + tw > win_w - 36 {
            break;
        }
        let act = i == app.active_tab;
        let hov = matches!(app.hover, HoverZone::Tab(t) | HoverZone::TabClose(t) if t == i);
        let bg = if act {
            accent.soft_bg
        } else if hov {
            accent.surface_elevated
        } else {
            accent.surface
        };
        sc.fill_rounded_rect(tx, ty, tw, th_h, th_h / 2, bg, 255);
        if act {
            sc.stroke_rounded_rect(tx, ty, tw, th_h, th_h / 2, accent.primary, 190);
        }
        if tab.dirty {
            sc.fill_circle(tx + 12, ty + th_h / 2, 3.2, accent.tertiary, 255);
        }
        let title_x = tx + if tab.dirty { 21 } else { 12 };
        let title = sc.truncate_text(fonts, &tab.title(), 11.0, tw - 44);
        sc.draw_text_w(
            fonts,
            &title,
            title_x,
            ty + 17,
            11.0,
            if act { accent.soft_fg } else { accent.text_secondary },
            act,
        );
        let close_hov = app.hover == HoverZone::TabClose(i);
        sc.draw_text(
            fonts,
            "×",
            tx + tw - 17,
            ty + 17,
            12.0,
            if close_hov { accent.danger } else { accent.text_muted },
        );
    }
    let (nx, ny, nw, nh) = new_tab_rect(app.tabs.len(), win_w);
    draw_btn(&mut sc, fonts, nx, ny, nw, nh, "+", app.hover == HoverZone::NewTab, false, accent);

    // Find Bar
    if app.find_open {
        let fy = TOOLBAR_H + TABBAR_H;
        sc.fill_rect(0, fy, win_w, FINDBAR_H, accent.bg_header, 255);
        sc.fill_rect(0, fy + FINDBAR_H - 1, win_w, 1, accent.border_hairline, 255);
        let fw = ((win_w - 320) / 2).clamp(110, 220);
        draw_input(&mut sc, fonts, 10, fy + 4, fw, 26, &app.find_query, "Find text...", app.find_focus == 1, accent);
        let rx = 18 + fw;
        draw_input(&mut sc, fonts, rx, fy + 4, fw, 26, &app.replace_query, "Replace with...", app.find_focus == 2, accent);
        let mut ax = rx + fw + 8;
        for (i, &(lbl, w)) in FIND_ACTIONS.iter().enumerate() {
            draw_btn(&mut sc, fonts, ax, fy + 4, w, 26, lbl, app.hover == HoverZone::FindAction(i), false, accent);
            ax += w + 5;
        }
        let hits = app.cur().find_all(&app.find_query, false);
        if !app.find_query.is_empty() {
            let cnt = format!("{}/{}", if hits.is_empty() { 0 } else { app.find_hit_idx.min(hits.len() - 1) + 1 }, hits.len());
            let cw = sc.measure_text(fonts, &cnt, 10.5);
            sc.draw_text(fonts, &cnt, (win_w - cw - 12).max(ax + 4), fy + 21, 10.5, accent.text_secondary);
        }
    }

    // Editor Canvas
    let ed_top = app.editor_top();
    let ed_h = (win_h - ed_top - STATUS_H).max(20);
    let gw = app.gutter_w();
    let phys_px = app.font_px * scale;
    let (phys_asc, phys_lh) = mono.line_metrics(phys_px);
    let lh = ((phys_lh as f32) / scale).round().max(12.0) as i32;
    let vis_lines = (ed_h / lh).max(1) as usize;
    let cw = ((mono.cell_w(phys_px) as f32) / scale).max(5.0);

    sc.fill_rect(0, ed_top, gw, ed_h, accent.bg_sidebar, 255);
    sc.fill_rect(gw, ed_top, 1, ed_h, accent.border_hairline, 255);

    let buf = app.cur();
    let sel = buf.selection_range();
    let hits = if app.find_open && !app.find_query.is_empty() {
        buf.find_all(&app.find_query, false)
    } else {
        Vec::new()
    };

    for row in 0..=vis_lines {
        let li = buf.scroll_line + row;
        if li >= buf.lines.len() {
            break;
        }
        let ry = ed_top + 4 + (row as i32) * lh;
        if ry >= ed_top + ed_h {
            break;
        }
        if li == buf.cursor.0 {
            sc.fill_rect(0, ry, gw, lh, accent.surface, 255);
            sc.fill_rect(gw + 1, ry, win_w - gw - 1, lh, accent.surface, 130);
        }
        let num_str = format!("{}", li + 1);
        let nw = sc.measure_text(fonts, &num_str, 10.5);
        sc.draw_text(
            fonts,
            &num_str,
            gw - nw - 10,
            ry + lh - 5,
            10.5,
            if li == buf.cursor.0 { accent.soft_fg } else { accent.text_muted },
        );

        let line_len = buf.line_len(li);
        // Find highlights on this line
        for &(hl, hc, hlen) in &hits {
            if hl == li && hc + hlen > buf.scroll_col {
                let s0 = hc.saturating_sub(buf.scroll_col);
                let s1 = (hc + hlen).saturating_sub(buf.scroll_col);
                let hx = gw + 8 + (s0 as f32 * cw).round() as i32;
                let hw = ((s1 - s0) as f32 * cw).round() as i32;
                sc.fill_rounded_rect(hx, ry + 1, hw.max(4), lh - 2, 4, accent.tertiary, 75);
            }
        }
        // Selection highlight
        if let Some(((l0, c0), (l1, c1))) = sel {
            if li >= l0 && li <= l1 {
                let sc0 = if li == l0 { c0 } else { 0 };
                let sc1 = if li == l1 { c1 } else { line_len + 1 };
                if sc1 > buf.scroll_col {
                    let v0 = sc0.saturating_sub(buf.scroll_col);
                    let v1 = sc1.saturating_sub(buf.scroll_col);
                    let sx = gw + 8 + (v0 as f32 * cw).round() as i32;
                    let sw = ((v1 - v0) as f32 * cw).round() as i32;
                    sc.fill_rect(sx, ry, sw.max(4), lh, accent.soft_bg, 210);
                }
            }
        }
    }

    // Cursor bar
    if app.find_focus == 0 && buf.cursor.0 >= buf.scroll_line && buf.cursor.0 <= buf.scroll_line + vis_lines {
        let row = buf.cursor.0 - buf.scroll_line;
        let ry = ed_top + 4 + (row as i32) * lh;
        if buf.cursor.1 >= buf.scroll_col {
            let cx = gw + 8 + ((buf.cursor.1 - buf.scroll_col) as f32 * cw).round() as i32;
            sc.fill_rect(cx, ry + 1, 2, lh - 2, accent.primary, 255);
        }
    }

    // Scrollbar
    draw_vscrollbar(
        &mut sc,
        win_w - 8,
        ed_top + 4,
        ed_h - 8,
        buf.lines.len() as i32,
        vis_lines as i32,
        buf.scroll_line as i32,
        accent,
    );

    // Draw mono text directly in physical pixel coords
    let phys_ed_x = scale_i32(gw + 8, scale);
    let phys_ed_max_x = scale_i32(win_w - 12, scale);
    let phys_cw = mono.cell_w(phys_px);
    for row in 0..=vis_lines {
        let li = buf.scroll_line + row;
        if li >= buf.lines.len() {
            break;
        }
        let ry = ed_top + 4 + (row as i32) * lh;
        if ry >= ed_top + ed_h {
            break;
        }
        let phys_base_y = scale_i32(ry, scale) + phys_asc + 1;
        let line_str = &buf.lines[li];
        let line_chars: Vec<char> = line_str.chars().collect();
        let spans = tokenize_line(line_str, buf.lang);
        for (s0, s1, kind) in spans {
            let col_hex = kind.color(accent.soft_fg);
            let bold = matches!(kind, buffer::TokenKind::Keyword);
            for (ci, &ch) in line_chars.iter().enumerate().take(s1).skip(s0) {
                if ci < buf.scroll_col || ch == ' ' || ch == '\t' {
                    continue;
                }
                let px = phys_ed_x + ((ci - buf.scroll_col) as i32) * phys_cw;
                if px + phys_cw > phys_ed_max_x {
                    break;
                }
                mono.draw_mono_char(sc.inner, ch, px, phys_base_y, phys_px, col_hex, bold);
            }
        }
    }

    // Status bar
    let left_stat = if let Some(ref msg) = app.status_flash {
        msg.clone()
    } else {
        format!(
            "Ln {}, Col {}  ·  {} lines{}",
            buf.cursor.0 + 1,
            buf.cursor.1 + 1,
            buf.lines.len(),
            if buf.dirty { "  ·  Modified" } else { "" }
        )
    };
    let right_stat = format!("{}  ·  UTF-8  ·  {}px", buf.lang.label(), app.font_px as i32);
    draw_status_bar(&mut sc, fonts, win_w, win_h, STATUS_H, &left_stat, &right_stat, accent);

    // Overlays
    if let Some(ref menu) = app.ctx_menu {
        menu.draw(&mut sc, fonts, accent);
    }
    if let Some(ref dlg) = app.dialog {
        dlg.draw(&mut sc, fonts, win_w, win_h, accent);
    }
    if app.close_confirm.is_some() {
        sc.fill_rect(0, 0, win_w, win_h, accent.bg_deep, 175);
        let bw = 360;
        let bh = 152;
        let bx = (win_w - bw) / 2;
        let by = (win_h - bh) / 2;
        sc.fill_rounded_rect(bx, by, bw, bh, 22, accent.surface_elevated, 255);
        sc.stroke_rounded_rect(bx, by, bw, bh, 22, accent.border_subtle, 235);
        sc.draw_text_bold(fonts, "Unsaved Changes", bx + 18, by + 32, 14.5, accent.text_primary);
        sc.draw_text(
            fonts,
            "Save changes before closing this document?",
            bx + 18,
            by + 64,
            12.0,
            accent.text_secondary,
        );
        let y0 = by + bh - 46;
        draw_btn(&mut sc, fonts, bx + bw - 266, y0, 76, 30, "Cancel", app.hover == HoverZone::ModalCancel, false, accent);
        draw_danger_btn(&mut sc, fonts, bx + bw - 180, y0, 78, 30, "Discard", app.hover == HoverZone::ModalDiscard);
        draw_primary_btn(&mut sc, fonts, bx + bw - 92, y0, 76, 30, "Save", app.hover == HoverZone::ModalSave, accent);
    }
}

fn main() {
    let mut tabs = Vec::new();
    for arg in std::env::args().skip(1) {
        let p = PathBuf::from(&arg);
        match TextBuffer::from_file(p) {
            Ok(b) => tabs.push(b),
            Err(_) => tabs.push(TextBuffer::new_empty()),
        }
    }
    if tabs.is_empty() {
        tabs.push(TextBuffer::new_empty());
    }

    let mut win = match AppWindow::new("RustX Notepad", "rustx-notepad", 920, 620) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };
    let mut canvas = win.init_canvas();
    let mut fonts = FontCache::new();
    let mut mono = MonoFontCache::new();

    let mut app = NotepadApp {
        tabs,
        active_tab: 0,
        font_px: 14.0,
        wrap: false,
        find_open: false,
        find_query: String::new(),
        replace_query: String::new(),
        find_focus: 0,
        find_hit_idx: 0,
        status_flash: None,
        hover: HoverZone::None,
        dragging_sel: false,
        last_click: None,
        ctx_menu: None,
        dialog: None,
        dialog_save_tab: None,
        close_confirm: None,
    };
    win.set_title(&format!("{} — RustX Notepad", app.cur().title()));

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
                    if app.tabs.iter().any(|t| t.dirty) {
                        app.close_confirm = Some(CloseIntent::Window);
                        dirty = true;
                    } else {
                        should_exit = true;
                        break;
                    }
                }
                Event::DestroyNotify(e) if e.window == win.win => {
                    should_exit = true;
                    break;
                }
                Event::SelectionRequest(req) => win.handle_selection_request(&req),
                Event::SelectionNotify(ev) => {
                    if let Some(txt) = win.take_selection_notify(&ev) {
                        if app.find_focus == 1 {
                            app.find_query.push_str(&txt.replace('\n', ""));
                        } else if app.find_focus == 2 {
                            app.replace_query.push_str(&txt.replace('\n', ""));
                        } else {
                            app.cur_mut().insert_text(&txt);
                            let (lw, lh) = win.logical_size(&canvas);
                            app.ensure_cursor_visible(lw, lh, &mut mono, win.win_scale);
                        }
                        dirty = true;
                    }
                }
                Event::MotionNotify(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);
                    if let Some(ref mut dlg) = app.dialog {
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
                    if app.dragging_sel {
                        let pos = app.pos_from_point(lx, ly, &mut mono, win.win_scale);
                        if pos != app.cur().cursor {
                            app.cur_mut().cursor = pos;
                            dirty = true;
                        }
                        continue;
                    }
                    let nh = app.hit_test(lx, ly, lw, lh);
                    if nh != app.hover {
                        app.hover = nh;
                        let cur = match nh {
                            HoverZone::Editor | HoverZone::FindInput | HoverZone::ReplaceInput => {
                                AppCursor::Text
                            }
                            HoverZone::None => AppCursor::Default,
                            _ => AppCursor::Pointer,
                        };
                        win.set_cursor(cur);
                        dirty = true;
                    }
                }
                Event::ButtonRelease(e) if e.detail == 1 => {
                    app.dragging_sel = false;
                }
                Event::ButtonPress(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);

                    if let Some(ref mut dlg) = app.dialog {
                        if e.detail == 4 || e.detail == 5 {
                            if dlg.handle_wheel(if e.detail == 4 { -1 } else { 1 }, lh) {
                                dirty = true;
                            }
                        } else if e.detail == 1 {
                            match dlg.handle_click(lx, ly, lw, lh) {
                                FileDialogOutcome::None => dirty = true,
                                FileDialogOutcome::Cancelled => {
                                    app.dialog = None;
                                    app.dialog_save_tab = None;
                                    dirty = true;
                                }
                                FileDialogOutcome::Confirmed(path) => {
                                    let save_idx = app.dialog_save_tab.take();
                                    let is_save = dlg.mode == FileDialogMode::SaveFile;
                                    app.dialog = None;
                                    if is_save {
                                        let idx = save_idx.unwrap_or(app.active_tab);
                                        if let Some(tab) = app.tabs.get_mut(idx) {
                                            if let Err(err) = tab.save_as(path) {
                                                app.status_flash = Some(err);
                                            } else {
                                                app.status_flash = Some("File saved".to_string());
                                                win.set_title(&format!("{} — RustX Notepad", tab.title()));
                                                send_toast("RustX Notepad", "rustx-notepad", "Saved", &tab.title(), 2200);
                                            }
                                        }
                                    } else {
                                        match TextBuffer::from_file(path) {
                                            Ok(b) => {
                                                let reuse = app.tabs.len() == 1 && !app.tabs[0].dirty && app.tabs[0].path.is_none() && app.tabs[0].lines == [""];
                                                if reuse {
                                                    app.tabs[0] = b;
                                                    app.active_tab = 0;
                                                } else {
                                                    app.tabs.push(b);
                                                    app.active_tab = app.tabs.len() - 1;
                                                }
                                                win.set_title(&format!("{} — RustX Notepad", app.cur().title()));
                                            }
                                            Err(err) => app.status_flash = Some(err),
                                        }
                                    }
                                    dirty = true;
                                }
                            }
                        }
                        continue;
                    }

                    if e.detail == 4 || e.detail == 5 {
                        let max_s = app.cur().lines.len().saturating_sub(4);
                        let next = if e.detail == 4 {
                            app.cur().scroll_line.saturating_sub(3)
                        } else {
                            (app.cur().scroll_line + 3).min(max_s)
                        };
                        if next != app.cur().scroll_line {
                            app.cur_mut().scroll_line = next;
                            dirty = true;
                        }
                        continue;
                    }

                    if let Some(menu) = app.ctx_menu.take() {
                        if let Some(act) = menu.hit(lx, ly) {
                            match act {
                                1 => {
                                    let s = app.cur().selected_text();
                                    if !s.is_empty() {
                                        win.copy_to_clipboard(s);
                                        app.cur_mut().delete_selection();
                                    }
                                }
                                2 => {
                                    let s = app.cur().selected_text();
                                    if !s.is_empty() {
                                        win.copy_to_clipboard(s);
                                    }
                                }
                                3 => win.request_clipboard(),
                                4 => app.cur_mut().select_all(),
                                5 => {
                                    app.cur_mut().undo();
                                }
                                6 => {
                                    app.cur_mut().redo();
                                }
                                7 => {
                                    app.find_open = true;
                                    app.find_focus = 1;
                                }
                                _ => {}
                            }
                            dirty = true;
                            continue;
                        }
                        dirty = true;
                        if e.detail == 1 && !menu.contains(lx, ly) {
                            // fall through
                        } else {
                            continue;
                        }
                    }

                    if e.detail == 3 && ly >= app.editor_top() && ly < lh - STATUS_H {
                        let has_sel = app.cur().selection_range().is_some();
                        app.ctx_menu = Some(ContextMenu::open(
                            vec![
                                ("Cut".into(), 1, has_sel),
                                ("Copy".into(), 2, has_sel),
                                ("Paste".into(), 3, true),
                                ("Select All".into(), 4, true),
                                ("Undo".into(), 5, true),
                                ("Redo".into(), 6, true),
                                ("Find & Replace".into(), 7, true),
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
                        app.status_flash = None;
                        let hit = app.hit_test(lx, ly, lw, lh);
                        match hit {
                            HoverZone::ModalCancel => {
                                app.close_confirm = None;
                                dirty = true;
                            }
                            HoverZone::ModalDiscard => {
                                if let Some(intent) = app.close_confirm.take() {
                                    match intent {
                                        CloseIntent::Tab(idx) => app.force_close_tab(idx),
                                        CloseIntent::Window => {
                                            should_exit = true;
                                            break;
                                        }
                                    }
                                }
                                win.set_title(&format!("{} — RustX Notepad", app.cur().title()));
                                dirty = true;
                            }
                            HoverZone::ModalSave => {
                                if let Some(intent) = app.close_confirm.take() {
                                    let idx = match intent {
                                        CloseIntent::Tab(i) => i,
                                        CloseIntent::Window => app.active_tab,
                                    };
                                    if app.tabs[idx].path.is_some() {
                                        let _ = app.tabs[idx].save();
                                        if let CloseIntent::Tab(i) = intent {
                                            app.force_close_tab(i);
                                        } else if !app.tabs.iter().any(|t| t.dirty) {
                                            should_exit = true;
                                            break;
                                        }
                                    } else {
                                        let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/tmp"));
                                        app.dialog_save_tab = Some(idx);
                                        app.dialog = Some(FileDialog::open(
                                            FileDialogMode::SaveFile,
                                            "Save File As",
                                            &home,
                                            "untitled.txt",
                                            &[],
                                        ));
                                    }
                                }
                                dirty = true;
                            }
                            HoverZone::ToolBtn(i) => {
                                match TOOL_LABELS.get(i).copied() {
                                    Some("New") => {
                                        app.tabs.push(TextBuffer::new_empty());
                                        app.active_tab = app.tabs.len() - 1;
                                        win.set_title(&format!("{} — RustX Notepad", app.cur().title()));
                                    }
                                    Some("Open") => {
                                        let start = app
                                            .cur()
                                            .path
                                            .as_ref()
                                            .and_then(|p| p.parent())
                                            .map(|p| p.to_path_buf())
                                            .unwrap_or_else(|| std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/tmp")));
                                        app.dialog = Some(FileDialog::open(
                                            FileDialogMode::OpenFile,
                                            "Open Text File",
                                            &start,
                                            "",
                                            &[],
                                        ));
                                    }
                                    Some("Save") => {
                                        if app.cur().path.is_some() {
                                            if let Err(err) = app.cur_mut().save() {
                                                app.status_flash = Some(err);
                                            } else {
                                                app.status_flash = Some("Saved".to_string());
                                            }
                                        } else {
                                            let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/tmp"));
                                            app.dialog_save_tab = Some(app.active_tab);
                                            app.dialog = Some(FileDialog::open(
                                                FileDialogMode::SaveFile,
                                                "Save File As",
                                                &home,
                                                "untitled.txt",
                                                &[],
                                            ));
                                        }
                                    }
                                    Some("Save As") => {
                                        let start = app
                                            .cur()
                                            .path
                                            .as_ref()
                                            .and_then(|p| p.parent())
                                            .map(|p| p.to_path_buf())
                                            .unwrap_or_else(|| std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/tmp")));
                                        let def = app.cur().title();
                                        app.dialog_save_tab = Some(app.active_tab);
                                        app.dialog = Some(FileDialog::open(
                                            FileDialogMode::SaveFile,
                                            "Save File As",
                                            &start,
                                            &def,
                                            &[],
                                        ));
                                    }
                                    Some("Undo") => {
                                        app.cur_mut().undo();
                                    }
                                    Some("Redo") => {
                                        app.cur_mut().redo();
                                    }
                                    Some("Find") => {
                                        app.find_open = !app.find_open;
                                        app.find_focus = if app.find_open { 1 } else { 0 };
                                    }
                                    Some("Wrap") => {
                                        app.wrap = !app.wrap;
                                    }
                                    Some("A-") => {
                                        app.font_px = (app.font_px - 1.0).max(10.0);
                                    }
                                    Some("A+") => {
                                        app.font_px = (app.font_px + 1.0).min(28.0);
                                    }
                                    _ => {}
                                }
                                dirty = true;
                            }
                            HoverZone::Tab(idx) => {
                                app.active_tab = idx;
                                win.set_title(&format!("{} — RustX Notepad", app.cur().title()));
                                dirty = true;
                            }
                            HoverZone::TabClose(idx) => {
                                app.close_tab_or_confirm(idx);
                                win.set_title(&format!("{} — RustX Notepad", app.cur().title()));
                                dirty = true;
                            }
                            HoverZone::NewTab => {
                                app.tabs.push(TextBuffer::new_empty());
                                app.active_tab = app.tabs.len() - 1;
                                win.set_title(&format!("{} — RustX Notepad", app.cur().title()));
                                dirty = true;
                            }
                            HoverZone::FindInput => {
                                app.find_focus = 1;
                                dirty = true;
                            }
                            HoverZone::ReplaceInput => {
                                app.find_focus = 2;
                                dirty = true;
                            }
                            HoverZone::FindAction(i) => {
                                let hits = app.cur().find_all(&app.find_query, false);
                                match i {
                                    0 if !hits.is_empty() => {
                                        app.find_hit_idx = if app.find_hit_idx == 0 { hits.len() - 1 } else { app.find_hit_idx - 1 };
                                        let h = hits[app.find_hit_idx];
                                        app.cur_mut().anchor = Some((h.0, h.1));
                                        app.cur_mut().cursor = (h.0, h.1 + h.2);
                                        app.ensure_cursor_visible(lw, lh, &mut mono, win.win_scale);
                                    }
                                    1 if !hits.is_empty() => {
                                        app.find_hit_idx = (app.find_hit_idx + 1) % hits.len();
                                        let h = hits[app.find_hit_idx];
                                        app.cur_mut().anchor = Some((h.0, h.1));
                                        app.cur_mut().cursor = (h.0, h.1 + h.2);
                                        app.ensure_cursor_visible(lw, lh, &mut mono, win.win_scale);
                                    }
                                    2 => {
                                        let q = app.find_query.clone();
                                        let r = app.replace_query.clone();
                                        app.cur_mut().replace_current_or_next(&q, &r);
                                    }
                                    3 => {
                                        let q = app.find_query.clone();
                                        let r = app.replace_query.clone();
                                        let n = app.cur_mut().replace_all(&q, &r);
                                        app.status_flash = Some(format!("Replaced {} occurrences", n));
                                    }
                                    4 => {
                                        app.find_open = false;
                                        app.find_focus = 0;
                                    }
                                    _ => {}
                                }
                                dirty = true;
                            }
                            HoverZone::Editor => {
                                app.find_focus = 0;
                                let pos = app.pos_from_point(lx, ly, &mut mono, win.win_scale);
                                let now = std::time::Instant::now();
                                let dbl = app
                                    .last_click
                                    .map(|(p, t)| p == pos && now.duration_since(t).as_millis() < 400)
                                    .unwrap_or(false);
                                app.last_click = Some((pos, now));
                                if dbl {
                                    app.cur_mut().select_word_at(pos.0, pos.1);
                                } else {
                                    app.cur_mut().cursor = pos;
                                    app.cur_mut().anchor = Some(pos);
                                    app.dragging_sel = true;
                                }
                                dirty = true;
                            }
                            HoverZone::None => {}
                        }
                    }
                }
                Event::KeyPress(e) => {
                    let shift = e.state.contains(KeyButMask::SHIFT);
                    let ctrl = e.state.contains(KeyButMask::CONTROL);
                    let (sym, ch) = win.keymap.keycode_to_key(e.detail, shift);
                    let (lw, lh) = win.logical_size(&canvas);

                    if let Some(ref mut dlg) = app.dialog {
                        match dlg.handle_key(sym, ch) {
                            FileDialogOutcome::None => dirty = true,
                            FileDialogOutcome::Cancelled => {
                                app.dialog = None;
                                app.dialog_save_tab = None;
                                dirty = true;
                            }
                            FileDialogOutcome::Confirmed(path) => {
                                let save_idx = app.dialog_save_tab.take();
                                let is_save = dlg.mode == FileDialogMode::SaveFile;
                                app.dialog = None;
                                if is_save {
                                    let idx = save_idx.unwrap_or(app.active_tab);
                                    if let Some(tab) = app.tabs.get_mut(idx) {
                                        let _ = tab.save_as(path);
                                        win.set_title(&format!("{} — RustX Notepad", tab.title()));
                                    }
                                } else if let Ok(b) = TextBuffer::from_file(path) {
                                    app.tabs.push(b);
                                    app.active_tab = app.tabs.len() - 1;
                                    win.set_title(&format!("{} — RustX Notepad", app.cur().title()));
                                }
                                dirty = true;
                            }
                        }
                        continue;
                    }

                    if app.find_open && app.find_focus != 0 {
                        if sym == KEY_ESCAPE {
                            app.find_open = false;
                            app.find_focus = 0;
                            dirty = true;
                            continue;
                        }
                        if sym == KEY_TAB {
                            app.find_focus = if app.find_focus == 1 { 2 } else { 1 };
                            dirty = true;
                            continue;
                        }
                        if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                            let hits = app.cur().find_all(&app.find_query, false);
                            if !hits.is_empty() {
                                app.find_hit_idx = (app.find_hit_idx + 1) % hits.len();
                                let h = hits[app.find_hit_idx];
                                app.cur_mut().anchor = Some((h.0, h.1));
                                app.cur_mut().cursor = (h.0, h.1 + h.2);
                                app.ensure_cursor_visible(lw, lh, &mut mono, win.win_scale);
                            }
                            dirty = true;
                            continue;
                        }
                        let target = if app.find_focus == 1 {
                            &mut app.find_query
                        } else {
                            &mut app.replace_query
                        };
                        if sym == KEY_BACKSPACE {
                            target.pop();
                            dirty = true;
                            continue;
                        } else if !ctrl {
                            if let Some(c) = ch {
                                if !c.is_control() {
                                    target.push(c);
                                    dirty = true;
                                    continue;
                                }
                            }
                        }
                    }

                    if ctrl {
                        match ch.map(|c| c.to_ascii_lowercase()) {
                            Some('s') => {
                                if app.cur().path.is_some() {
                                    if let Err(err) = app.cur_mut().save() {
                                        app.status_flash = Some(err);
                                    } else {
                                        app.status_flash = Some("Saved".to_string());
                                    }
                                } else {
                                    let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/tmp"));
                                    app.dialog_save_tab = Some(app.active_tab);
                                    app.dialog = Some(FileDialog::open(
                                        FileDialogMode::SaveFile,
                                        "Save File As",
                                        &home,
                                        "untitled.txt",
                                        &[],
                                    ));
                                }
                                dirty = true;
                            }
                            Some('o') => {
                                let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/tmp"));
                                app.dialog = Some(FileDialog::open(FileDialogMode::OpenFile, "Open Text File", &home, "", &[]));
                                dirty = true;
                            }
                            Some('n') => {
                                app.tabs.push(TextBuffer::new_empty());
                                app.active_tab = app.tabs.len() - 1;
                                win.set_title(&format!("{} — RustX Notepad", app.cur().title()));
                                dirty = true;
                            }
                            Some('f') => {
                                app.find_open = true;
                                app.find_focus = 1;
                                dirty = true;
                            }
                            Some('a') => {
                                app.cur_mut().select_all();
                                dirty = true;
                            }
                            Some('c') => {
                                let s = app.cur().selected_text();
                                if !s.is_empty() {
                                    win.copy_to_clipboard(s);
                                }
                            }
                            Some('x') => {
                                let s = app.cur().selected_text();
                                if !s.is_empty() {
                                    win.copy_to_clipboard(s);
                                    app.cur_mut().delete_selection();
                                    dirty = true;
                                }
                            }
                            Some('v') => win.request_clipboard(),
                            Some('z') => {
                                if app.cur_mut().undo() {
                                    dirty = true;
                                }
                            }
                            Some('y') => {
                                if app.cur_mut().redo() {
                                    dirty = true;
                                }
                            }
                            _ => {}
                        }
                        continue;
                    }

                    let mut edited = true;
                    match sym {
                        KEY_LEFT => app.cur_mut().move_left(shift),
                        KEY_RIGHT => app.cur_mut().move_right(shift),
                        KEY_UP => app.cur_mut().move_up(shift),
                        KEY_DOWN => app.cur_mut().move_down(shift),
                        KEY_HOME => app.cur_mut().move_home(shift),
                        KEY_END => app.cur_mut().move_end(shift),
                        KEY_PAGE_UP => {
                            for _ in 0..16 {
                                app.cur_mut().move_up(shift);
                            }
                        }
                        KEY_PAGE_DOWN => {
                            for _ in 0..16 {
                                app.cur_mut().move_down(shift);
                            }
                        }
                        KEY_BACKSPACE => app.cur_mut().backspace(),
                        KEY_DELETE => app.cur_mut().delete_forward(),
                        KEY_RETURN | KEY_KP_ENTER => app.cur_mut().insert_newline(),
                        KEY_TAB => app.cur_mut().insert_tab(),
                        _ => {
                            if let Some(c) = ch {
                                if !c.is_control() {
                                    app.cur_mut().insert_char(c);
                                } else {
                                    edited = false;
                                }
                            } else {
                                edited = false;
                            }
                        }
                    }
                    if edited {
                        app.ensure_cursor_visible(lw, lh, &mut mono, win.win_scale);
                        dirty = true;
                    }
                }
                _ => {}
            }
        }

        if x11_broken || should_exit {
            break;
        }
        if dirty {
            let (lw, lh) = win.logical_size(&canvas);
            draw_app(&mut canvas, &mut fonts, &mut mono, &app, lw, lh, win.win_scale, win.accent);
        }
        if dirty || expose_rect.is_some() {
            win.present(&canvas, dirty, expose_rect);
            dirty = false;
            expose_rect = None;
        }
        let (_, _, x_err) = wait_x11_or_pipe(win.x11_fd, -1, -1);
        if x_err {
            break;
        }
    }
}
