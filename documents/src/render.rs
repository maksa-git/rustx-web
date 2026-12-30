use crate::model::{
    spans_plain_text, DocBlock, DocContent, DocMetadata, InlineSpan, JumpTarget, LoadedDoc,
    SheetData, Slide,
};
use rustx_common::app::fmt_bytes;
use rustx_common::gfx::{FontCache, ScaledCanvas};
use rustx_common::icons::{
    draw_icon_badge, draw_icon_btn, draw_icon_input, draw_symbol_state, Symbol,
};
use rustx_common::motion::{load_reduced_motion, SpringPool, SETTLE};
use rustx_common::theme::{adwaita, state_layer, AccentPalette, ColorScheme};
use rustx_common::ui::{
    draw_btn, draw_flat_btn, draw_input, draw_modal_surface,
    draw_primary_btn, draw_spinner, draw_status_bar, draw_vscrollbar,
    toolbar_hit, FileDialog, Rect, ToolbarButton, ToolbarLayout,
};
use rustx_media::image_decode::DecodedImage;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

const INFO_MODAL_SIZE: (i32, i32) = (440, 320);
const PASSWORD_MODAL_SIZE: (i32, i32) = (380, 180);

pub const SP_FINDBAR: u64 = 1;
pub const SP_SIDEBAR_TAB: u64 = 2;
pub const SP_DIALOG: u64 = 3;
pub const SP_SIDEBAR_SLIDE: u64 = 4;
pub const SP_BTN_PRESS: u64 = 5;
pub const SP_PAGE_HINT: u64 = 6;
pub const SP_STATUS_FADE: u64 = 7;

pub const TOOLBAR_H: i32 = 46;
pub const FINDBAR_H: i32 = 34;
pub const SIDEBAR_W: i32 = 236;
pub const STATUS_H: i32 = 24;
pub const FORMULA_H: i32 = 30;
pub const SHEET_TABS_H: i32 = 30;
pub const COL_HEAD_H: i32 = 26;
pub const ROW_NUM_W: i32 = 52;
pub const CELL_W: i32 = 122;
pub const CELL_H: i32 = 26;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SidebarTab {
    Contents,
    Pages,
    Bookmarks,
}

#[derive(Clone, Copy, PartialEq)]
pub enum ZoomMode {
    FitWidth,
    FitPage,
    Custom(f32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DialogPurpose {
    OpenDoc,
    ExportFile,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HoverZone {
    None,
    Tool(usize),
    SidebarTab(SidebarTab),
    SidebarRow(usize),
    FindInput,
    FindPrev,
    FindNext,
    FindClose,
    Viewport,
    RecentItem(usize),
    WelcomeOpen,
    SheetTab(usize),
    SheetCell(usize, usize),
    InstallToolBtn,
    ModalCancel,
    ModalOk,
    PwdInput,
}

#[derive(Clone, Hash, PartialEq, Eq)]
pub struct PageCacheKey {
    pub page_idx: usize,
    pub zoom_milli: u32,
    pub rot: u8,
    pub invert: bool,
}

#[derive(Clone)]
pub enum LayoutLine {
    Heading {
        block_idx: usize,
        level: u8,
        text: String,
    },
    TextLine {
        block_idx: usize,
        indent: i32,
        marker: Option<String>,
        quote: bool,
        spans: Vec<InlineSpan>,
    },
    CodeLine {
        block_idx: usize,
        header: Option<String>,
        text: String,
    },
    TableRow {
        block_idx: usize,
        is_header: bool,
        cells: Vec<String>,
    },
    Image {
        w: i32,
        h: i32,
        src_w: u32,
        src_h: u32,
        rgba: Vec<u8>,
        caption: String,
    },
    Rule,
    PageBreak(String),
    Spacer,
}

pub struct LaidItem {
    pub y: i32,
    pub h: i32,
    pub line: LayoutLine,
}

pub struct ReflowLayout {
    pub built_width: i32,
    pub built_scale_milli: u32,
    pub total_h: i32,
    pub block_y: Vec<i32>,
    pub items: Vec<LaidItem>,
}

impl ReflowLayout {
    pub fn empty() -> Self {
        Self {
            built_width: 0,
            built_scale_milli: 0,
            total_h: 0,
            block_y: Vec::new(),
            items: Vec::new(),
        }
    }
}

pub fn col_alpha_label(mut col: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push((b'A' + (col % 26) as u8) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    s.into_iter().rev().collect()
}

pub struct DocState {
    pub doc: Option<LoadedDoc>,
    pub loading: bool,
    pub loading_msg: String,
    pub error_msg: Option<String>,
    pub render_error: Option<String>,
    pub status_msg: Option<String>,
    pub recent: Vec<String>,
    pub bookmarks: Vec<usize>,

    pub sidebar_open: bool,
    pub sidebar_tab: SidebarTab,
    pub sidebar_scroll: usize,

    pub cur_page: usize,
    pub cur_sheet: usize,
    pub rot_quarters: u8,
    pub zoom_mode: ZoomMode,
    pub zoom_val: f32,
    pub night_visual: bool,
    pub paper_reflow: bool,

    pub scroll_x: i32,
    pub scroll_y: i32,
    pub reflow_scroll: i32,
    pub sheet_row_scroll: usize,
    pub sheet_col_scroll: usize,
    pub sel_cell: (usize, usize),

    pub dragging_pan: bool,
    pub drag_last: (i32, i32),

    pub page_cache: HashMap<PageCacheKey, DecodedImage>,
    pub page_cache_order: Vec<PageCacheKey>,

    pub reflow_layout: ReflowLayout,
    pub reflow_version: u64,
    pub reflow_built_version: u64,

    pub find_open: bool,
    pub find_query: String,
    pub find_focused: bool,
    pub find_hits: Vec<usize>,
    pub find_cursor: usize,

    pub show_info: bool,
    pub password_prompt: Option<(PathBuf, String, Option<String>)>,
    pub installing_tool: bool,
    pub hover: HoverZone,
    pub pressed: HoverZone,
    pub dialog: Option<(FileDialog, DialogPurpose)>,
    pub last_click: Option<(Instant, i32, i32)>,
    pub springs: SpringPool,
    pub spinner_start: Instant,
}

impl DocState {
    pub fn new(recent: Vec<String>) -> Self {
        Self {
            doc: None,
            loading: false,
            loading_msg: String::new(),
            error_msg: None,
            render_error: None,
            status_msg: None,
            recent,
            bookmarks: Vec::new(),
            sidebar_open: true,
            sidebar_tab: SidebarTab::Contents,
            sidebar_scroll: 0,
            cur_page: 0,
            cur_sheet: 0,
            rot_quarters: 0,
            zoom_mode: ZoomMode::FitWidth,
            zoom_val: 1.0,
            night_visual: false,
            paper_reflow: false,
            scroll_x: 0,
            scroll_y: 0,
            reflow_scroll: 0,
            sheet_row_scroll: 0,
            sheet_col_scroll: 0,
            sel_cell: (0, 0),
            dragging_pan: false,
            drag_last: (0, 0),
            page_cache: HashMap::new(),
            page_cache_order: Vec::new(),
            reflow_layout: ReflowLayout::empty(),
            reflow_version: 1,
            reflow_built_version: 0,
            find_open: false,
            find_query: String::new(),
            find_focused: false,
            find_hits: Vec::new(),
            find_cursor: 0,
            show_info: false,
            password_prompt: None,
            installing_tool: false,
            hover: HoverZone::None,
            pressed: HoverZone::None,
            dialog: None,
            last_click: None,
            springs: SpringPool::with_reduced_motion(load_reduced_motion()),
            spinner_start: Instant::now(),
        }
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status_msg = Some(msg.into());
        self.springs.snap(SP_STATUS_FADE, 0.0);
        self.springs.set_target(SP_STATUS_FADE, 1.0, SETTLE);
    }

    pub fn pulse_page_hint(&mut self) {
        self.springs.snap(SP_PAGE_HINT, 1.0);
        self.springs.set_target(SP_PAGE_HINT, 0.0, SETTLE);
    }

    pub fn set_loaded_doc(&mut self, doc: LoadedDoc, bookmarks: Vec<usize>, recent: Vec<String>) {
        self.sidebar_open = !doc.toc.is_empty() || doc.meta.page_count > 1;
        self.bookmarks = bookmarks.into_iter().filter(|&i| i < doc.meta.page_count).collect();
        self.doc = Some(doc);
        self.sidebar_scroll = 0;
        self.sidebar_tab = SidebarTab::Contents;
        self.reflow_layout = ReflowLayout::empty();
        self.find_query.clear();
        self.find_open = false;
        self.find_focused = false;
        self.dragging_pan = false;
        self.status_msg = None;
        self.show_info = false;
        self.recent = recent;
        self.loading = false;
        self.error_msg = None;
        self.render_error = None;
        self.cur_page = 0;
        self.cur_sheet = 0;
        self.rot_quarters = 0;
        self.zoom_mode = ZoomMode::FitWidth;
        self.zoom_val = 1.0;
        self.scroll_x = 0;
        self.scroll_y = 0;
        self.reflow_scroll = 0;
        self.sheet_row_scroll = 0;
        self.sheet_col_scroll = 0;
        self.sel_cell = (0, 0);
        self.page_cache.clear();
        self.page_cache_order.clear();
        self.reflow_version = self.reflow_version.wrapping_add(1);
        self.find_hits.clear();
        self.find_cursor = 0;
        self.password_prompt = None;
        self.springs.snap(SP_FINDBAR, 0.0);
        self.springs.snap(SP_SIDEBAR_TAB, 0.0);
        self.springs.snap(SP_SIDEBAR_SLIDE, if self.sidebar_open { 1.0 } else { 0.0 });
        self.springs.snap(SP_PAGE_HINT, 0.0);
        self.springs.snap(SP_STATUS_FADE, 1.0);
        self.pressed = HoverZone::None;
    }

    pub fn cache_page_image(&mut self, key: PageCacheKey, img: DecodedImage) {
        self.page_cache_order.retain(|k| k != &key);
        self.page_cache_order.push(key.clone());
        self.page_cache.insert(key, img);
        while self.page_cache_order.len() > 1 && (self.page_cache_order.len() > 8
            || self.page_cache.values().map(|img| img.rgba.len()).sum::<usize>() > 128 * 1024 * 1024)
        {
            let oldest = self.page_cache_order.remove(0);
            self.page_cache.remove(&oldest);
        }
    }

    pub fn top_y(&self) -> i32 {
        TOOLBAR_H + if self.find_open { FINDBAR_H } else { 0 }
    }

    pub fn view_rect(&self, win_w: i32, win_h: i32) -> (i32, i32, i32, i32) {
        let sx = if self.doc.is_some() && self.sidebar_open {
            SIDEBAR_W
        } else {
            0
        };
        let top = self.top_y();
        (sx, top, (win_w - sx).max(160), (win_h - top - STATUS_H).max(120))
    }

    pub fn effective_visual_zoom(&self, vw: i32, vh: i32) -> f32 {
        let Some(ref d) = self.doc else { return 1.0 };
        let (bw, bh) = match &d.content {
            DocContent::Pdf(pdf) => {
                let (w, h) = pdf.page_base_dims(self.cur_page);
                if self.rot_quarters % 2 == 1 {
                    (h, w)
                } else {
                    (w, h)
                }
            }
            DocContent::RasterPages { .. } => {
                if let Some(img) = self.current_cached_image(vw, vh) {
                    (img.width as f32, img.height as f32)
                } else {
                    (800.0, 1100.0)
                }
            }
            _ => return self.zoom_val,
        };
        match self.zoom_mode {
            ZoomMode::FitWidth => ((vw - 36).max(120) as f32 / bw.max(1.0)).clamp(0.25, 3.0),
            ZoomMode::FitPage => {
                let zw = (vw - 36).max(120) as f32 / bw.max(1.0);
                let zh = (vh - 28).max(120) as f32 / bh.max(1.0);
                zw.min(zh).clamp(0.25, 3.0)
            }
            ZoomMode::Custom(z) => z.clamp(0.25, 4.0),
        }
    }

    pub fn desired_page_key(&self, vw: i32, vh: i32) -> PageCacheKey {
        let z = match self.doc.as_ref().map(|d| &d.content) {
            Some(DocContent::Pdf(_)) => self.effective_visual_zoom(vw, vh),
            _ => 1.0,
        };
        let bucket = ((z * 20.0).round() as u32).max(4) * 50;
        PageCacheKey {
            page_idx: self.cur_page,
            zoom_milli: bucket,
            rot: self.rot_quarters % 4,
            invert: self.night_visual,
        }
    }

    pub fn current_cached_image(&self, _vw: i32, _vh: i32) -> Option<&DecodedImage> {
        self.page_cache
            .iter()
            .find(|(k, _)| k.page_idx == self.cur_page && k.rot == (self.rot_quarters % 4) && k.invert == self.night_visual)
            .map(|(_, v)| v)
    }

    pub fn ensure_reflow_layout(&mut self, fonts: &mut FontCache, sc_scale: f32, vw: i32) {
        let Some(ref doc) = self.doc else { return };
        let DocContent::Reflow { blocks, .. } = &doc.content else {
            return;
        };
        let scale_m = (self.zoom_val * 100.0).round() as u32;
        if self.reflow_built_version == self.reflow_version
            && (self.reflow_layout.built_width - vw).abs() < 4
            && self.reflow_layout.built_scale_milli == scale_m
        {
            return;
        }
        let page_w = (vw - 48).clamp(320, 820);
        let z = self.zoom_val.clamp(0.65, 2.0);
        let mut sc_tmp = rustx_common::gfx::Canvas::new(16, 16);
        let sc = ScaledCanvas::new(&mut sc_tmp, sc_scale);
        let mut items = Vec::new();
        let mut block_y = Vec::with_capacity(blocks.len());
        let mut y = 20i32;

        for (bidx, blk) in blocks.iter().enumerate() {
            block_y.push(y);
            match blk {
                DocBlock::Heading { level, text } => {
                    let px = match level {
                        1 => 22.0,
                        2 => 18.0,
                        3 => 15.5,
                        _ => 13.5,
                    } * z;
                    let line_h = (px * 1.45).round() as i32;
                    let wrapped = wrap_plain(&sc, fonts, text, px, true, page_w - 24);
                    for wline in wrapped {
                        items.push(LaidItem {
                            y,
                            h: line_h,
                            line: LayoutLine::Heading {
                                block_idx: bidx,
                                level: *level,
                                text: wline,
                            },
                        });
                        y += line_h;
                    }
                    y += 8;
                }
                DocBlock::Paragraph(spans) => {
                    let px = 12.5 * z;
                    let line_h = (px * 1.58).round() as i32;
                    let lines = wrap_spans(&sc, fonts, spans, px, page_w - 24);
                    for l in lines {
                        items.push(LaidItem {
                            y,
                            h: line_h,
                            line: LayoutLine::TextLine {
                                block_idx: bidx,
                                indent: 0,
                                marker: None,
                                quote: false,
                                spans: l,
                            },
                        });
                        y += line_h;
                    }
                    y += 10;
                }
                DocBlock::ListItem { depth, marker, spans } => {
                    let px = 12.5 * z;
                    let line_h = (px * 1.55).round() as i32;
                    let indent = 18 + (*depth as i32) * 18;
                    let lines = wrap_spans(&sc, fonts, spans, px, (page_w - indent - 28).max(160));
                    for (li, l) in lines.into_iter().enumerate() {
                        items.push(LaidItem {
                            y,
                            h: line_h,
                            line: LayoutLine::TextLine {
                                block_idx: bidx,
                                indent,
                                marker: if li == 0 { Some(marker.clone()) } else { None },
                                quote: false,
                                spans: l,
                            },
                        });
                        y += line_h;
                    }
                    y += 4;
                }
                DocBlock::Quote(spans) => {
                    let px = 12.0 * z;
                    let line_h = (px * 1.55).round() as i32;
                    let lines = wrap_spans(&sc, fonts, spans, px, (page_w - 44).max(160));
                    for l in lines {
                        items.push(LaidItem {
                            y,
                            h: line_h,
                            line: LayoutLine::TextLine {
                                block_idx: bidx,
                                indent: 18,
                                marker: None,
                                quote: true,
                                spans: l,
                            },
                        });
                        y += line_h;
                    }
                    y += 10;
                }
                DocBlock::CodeBlock { lang, code } => {
                    let px = 11.2 * z;
                    let line_h = (px * 1.5).round() as i32;
                    let mut first = true;
                    for raw_l in code.lines() {
                        items.push(LaidItem {
                            y,
                            h: line_h + 2,
                            line: LayoutLine::CodeLine {
                                block_idx: bidx,
                                header: if first && !lang.is_empty() {
                                    Some(lang.clone())
                                } else {
                                    None
                                },
                                text: raw_l.to_string(),
                            },
                        });
                        y += line_h + 2;
                        first = false;
                    }
                    if first {
                        y += line_h;
                    }
                    y += 12;
                }
                DocBlock::Table { headers, rows } => {
                    let rh = (26.0 * z).round() as i32;
                    if !headers.is_empty() {
                        items.push(LaidItem {
                            y,
                            h: rh,
                            line: LayoutLine::TableRow {
                                block_idx: bidx,
                                is_header: true,
                                cells: headers.clone(),
                            },
                        });
                        y += rh;
                    }
                    for r in rows {
                        items.push(LaidItem {
                            y,
                            h: rh,
                            line: LayoutLine::TableRow {
                                block_idx: bidx,
                                is_header: false,
                                cells: r.clone(),
                            },
                        });
                        y += rh;
                    }
                    y += 12;
                }
                DocBlock::Image { width, height, rgba, caption } => {
                    let max_iw = (page_w - 32).max(120) as f32;
                    let max_ih = 380.0;
                    let s = (max_iw / (*width).max(1) as f32).min(max_ih / (*height).max(1) as f32).min(1.0);
                    let dw = ((*width as f32) * s).round().max(24.0) as i32;
                    let dh = ((*height as f32) * s).round().max(24.0) as i32;
                    let total_bh = dh + if caption.is_empty() { 8 } else { 26 };
                    items.push(LaidItem {
                        y,
                        h: total_bh,
                        line: LayoutLine::Image {
                            w: dw,
                            h: dh,
                            src_w: *width,
                            src_h: *height,
                            rgba: rgba.clone(),
                            caption: caption.clone(),
                        },
                    });
                    y += total_bh + 8;
                }
                DocBlock::Rule => {
                    items.push(LaidItem {
                        y,
                        h: 16,
                        line: LayoutLine::Rule,
                    });
                    y += 16;
                }
                DocBlock::PageBreak(lbl) => {
                    items.push(LaidItem {
                        y,
                        h: 32,
                        line: LayoutLine::PageBreak(lbl.clone()),
                    });
                    y += 32;
                }
            }
            items.push(LaidItem {
                y,
                h: 0,
                line: LayoutLine::Spacer,
            });
        }
        self.reflow_layout = ReflowLayout {
            built_width: vw,
            built_scale_milli: scale_m,
            total_h: y + 40,
            block_y,
            items,
        };
        self.reflow_built_version = self.reflow_version;
    }

    pub fn run_search(&mut self) {
        self.find_hits.clear();
        self.find_cursor = 0;
        let q = self.find_query.trim().to_lowercase();
        if q.is_empty() {
            return;
        }
        let Some(ref d) = self.doc else { return };
        match &d.content {
            DocContent::Pdf(pdf) => {
                for (pidx, _) in pdf.search_all(&q) {
                    self.find_hits.push(pidx);
                }
            }
            DocContent::Slides(slides) => {
                for (sidx, s) in slides.iter().enumerate() {
                    let hit = s.title.to_lowercase().contains(&q)
                        || s.notes.to_lowercase().contains(&q)
                        || s.blocks.iter().any(|b| block_matches(b, &q));
                    if hit {
                        self.find_hits.push(sidx);
                    }
                }
            }
            DocContent::Reflow { blocks, .. } => {
                for (bidx, b) in blocks.iter().enumerate() {
                    if block_matches(b, &q) {
                        self.find_hits.push(bidx);
                    }
                }
            }
            DocContent::Spreadsheet { sheets } => {
                if let Some(sheet) = sheets.get(self.cur_sheet) {
                    for (r, row) in sheet.rows.iter().enumerate() {
                        for (c, val) in row.iter().enumerate() {
                            if val.to_lowercase().contains(&q) {
                                self.find_hits.push((r << 12) | (c & 0xFFF));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        if !self.find_hits.is_empty() {
            self.jump_to_hit(0);
        }
    }

    pub fn step_find(&mut self, dir: i32) {
        if self.find_hits.is_empty() {
            return;
        }
        let n = self.find_hits.len();
        self.find_cursor = if dir < 0 {
            (self.find_cursor + n - 1) % n
        } else {
            (self.find_cursor + 1) % n
        };
        self.jump_to_hit(self.find_cursor);
    }

    fn jump_to_hit(&mut self, idx: usize) {
        let Some(&val) = self.find_hits.get(idx) else { return };
        let Some(ref d) = self.doc else { return };
        match &d.content {
            DocContent::Pdf(_) | DocContent::Slides(_) => {
                self.cur_page = val;
                self.scroll_x = 0;
                self.scroll_y = 0;
            }
            DocContent::Reflow { .. } => {
                if let Some(&y) = self.reflow_layout.block_y.get(val) {
                    self.reflow_scroll = (y - 32).max(0);
                }
            }
            DocContent::Spreadsheet { .. } => {
                let r = val >> 12;
                let c = val & 0xFFF;
                self.sel_cell = (r, c);
                self.sheet_row_scroll = r.saturating_sub(2);
                self.sheet_col_scroll = c.saturating_sub(1);
            }
            _ => {}
        }
    }

    pub fn current_index(&self) -> usize {
        if matches!(self.doc.as_ref().map(|d| &d.content), Some(DocContent::Spreadsheet { .. })) {
            self.cur_sheet
        } else {
            self.cur_page
        }
    }

    pub fn move_cell(&mut self, dx: isize, dy: isize, vw: i32, vh: i32) {
        let Some(DocContent::Spreadsheet { sheets }) = self.doc.as_ref().map(|d| &d.content) else { return };
        let Some(sheet) = sheets.get(self.cur_sheet) else { return };
        let rows = ((vh - FORMULA_H - SHEET_TABS_H - COL_HEAD_H) / CELL_H).max(1) as usize;
        let cols = ((vw - ROW_NUM_W - 10) / CELL_W).max(1) as usize;
        let r = self.sel_cell.0.saturating_add_signed(dy).min(sheet.rows.len().saturating_sub(1));
        let c = self.sel_cell.1.saturating_add_signed(dx).min(sheet.col_count.saturating_sub(1));
        self.sel_cell = (r, c);
        self.sheet_row_scroll = self.sheet_row_scroll.clamp((r + 1).saturating_sub(rows), r);
        self.sheet_col_scroll = self.sheet_col_scroll.clamp((c + 1).saturating_sub(cols), c);
    }

    pub fn jump_to_target(&mut self, target: JumpTarget) {
        match target {
            JumpTarget::Page(p) => {
                self.cur_page = p;
                self.scroll_x = 0;
                self.scroll_y = 0;
            }
            JumpTarget::Block(b) => {
                if let Some(&y) = self.reflow_layout.block_y.get(b) {
                    self.reflow_scroll = (y - 24).max(0);
                }
            }
            JumpTarget::Sheet(s) => {
                if !matches!(self.doc.as_ref().map(|d| &d.content), Some(DocContent::Spreadsheet { sheets }) if s < sheets.len()) {
                    return;
                }
                self.cur_sheet = s;
                self.sheet_row_scroll = 0;
                self.sheet_col_scroll = 0;
                self.sel_cell = (0, 0);
                self.run_search();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_navigation_resets_selection_and_search_and_keeps_cells_visible() {
        let mut state = DocState::new(Vec::new());
        let sheet = |value: &str| SheetData {
            name: value.to_string(),
            rows: vec![vec![value.to_owned(); 10]; 20],
            col_count: 10,
            truncated_note: None,
        };
        let doc = LoadedDoc {
            path: "test.xlsx".into(),
            meta: DocMetadata { page_count: 2, ..Default::default() },
            toc: Vec::new(),
            content: DocContent::Spreadsheet { sheets: vec![sheet("one"), sheet("two")] },
        };
        state.set_loaded_doc(doc, vec![1, usize::MAX], vec![]);
        assert_eq!(state.bookmarks, [1]);
        state.find_query = "one".into();
        state.run_search();
        assert_eq!(state.find_hits.len(), 200);
        state.move_cell(100, 100, 320, 180);
        assert_eq!(state.sel_cell, (19, 9));
        assert!(state.sheet_row_scroll > 0 && state.sheet_col_scroll > 0);
        state.jump_to_target(JumpTarget::Sheet(1));
        assert_eq!(state.current_index(), 1);
        assert!(state.find_hits.is_empty());
        assert_eq!(state.sel_cell, (0, 0));
        assert_eq!((state.sheet_row_scroll, state.sheet_col_scroll), (0, 0));
        state.jump_to_target(JumpTarget::Sheet(99));
        assert_eq!(state.current_index(), 1);
    }
}

fn block_matches(b: &DocBlock, q: &str) -> bool {
    match b {
        DocBlock::Heading { text, .. } => text.to_lowercase().contains(q),
        DocBlock::Paragraph(sp) | DocBlock::Quote(sp) | DocBlock::ListItem { spans: sp, .. } => {
            spans_plain_text(sp).to_lowercase().contains(q)
        }
        DocBlock::CodeBlock { code, .. } => code.to_lowercase().contains(q),
        DocBlock::Table { headers, rows } => {
            headers.iter().any(|h| h.to_lowercase().contains(q))
                || rows
                    .iter()
                    .any(|r| r.iter().any(|c| c.to_lowercase().contains(q)))
        }
        DocBlock::Image { caption, .. } => caption.to_lowercase().contains(q),
        DocBlock::Rule | DocBlock::PageBreak(_) => false,
    }
}

fn wrap_plain(
    sc: &ScaledCanvas,
    fonts: &mut FontCache,
    text: &str,
    px: f32,
    bold: bool,
    max_w: i32,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let cand = if cur.is_empty() {
            word.to_string()
        } else {
            format!("{} {}", cur, word)
        };
        if sc.measure_text_w(fonts, &cand, px, bold) <= max_w || cur.is_empty() {
            cur = cand;
        } else {
            lines.push(cur);
            cur = word.to_string();
        }
    }
    if !cur.is_empty() || lines.is_empty() {
        lines.push(cur);
    }
    lines
}

fn wrap_spans(
    sc: &ScaledCanvas,
    fonts: &mut FontCache,
    spans: &[InlineSpan],
    px: f32,
    max_w: i32,
) -> Vec<Vec<InlineSpan>> {
    let mut words: Vec<InlineSpan> = Vec::new();
    for sp in spans {
        let parts: Vec<&str> = sp.text.split_inclusive(char::is_whitespace).collect();
        for part in parts {
            words.push(InlineSpan {
                text: part.to_string(),
                bold: sp.bold,
                italic: sp.italic,
                code: sp.code,
                strike: sp.strike,
                link: sp.link,
            });
        }
    }
    let mut lines: Vec<Vec<InlineSpan>> = Vec::new();
    let mut cur: Vec<InlineSpan> = Vec::new();
    let mut cur_w = 0i32;

    for w in words {
        let tw = sc.measure_text_w(fonts, &w.text, px, w.bold);
        if cur_w + tw > max_w && !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
            cur_w = 0;
        }
        cur_w += tw;
        cur.push(w);
    }
    if !cur.is_empty() || lines.is_empty() {
        lines.push(cur);
    }
    lines
}

fn sidebar_header_rects(x0: i32) -> (Rect, Rect) {
    (
        Rect::new(x0 + 10, 10, 28, 26),
        Rect::new(x0 + SIDEBAR_W - 39, 10, 28, 26),
    )
}

fn toolbar_buttons(win_w: i32, state: &DocState) -> Vec<ToolbarButton<usize, &'static str>> {
    let has_doc = state.doc.is_some();
    let sidebar_split = has_doc && state.sidebar_open;
    let is_visual = matches!(
        state.doc.as_ref().map(|d| &d.content),
        Some(DocContent::Pdf(_)) | Some(DocContent::RasterPages { .. }) | Some(DocContent::Slides(_))
    );
    let is_reflow = matches!(
        state.doc.as_ref().map(|d| &d.content),
        Some(DocContent::Reflow { .. })
    );
    let defs: &[(&str, i32, usize, bool)] = &[
        ("Open", 54, 0, true),
        ("Side", 46, 1, has_doc && !sidebar_split),
        ("<", 28, 2, has_doc),
        (">", 28, 3, has_doc),
        ("-", 26, 4, has_doc),
        ("FitW", 44, 5, has_doc && is_visual),
        ("FitP", 42, 6, has_doc && is_visual),
        ("100%", 46, 7, has_doc),
        ("+", 26, 8, has_doc),
        ("Rot", 38, 9, has_doc && is_visual),
        (if is_reflow { "Paper" } else { "Night" }, 48, 10, has_doc),
        ("Find", 44, 11, has_doc && !sidebar_split),
        ("Copy", 48, 12, has_doc),
        ("Export", 56, 13, has_doc),
        ("Mark", 46, 14, has_doc),
        ("Info", 42, 15, has_doc),
    ];

    let start_x = if sidebar_split { SIDEBAR_W + 10 } else { 10 };
    let mut layout = ToolbarLayout::new(Rect::new(start_x, 10, (win_w - start_x - 10).max(0), 26), 5);
    let mut buttons = Vec::new();
    for &(label, width, id, enabled) in defs {
        if !enabled {
            continue;
        }
        if id == 3 {
            layout.advance(78); // Reserve the page counter between Previous and Next.
        }
        let Some(bounds) = layout.place(width) else { break };
        buttons.push(ToolbarButton::new(id, bounds, label));
    }
    buttons
}

fn welcome_rect(win_w: i32, win_h: i32) -> Rect {
    let cw = (win_w - 32).clamp(240, 680).min((win_w - 16).max(200));
    let ch = (win_h - TOOLBAR_H - STATUS_H - 24).clamp(160, 430);
    let cx = (win_w - cw) / 2;
    let cy = TOOLBAR_H + ((win_h - TOOLBAR_H - STATUS_H - ch).max(12) / 2).min(34);
    Rect::new(cx, cy, cw, ch)
}

fn visible_recent_count(ch: i32, total: usize) -> usize {
    let max_fit = ((ch - 206) / 34).max(0) as usize;
    total.min(6).min(max_fit)
}

fn clamped_modal_rect(win_w: i32, win_h: i32, size: (i32, i32)) -> Rect {
    let bw = size.0.min((win_w - 16).max(180));
    let bh = size.1.min((win_h - 16).max(120));
    Rect::centered((win_w, win_h), (bw, bh))
}

pub fn hit_test_ui(state: &DocState, lx: i32, ly: i32, win_w: i32, win_h: i32) -> HoverZone {
    if state.password_prompt.is_some() {
        let Rect { x: bx, y: by, width: bw, height: bh } = clamped_modal_rect(win_w, win_h, PASSWORD_MODAL_SIZE);
        if lx >= bx + 20 && lx <= bx + bw - 20 && ly >= by + 76 && ly <= by + 108 {
            return HoverZone::PwdInput;
        }
        if ly >= by + bh - 44 && ly <= by + bh - 14 {
            if lx >= bx + bw - 104 && lx <= bx + bw - 16 {
                return HoverZone::ModalOk;
            }
            if lx >= bx + bw - 196 && lx <= bx + bw - 114 {
                return HoverZone::ModalCancel;
            }
        }
        return HoverZone::None;
    }

    if state.show_info {
        let Rect { x: bx, y: by, width: bw, height: bh } = clamped_modal_rect(win_w, win_h, INFO_MODAL_SIZE);
        if lx >= bx + bw - 96 && lx <= bx + bw - 16 && ly >= by + bh - 44 && ly <= by + bh - 14 {
            return HoverZone::ModalCancel;
        }
        return HoverZone::None;
    }

    let (vx, vy, vw, vh) = state.view_rect(win_w, win_h);
    if ly < TOOLBAR_H {
        if state.doc.is_some() && state.sidebar_open && lx < SIDEBAR_W {
            let (find_r, close_r) = sidebar_header_rects(0);
            if find_r.contains(lx, ly) {
                return HoverZone::Tool(11);
            }
            if close_r.contains(lx, ly) {
                return HoverZone::Tool(1);
            }
            return HoverZone::None;
        }
        return toolbar_hit(&toolbar_buttons(win_w, state), lx, ly)
            .map_or(HoverZone::None, HoverZone::Tool);
    }

    if state.doc.is_some() && state.sidebar_open && lx < SIDEBAR_W && ly >= TOOLBAR_H && ly < win_h - STATUS_H {
        if ly < TOOLBAR_H + 38 {
            let tw = (SIDEBAR_W - 21) / 3;
            let idx = ((lx - 10) / tw).clamp(0, 2);
            let tab = match idx {
                0 => SidebarTab::Contents,
                1 => SidebarTab::Pages,
                _ => SidebarTab::Bookmarks,
            };
            return HoverZone::SidebarTab(tab);
        }
        if ly < TOOLBAR_H + 48 {
            return HoverZone::None;
        }
        let row = ((ly - (TOOLBAR_H + 48)) / 28) as usize;
        return HoverZone::SidebarRow(state.sidebar_scroll + row);
    }

    if state.find_open && ly >= TOOLBAR_H && ly < TOOLBAR_H + FINDBAR_H {
        let (in_r, prev_r, next_r, close_r, _) = findbar_layout(vw, TOOLBAR_H + 4);
        let fx = lx - vx;
        if in_r.contains(fx, ly) {
            return HoverZone::FindInput;
        }
        if prev_r.contains(fx, ly) {
            return HoverZone::FindPrev;
        }
        if next_r.contains(fx, ly) {
            return HoverZone::FindNext;
        }
        if close_r.contains(fx, ly) {
            return HoverZone::FindClose;
        }
        return HoverZone::None;
    }

    if state.doc.is_none() {
        let card = welcome_rect(win_w, win_h);
        let btn_y = if state.error_msg.is_some() { card.y + 132 } else { card.y + 124 }.min(card.y + card.height - 40);
        let btn_w = 144.min((card.width - 56).max(100));
        if lx >= card.x + 28 && lx <= card.x + 28 + btn_w && ly >= btn_y && ly <= btn_y + 32 {
            return HoverZone::WelcomeOpen;
        }
        let rec_y = card.y + 194;
        let vis_rec = visible_recent_count(card.height, state.recent.len());
        if vis_rec > 0 && lx >= card.x + 24 && lx <= card.x + card.width - 24 && ly >= rec_y {
            let row = ((ly - rec_y) / 34) as usize;
            if row < vis_rec {
                return HoverZone::RecentItem(row);
            }
        }
        return HoverZone::None;
    }

    if let Some(ref doc) = state.doc {
        if let DocContent::NeedsExternalTool { .. } = &doc.content {
            let cx = vx + vw / 2;
            let cy = vy + vh / 2;
            if lx >= cx - 105 && lx <= cx + 105 && ly >= cy + 36 && ly <= cy + 70 {
                return HoverZone::InstallToolBtn;
            }
        }
        if let DocContent::Spreadsheet { sheets } = &doc.content {
            if ly >= vy + vh - SHEET_TABS_H && ly < vy + vh {
                let mut tx = vx + 10;
                for (i, s) in sheets.iter().enumerate() {
                    let tw = (s.name.len() as i32 * 8 + 24).clamp(64, 150);
                    if lx >= tx && lx <= tx + tw {
                        return HoverZone::SheetTab(i);
                    }
                    tx += tw + 6;
                }
                return HoverZone::None;
            }
            let grid_y = vy + FORMULA_H + COL_HEAD_H;
            let grid_x = vx + ROW_NUM_W;
            if lx >= grid_x && ly >= grid_y && ly < vy + vh - SHEET_TABS_H {
                let r = state.sheet_row_scroll + ((ly - grid_y) / CELL_H) as usize;
                let c = state.sheet_col_scroll + ((lx - grid_x) / CELL_W) as usize;
                if sheets.get(state.cur_sheet).is_some_and(|s| r < s.rows.len() && c < s.col_count) {
                    return HoverZone::SheetCell(r, c);
                }
            }
        }
    }

    if lx >= vx && lx < vx + vw && ly >= vy && ly < vy + vh {
        return HoverZone::Viewport;
    }
    HoverZone::None
}

pub fn draw_app(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    state: &mut DocState,
    win_w: i32,
    win_h: i32,
    accent: AccentPalette,
) {
    sc.fill_rect(0, 0, win_w, win_h, accent.bg_base, 255);
    let (vx, vy, vw, vh) = state.view_rect(win_w, win_h);
    let find_t = state.springs.get(SP_FINDBAR).clamp(0.0, 1.0);
    if state.doc.is_none() {
        draw_welcome(sc, fonts, state, win_w, win_h, accent);
        draw_toolbar(sc, fonts, state, win_w, accent);
    } else {
        draw_viewport(sc, fonts, state, vx, vy, vw, vh, accent);
        if state.find_open || find_t > 0.01 {
            draw_findbar(sc, fonts, state, vx, vw, find_t, accent);
        }
        // Paint seamless content headerbar before full-height sidebar so split line runs top-to-bottom.
        draw_toolbar(sc, fonts, state, win_w, accent);
        let sidebar_t = state
            .springs
            .get_or(SP_SIDEBAR_SLIDE, if state.sidebar_open { 1.0 } else { 0.0 })
            .clamp(0.0, 1.0);
        if state.sidebar_open || sidebar_t > 0.01 {
            let offset_x = -((1.0 - sidebar_t) * SIDEBAR_W as f32).round() as i32;
            draw_sidebar_at(sc, fonts, state, offset_x, 0, win_h - STATUS_H, sidebar_t, accent);
        }
    }

    draw_status(sc, fonts, state, win_w, win_h, accent);

    if state.show_info {
        draw_info_modal(sc, fonts, state, win_w, win_h, accent);
    }
    if state.password_prompt.is_some() {
        draw_password_modal(sc, fonts, state, win_w, win_h, accent);
    }
    if let Some((ref dlg, _)) = state.dialog {
        dlg.draw(sc, fonts, win_w, win_h, accent);
    }
}

fn draw_toolbar(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    state: &DocState,
    win_w: i32,
    accent: AccentPalette,
) {
    // Seamless flat content headerbar (#222226, no bottom border line)
    sc.fill_rect(0, 0, win_w, TOOLBAR_H, accent.bg_base, 255);
    let btns = toolbar_buttons(win_w, state);
    let total_pages = state
        .doc
        .as_ref()
        .map(|d| match &d.content {
            DocContent::Spreadsheet { sheets } => sheets.len().max(1),
            _ => d.meta.page_count.max(1),
        })
        .unwrap_or(1);
    let cur = match state.doc.as_ref().map(|d| &d.content) {
        Some(DocContent::Spreadsheet { .. }) => state.cur_sheet + 1,
        _ => state.cur_page + 1,
    };

    let press_dy = (state.springs.get(SP_BTN_PRESS).clamp(0.0, 1.0) * 1.5).round() as i32;
    let page_hint = state.springs.get(SP_PAGE_HINT).clamp(0.0, 1.0);
    for button in btns {
        let id = button.action;
        let hov = state.hover == HoverZone::Tool(id);
        let mut bounds = button.bounds;
        if state.pressed == HoverZone::Tool(id) {
            bounds.y += press_dy;
        }
        let active = match id {
            1 => state.sidebar_open,
            5 => state.zoom_mode == ZoomMode::FitWidth,
            6 => state.zoom_mode == ZoomMode::FitPage,
            10 => state.night_visual || state.paper_reflow,
            11 => state.find_open,
            14 => state.bookmarks.contains(&state.current_index()),
            15 => state.show_info,
            _ => false,
        };
        let symbol = match id {
            0 => Some(Symbol::Folder),
            1 => Some(if state.sidebar_open { Symbol::PanelClose } else { Symbol::PanelOpen }),
            2 => Some(Symbol::ChevronLeft), 3 => Some(Symbol::ChevronRight),
            4 => Some(Symbol::ZoomOut), 5 | 6 => Some(Symbol::Fit),
            7 => Some(Symbol::ActualSize), 8 => Some(Symbol::ZoomIn),
            9 => Some(Symbol::RotateRight), 11 => Some(Symbol::Search),
            12 => Some(Symbol::Copy), 14 => Some(Symbol::Bookmark), 15 => Some(Symbol::Info),
            _ => None,
        };
        if let Some(symbol) = symbol {
            draw_icon_btn(sc, fonts, bounds, "", symbol, hov, active, accent);
        } else {
            draw_flat_btn(
                sc,
                fonts,
                bounds.x,
                bounds.y,
                bounds.width,
                bounds.height,
                button.label,
                hov,
                active,
                accent,
            );
        }
        if id == 2 {
            let Rect { x, y: by, width, height: bh } = button.bounds;
            let px = x + width + 5;
            sc.fill_rounded_rect(px, by, 72, bh, adwaita::RADIUS_SM, 0x36363A, 255);
            if page_hint > 0.02 {
                let pill_brd = state_layer(0x36363A, accent.primary, (page_hint * 85.0).round() as u32);
                sc.stroke_rounded_rect(px, by, 72, bh, adwaita::RADIUS_SM, pill_brd, 215);
            }
            let txt = format!("{} / {}", cur, total_pages);
            let tw = sc.measure_text(fonts, &txt, 11.0);
            sc.draw_text(fonts, &txt, px + (72 - tw) / 2, by + 17, 11.0, 0xFFFFFF);
        }
    }
}

fn findbar_layout(win_w: i32, fy: i32) -> (Rect, Rect, Rect, Rect, Option<i32>) {
    let close_x = (win_w - 68).max(12);
    let close_r = Rect::new(close_x, fy, 56.min((win_w - 24).max(40)), 26);
    if win_w >= 460 {
        let in_r = Rect::new(12, fy, 256, 26);
        let prev_r = Rect::new(276, fy, 30, 26);
        let next_r = Rect::new(312, fy, 30, 26);
        let sum_x = if close_x - 354 >= 64 { Some(354) } else { None };
        (in_r, prev_r, next_r, close_r, sum_x)
    } else {
        let next_x = (close_r.x - 36).max(12);
        let prev_x = (next_x - 36).max(12);
        let in_w = (prev_x - 20).max(60);
        let in_r = Rect::new(12, fy, in_w, 26);
        let prev_r = Rect::new(prev_x, fy, 30, 26);
        let next_r = Rect::new(next_x, fy, 30, 26);
        (in_r, prev_r, next_r, close_r, None)
    }
}

fn draw_findbar(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    state: &DocState,
    x0: i32,
    width: i32,
    find_t: f32,
    accent: AccentPalette,
) {
    let slide_y = TOOLBAR_H - ((1.0 - find_t) * FINDBAR_H as f32).round() as i32;
    sc.fill_rect(x0, slide_y, width, FINDBAR_H, accent.bg_base, 255);
    sc.fill_rect(x0, slide_y + FINDBAR_H - 1, width, 1, 0xFFFFFF, 20);
    let fy = slide_y + 4;
    let press_dy = (state.springs.get(SP_BTN_PRESS).clamp(0.0, 1.0) * 1.5).round() as i32;
    let (mut in_r, mut prev_r, mut next_r, mut close_r, sum_x) = findbar_layout(width, fy);
    in_r.x += x0;
    prev_r.x += x0;
    next_r.x += x0;
    close_r.x += x0;
    if state.pressed == HoverZone::FindPrev { prev_r.y += press_dy; }
    if state.pressed == HoverZone::FindNext { next_r.y += press_dy; }
    if state.pressed == HoverZone::FindClose { close_r.y += press_dy; }
    draw_icon_input(sc, fonts, in_r, &state.find_query, "Search document text...", Symbol::Search, state.find_focused, accent);
    draw_icon_btn(sc, fonts, prev_r, "", Symbol::ChevronLeft, state.hover == HoverZone::FindPrev, false, accent);
    draw_icon_btn(sc, fonts, next_r, "", Symbol::ChevronRight, state.hover == HoverZone::FindNext, false, accent);
    if let Some(sx_rel) = sum_x {
        let sx = x0 + sx_rel;
        let summary = if state.find_query.is_empty() {
            "Type to search".to_string()
        } else if state.find_hits.is_empty() {
            "No matches".to_string()
        } else {
            format!("Hit {} of {}", state.find_cursor + 1, state.find_hits.len())
        };
        let max_sum = (close_r.x - sx - 10).max(0);
        let sum_t = sc.truncate_text(fonts, &summary, 11.5, max_sum);
        sc.draw_text(fonts, &sum_t, sx, fy + 17, 11.5, accent.text_secondary);
    }
    draw_btn(sc, fonts, close_r.x, close_r.y, close_r.width, close_r.height, "Close", state.hover == HoverZone::FindClose, false, accent);
}

fn draw_welcome(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    state: &DocState,
    win_w: i32,
    win_h: i32,
    accent: AccentPalette,
) {
    let card = welcome_rect(win_w, win_h);
    let (cx, cy, cw, ch) = (card.x, card.y, card.width, card.height);
    // Borderless tonal card (#303034, 12px radius)
    sc.fill_rounded_rect(cx, cy, cw, ch, adwaita::RADIUS_MD, 0x303034, 255);

    draw_icon_badge(sc, Rect::new(cx + 28, cy + 16, 40, 40), Symbol::FileText, true, accent.soft_bg, accent.soft_fg, 22);
    let title = sc.truncate_text_bold(fonts, "RustX Documents", 19.0, (cw - 104).max(80));
    sc.draw_text_bold(fonts, &title, cx + 78, cy + 43, 19.0, accent.text_primary);
    let sub = sc.truncate_text(
        fonts,
        "Universal document, office, spreadsheet, presentation & e-book reader",
        12.0,
        (cw - 56).max(80),
    );
    sc.draw_text(fonts, &sub, cx + 28, cy + 72, 12.0, accent.text_secondary);
    let btn_y = if state.error_msg.is_some() { cy + 132 } else { cy + 124 }.min(cy + ch - 40);
    let err_y = (btn_y - 30).min(cy + 102);
    if state.error_msg.is_none() || err_y >= cy + 98 {
        let fmts = sc.truncate_text(
            fonts,
            "PDF · DOCX · ODT · RTF · XLSX/ODS/CSV · PPTX/ODP · EPUB · FB2 · CBZ · MD · HTML · XPS",
            11.0,
            (cw - 56).max(80),
        );
        sc.draw_text(fonts, &fmts, cx + 28, cy + 94, 11.0, accent.soft_fg);
    }
    if let Some(ref err) = state.error_msg {
        sc.fill_rounded_rect(cx + 28, err_y, (cw - 56).max(80), 24, adwaita::RADIUS_SM, accent.danger_bg, 255);
        let msg = sc.truncate_text(fonts, err, 11.0, (cw - 72).max(60));
        sc.draw_text(fonts, &msg, cx + 36, err_y + 16, 11.0, accent.danger_fg);
    }

    let btn_w = 144.min((cw - 56).max(100));
    draw_primary_btn(
        sc,
        fonts,
        cx + 28,
        btn_y,
        btn_w,
        32,
        "Open Document...",
        state.hover == HoverZone::WelcomeOpen,
        accent,
    );

    let vis_rec = visible_recent_count(ch, state.recent.len());
    if ch >= 220 {
        sc.draw_text_bold(fonts, "Recent Documents", cx + 28, cy + 184, 12.5, accent.text_primary);
        let rec_y = cy + 194;
        if state.recent.is_empty() {
            sc.draw_text(fonts, "No recent documents yet.", cx + 28, rec_y + 20, 11.5, accent.text_muted);
        } else if vis_rec > 0 {
            let list_w = cw - 48;
            let list_h = (vis_rec as i32) * 34;
            sc.fill_rounded_rect(cx + 24, rec_y, list_w, list_h, adwaita::RADIUS_MD, 0x26262A, 255);
            for (i, p) in state.recent.iter().take(vis_rec).enumerate() {
                let ry = rec_y + (i as i32) * 34;
                let hov = state.hover == HoverZone::RecentItem(i);
                if hov {
                    let tr = if i == 0 { adwaita::RADIUS_MD } else { 0 };
                    let br = if i + 1 == vis_rec { adwaita::RADIUS_MD } else { 0 };
                    sc.fill_rounded_rect_corners(cx + 24, ry, list_w, 34, tr, tr, br, br, 0xFFFFFF, 18);
                }
                if i + 1 < vis_rec {
                    sc.fill_rect(cx + 36, ry + 33, list_w - 24, 1, 0xFFFFFF, 20);
                }
                draw_symbol_state(sc, Symbol::FileText, false, cx + 40, ry + 17, 15, accent.soft_fg);
                let name = std::path::Path::new(p)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(p);
                let line = format!("{}  —  {}", name, p);
                let disp = sc.truncate_text(fonts, &line, 11.5, (list_w - 46).max(40));
                sc.draw_text(fonts, &disp, cx + 56, ry + 21, 11.5, accent.text_primary);
            }
        }
    }
}

fn draw_sidebar_at(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    state: &DocState,
    x0: i32,
    y0: i32,
    y1: i32,
    slide_t: f32,
    accent: AccentPalette,
) {
    let h = y1 - y0;
    if slide_t > 0.01 && slide_t < 0.99 {
        sc.fill_rect(x0 + SIDEBAR_W, y0, 6, h, 0x000000, (slide_t * 48.0).round() as u8);
    }
    // Full-height GNOME 47/48 Nautilus-style sidebar (#2E2E32) + crisp 1px dark vertical divider (#18181B)
    sc.fill_rect(x0, y0, SIDEBAR_W, h, 0x2E2E32, 255);
    sc.fill_rect(x0 + SIDEBAR_W - 1, y0, 1, h, 0x18181B, 255);

    // Integrated sidebar headerbar (no divider line beneath; flat monochrome Ref 3 icons)
    let press_dy = (state.springs.get(SP_BTN_PRESS).clamp(0.0, 1.0) * 1.5).round() as i32;
    let (mut find_r, mut close_r) = sidebar_header_rects(x0);
    if state.pressed == HoverZone::Tool(11) { find_r.y += press_dy; }
    if state.pressed == HoverZone::Tool(1) { close_r.y += press_dy; }
    if state.find_open {
        sc.fill_rounded_rect(find_r.x, find_r.y, find_r.width, find_r.height, adwaita::RADIUS_SM, 0xFFFFFF, 28);
    } else if state.hover == HoverZone::Tool(11) {
        sc.fill_rounded_rect(find_r.x, find_r.y, find_r.width, find_r.height, adwaita::RADIUS_SM, 0xFFFFFF, 16);
    }
    draw_symbol_state(sc, Symbol::Search, state.find_open, find_r.x + find_r.width / 2, find_r.y + find_r.height / 2, 16, 0xFFFFFF);
    let sb_title = "Documents";
    let tw_title = sc.measure_text_bold(fonts, sb_title, 13.0);
    sc.draw_text_bold(fonts, sb_title, x0 + (SIDEBAR_W - 1 - tw_title) / 2, y0 + 27, 13.0, 0xFFFFFF);
    if state.hover == HoverZone::Tool(1) {
        sc.fill_rounded_rect(close_r.x, close_r.y, close_r.width, close_r.height, adwaita::RADIUS_SM, 0xFFFFFF, 16);
    }
    draw_symbol_state(sc, Symbol::PanelClose, false, close_r.x + close_r.width / 2, close_r.y + close_r.height / 2, 16, 0xFFFFFF);

    // Neutral segmented toggle (track #3A3A3E, active segment #555559, no blue fill)
    let seg_x = x0 + 10;
    let seg_y = y0 + TOOLBAR_H + 6;
    let seg_w = SIDEBAR_W - 21;
    let seg_h = 26;
    let tw = seg_w / 3;
    sc.fill_rounded_rect(seg_x, seg_y, seg_w, seg_h, adwaita::RADIUS_SM, 0x3A3A3E, 255);

    let tab_pos = state.springs.get(SP_SIDEBAR_TAB).clamp(0.0, 2.0);
    let ind_x = seg_x + 2 + (tab_pos * tw as f32).round() as i32;
    let ind_w = tw - 4;
    sc.fill_rounded_rect(ind_x, seg_y + 2, ind_w, seg_h - 4, 7, 0x555559, 255);

    let tabs = [
        (SidebarTab::Contents, "TOC"),
        (SidebarTab::Pages, "Pages"),
        (SidebarTab::Bookmarks, "Marks"),
    ];
    for (i, &(tab, lbl)) in tabs.iter().enumerate() {
        let tx = seg_x + (i as i32) * tw;
        let selected = state.sidebar_tab == tab;
        let hovered = state.hover == HoverZone::SidebarTab(tab);
        if !selected && hovered {
            sc.fill_rounded_rect(tx + 2, seg_y + 2, tw - 4, seg_h - 4, 7, 0xFFFFFF, 18);
        }
        let lw = sc.measure_text_w(fonts, lbl, 11.0, selected);
        sc.draw_text_w(
            fonts,
            lbl,
            tx + (tw - lw) / 2,
            seg_y + 17,
            11.0,
            if selected { 0xFFFFFF } else { accent.text_secondary },
            selected,
        );
    }

    // Horizontal section divider hairline (rgba(255,255,255,0.08))
    sc.fill_rect(x0 + 10, y0 + TOOLBAR_H + 40, SIDEBAR_W - 21, 1, 0xFFFFFF, 20);

    let Some(ref doc) = state.doc else { return };
    let list_y = y0 + TOOLBAR_H + 48;
    let vis = ((h - TOOLBAR_H - 54) / 28).max(1) as usize;
    let entries: Vec<String> = match state.sidebar_tab {
        SidebarTab::Contents => doc
            .toc
            .iter()
            .map(|t| format!("{}{}", "  ".repeat((t.level as usize).saturating_sub(1)), t.title))
            .collect(),
        SidebarTab::Pages => match &doc.content {
            DocContent::Spreadsheet { sheets } => sheets.iter().map(|s| s.name.clone()).collect(),
            DocContent::Slides(slides) => slides
                .iter()
                .enumerate()
                .map(|(i, s)| format!("{}. {}", i + 1, s.title))
                .collect(),
            DocContent::RasterPages { labels, .. } => labels
                .iter()
                .enumerate()
                .map(|(i, l)| format!("{}. {}", i + 1, l))
                .collect(),
            _ => (0..doc.meta.page_count.max(1))
                .map(|i| format!("Page {}", i + 1))
                .collect(),
        },
        SidebarTab::Bookmarks => state
            .bookmarks
            .iter()
            .map(|b| format!("Bookmark Page {}", b + 1))
            .collect(),
    };

    if entries.is_empty() {
        sc.draw_text(fonts, "No items", x0 + 18, list_y + 20, 11.5, accent.text_muted);
        return;
    }

    for row in 0..vis {
        let idx = state.sidebar_scroll + row;
        let Some(lbl) = entries.get(idx) else { break };
        let ry = list_y + (row as i32) * 28;
        let hov = state.hover == HoverZone::SidebarRow(idx);
        let active = match state.sidebar_tab {
            SidebarTab::Pages => idx == state.current_index(),
            SidebarTab::Bookmarks => state.bookmarks.get(idx).copied() == Some(state.current_index()),
            SidebarTab::Contents => false,
        };
        if active {
            // Soft neutral translucent grey pill (rgba(255,255,255,0.11), 9px radius, no blue fill)
            sc.fill_rounded_rect(x0 + 8, ry + 1, SIDEBAR_W - 22, 24, adwaita::RADIUS_SM, 0xFFFFFF, 28);
        } else if hov {
            sc.fill_rounded_rect(x0 + 8, ry + 1, SIDEBAR_W - 22, 24, adwaita::RADIUS_SM, 0xFFFFFF, 16);
        }
        let disp = sc.truncate_text(fonts, lbl, 11.2, SIDEBAR_W - 36);
        sc.draw_text_w(
            fonts,
            &disp,
            x0 + 16,
            ry + 17,
            11.2,
            if active { 0xFFFFFF } else { accent.text_primary },
            active,
        );
    }
    draw_vscrollbar(
        sc,
        x0 + SIDEBAR_W - 9,
        list_y,
        h - TOOLBAR_H - 54,
        entries.len() as i32,
        vis as i32,
        state.sidebar_scroll as i32,
        accent,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_viewport(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    state: &mut DocState,
    vx: i32,
    vy: i32,
    vw: i32,
    vh: i32,
    accent: AccentPalette,
) {
    let sc_scale = sc.scale;
    state.ensure_reflow_layout(fonts, sc_scale, vw);

    let Some(ref doc) = state.doc else { return };
    match &doc.content {
        DocContent::Pdf(_) | DocContent::RasterPages { .. } => {
            draw_visual_page(sc, fonts, state, vx, vy, vw, vh, accent);
        }
        DocContent::Slides(slides) => {
            if let Some(slide) = slides.get(state.cur_page) {
                draw_slide_view(sc, fonts, slide, state.cur_page, slides.len(), state.night_visual, vx, vy, vw, vh, accent);
            }
        }
        DocContent::Reflow { .. } => {
            draw_reflow_view(sc, fonts, state, vx, vy, vw, vh, accent);
        }
        DocContent::Spreadsheet { sheets } => {
            if let Some(sheet) = sheets.get(state.cur_sheet) {
                draw_spreadsheet_view(sc, fonts, sheets, sheet, state, vx, vy, vw, vh, accent);
            }
        }
        DocContent::NeedsExternalTool { format, message, .. } => {
            let phase = if state.springs.reduced_motion {
                0.0
            } else {
                state.spinner_start.elapsed().as_secs_f32() * 5.0
            };
            draw_missing_tool_card(sc, fonts, format, message, state.installing_tool, phase, state.hover == HoverZone::InstallToolBtn, vx, vy, vw, vh, accent);
        }
    }
}

fn draw_visual_page(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    state: &DocState,
    vx: i32,
    vy: i32,
    vw: i32,
    vh: i32,
    accent: AccentPalette,
) {
    sc.fill_rect(vx, vy, vw, vh, accent.bg_deep, 255);
    let key = state.desired_page_key(vw, vh);
    let img = state
        .page_cache
        .get(&key)
        .or_else(|| state.current_cached_image(vw, vh));
    let Some(img) = img else {
        let cw = 256.min((vw - 24).max(160));
        let ch = if state.render_error.is_none() { 68 } else { 48 };
        let cx = vx + (vw - cw) / 2;
        let cy = vy + (vh - ch) / 2;
        sc.fill_rounded_rect(cx, cy, cw, ch, adwaita::RADIUS_MD, 0x303034, 255);
        let msg = match state.render_error.as_deref() {
            Some(err) => sc.truncate_text(fonts, err, 12.0, cw - 28),
            None => format!("Rendering page {}...", state.cur_page + 1),
        };
        if state.render_error.is_none() {
            let phase = if state.springs.reduced_motion {
                0.0
            } else {
                state.spinner_start.elapsed().as_secs_f32() * 5.0
            };
            draw_spinner(sc, vx + vw / 2, cy + 24, 10.0, phase, accent);
            let tw = sc.measure_text(fonts, &msg, 12.0);
            sc.draw_text(fonts, &msg, vx + (vw - tw) / 2, cy + 52, 12.0, accent.text_primary);
        } else {
            let tw = sc.measure_text(fonts, &msg, 12.0);
            sc.draw_text(fonts, &msg, vx + (vw - tw) / 2, cy + 29, 12.0, accent.text_primary);
        }
        return;
    };

    let (disp_w, disp_h) = match state.doc.as_ref().map(|d| &d.content) {
        Some(DocContent::Pdf(_)) => {
            // PDF is already rendered at effective_visual_zoom relative to 72pt dims; adjust if stale zoom
            let z = state.effective_visual_zoom(vw, vh);
            let k_z = (key.zoom_milli as f32 / 1000.0).max(0.2);
            let ratio = z / k_z;
            (
                ((img.width as f32) * ratio).round().max(10.0) as i32,
                ((img.height as f32) * ratio).round().max(10.0) as i32,
            )
        }
        _ => {
            let iw = img.width.max(1) as f32;
            let ih = img.height.max(1) as f32;
            let s = match state.zoom_mode {
                ZoomMode::FitWidth => ((vw - 36).max(80) as f32 / iw).clamp(0.15, 4.0),
                ZoomMode::FitPage => ((vw - 36).max(80) as f32 / iw).min((vh - 28).max(80) as f32 / ih).clamp(0.15, 4.0),
                ZoomMode::Custom(z) => z.clamp(0.15, 4.0),
            };
            ((iw * s).round().max(12.0) as i32, (ih * s).round().max(12.0) as i32)
        }
    };

    let dx = if disp_w <= vw - 24 {
        vx + (vw - disp_w) / 2
    } else {
        let max_sx = disp_w - vw + 24;
        vx + 12 - state.scroll_x.clamp(0, max_sx)
    };
    let dy = if disp_h <= vh - 24 {
        vy + (vh - disp_h) / 2
    } else {
        let max_sy = disp_h - vh + 24;
        vy + 12 - state.scroll_y.clamp(0, max_sy)
    };

    sc.fill_rect(dx + 4, dy + 6, disp_w, disp_h, 0x000000, 110);
    sc.blit_rgba_scaled_clipped(
        dx,
        dy,
        disp_w,
        disp_h,
        img.width,
        img.height,
        &img.rgba,
        false,
        vx,
        vy,
        vw,
        vh,
    );
    sc.stroke_rounded_rect(dx.max(vx), dy.max(vy), disp_w.min(vw), disp_h.min(vh), 2, accent.border_subtle, 180);

    if disp_h > vh - 24 {
        draw_vscrollbar(sc, vx + vw - 9, vy + 4, vh - 8, disp_h + 24, vh, state.scroll_y, accent);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_slide_view(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    slide: &Slide,
    idx: usize,
    total: usize,
    light_deck: bool,
    vx: i32,
    vy: i32,
    vw: i32,
    vh: i32,
    accent: AccentPalette,
) {
    sc.fill_rect(vx, vy, vw, vh, accent.bg_deep, 255);
    let has_notes = !slide.notes.trim().is_empty();
    let notes_h = if has_notes { 64 } else { 0 };
    let avail_w = (vw - 44).max(320);
    let avail_h = (vh - 36 - notes_h).max(200);
    let sw = avail_w.min((avail_h as f32 * 16.0 / 9.0) as i32);
    let sh = ((sw as f32) * 9.0 / 16.0) as i32;
    let sx = vx + (vw - sw) / 2;
    let sy = vy + (vh - notes_h - sh) / 2;

    let (bg, brd, fg, fg_dim) = if light_deck {
        (
            adwaita::light::VIEW_BG_COLOR,
            adwaita::light::BORDER_COLOR,
            adwaita::light::WINDOW_FG_COLOR,
            adwaita::light::DIM_LABEL_COLOR,
        )
    } else {
        (accent.surface_elevated, accent.border_subtle, accent.text_primary, accent.text_secondary)
    };
    let paper_accent = if light_deck && !accent.is_light() {
        AccentPalette::from_seed_with_scheme(accent.primary, accent.name, ColorScheme::Light)
    } else {
        accent
    };
    sc.fill_rounded_rect(sx + 4, sy + 6, sw, sh, 12, 0x000000, 120);
    sc.fill_rounded_rect(sx, sy, sw, sh, 12, bg, 255);
    sc.stroke_rounded_rect(sx, sy, sw, sh, 12, brd, 255);
    sc.fill_rect(sx, sy + 10, 5, 42, paper_accent.primary, 255);

    let title_disp = sc.truncate_text_bold(fonts, &slide.title, 20.0, sw - 70);
    sc.draw_text_bold(fonts, &title_disp, sx + 28, sy + 42, 20.0, fg);
    sc.fill_rect(sx + 28, sy + 56, sw - 56, 1, brd, 220);

    let badge = format!("Slide {} / {}", idx + 1, total);
    let bw = sc.measure_text(fonts, &badge, 10.5);
    sc.draw_text(fonts, &badge, sx + sw - bw - 22, sy + 38, 10.5, fg_dim);

    let mut cy = sy + 88;
    for blk in &slide.blocks {
        if cy > sy + sh - 24 {
            break;
        }
        match blk {
            DocBlock::ListItem { spans, .. } | DocBlock::Paragraph(spans) => {
                let indent = sx + 32 + (*depth_of_blk(blk) as i32) * 20;
                let txt = spans_plain_text(spans);
                let lines = wrap_plain(sc, fonts, &txt, 14.0, false, (sx + sw - indent - 28).max(120));
                for (li, line) in lines.into_iter().enumerate() {
                    if cy > sy + sh - 22 {
                        break;
                    }
                    if li == 0 {
                        sc.fill_circle(indent - 10, cy - 4, 3.0, paper_accent.primary, 255);
                    }
                    sc.draw_text(fonts, &line, indent, cy, 14.0, fg);
                    cy += 22;
                }
                cy += 6;
            }
            DocBlock::Table { headers, rows } => {
                let cols = headers.len().max(1);
                let cw = (sw - 60) / cols as i32;
                for (ci, h) in headers.iter().enumerate() {
                    let hx = sx + 30 + (ci as i32) * cw;
                    sc.fill_rect(hx, cy - 16, cw - 2, 22, paper_accent.soft_bg, 220);
                    let hd = sc.truncate_text_bold(fonts, h, 11.5, cw - 8);
                    sc.draw_text_bold(fonts, &hd, hx + 4, cy, 11.5, paper_accent.soft_fg);
                }
                cy += 24;
                for r in rows.iter().take(6) {
                    if cy > sy + sh - 20 {
                        break;
                    }
                    for (ci, val) in r.iter().take(cols).enumerate() {
                        let cx = sx + 30 + (ci as i32) * cw;
                        let vd = sc.truncate_text(fonts, val, 11.5, cw - 8);
                        sc.draw_text(fonts, &vd, cx + 4, cy, 11.5, fg);
                    }
                    cy += 22;
                }
                cy += 8;
            }
            DocBlock::Image { width, height, rgba, .. } => {
                let mw = (sw / 2).max(160);
                let mh = (sy + sh - cy - 16).max(80).min(240);
                sc.blit_rgba_scaled_fit(sx + sw - mw - 24, cy - 10, mw, mh, *width, *height, rgba, false);
                cy += mh + 8;
            }
            _ => {}
        }
    }

    if has_notes {
        let ny = vy + vh - notes_h + 4;
        sc.fill_rounded_rect(vx + 16, ny, vw - 32, notes_h - 10, adwaita::RADIUS_MD, accent.surface, 255);
        sc.stroke_rounded_rect(vx + 16, ny, vw - 32, notes_h - 10, adwaita::RADIUS_MD, accent.border_hairline, 210);
        sc.draw_text_bold(fonts, "Speaker Notes:", vx + 28, ny + 20, 11.0, accent.soft_fg);
        let nd = sc.truncate_text(fonts, &slide.notes.replace('\n', "  "), 11.0, vw - 60);
        sc.draw_text(fonts, &nd, vx + 28, ny + 40, 11.0, accent.text_secondary);
    }
}

fn depth_of_blk(b: &DocBlock) -> &u8 {
    match b {
        DocBlock::ListItem { depth, .. } => depth,
        _ => &0,
    }
}

fn draw_reflow_view(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    state: &DocState,
    vx: i32,
    vy: i32,
    vw: i32,
    vh: i32,
    accent: AccentPalette,
) {
    let paper = state.paper_reflow;
    let (bg_outer, bg_sheet, brd, fg_main, fg_dim, code_bg) = if paper {
        (0xDFDCD3, 0xF7F5EE, 0xD0CCC0, 0x1E293B, 0x475569, 0xECE8DD)
    } else {
        (accent.bg_deep, accent.bg_base, accent.border_hairline, accent.text_primary, accent.text_secondary, accent.input_bg)
    };
    let paper_accent = if paper && !accent.is_light() {
        AccentPalette::from_seed_with_scheme(accent.primary, accent.name, ColorScheme::Light)
    } else {
        accent
    };

    sc.fill_rect(vx, vy, vw, vh, bg_outer, 255);
    let sheet_w = (vw - 48).clamp(320, 820);
    let sx = vx + (vw - sheet_w) / 2;
    sc.fill_rect(sx, vy, sheet_w, vh, bg_sheet, 255);
    sc.fill_rect(sx, vy, 1, vh, brd, 255);
    sc.fill_rect(sx + sheet_w - 1, vy, 1, vh, brd, 255);

    let z = state.zoom_val.clamp(0.65, 2.0);
    let q = state.find_query.trim().to_lowercase();
    let cur_hit_blk = state.find_hits.get(state.find_cursor).copied();

    for item in &state.reflow_layout.items {
        let top = vy + item.y - state.reflow_scroll;
        let bot = top + item.h;
        if bot < vy || top > vy + vh {
            continue;
        }
        match &item.line {
            LayoutLine::Heading { block_idx, level, text } => {
                let px = match level {
                    1 => 22.0,
                    2 => 18.0,
                    3 => 15.5,
                    _ => 13.5,
                } * z;
                if !q.is_empty() && text.to_lowercase().contains(&q) {
                    sc.fill_rounded_rect(
                        sx + 10,
                        top,
                        sheet_w - 20,
                        item.h,
                        4,
                        if cur_hit_blk == Some(*block_idx) { paper_accent.soft_bg } else { paper_accent.primary },
                        if cur_hit_blk == Some(*block_idx) { 180 } else { 70 },
                    );
                }
                sc.draw_text_bold(fonts, text, sx + 14, top + (px * 1.1) as i32, px, if *level == 1 { paper_accent.soft_fg } else { fg_main });
            }
            LayoutLine::TextLine { block_idx, indent, marker, quote, spans } => {
                let px = if *quote { 12.0 } else { 12.5 } * z;
                let tx_start = sx + 14 + *indent;
                let line_txt = spans_plain_text(spans).to_lowercase();
                if !q.is_empty() && line_txt.contains(&q) {
                    sc.fill_rounded_rect(
                        tx_start - 4,
                        top,
                        sheet_w - 28 - *indent,
                        item.h,
                        4,
                        if cur_hit_blk == Some(*block_idx) { paper_accent.soft_bg } else { paper_accent.primary },
                        if cur_hit_blk == Some(*block_idx) { 170 } else { 65 },
                    );
                }
                if *quote {
                    sc.fill_rect(sx + 16, top, 3, item.h, paper_accent.primary, 220);
                }
                if let Some(m) = marker {
                    sc.draw_text_bold(fonts, m, tx_start - 16, top + (px * 1.1) as i32, px, paper_accent.soft_fg);
                }
                let mut cx = tx_start;
                for sp in spans {
                    let sw = sc.measure_text_w(fonts, &sp.text, px, sp.bold);
                    if sp.code {
                        sc.fill_rounded_rect(cx - 2, top + 2, sw + 4, item.h - 4, 4, code_bg, 230);
                    }
                    let col = if sp.link {
                        paper_accent.soft_fg
                    } else if *quote {
                        fg_dim
                    } else {
                        fg_main
                    };
                    sc.draw_text_w(fonts, &sp.text, cx, top + (px * 1.1) as i32, px, col, sp.bold);
                    if sp.strike {
                        sc.fill_rect(cx, top + item.h / 2, sw, 1, fg_dim, 220);
                    }
                    cx += sw;
                }
            }
            LayoutLine::CodeLine { block_idx, header, text } => {
                let hit = !q.is_empty() && text.to_lowercase().contains(&q);
                sc.fill_rect(
                    sx + 14,
                    top,
                    sheet_w - 28,
                    item.h,
                    if hit && cur_hit_blk == Some(*block_idx) {
                        paper_accent.soft_bg
                    } else if hit {
                        paper_accent.primary
                    } else {
                        code_bg
                    },
                    if hit && cur_hit_blk != Some(*block_idx) { 80 } else { 255 },
                );
                if let Some(lang) = header {
                    sc.draw_text_bold(fonts, lang, sx + sheet_w - 72, top + 13, 9.5, paper_accent.soft_fg);
                }
                let disp = sc.truncate_text(fonts, text, 11.2 * z, sheet_w - 50);
                sc.draw_text(fonts, &disp, sx + 24, top + (11.2 * z * 1.15) as i32, 11.2 * z, fg_main);
            }
            LayoutLine::TableRow { block_idx, is_header, cells } => {
                let cols = cells.len().max(1);
                let tw = (sheet_w - 28) / cols as i32;
                let row_hit = !q.is_empty() && cells.iter().any(|c| c.to_lowercase().contains(&q));
                for (ci, c) in cells.iter().enumerate() {
                    let cx = sx + 14 + (ci as i32) * tw;
                    let cell_bg = if *is_header || (row_hit && cur_hit_blk == Some(*block_idx)) {
                        paper_accent.soft_bg
                    } else {
                        bg_sheet
                    };
                    sc.fill_rect(cx, top, tw, item.h, cell_bg, if *is_header || row_hit { 200 } else { 255 });
                    sc.stroke_rounded_rect(cx, top, tw, item.h, 0, brd, 220);
                    let disp = sc.truncate_text_w(fonts, c, 11.2 * z, tw - 10, *is_header);
                    sc.draw_text_w(
                        fonts,
                        &disp,
                        cx + 6,
                        top + (item.h + 8) / 2,
                        11.2 * z,
                        if *is_header { paper_accent.soft_fg } else { fg_main },
                        *is_header,
                    );
                }
            }
            LayoutLine::Image { w, h, src_w, src_h, rgba, caption, .. } => {
                let ix = sx + (sheet_w - *w) / 2;
                sc.blit_rgba_scaled_clipped(ix, top + 4, *w, *h, *src_w, *src_h, rgba, false, sx, vy, sheet_w, vh);
                if !caption.is_empty() {
                    let cw = sc.measure_text(fonts, caption, 10.5);
                    sc.draw_text(fonts, caption, sx + (sheet_w - cw) / 2, top + *h + 20, 10.5, fg_dim);
                }
            }
            LayoutLine::Rule => {
                sc.fill_rect(sx + 16, top + 8, sheet_w - 32, 1, brd, 255);
            }
            LayoutLine::PageBreak(lbl) => {
                sc.fill_rect(sx + 16, top + 16, sheet_w - 32, 1, paper_accent.primary, 120);
                if !lbl.is_empty() {
                    sc.fill_rounded_rect(sx + sheet_w / 2 - 70, top + 6, 140, 20, 10, bg_outer, 255);
                    let dl = sc.truncate_text(fonts, lbl, 10.0, 124);
                    let lw = sc.measure_text(fonts, &dl, 10.0);
                    sc.draw_text(fonts, &dl, sx + (sheet_w - lw) / 2, top + 19, 10.0, fg_dim);
                }
            }
            LayoutLine::Spacer => {}
        }
    }

    draw_vscrollbar(
        sc,
        vx + vw - 9,
        vy + 4,
        vh - 8,
        state.reflow_layout.total_h,
        vh,
        state.reflow_scroll,
        accent,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_spreadsheet_view(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    sheets: &[SheetData],
    sheet: &SheetData,
    state: &DocState,
    vx: i32,
    vy: i32,
    vw: i32,
    vh: i32,
    accent: AccentPalette,
) {
    // Formula / value bar
    sc.fill_rect(vx, vy, vw, FORMULA_H, accent.bg_header, 255);
    sc.fill_rect(vx, vy + FORMULA_H - 1, vw, 1, accent.border_hairline, 255);
    let (sr, sc_col) = state.sel_cell;
    let cell_ref = format!("{}{}", col_alpha_label(sc_col), sr + 1);
    let cell_val = sheet
        .rows
        .get(sr)
        .and_then(|r| r.get(sc_col))
        .map(String::as_str)
        .unwrap_or("");
    sc.fill_rounded_rect(vx + 8, vy + 4, 56, 22, adwaita::RADIUS_XS, accent.soft_bg, 255);
    sc.draw_text_bold(fonts, &cell_ref, vx + 16, vy + 19, 11.0, accent.soft_fg);
    let disp_val = sc.truncate_text(fonts, cell_val, 11.5, vw - 90);
    sc.draw_text(fonts, &disp_val, vx + 74, vy + 19, 11.5, accent.text_primary);

    // Grid
    let gy = vy + FORMULA_H;
    let gh = (vh - FORMULA_H - SHEET_TABS_H).max(CELL_H * 2);
    let gx = vx + ROW_NUM_W;
    let gw = (vw - ROW_NUM_W - 10).max(CELL_W);
    let vis_cols = ((gw + CELL_W - 1) / CELL_W) as usize;
    let vis_rows = (((gh - COL_HEAD_H) + CELL_H - 1) / CELL_H) as usize;

    sc.fill_rect(vx, gy, ROW_NUM_W, COL_HEAD_H, accent.surface_elevated, 255);
    sc.fill_rect(vx, gy + COL_HEAD_H - 1, vw, 1, accent.border_subtle, 255);

    for vc in 0..vis_cols {
        let col_idx = state.sheet_col_scroll + vc;
        let cx = gx + (vc as i32) * CELL_W;
        let cw = CELL_W.min(vx + vw - cx);
        if cw <= 0 {
            break;
        }
        sc.fill_rect(cx, gy, cw, COL_HEAD_H - 1, accent.surface_elevated, 255);
        sc.fill_rect(cx + cw - 1, gy, 1, COL_HEAD_H, accent.border_hairline, 255);
        let lbl = col_alpha_label(col_idx);
        let lw = sc.measure_text_bold(fonts, &lbl, 11.0);
        sc.draw_text_bold(fonts, &lbl, cx + (cw - lw) / 2, gy + 17, 11.0, accent.text_secondary);
    }

    let q = state.find_query.trim().to_lowercase();
    for vr in 0..vis_rows {
        let row_idx = state.sheet_row_scroll + vr;
        let ry = gy + COL_HEAD_H + (vr as i32) * CELL_H;
        if ry >= gy + gh {
            break;
        }
        let rh = CELL_H.min(gy + gh - ry);
        sc.fill_rect(vx, ry, ROW_NUM_W - 1, rh, accent.surface, 255);
        sc.fill_rect(vx, ry + rh - 1, ROW_NUM_W, 1, accent.border_hairline, 255);
        sc.fill_rect(vx + ROW_NUM_W - 1, ry, 1, rh, accent.border_subtle, 255);
        sc.draw_text(fonts, &(row_idx + 1).to_string(), vx + 8, ry + 17, 10.5, accent.text_muted);

        let row_data = sheet.rows.get(row_idx);
        for vc in 0..vis_cols {
            let col_idx = state.sheet_col_scroll + vc;
            let cx = gx + (vc as i32) * CELL_W;
            let cw = CELL_W.min(vx + vw - cx);
            if cw <= 0 {
                break;
            }
            let val = row_data.and_then(|r| r.get(col_idx)).map(String::as_str).unwrap_or("");
            let is_sel = (row_idx, col_idx) == state.sel_cell;
            let is_hdr = row_idx == 0;
            let is_hit = !q.is_empty() && val.to_lowercase().contains(&q);
            let bg = if is_sel {
                accent.soft_bg
            } else if is_hit {
                accent.tertiary
            } else if is_hdr {
                accent.surface_elevated
            } else if row_idx % 2 == 1 {
                accent.bg_sidebar
            } else {
                accent.bg_base
            };
            sc.fill_rect(cx, ry, cw, rh, bg, if is_hit && !is_sel { 85 } else { 255 });
            sc.fill_rect(cx + cw - 1, ry, 1, rh, accent.border_hairline, 255);
            sc.fill_rect(cx, ry + rh - 1, cw, 1, accent.border_hairline, 255);
            if is_sel {
                sc.stroke_rounded_rect(cx, ry, cw - 1, rh - 1, 2, accent.primary, 255);
            }
            if !val.is_empty() {
                let disp = sc.truncate_text_w(fonts, val, 11.0, cw - 10, is_hdr);
                sc.draw_text_w(
                    fonts,
                    &disp,
                    cx + 5,
                    ry + 17,
                    11.0,
                    if is_sel { accent.soft_fg } else { accent.text_primary },
                    is_hdr,
                );
            }
        }
    }

    draw_vscrollbar(
        sc,
        vx + vw - 8,
        gy + COL_HEAD_H,
        gh - COL_HEAD_H,
        sheet.rows.len().max(1) as i32,
        vis_rows as i32,
        state.sheet_row_scroll as i32,
        accent,
    );

    // Sheet tabs bar
    let ty = vy + vh - SHEET_TABS_H;
    sc.fill_rect(vx, ty, vw, SHEET_TABS_H, accent.bg_sidebar, 255);
    sc.fill_rect(vx, ty, vw, 1, accent.border_hairline, 255);
    let mut tx = vx + 10;
    for (i, s) in sheets.iter().enumerate() {
        let tw = (s.name.len() as i32 * 8 + 24).clamp(64, 150);
        if tx + tw > vx + vw - 10 {
            break;
        }
        draw_btn(
            sc,
            fonts,
            tx,
            ty + 3,
            tw,
            24,
            &s.name,
            state.hover == HoverZone::SheetTab(i),
            state.cur_sheet == i,
            accent,
        );
        tx += tw + 6;
    }
    if let Some(ref note) = sheet.truncated_note {
        let nw = sc.measure_text(fonts, note, 10.5);
        sc.draw_text(fonts, note, vx + vw - nw - 12, ty + 19, 10.5, accent.text_muted);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_missing_tool_card(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    format: &str,
    message: &str,
    installing: bool,
    spinner_phase: f32,
    hover: bool,
    vx: i32,
    vy: i32,
    vw: i32,
    vh: i32,
    accent: AccentPalette,
) {
    let cw = 460.min((vw - 32).max(200));
    let ch = 170;
    let cx = vx + (vw - cw) / 2;
    let cy = vy + (vh - ch) / 2;
    sc.fill_rounded_rect(cx, cy, cw, ch, adwaita::RADIUS_MD, 0x303034, 255);
    sc.draw_text_bold(fonts, format, cx + 22, cy + 34, 15.0, accent.text_primary);
    let disp = sc.truncate_text(fonts, message, 11.5, (cw - 44).max(80));
    sc.draw_text(fonts, &disp, cx + 22, cy + 62, 11.5, accent.text_secondary);
    let btn_lbl = if installing { "Installing Helper Tool..." } else { "Install Helper Tool" };
    draw_primary_btn(sc, fonts, cx + cw / 2 - 105, vy + vh / 2 + 36, 210, 34, btn_lbl, hover && !installing, accent);
    if installing {
        draw_spinner(sc, cx + cw / 2 - 122, vy + vh / 2 + 53, 9.0, spinner_phase, accent);
    }
}

fn draw_status(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    state: &DocState,
    win_w: i32,
    win_h: i32,
    accent: AccentPalette,
) {
    let left = if let Some(ref msg) = state.status_msg {
        msg.clone()
    } else if state.loading {
        state.loading_msg.clone()
    } else if let Some(ref doc) = state.doc {
        format!(
            "{} · {} · {}",
            doc.meta.title,
            doc.meta.format,
            fmt_bytes(doc.meta.file_bytes)
        )
    } else {
        "Ready — Open any PDF, Office, Spreadsheet, E-Book or Markdown file".to_string()
    };
    let right = if let Some(ref doc) = state.doc {
        match &doc.content {
            DocContent::Spreadsheet { sheets } => {
                let s = sheets.get(state.cur_sheet);
                format!(
                    "Sheet {}/{} · {} rows",
                    state.cur_sheet + 1,
                    sheets.len(),
                    s.map(|x| x.rows.len()).unwrap_or(0)
                )
            }
            DocContent::Reflow { .. } => {
                format!("{} words · Zoom {}%", doc.meta.word_count, (state.zoom_val * 100.0).round() as i32)
            }
            _ => {
                format!(
                    "Page {} / {} · {}%",
                    state.cur_page + 1,
                    doc.meta.page_count.max(1),
                    (state.zoom_val * 100.0).round() as i32
                )
            }
        }
    } else {
        "RustX Documents v2.1".to_string()
    };
    let fade_t = state.springs.get_or(SP_STATUS_FADE, 1.0).clamp(0.0, 1.0);
    let mut status_accent = accent;
    if fade_t < 0.99 {
        status_accent.text_secondary = state_layer(
            accent.bg_sidebar,
            accent.text_secondary,
            (fade_t * 100.0).round() as u32,
        );
    }
    draw_status_bar(sc, fonts, win_w, win_h, STATUS_H, &left, &right, status_accent);
}

fn draw_info_modal(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    state: &DocState,
    win_w: i32,
    win_h: i32,
    accent: AccentPalette,
) {
    let Some(ref doc) = state.doc else { return };
    let mut bounds = clamped_modal_rect(win_w, win_h, INFO_MODAL_SIZE);
    let dy = state.springs.get(SP_DIALOG).round() as i32;
    bounds.y += dy;
    draw_modal_surface(sc, (win_w, win_h), bounds, accent);
    let Rect { x: bx, y: by, width: bw, height: bh } = bounds;
    sc.draw_text_bold(fonts, "Document Properties", bx + 20, by + 32, 15.0, accent.text_primary);
    sc.fill_rect(bx + 1, by + 44, bw - 2, 1, accent.border_hairline, 255);

    let meta: &DocMetadata = &doc.meta;
    let mut rows = vec![
        ("Title".to_string(), meta.title.clone()),
        ("Format".to_string(), meta.format.clone()),
        ("Author".to_string(), if meta.author.is_empty() { "-".into() } else { meta.author.clone() }),
        ("Subject".to_string(), if meta.subject.is_empty() { "-".into() } else { meta.subject.clone() }),
        ("Pages/Sheets".to_string(), meta.page_count.to_string()),
        ("Word Count".to_string(), meta.word_count.to_string()),
        ("File Size".to_string(), fmt_bytes(meta.file_bytes)),
    ];
    for (k, v) in meta.extra.iter().take(3) {
        rows.push((k.clone(), v.clone()));
    }
    for (i, (k, v)) in rows.iter().take(8).enumerate() {
        let ry = by + 68 + (i as i32) * 24;
        if ry > by + bh - 54 {
            break;
        }
        sc.draw_text(fonts, k, bx + 20, ry, 11.5, accent.text_secondary);
        let dv = sc.truncate_text(fonts, v, 11.5, (bw - 160).max(40));
        sc.draw_text(fonts, &dv, bx + 135, ry, 11.5, accent.text_primary);
    }
    draw_btn(sc, fonts, bx + bw - 96, by + bh - 44, 80, 30, "Close", state.hover == HoverZone::ModalCancel, false, accent);
}

fn draw_password_modal(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    state: &DocState,
    win_w: i32,
    win_h: i32,
    accent: AccentPalette,
) {
    let Some((_, ref pwd, ref err)) = state.password_prompt else { return };
    let mut bounds = clamped_modal_rect(win_w, win_h, PASSWORD_MODAL_SIZE);
    let dy = state.springs.get(SP_DIALOG).round() as i32;
    bounds.y += dy;
    draw_modal_surface(sc, (win_w, win_h), bounds, accent);
    let Rect { x: bx, y: by, width: bw, height: bh } = bounds;
    sc.draw_text_bold(fonts, "Encrypted PDF", bx + 20, by + 32, 15.0, accent.text_primary);
    sc.draw_text(fonts, "Enter password to unlock this document:", bx + 20, by + 56, 11.5, accent.text_secondary);
    let masked: String = "•".repeat(pwd.chars().count());
    draw_input(sc, fonts, bx + 20, by + 76, bw - 40, 32, &masked, "Password...", true, accent);
    if let Some(ref e) = err {
        sc.draw_text(fonts, e, bx + 20, by + 124, 10.5, accent.danger_fg);
    }
    draw_btn(sc, fonts, bx + bw - 196, by + bh - 44, 82, 30, "Cancel", state.hover == HoverZone::ModalCancel, false, accent);
    draw_primary_btn(sc, fonts, bx + bw - 104, by + bh - 44, 88, 30, "Unlock", state.hover == HoverZone::ModalOk, accent);
}

#[test]
fn findbar_layout_never_overlaps_across_widths() {
    for win_w in [320, 360, 400, 459, 460, 520, 900] {
        let (in_r, prev_r, next_r, close_r, _) = findbar_layout(win_w, TOOLBAR_H + 4);
        assert!(in_r.x + in_r.width <= prev_r.x, "input overlaps prev at {win_w}");
        assert!(prev_r.x + prev_r.width <= next_r.x, "prev overlaps next at {win_w}");
        assert!(next_r.x + next_r.width <= close_r.x, "next overlaps close at {win_w}");
        assert!(close_r.x + close_r.width <= win_w, "close overflows at {win_w}");
    }
}
