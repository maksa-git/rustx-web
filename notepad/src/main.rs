mod buffer;

use buffer::{tokenize_line, TextBuffer};
use rustx_common::app::{
    next_poll_timeout_ms, AppCursor, AppFrame, AppWindow, WindowEvent, KEY_BACKSPACE, KEY_DELETE,
    KEY_DOWN, KEY_END, KEY_ESCAPE, KEY_HOME, KEY_KP_ENTER, KEY_LEFT, KEY_PAGE_DOWN, KEY_PAGE_UP,
    KEY_RETURN, KEY_RIGHT, KEY_TAB, KEY_UP,
};
use rustx_common::gfx::{scale_i32, Canvas, FontCache, MonoFontCache, ScaledCanvas};
use rustx_common::icons::{draw_icon_input, draw_symbol, draw_symbol_state, Symbol};
use rustx_common::motion::{load_reduced_motion, SpringPool, PRESS, SETTLE, SNAPPY};
use rustx_common::notify::send_toast;
use rustx_common::theme::{adwaita, state_layer, AccentPalette};
use rustx_common::ui::{
    draw_btn, draw_danger_btn, draw_flat_btn, draw_input, draw_linked_btn, draw_modal_surface,
    draw_primary_btn, draw_status_bar, toolbar_hit,
    ContextMenu, FileDialog, FileDialogMode, FileDialogOutcome, Rect, ToolbarButton, ToolbarLayout,
};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

const CLOSE_MODAL_SIZE: (i32, i32) = (360, 152);

const TOOLBAR_H: i32 = 40;
const TABBAR_H: i32 = 30;
const FINDBAR_H: i32 = 34;
const STATUS_H: i32 = 24;

const S_TAB_X: u64 = 1;
const S_TAB_W: u64 = 2;
const S_FINDBAR: u64 = 3;
const S_MODAL: u64 = 4;
const S_CTX: u64 = 5;
const S_SCROLL_ALPHA: u64 = 6;
const S_TOOL_BASE: u64 = 100;
const S_FIND_BTN_BASE: u64 = 200;
const S_NEW_TAB: u64 = 300;
const S_MODAL_BTN_BASE: u64 = 310;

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
    status_flash: Option<String>,
    hover: HoverZone,
    dragging_sel: bool,
    last_click: Option<((usize, usize), std::time::Instant)>,
    ctx_menu: Option<ContextMenu>,
    dialog: Option<FileDialog>,
    dialog_save_tab: Option<usize>,
    close_after_save: Option<CloseIntent>,
    close_confirm: Option<CloseIntent>,
    springs: SpringPool,
    pressed: HoverZone,
    scroll_hide_at: Option<Instant>,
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

    fn cur_findbar_h(&self) -> i32 {
        (FINDBAR_H as f32 * self.springs.get(S_FINDBAR).clamp(0.0, 1.0)).round() as i32
    }

    fn editor_top(&self) -> i32 {
        TOOLBAR_H + TABBAR_H + self.cur_findbar_h()
    }

    fn press_key_id(zone: HoverZone) -> Option<u64> {
        match zone {
            HoverZone::ToolBtn(i) => Some(S_TOOL_BASE + i as u64),
            HoverZone::FindAction(i) => Some(S_FIND_BTN_BASE + i as u64),
            HoverZone::NewTab => Some(S_NEW_TAB),
            HoverZone::ModalCancel => Some(S_MODAL_BTN_BASE),
            HoverZone::ModalDiscard => Some(S_MODAL_BTN_BASE + 1),
            HoverZone::ModalSave => Some(S_MODAL_BTN_BASE + 2),
            _ => None,
        }
    }

    fn set_press(&mut self, zone: HoverZone, down: bool) {
        if let Some(id) = Self::press_key_id(zone) {
            self.springs.set_target(id, if down { 1.0 } else { 0.0 }, PRESS);
        }
        if down {
            self.pressed = zone;
        } else if self.pressed == zone {
            self.pressed = HoverZone::None;
        }
    }

    fn release_pressed(&mut self) {
        let prev = self.pressed;
        self.pressed = HoverZone::None;
        if let Some(id) = Self::press_key_id(prev) {
            self.springs.set_target(id, 0.0, PRESS);
        }
    }

    fn press_inset(&self, zone: HoverZone) -> i32 {
        Self::press_key_id(zone)
            .map(|id| (self.springs.get(id).clamp(0.0, 1.0) * 1.5).round() as i32)
            .unwrap_or(0)
    }

    fn bump_scrollbar(&mut self) {
        self.springs.set_target(S_SCROLL_ALPHA, 1.0, SNAPPY);
        self.scroll_hide_at = Some(Instant::now() + Duration::from_millis(1200));
    }

    fn scroll_idle_timeout_ms(&mut self) -> (i32, bool) {
        if let Some(deadline) = self.scroll_hide_at {
            let now = Instant::now();
            if now >= deadline {
                self.scroll_hide_at = None;
                self.springs.set_target(S_SCROLL_ALPHA, 0.0, SETTLE);
                return (-1, true);
            }
            return (deadline.duration_since(now).as_millis().clamp(1, 5000) as i32, false);
        }
        (-1, false)
    }

    fn sync_targets(&mut self) {
        let (tx, _, tw, _) = Self::tab_rect(self.active_tab);
        self.springs.set_target(S_TAB_X, tx as f32, SNAPPY);
        self.springs.set_target(S_TAB_W, tw as f32, SNAPPY);
        self.springs.set_target(S_FINDBAR, if self.find_open { 1.0 } else { 0.0 }, SETTLE);
        if self.close_confirm.is_some() {
            self.springs.set_target(S_MODAL, 1.0, SNAPPY);
        } else {
            self.springs.set_target(S_MODAL, 0.0, SNAPPY);
        }
        if self.ctx_menu.is_some() {
            self.springs.set_target(S_CTX, 1.0, SNAPPY);
        } else {
            self.springs.snap(S_CTX, 0.0);
        }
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

    fn step_find(&mut self, backwards: bool) {
        let hits = self.cur().find_all(&self.find_query, false);
        let cursor = self.cur().cursor;
        let start = self.cur().selection_range().map_or(cursor, |(a, _)| a);
        let target = if backwards {
            hits.iter().rev().find(|&&(l, c, _)| (l, c) < start).or_else(|| hits.last())
        } else {
            hits.iter().find(|&&(l, c, _)| (l, c) >= cursor).or_else(|| hits.first())
        };
        if let Some(&(line, col, len)) = target {
            self.cur_mut().anchor = Some((line, col));
            self.cur_mut().cursor = (line, col + len);
        }
    }

    fn close_tab_or_confirm(&mut self, idx: usize) {
        if self.tabs.get(idx).is_some_and(|t| t.dirty) {
            self.active_tab = idx;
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
            if idx < self.active_tab {
                self.active_tab -= 1;
            } else if self.active_tab >= self.tabs.len() {
                self.active_tab = self.tabs.len() - 1;
            }
        }
    }

    fn confirm_window_close(&mut self) -> bool {
        let Some(idx) = self.tabs.iter().position(|tab| tab.dirty) else { return true };
        self.active_tab = idx;
        self.ctx_menu = None;
        self.dragging_sel = false;
        self.close_confirm = Some(CloseIntent::Window);
        false
    }

    fn finish_close(&mut self, intent: CloseIntent) -> bool {
        self.force_close_tab(self.active_tab);
        intent == CloseIntent::Window && self.confirm_window_close()
    }

    fn handle_dialog(&mut self, outcome: FileDialogOutcome, win: &AppWindow) -> bool {
        if matches!(outcome, FileDialogOutcome::None) { return false; }
        self.dialog = None;
        let save_idx = self.dialog_save_tab.take();
        let close = self.close_after_save.take();
        let FileDialogOutcome::Confirmed(path) = outcome else { return false };
        if let Some(idx) = save_idx {
            match self.tabs[idx].save_as(path) {
                Err(err) => self.status_flash = Some(err),
                Ok(()) => {
                    self.status_flash = Some("File saved".into());
                    send_toast("RustX Notepad", "rustx-notepad", "Saved", &self.tabs[idx].title(), 2200);
                    if close.is_some_and(|intent| self.finish_close(intent)) { return true; }
                }
            }
        } else {
            match TextBuffer::from_file(path) {
                Ok(b) if self.tabs.len() == 1 && !self.cur().dirty && self.cur().path.is_none() && self.cur().lines == [""] => self.tabs[0] = b,
                Ok(b) => {
                    self.tabs.push(b);
                    self.active_tab = self.tabs.len() - 1;
                }
                Err(err) => self.status_flash = Some(err),
            }
        }
        win.set_title(&format!("{} — RustX Notepad", self.cur().title()));
        false
    }

    fn hit_test(&self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> HoverZone {
        if self.close_confirm.is_some() {
            let (bw, bh) = CLOSE_MODAL_SIZE;
            let Rect { x: bx, y: by, .. } = Rect::centered((win_w, win_h), (bw, bh));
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
            return toolbar_hit(&tool_buttons(win_w), lx, ly)
                .map_or(HoverZone::None, HoverZone::ToolBtn);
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

        let cur_fb_h = self.cur_findbar_h();
        if self.find_open && cur_fb_h >= 28 && ly < TOOLBAR_H + TABBAR_H + cur_fb_h {
            let fy = TOOLBAR_H + TABBAR_H + (cur_fb_h - 26) / 2;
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
                // Prev & Next (0, 1) are linked with 0 gap; others use 5px gap
                ax += *w + if i == 0 { 0 } else { 5 };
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

fn tool_buttons(win_w: i32) -> Vec<ToolbarButton<usize, &'static str>> {
    let mut layout = ToolbarLayout::new(Rect::new(10, 7, win_w - 18, 26), 1);
    let mut buttons = Vec::new();
    for (id, &label) in TOOL_LABELS.iter().enumerate() {
        if id != 0 && TOOL_GROUP_STARTS.contains(&id) {
            layout.advance(8);
        }
        let width = match label {
            "Save As" => 66,
            "A-" | "A+" => 34,
            "Wrap" => 50,
            _ => 62,
        };
        let Some(bounds) = layout.place(width) else { break };
        buttons.push(ToolbarButton::new(id, bounds, label));
    }
    buttons
}

fn new_tab_rect(tab_count: usize, win_w: i32) -> (i32, i32, i32, i32) {
    let x = (8 + (tab_count as i32) * 156).min(win_w - 36);
    (x, TOOLBAR_H + 3, 28, TABBAR_H - 6)
}

fn draw_app(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    mono: &mut MonoFontCache,
    app: &mut NotepadApp,
    win_w: i32,
    win_h: i32,
    scale: f32,
    accent: AccentPalette,
) {
    canvas.clear(accent.input_bg);
    let mut sc = ScaledCanvas::new(canvas, scale);

    // Seamless flat AdwHeaderBar (#222226 dark, no bottom divider line)
    sc.fill_rect(0, 0, win_w, TOOLBAR_H, accent.bg_base, 255);
    let buttons = tool_buttons(win_w);
    let is_light = accent.is_light();
    let seg_track = if is_light { accent.surface_elevated } else { 0x3A3A3E };
    let seg_active = if is_light { state_layer(accent.bg_base, 0x000000, 14) } else { 0x555559 };
    for button in &buttons {
        let i = button.action;
        let lbl = button.label;
        let ins = app.press_inset(HoverZone::ToolBtn(i));
        let Rect { x: bx, y: by, width: bw, height: bh } = button.bounds;
        let draw_bounds = Rect::new(bx + ins, by + ins, (bw - ins * 2).max(12), (bh - ins * 2).max(12));
        let hov = app.hover == HoverZone::ToolBtn(i);
        let is_save_dirty = lbl == "Save" && app.cur().dirty;
        let is_toggle_on = (lbl == "Find" && app.find_open) || (lbl == "Wrap" && app.wrap);
        let active = is_save_dirty || is_toggle_on;
        let is_start = TOOL_GROUP_STARTS.contains(&i);
        let is_end = i + 1 == buttons.len() || TOOL_GROUP_STARTS.contains(&(i + 1));
        let left = if is_start { adwaita::RADIUS_SM } else { 0 };
        let right = if is_end { adwaita::RADIUS_SM } else { 0 };
        // Neutral active grey for segmented toggles (Find/Wrap); accent blue only for dirty Save
        let (fill, text) = if is_save_dirty {
            (if hov { accent.hover } else { accent.primary }, accent.on_primary)
        } else if is_toggle_on {
            (if hov { state_layer(seg_active, accent.text_primary, 8) } else { seg_active }, accent.text_primary)
        } else {
            (if hov { state_layer(seg_track, accent.text_primary, 8) } else { seg_track }, accent.text_primary)
        };
        sc.fill_rounded_rect_corners(
            draw_bounds.x, draw_bounds.y, draw_bounds.width, draw_bounds.height,
            left, right, right, left, fill, 255,
        );
        if !is_start {
            sc.fill_rect(bx, draw_bounds.y + 4, 1, (draw_bounds.height - 8).max(4), 0xFFFFFF, if is_light { 0 } else { 20 });
            if is_light {
                sc.fill_rect(bx, draw_bounds.y + 4, 1, (draw_bounds.height - 8).max(4), 0x000000, 22);
            }
        }
        let tw = sc.measure_text_bold(fonts, lbl, 11.5);
        let tx = if let Some(symbol) = TOOL_SYMBOLS[i] {
            let start = draw_bounds.x + (draw_bounds.width - tw - 17) / 2;
            draw_symbol_state(&mut sc, symbol, active, start + 6, draw_bounds.y + draw_bounds.height / 2, 14, text);
            start + 17
        } else {
            draw_bounds.x + (draw_bounds.width - tw) / 2
        };
        sc.draw_text_bold(fonts, lbl, tx, draw_bounds.y + (draw_bounds.height + 9) / 2, 11.5, text);
    }

    // AdwTabBar (seamless #222226 bar, borderless neutral translucent active pill)
    sc.fill_rect(0, TOOLBAR_H, win_w, TABBAR_H, accent.bg_base, 255);
    sc.fill_rect(0, TOOLBAR_H + TABBAR_H - 1, win_w, 1, if is_light { 0x000000 } else { 0xFFFFFF }, 20);
    let tab_ind_x = app.springs.get_or(S_TAB_X, NotepadApp::tab_rect(app.active_tab).0 as f32).round() as i32;
    let tab_ind_w = app.springs.get_or(S_TAB_W, 152.0).round() as i32;
    let max_tab_right = win_w - 40;
    if tab_ind_x < max_tab_right {
        let clamped_x = tab_ind_x.max(4);
        let clamped_w = (tab_ind_w - (clamped_x - tab_ind_x)).min(max_tab_right - clamped_x).max(12);
        sc.fill_rounded_rect(
            clamped_x, TOOLBAR_H + 3, clamped_w, TABBAR_H - 6, adwaita::RADIUS_SM,
            if is_light { 0x000000 } else { 0xFFFFFF },
            if is_light { 18 } else { 28 },
        );
    }
    for (i, tab) in app.tabs.iter().enumerate() {
        let (tx, ty, tw, th_h) = NotepadApp::tab_rect(i);
        if tx + tw > win_w - 36 {
            break;
        }
        let act = i == app.active_tab;
        let hov = matches!(app.hover, HoverZone::Tab(t) | HoverZone::TabClose(t) if t == i);
        if !act && hov {
            sc.fill_rounded_rect(
                tx, ty, tw, th_h, adwaita::RADIUS_SM,
                if is_light { 0x000000 } else { 0xFFFFFF },
                15,
            );
        }
        if tab.dirty {
            sc.fill_circle(tx + 12, ty + th_h / 2, 3.2, accent.primary, 255);
        }
        let title_x = tx + if tab.dirty { 21 } else { 12 };
        let title = sc.truncate_text(fonts, &tab.title(), 11.0, tw - 44);
        sc.draw_text_w(
            fonts,
            &title,
            title_x,
            ty + 17,
            11.0,
            if act { accent.text_primary } else if hov { accent.text_primary } else { accent.text_secondary },
            act,
        );
        let close_hov = app.hover == HoverZone::TabClose(i);
        if close_hov {
            sc.fill_circle(tx + tw - 12, ty + th_h / 2, 8.5, state_layer(accent.surface_elevated, accent.danger, 18), 255);
        }
        draw_symbol(
            &mut sc,
            Symbol::Close,
            tx + tw - 12,
            ty + th_h / 2,
            11,
            if close_hov { accent.danger } else { accent.text_muted },
        );
    }
    let (nx, ny, nw, nh) = new_tab_rect(app.tabs.len(), win_w);
    let nins = app.press_inset(HoverZone::NewTab);
    draw_flat_btn(&mut sc, fonts, nx + nins, ny + nins, nw - nins * 2, nh - nins * 2, "", app.hover == HoverZone::NewTab, false, accent);
    draw_symbol(&mut sc, Symbol::Plus, nx + nw / 2, ny + nh / 2, 14, accent.text_secondary);

    // Collapsible animated Find / Replace Bar
    let buf = app.cur();
    let sel = buf.selection_range();
    let find_t = app.springs.get(S_FINDBAR).clamp(0.0, 1.0);
    let cur_fb_h = app.cur_findbar_h();
    let hits = if app.find_open {
        buf.find_all(&app.find_query, false)
    } else {
        Vec::new()
    };
    if cur_fb_h > 0 {
        let fy = TOOLBAR_H + TABBAR_H;
        sc.fill_rect(0, fy, win_w, cur_fb_h, accent.bg_base, 255);
        sc.fill_rect(0, fy + cur_fb_h - 1, win_w, 1, if is_light { 0x000000 } else { 0xFFFFFF }, 20);
        if cur_fb_h >= 22 && find_t > 0.2 {
            let row_y = fy + (cur_fb_h - 26) / 2;
            let fw = ((win_w - 320) / 2).clamp(110, 220);
            draw_icon_input(&mut sc, fonts, Rect::new(10, row_y, fw, 26), &app.find_query, "Find text...", Symbol::Search, app.find_focus == 1, accent);
            let rx = 18 + fw;
            draw_input(&mut sc, fonts, rx, row_y, fw, 26, &app.replace_query, "Replace with...", app.find_focus == 2, accent);
            let mut ax = rx + fw + 8;
            for (i, &(lbl, w)) in FIND_ACTIONS.iter().enumerate() {
                let ins = app.press_inset(HoverZone::FindAction(i));
                let hov = app.hover == HoverZone::FindAction(i);
                let b = Rect::new(ax + ins, row_y + ins, (w - ins * 2).max(12), (26 - ins * 2).max(12));
                if i == 0 {
                    draw_linked_btn(&mut sc, fonts, b, (adwaita::RADIUS_SM, 0), lbl, hov, false, accent);
                } else if i == 1 {
                    draw_linked_btn(&mut sc, fonts, b, (0, adwaita::RADIUS_SM), lbl, hov, false, accent);
                    sc.fill_rect(ax, row_y + 4, 1, 18, accent.border_hairline, 255);
                } else if i == 4 {
                    draw_flat_btn(&mut sc, fonts, b.x, b.y, b.width, b.height, "", hov, false, accent);
                    draw_symbol(&mut sc, Symbol::Close, b.x + b.width / 2, b.y + b.height / 2, 12, accent.text_secondary);
                } else {
                    draw_btn(&mut sc, fonts, b.x, b.y, b.width, b.height, lbl, hov, false, accent);
                }
                ax += w + if i == 0 { 0 } else { 5 };
            }
            if !app.find_query.is_empty() {
                let current = sel.and_then(|((l, c), (end, col))| {
                    if l != end { return None; }
                    hits.binary_search(&(l, c, col - c)).ok()
                });
                let cnt = if hits.len() > TextBuffer::MAX_MATCHES {
                    format!("{}+", TextBuffer::MAX_MATCHES)
                } else {
                    format!("{}/{}", current.map_or(0, |idx| idx + 1), hits.len())
                };
                let cw = sc.measure_text(fonts, &cnt, 10.5);
                sc.draw_text(fonts, &cnt, (win_w - cw - 12).max(ax + 4), row_y + 17, 10.5, accent.text_secondary);
            }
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

    sc.fill_rect(0, ed_top, gw, ed_h, if is_light { accent.bg_sidebar } else { accent.bg_deep }, 255);
    sc.fill_rect(gw, ed_top, 1, ed_h, if is_light { 0x000000 } else { 0xFFFFFF }, 18);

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
            let active_line_bg = state_layer(accent.input_bg, accent.text_primary, 5);
            let gutter_base = if is_light { accent.bg_sidebar } else { accent.bg_deep };
            sc.fill_rect(0, ry, gw, lh, state_layer(gutter_base, accent.text_primary, 5), 255);
            sc.fill_rect(gw + 1, ry, win_w - gw - 1, lh, active_line_bg, 255);
        }
        let num_str = format!("{}", li + 1);
        let nw = sc.measure_text(fonts, &num_str, 10.5);
        sc.draw_text(
            fonts,
            &num_str,
            gw - nw - 10,
            ry + lh - 5,
            10.5,
            if li == buf.cursor.0 {
                if accent.is_light() { accent.text_primary } else { accent.soft_fg }
            } else {
                accent.text_secondary
            },
        );

        let line_len = buf.line_len(li);
        // Find highlights on this line
        let first = hits.partition_point(|&(l, _, _)| l < li);
        for &(hl, hc, hlen) in &hits[first..] {
            if hl != li { break; }
            if hc + hlen > buf.scroll_col {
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

    // Fading 6px scrollbar thumb
    let total_lines = buf.lines.len() as i32;
    let vis_i = vis_lines as i32;
    let sb_alpha = (app.springs.get(S_SCROLL_ALPHA).clamp(0.0, 1.0) * 165.0).round() as u8;
    if total_lines > vis_i && vis_i > 0 && sb_alpha > 2 {
        let track_y = ed_top + 4;
        let track_h = (ed_h - 8).max(1);
        let thumb_h = ((track_h as f32 * vis_i as f32) / total_lines as f32).round().max(24.0) as i32;
        let max_scroll = (total_lines - vis_i).max(1) as f32;
        let frac = (buf.scroll_line as f32 / max_scroll).clamp(0.0, 1.0);
        let thumb_y = track_y + ((track_h - thumb_h) as f32 * frac).round() as i32;
        sc.fill_rounded_rect(win_w - 8, thumb_y, 6, thumb_h, 3, accent.text_muted, sb_alpha);
    }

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
            let col_hex = kind.color(accent.soft_fg, accent.is_light());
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

    // Overlays with crisp micro pop-in
    let ctx_t = app.springs.get(S_CTX).clamp(0.0, 1.0);
    if let Some(ref mut menu) = app.ctx_menu {
        let orig_y = menu.y;
        menu.y = orig_y + ((1.0 - ctx_t) * 5.0).round() as i32;
        menu.draw(&mut sc, fonts, accent);
        menu.y = orig_y;
    }
    if let Some(ref dlg) = app.dialog {
        dlg.draw(&mut sc, fonts, win_w, win_h, accent);
    }
    let modal_t = app.springs.get(S_MODAL).clamp(0.0, 1.0);
    if app.close_confirm.is_some() || modal_t > 0.01 {
        let base_bounds = Rect::centered((win_w, win_h), CLOSE_MODAL_SIZE);
        let dy = ((1.0 - modal_t) * 7.0).round() as i32;
        let bounds = Rect::new(base_bounds.x, base_bounds.y + dy, base_bounds.width, base_bounds.height);
        draw_modal_surface(&mut sc, (win_w, win_h), bounds, accent);
        let Rect { x: bx, y: by, width: bw, height: bh } = bounds;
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
        let c_ins = app.press_inset(HoverZone::ModalCancel);
        let d_ins = app.press_inset(HoverZone::ModalDiscard);
        let s_ins = app.press_inset(HoverZone::ModalSave);
        draw_btn(&mut sc, fonts, bx + bw - 266 + c_ins, y0 + c_ins, 76 - c_ins * 2, 30 - c_ins * 2, "Cancel", app.hover == HoverZone::ModalCancel, false, accent);
        draw_danger_btn(&mut sc, fonts, bx + bw - 180 + d_ins, y0 + d_ins, 78 - d_ins * 2, 30 - d_ins * 2, "Discard", app.hover == HoverZone::ModalDiscard);
        draw_primary_btn(&mut sc, fonts, bx + bw - 92 + s_ins, y0 + s_ins, 76 - s_ins * 2, 30 - s_ins * 2, "Save", app.hover == HoverZone::ModalSave, accent);
    }
}

fn main() {
    let mut tabs = Vec::new();
    let mut open_error = None;
    for arg in std::env::args().skip(1) {
        let p = PathBuf::from(&arg);
        match TextBuffer::from_file(p) {
            Ok(b) => tabs.push(b),
            Err(err) => {
                eprintln!("{}: {err}", arg);
                open_error = Some(err);
            }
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
        status_flash: open_error,
        hover: HoverZone::None,
        dragging_sel: false,
        last_click: None,
        ctx_menu: None,
        dialog: None,
        dialog_save_tab: None,
        close_after_save: None,
        close_confirm: None,
        springs: {
            let mut s = SpringPool::with_reduced_motion(load_reduced_motion());
            let (tx, _, tw, _) = NotepadApp::tab_rect(0);
            s.snap(S_TAB_X, tx as f32);
            s.snap(S_TAB_W, tw as f32);
            s.snap(S_FINDBAR, 0.0);
            s.snap(S_MODAL, 0.0);
            s.snap(S_CTX, 0.0);
            s.snap(S_SCROLL_ALPHA, 0.0);
            s
        },
        pressed: HoverZone::None,
        scroll_hide_at: None,
    };
    win.set_title(&format!("{} — RustX Notepad", app.cur().title()));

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
                WindowEvent::CloseRequested if app.dialog.is_some() => continue,
                WindowEvent::CloseRequested if !app.confirm_window_close() => {
                    win.set_title(&format!("{} — RustX Notepad", app.cur().title()));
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
                Event::SelectionNotify(ev) => {
                    if let Some(txt) = win.take_selection_notify(&ev) {
                        if app.dialog.is_some() || app.close_confirm.is_some() { continue; }
                        if app.find_focus == 1 {
                            app.find_query.push_str(&txt.replace('\n', ""));
                        } else if app.find_focus == 2 {
                            app.replace_query.push_str(&txt.replace('\n', ""));
                        } else {
                            app.cur_mut().insert_text(&txt);
                            let (lw, lh) = win.logical_size(&canvas);
                            app.ensure_cursor_visible(lw, lh, &mut mono, win.win_scale);
                        }
                        frame.invalidate();
                    }
                }
                Event::MotionNotify(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);
                    if let Some(ref mut dlg) = app.dialog {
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
                    if app.dragging_sel {
                        let pos = app.pos_from_point(lx, ly, &mut mono, win.win_scale);
                        if pos != app.cur().cursor {
                            app.cur_mut().cursor = pos;
                            frame.invalidate();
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
                        frame.invalidate();
                    }
                }
                Event::LeaveNotify(_) => {
                    if app.pressed != HoverZone::None || app.hover != HoverZone::None {
                        app.release_pressed();
                        app.hover = HoverZone::None;
                        frame.invalidate();
                    }
                }
                Event::ButtonRelease(e) if e.detail == 1 => {
                    app.dragging_sel = false;
                    if app.pressed != HoverZone::None {
                        app.release_pressed();
                        frame.invalidate();
                    }
                }
                Event::ButtonPress(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);

                    if let Some(ref mut dlg) = app.dialog {
                        if e.detail == 4 || e.detail == 5 {
                            if dlg.handle_wheel(if e.detail == 4 { -1 } else { 1 }, lh) {
                                frame.invalidate();
                            }
                        } else if e.detail == 1 {
                            let outcome = dlg.handle_click(lx, ly, lw, lh);
                            if app.handle_dialog(outcome, &win) {
                                should_exit = true;
                                break;
                            }
                            frame.invalidate();
                        }
                        continue;
                    }

                    if app.close_confirm.is_some() && e.detail != 1 { continue; }
                    if e.detail == 4 || e.detail == 5 {
                        let max_s = app.cur().lines.len().saturating_sub(4);
                        let next = if e.detail == 4 {
                            app.cur().scroll_line.saturating_sub(3)
                        } else {
                            (app.cur().scroll_line + 3).min(max_s)
                        };
                        if next != app.cur().scroll_line {
                            app.cur_mut().scroll_line = next;
                            app.bump_scrollbar();
                            frame.invalidate();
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
                            frame.invalidate();
                            continue;
                        }
                        frame.invalidate();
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
                        app.springs.snap(S_CTX, 0.0);
                        app.springs.set_target(S_CTX, 1.0, SNAPPY);
                        frame.invalidate();
                        continue;
                    }

                    if e.detail == 1 {
                        app.status_flash = None;
                        let hit = app.hit_test(lx, ly, lw, lh);
                        if NotepadApp::press_key_id(hit).is_some() {
                            app.set_press(hit, true);
                            frame.invalidate();
                        }
                        match hit {
                            HoverZone::ModalCancel => {
                                app.close_confirm = None;
                                frame.invalidate();
                            }
                            HoverZone::ModalDiscard => {
                                if let Some(intent) = app.close_confirm.take() {
                                    if app.finish_close(intent) {
                                        should_exit = true;
                                        break;
                                    }
                                }
                                win.set_title(&format!("{} — RustX Notepad", app.cur().title()));
                                frame.invalidate();
                            }
                            HoverZone::ModalSave => {
                                if let Some(intent) = app.close_confirm.take() {
                                    let idx = match intent {
                                        CloseIntent::Tab(i) => i,
                                        CloseIntent::Window => app.active_tab,
                                    };
                                    if app.tabs[idx].path.is_some() {
                                        if let Err(err) = app.tabs[idx].save() {
                                            app.status_flash = Some(err);
                                        } else if app.finish_close(intent) {
                                            should_exit = true;
                                            break;
                                        }
                                        win.set_title(&format!("{} — RustX Notepad", app.cur().title()));
                                    } else {
                                        app.close_after_save = Some(intent);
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
                                frame.invalidate();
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
                                frame.invalidate();
                            }
                            HoverZone::Tab(idx) => {
                                app.active_tab = idx;
                                win.set_title(&format!("{} — RustX Notepad", app.cur().title()));
                                frame.invalidate();
                            }
                            HoverZone::TabClose(idx) => {
                                app.close_tab_or_confirm(idx);
                                win.set_title(&format!("{} — RustX Notepad", app.cur().title()));
                                frame.invalidate();
                            }
                            HoverZone::NewTab => {
                                app.tabs.push(TextBuffer::new_empty());
                                app.active_tab = app.tabs.len() - 1;
                                win.set_title(&format!("{} — RustX Notepad", app.cur().title()));
                                frame.invalidate();
                            }
                            HoverZone::FindInput => {
                                app.find_focus = 1;
                                frame.invalidate();
                            }
                            HoverZone::ReplaceInput => {
                                app.find_focus = 2;
                                frame.invalidate();
                            }
                            HoverZone::FindAction(i) => {
                                match i {
                                    0 | 1 => {
                                        app.step_find(i == 0);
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
                                        app.status_flash = Some(match app.cur_mut().replace_all(&q, &r) {
                                            Ok(n) => format!("Replaced {n} occurrences"),
                                            Err(msg) => msg.into(),
                                        });
                                    }
                                    4 => {
                                        app.find_open = false;
                                        app.find_focus = 0;
                                    }
                                    _ => {}
                                }
                                frame.invalidate();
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
                                frame.invalidate();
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
                        let outcome = dlg.handle_key(sym, ch);
                        if app.handle_dialog(outcome, &win) {
                            should_exit = true;
                            break;
                        }
                        frame.invalidate();
                        continue;
                    }
                    if app.close_confirm.is_some() {
                        if sym == KEY_ESCAPE {
                            app.close_confirm = None;
                            frame.invalidate();
                        }
                        continue;
                    }

                    if app.find_open && app.find_focus != 0 {
                        if sym == KEY_ESCAPE {
                            app.find_open = false;
                            app.find_focus = 0;
                            frame.invalidate();
                            continue;
                        }
                        if sym == KEY_TAB {
                            app.find_focus = if app.find_focus == 1 { 2 } else { 1 };
                            frame.invalidate();
                            continue;
                        }
                        if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                            app.step_find(shift);
                            app.ensure_cursor_visible(lw, lh, &mut mono, win.win_scale);
                            frame.invalidate();
                            continue;
                        }
                        let target = if app.find_focus == 1 {
                            &mut app.find_query
                        } else {
                            &mut app.replace_query
                        };
                        if sym == KEY_BACKSPACE {
                            target.pop();
                            frame.invalidate();
                            continue;
                        } else if !ctrl {
                            if let Some(c) = ch {
                                if !c.is_control() {
                                    target.push(c);
                                    frame.invalidate();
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
                                frame.invalidate();
                            }
                            Some('o') => {
                                let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/tmp"));
                                app.dialog = Some(FileDialog::open(FileDialogMode::OpenFile, "Open Text File", &home, "", &[]));
                                frame.invalidate();
                            }
                            Some('n') => {
                                app.tabs.push(TextBuffer::new_empty());
                                app.active_tab = app.tabs.len() - 1;
                                win.set_title(&format!("{} — RustX Notepad", app.cur().title()));
                                frame.invalidate();
                            }
                            Some('f') => {
                                app.find_open = true;
                                app.find_focus = 1;
                                frame.invalidate();
                            }
                            Some('a') => {
                                app.cur_mut().select_all();
                                frame.invalidate();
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
                                    frame.invalidate();
                                }
                            }
                            Some('v') => win.request_clipboard(),
                            Some('z') => {
                                if app.cur_mut().undo() {
                                    frame.invalidate();
                                }
                            }
                            Some('y') => {
                                if app.cur_mut().redo() {
                                    frame.invalidate();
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
                        app.bump_scrollbar();
                        frame.invalidate();
                    }
                }
                _ => {}
            }
        }

        if x11_broken || should_exit {
            break;
        }
        let (scroll_idle_ms, scroll_expired) = app.scroll_idle_timeout_ms();
        app.sync_targets();
        let was_anim = app.springs.any_active();
        let still_anim = app.springs.tick();
        if was_anim || still_anim || scroll_expired {
            frame.invalidate();
        }
        frame.present(&win, &mut canvas, |canvas| {
            let (lw, lh) = win.logical_size(canvas);
            draw_app(canvas, &mut fonts, &mut mono, &mut app, lw, lh, win.win_scale, win.accent);
        });
        let timeout = next_poll_timeout_ms(app.springs.any_active(), scroll_idle_ms);
        if win.wait_for_work(None, timeout).is_none() {
            break;
        }
    }
}
