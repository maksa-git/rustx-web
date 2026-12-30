use rustx_common::cram::CramBlob;
use std::borrow::Cow;
use std::collections::VecDeque;
use vte::{Params, Perform};

pub const DEFAULT_BG: u32 = 0x1D1D20;
pub const DEFAULT_FG: u32 = 0xF6F5F4;

pub const FLAG_BOLD: u8 = 1;
pub const FLAG_DIM: u8 = 2;
pub const FLAG_INVERSE: u8 = 4;
pub const FLAG_UNDERLINE: u8 = 8;

const MAX_SCROLLBACK: usize = 4000;
const HOT_SCROLLBACK_ROWS: usize = 128;
const CRAM_CHUNK_ROWS: usize = 32;
const MAX_PENDING_REPLY: usize = 4096;
const MAX_TITLE_CHARS: usize = 512;

struct CramScrollChunk {
    rows: usize,
    blob: CramBlob,
}

fn pack_scroll_rows(rows: &[Vec<Cell>]) -> CramBlob {
    let mut raw = Vec::with_capacity(rows.len() * 1024);
    for row in rows {
        raw.extend_from_slice(&(row.len() as u32).to_le_bytes());
        for c in row {
            raw.extend_from_slice(&(c.ch as u32).to_le_bytes());
            raw.extend_from_slice(&c.fg.to_le_bytes());
            raw.extend_from_slice(&c.bg.to_le_bytes());
            raw.push(c.flags);
        }
    }
    CramBlob::compress(&raw)
}

fn unpack_scroll_row(blob: &CramBlob, target_row: usize) -> Option<Vec<Cell>> {
    let raw = blob.decompress();
    let mut pos = 0usize;
    let mut cur_row = 0usize;
    while pos + 4 <= raw.len() {
        let len = u32::from_le_bytes(raw[pos..pos + 4].try_into().ok()?) as usize;
        pos += 4;
        let row_bytes = len.saturating_mul(13);
        if pos + row_bytes > raw.len() {
            return None;
        }
        if cur_row == target_row {
            let mut out = Vec::with_capacity(len);
            for i in 0..len {
                let off = pos + i * 13;
                let cp = u32::from_le_bytes(raw[off..off + 4].try_into().ok()?);
                let fg = u32::from_le_bytes(raw[off + 4..off + 8].try_into().ok()?);
                let bg = u32::from_le_bytes(raw[off + 8..off + 12].try_into().ok()?);
                let flags = raw[off + 12];
                out.push(Cell {
                    ch: char::from_u32(cp).unwrap_or(' '),
                    fg,
                    bg,
                    flags,
                });
            }
            return Some(out);
        }
        pos += row_bytes;
        cur_row += 1;
    }
    None
}

const ANSI_16: [u32; 16] = [
    0x241F31, // 0 Black (Adwaita Dark)
    0xED333B, // 1 Red
    0x33D17A, // 2 Green
    0xE5A50A, // 3 Yellow
    0x62A0EA, // 4 Blue
    0xC061CB, // 5 Magenta
    0x33C7DE, // 6 Cyan
    0xDEDDDA, // 7 White
    0x77767B, // 8 Bright Black
    0xFF7B63, // 9 Bright Red
    0x8FF0A4, // 10 Bright Green
    0xF8E45C, // 11 Bright Yellow
    0x99C1F1, // 12 Bright Blue
    0xDC8ADD, // 13 Bright Magenta
    0x7BDFF2, // 14 Bright Cyan
    0xFFFFFF, // 15 Bright White
];

#[inline]
pub fn color_256(idx: u16) -> u32 {
    match idx {
        0..=15 => ANSI_16[idx as usize],
        16..=231 => {
            let n = (idx - 16) as u32;
            let b_i = n % 6;
            let g_i = (n / 6) % 6;
            let r_i = n / 36;
            let comp = |c: u32| if c == 0 { 0 } else { 55 + c * 40 };
            (comp(r_i) << 16) | (comp(g_i) << 8) | comp(b_i)
        }
        232..=255 => {
            let v = 8 + (idx as u32 - 232) * 10;
            (v << 16) | (v << 8) | v
        }
        _ => DEFAULT_FG,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: u32,
    pub bg: u32,
    pub flags: u8,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            ch: ' ',
            fg: DEFAULT_FG,
            bg: DEFAULT_BG,
            flags: 0,
        }
    }
}

pub struct TermGrid {
    pub cols: usize,
    pub rows: usize,
    cells: Vec<Vec<Cell>>,
    alt_cells: Vec<Vec<Cell>>,
    pub using_alt: bool,
    pub scrollback: VecDeque<Vec<Cell>>,
    cold_scrollback: VecDeque<CramScrollChunk>,
    cold_scrollback_rows: usize,
    pub scroll_offset: usize,
    pub cur_col: usize,
    pub cur_row: usize,
    pub cursor_visible: bool,
    pub app_cursor_keys: bool,
    pub bracketed_paste: bool,
    pub mouse_mode: u16,
    pub mouse_sgr: bool,
    pub sync_output: bool,
    pub alt_switched: bool,
    last_char: char,
    scroll_top: usize,
    scroll_bottom: usize,
    saved_cursor: (usize, usize, u32, u32, u8),
    alt_saved_cursor: (usize, usize, u32, u32, u8),
    cur_fg: u32,
    cur_bg: u32,
    cur_flags: u8,
    pending_wrap: bool,
    pub dirty_rows: Vec<bool>,
    pub full_redraw: bool,
    pub title: String,
    pub title_changed: bool,
    pub bell_pending: bool,
    pub pending_reply: Vec<u8>,
}

impl TermGrid {
    pub fn new(cols: usize, rows: usize) -> Self {
        let cols = cols.max(2);
        let rows = rows.max(2);
        Self {
            cols,
            rows,
            cells: vec![vec![Cell::default(); cols]; rows],
            alt_cells: vec![vec![Cell::default(); cols]; rows],
            using_alt: false,
            scrollback: VecDeque::with_capacity(HOT_SCROLLBACK_ROWS + 16),
            cold_scrollback: VecDeque::new(),
            cold_scrollback_rows: 0,
            scroll_offset: 0,
            cur_col: 0,
            cur_row: 0,
            cursor_visible: true,
            app_cursor_keys: false,
            bracketed_paste: false,
            mouse_mode: 0,
            mouse_sgr: false,
            sync_output: false,
            alt_switched: false,
            last_char: ' ',
            scroll_top: 0,
            scroll_bottom: rows - 1,
            saved_cursor: (0, 0, DEFAULT_FG, DEFAULT_BG, 0),
            alt_saved_cursor: (0, 0, DEFAULT_FG, DEFAULT_BG, 0),
            cur_fg: DEFAULT_FG,
            cur_bg: DEFAULT_BG,
            cur_flags: 0,
            pending_wrap: false,
            dirty_rows: vec![true; rows],
            full_redraw: true,
            title: "RustX Terminal".to_string(),
            title_changed: false,
            bell_pending: false,
            pending_reply: Vec::new(),
        }
    }

    #[inline]
    fn active_cells(&mut self) -> &mut Vec<Vec<Cell>> {
        if self.using_alt {
            &mut self.alt_cells
        } else {
            &mut self.cells
        }
    }

    #[inline]
    fn blank_cell(&self) -> Cell {
        Cell {
            ch: ' ',
            fg: self.cur_fg,
            bg: self.cur_bg,
            flags: 0,
        }
    }

    pub fn mark_all_dirty(&mut self) {
        self.dirty_rows.fill(true);
        self.full_redraw = true;
    }

    fn push_reply(&mut self, bytes: &[u8]) {
        if self.pending_reply.len().saturating_add(bytes.len()) <= MAX_PENDING_REPLY {
            self.pending_reply.extend_from_slice(bytes);
        }
    }

    pub fn total_scrollback_len(&self) -> usize {
        self.cold_scrollback_rows + self.scrollback.len()
    }

    pub fn clear_scrollback(&mut self) {
        self.scrollback.clear();
        self.cold_scrollback.clear();
        self.cold_scrollback_rows = 0;
        self.scroll_offset = 0;
        self.mark_all_dirty();
    }

    pub fn visible_row(&self, vis_row: usize) -> Option<Cow<'_, [Cell]>> {
        if vis_row >= self.rows {
            return None;
        }
        if self.using_alt || self.scroll_offset == 0 {
            return self
                .cells_active_ref()
                .get(vis_row)
                .map(|r| Cow::Borrowed(r.as_slice()));
        }
        let sb_len = self.total_scrollback_len();
        let offset = self.scroll_offset.min(sb_len);
        let start = sb_len - offset;
        let idx = start + vis_row;
        if idx < self.cold_scrollback_rows {
            let mut rem = idx;
            for chunk in &self.cold_scrollback {
                if rem < chunk.rows {
                    return unpack_scroll_row(&chunk.blob, rem).map(Cow::Owned);
                }
                rem -= chunk.rows;
            }
            None
        } else if idx < sb_len {
            self.scrollback
                .get(idx - self.cold_scrollback_rows)
                .map(|r| Cow::Borrowed(r.as_slice()))
        } else {
            self.cells
                .get(idx - sb_len)
                .map(|r| Cow::Borrowed(r.as_slice()))
        }
    }

    #[inline]
    fn cells_active_ref(&self) -> &Vec<Vec<Cell>> {
        if self.using_alt {
            &self.alt_cells
        } else {
            &self.cells
        }
    }

    pub fn resize(&mut self, new_cols: usize, new_rows: usize) {
        let new_cols = new_cols.max(2);
        let new_rows = new_rows.max(2);
        if new_cols == self.cols && new_rows == self.rows {
            return;
        }

        for screen in [&mut self.cells, &mut self.alt_cells] {
            for row in screen.iter_mut() {
                row.resize(new_cols, Cell::default());
            }
            screen.resize_with(new_rows, || vec![Cell::default(); new_cols]);
        }

        self.cols = new_cols;
        self.rows = new_rows;
        self.scroll_top = 0;
        self.scroll_bottom = new_rows - 1;
        self.cur_col = self.cur_col.min(new_cols - 1);
        self.cur_row = self.cur_row.min(new_rows - 1);
        self.pending_wrap = false;
        self.dirty_rows = vec![true; new_rows];
        self.full_redraw = true;
    }

    pub fn scroll_up_in_region(&mut self, top: usize, bottom: usize, count: usize) {
        let bottom = bottom.min(self.rows.saturating_sub(1));
        if top > bottom || count == 0 {
            return;
        }
        let count = count.min(bottom - top + 1);
        let blank = self.blank_cell();
        let cols = self.cols;
        let save_sb = !self.using_alt && top == 0 && bottom == self.rows - 1;

        for _ in 0..count {
            let removed = {
                let grid = self.active_cells();
                let line = grid.remove(top);
                grid.insert(bottom, vec![blank; cols]);
                line
            };
            if save_sb {
                self.scrollback.push_back(removed);
                if self.scrollback.len() >= HOT_SCROLLBACK_ROWS + CRAM_CHUNK_ROWS {
                    let mut batch = Vec::with_capacity(CRAM_CHUNK_ROWS);
                    for _ in 0..CRAM_CHUNK_ROWS {
                        if let Some(r) = self.scrollback.pop_front() {
                            batch.push(r);
                        }
                    }
                    let rows_cnt = batch.len();
                    let blob = pack_scroll_rows(&batch);
                    self.cold_scrollback.push_back(CramScrollChunk {
                        rows: rows_cnt,
                        blob,
                    });
                    self.cold_scrollback_rows += rows_cnt;
                }
                if self.total_scrollback_len() > MAX_SCROLLBACK {
                    if let Some(old) = self.cold_scrollback.pop_front() {
                        self.cold_scrollback_rows -= old.rows;
                    }
                }
                if self.scroll_offset > 0 {
                    self.scroll_offset = (self.scroll_offset + 1).min(self.total_scrollback_len());
                    self.mark_all_dirty();
                }
            }
        }
        for r in top..=bottom {
            self.dirty_rows[r] = true;
        }
    }

    pub fn scroll_down_in_region(&mut self, top: usize, bottom: usize, count: usize) {
        let bottom = bottom.min(self.rows.saturating_sub(1));
        if top > bottom || count == 0 {
            return;
        }
        let count = count.min(bottom - top + 1);
        let blank = self.blank_cell();
        let cols = self.cols;
        {
            let grid = self.active_cells();
            for _ in 0..count {
                grid.remove(bottom);
                grid.insert(top, vec![blank; cols]);
            }
        }
        for r in top..=bottom {
            self.dirty_rows[r] = true;
        }
    }

    fn line_feed(&mut self) {
        self.pending_wrap = false;
        if self.cur_row == self.scroll_bottom {
            let top = self.scroll_top;
            let bot = self.scroll_bottom;
            self.scroll_up_in_region(top, bot, 1);
        } else if self.cur_row + 1 < self.rows {
            self.dirty_rows[self.cur_row] = true;
            self.cur_row += 1;
            self.dirty_rows[self.cur_row] = true;
        }
    }

    fn reverse_index(&mut self) {
        self.pending_wrap = false;
        if self.cur_row == self.scroll_top {
            let top = self.scroll_top;
            let bot = self.scroll_bottom;
            self.scroll_down_in_region(top, bot, 1);
        } else if self.cur_row > 0 {
            self.dirty_rows[self.cur_row] = true;
            self.cur_row -= 1;
            self.dirty_rows[self.cur_row] = true;
        }
    }

    fn clear_row_range(&mut self, row: usize, start_col: usize, end_col: usize) {
        if row >= self.rows {
            return;
        }
        let blank = self.blank_cell();
        let cols = self.cols;
        let grid = self.active_cells();
        let end = end_col.min(cols);
        for c in start_col.min(end)..end {
            grid[row][c] = blank;
        }
        self.dirty_rows[row] = true;
    }

    fn set_sgr(&mut self, params: &Params) {
        if params.is_empty() {
            self.cur_fg = DEFAULT_FG;
            self.cur_bg = DEFAULT_BG;
            self.cur_flags = 0;
            return;
        }

        let mut iter = params.iter();
        while let Some(sub) = iter.next() {
            let p = sub[0];
            match p {
                0 => {
                    self.cur_fg = DEFAULT_FG;
                    self.cur_bg = DEFAULT_BG;
                    self.cur_flags = 0;
                }
                1 => self.cur_flags |= FLAG_BOLD,
                2 => self.cur_flags |= FLAG_DIM,
                4 => self.cur_flags |= FLAG_UNDERLINE,
                7 => self.cur_flags |= FLAG_INVERSE,
                22 => self.cur_flags &= !(FLAG_BOLD | FLAG_DIM),
                24 => self.cur_flags &= !FLAG_UNDERLINE,
                27 => self.cur_flags &= !FLAG_INVERSE,
                30..=37 => self.cur_fg = ANSI_16[(p - 30) as usize],
                39 => self.cur_fg = DEFAULT_FG,
                40..=47 => self.cur_bg = ANSI_16[(p - 40) as usize],
                49 => self.cur_bg = DEFAULT_BG,
                90..=97 => self.cur_fg = ANSI_16[8 + (p - 90) as usize],
                100..=107 => self.cur_bg = ANSI_16[8 + (p - 100) as usize],
                38 | 48 => {
                    let is_fg = p == 38;
                    let resolved = if sub.len() >= 3 && sub[1] == 5 {
                        Some(color_256(sub[2]))
                    } else if sub.len() >= 5 && sub[1] == 2 {
                        let (r, g, b) = if sub.len() >= 6 {
                            (sub[3], sub[4], sub[5])
                        } else {
                            (sub[2], sub[3], sub[4])
                        };
                        Some(((r.min(255) as u32) << 16) | ((g.min(255) as u32) << 8) | (b.min(255) as u32))
                    } else if let Some(kind) = iter.next() {
                        if kind[0] == 5 {
                            iter.next().map(|v| color_256(v[0]))
                        } else if kind[0] == 2 {
                            let r = iter.next().map(|v| v[0]).unwrap_or(0).min(255) as u32;
                            let g = iter.next().map(|v| v[0]).unwrap_or(0).min(255) as u32;
                            let b = iter.next().map(|v| v[0]).unwrap_or(0).min(255) as u32;
                            Some((r << 16) | (g << 8) | b)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some(col) = resolved {
                        if is_fg {
                            self.cur_fg = col;
                        } else {
                            self.cur_bg = col;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub fn extract_selection(&self, a: (usize, usize), b: (usize, usize)) -> String {
        let ((r0, c0), (r1, c1)) = if a <= b { (a, b) } else { (b, a) };
        let mut out = String::new();
        for r in r0..=r1.min(self.rows.saturating_sub(1)) {
            let Some(line) = self.visible_row(r) else {
                continue;
            };
            let start = if r == r0 { c0 } else { 0 };
            let end = if r == r1 { c1 + 1 } else { line.len() };
            let mut row_str = String::new();
            for c in start.min(line.len())..end.min(line.len()) {
                row_str.push(line[c].ch);
            }
            out.push_str(row_str.trim_end());
            if r < r1 {
                out.push('\n');
            }
        }
        out
    }

    pub fn word_bounds_at(&self, row: usize, col: usize) -> Option<((usize, usize), (usize, usize))> {
        let line = self.visible_row(row)?;
        if col >= line.len() {
            return None;
        }
        let ch = line[col].ch;
        if ch == ' ' || ch == '\0' {
            return None;
        }
        let is_word_char = |c: char| {
            c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':' | '~')
        };
        if !is_word_char(ch) {
            return Some(((row, col), (row, col)));
        }
        let mut c0 = col;
        while c0 > 0 && is_word_char(line[c0 - 1].ch) {
            c0 -= 1;
        }
        let mut c1 = col;
        while c1 + 1 < line.len() && is_word_char(line[c1 + 1].ch) {
            c1 += 1;
        }
        Some(((row, c0), (row, c1)))
    }
}

impl Perform for TermGrid {
    fn print(&mut self, c: char) {
        self.last_char = c;
        if self.pending_wrap {
            self.pending_wrap = false;
            self.cur_col = 0;
            self.line_feed();
        }
        let col = self.cur_col;
        let row = self.cur_row;
        let cell = Cell {
            ch: c,
            fg: self.cur_fg,
            bg: self.cur_bg,
            flags: self.cur_flags,
        };
        self.active_cells()[row][col] = cell;
        self.dirty_rows[row] = true;
        if col + 1 < self.cols {
            self.cur_col += 1;
        } else {
            self.pending_wrap = true;
        }
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            0x07 => {
                self.bell_pending = true;
            }
            0x08 => {
                self.pending_wrap = false;
                if self.cur_col > 0 {
                    self.cur_col -= 1;
                    self.dirty_rows[self.cur_row] = true;
                }
            }
            0x09 => {
                self.pending_wrap = false;
                let next = ((self.cur_col / 8) + 1) * 8;
                self.cur_col = next.min(self.cols - 1);
                self.dirty_rows[self.cur_row] = true;
            }
            0x0A..=0x0C => {
                self.line_feed();
            }
            0x0D => {
                self.pending_wrap = false;
                self.cur_col = 0;
                self.dirty_rows[self.cur_row] = true;
            }
            _ => {}
        }
    }

    fn hook(&mut self, _params: &Params, _intermediates: &[u8], _ignore: bool, _action: char) {}
    fn put(&mut self, _byte: u8) {}
    fn unhook(&mut self) {}

    fn osc_dispatch(&mut self, params: &[&[u8]], _bell_terminated: bool) {
        if params.len() >= 2 && (params[0] == b"0" || params[0] == b"2") {
            let t: String = String::from_utf8_lossy(params[1])
                .trim()
                .chars()
                .take(MAX_TITLE_CHARS)
                .collect::<String>()
                .trim_end()
                .to_string();
            if !t.is_empty() && t != self.title {
                self.title = t;
                self.title_changed = true;
            }
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], _ignore: bool, action: char) {
        let p = |i: usize, def: usize| -> usize {
            params
                .iter()
                .nth(i)
                .map(|s| if s[0] == 0 { def } else { s[0] as usize })
                .unwrap_or(def)
        };
        let p_raw = |i: usize, def: usize| -> usize {
            params.iter().nth(i).map(|s| s[0] as usize).unwrap_or(def)
        };

        if intermediates == b"?" {
            if action == 'h' || action == 'l' {
                let enable = action == 'h';
                for sub in params.iter() {
                    match sub[0] {
                        1 => self.app_cursor_keys = enable,
                        25 => {
                            self.cursor_visible = enable;
                            self.dirty_rows[self.cur_row] = true;
                        }
                        1000 | 1002 | 1003 => {
                            if enable {
                                self.mouse_mode = sub[0];
                            } else if self.mouse_mode == sub[0] {
                                self.mouse_mode = 0;
                            }
                        }
                        1006 => self.mouse_sgr = enable,
                        2004 => self.bracketed_paste = enable,
                        2026 => self.sync_output = enable,
                        47 | 1047 | 1049 => {
                            if enable && !self.using_alt {
                                if sub[0] == 1049 {
                                    self.saved_cursor = (
                                        self.cur_col,
                                        self.cur_row,
                                        self.cur_fg,
                                        self.cur_bg,
                                        self.cur_flags,
                                    );
                                }
                                self.using_alt = true;
                                for row in self.alt_cells.iter_mut() {
                                    row.fill(Cell::default());
                                }
                                self.scroll_offset = 0;
                                self.pending_wrap = false;
                                self.alt_switched = true;
                                self.last_char = ' ';
                                self.mark_all_dirty();
                            } else if !enable && self.using_alt {
                                self.using_alt = false;
                                if sub[0] == 1049 {
                                    let (cc, cr, fg, bg, fl) = self.saved_cursor;
                                    self.cur_col = cc.min(self.cols - 1);
                                    self.cur_row = cr.min(self.rows - 1);
                                    self.cur_fg = fg;
                                    self.cur_bg = bg;
                                    self.cur_flags = fl;
                                }
                                self.pending_wrap = false;
                                self.alt_switched = true;
                                self.last_char = ' ';
                                self.mark_all_dirty();
                            }
                        }
                        _ => {}
                    }
                }
            }
            return;
        }

        match action {
            'A' => {
                self.pending_wrap = false;
                self.dirty_rows[self.cur_row] = true;
                self.cur_row = self.cur_row.saturating_sub(p(0, 1)).max(self.scroll_top);
                self.dirty_rows[self.cur_row] = true;
            }
            'B' => {
                self.pending_wrap = false;
                self.dirty_rows[self.cur_row] = true;
                self.cur_row = (self.cur_row + p(0, 1)).min(self.scroll_bottom);
                self.dirty_rows[self.cur_row] = true;
            }
            'C' => {
                self.pending_wrap = false;
                self.cur_col = (self.cur_col + p(0, 1)).min(self.cols - 1);
                self.dirty_rows[self.cur_row] = true;
            }
            'D' => {
                self.pending_wrap = false;
                self.cur_col = self.cur_col.saturating_sub(p(0, 1));
                self.dirty_rows[self.cur_row] = true;
            }
            'E' => {
                self.pending_wrap = false;
                self.dirty_rows[self.cur_row] = true;
                self.cur_row = (self.cur_row + p(0, 1)).min(self.scroll_bottom);
                self.cur_col = 0;
                self.dirty_rows[self.cur_row] = true;
            }
            'F' => {
                self.pending_wrap = false;
                self.dirty_rows[self.cur_row] = true;
                self.cur_row = self.cur_row.saturating_sub(p(0, 1)).max(self.scroll_top);
                self.cur_col = 0;
                self.dirty_rows[self.cur_row] = true;
            }
            'G' | '`' => {
                self.pending_wrap = false;
                self.cur_col = (p(0, 1) - 1).min(self.cols - 1);
                self.dirty_rows[self.cur_row] = true;
            }
            'd' => {
                self.pending_wrap = false;
                self.dirty_rows[self.cur_row] = true;
                self.cur_row = (p(0, 1) - 1).min(self.rows - 1);
                self.dirty_rows[self.cur_row] = true;
            }
            'H' | 'f' => {
                self.pending_wrap = false;
                self.dirty_rows[self.cur_row] = true;
                self.cur_row = (p(0, 1) - 1).min(self.rows - 1);
                self.cur_col = (p(1, 1) - 1).min(self.cols - 1);
                self.dirty_rows[self.cur_row] = true;
            }
            'J' => {
                let mode = p_raw(0, 0);
                let cr = self.cur_row;
                let cc = self.cur_col;
                match mode {
                    0 => {
                        self.clear_row_range(cr, cc, self.cols);
                        for r in (cr + 1)..self.rows {
                            self.clear_row_range(r, 0, self.cols);
                        }
                    }
                    1 => {
                        for r in 0..cr {
                            self.clear_row_range(r, 0, self.cols);
                        }
                        self.clear_row_range(cr, 0, cc + 1);
                    }
                    2 => {
                        for r in 0..self.rows {
                            self.clear_row_range(r, 0, self.cols);
                        }
                    }
                    3 => self.clear_scrollback(),
                    _ => {}
                }
            }
            'K' => {
                let mode = p_raw(0, 0);
                let cr = self.cur_row;
                let cc = self.cur_col;
                match mode {
                    0 => self.clear_row_range(cr, cc, self.cols),
                    1 => self.clear_row_range(cr, 0, cc + 1),
                    2 => self.clear_row_range(cr, 0, self.cols),
                    _ => {}
                }
            }
            'X' => {
                let n = p(0, 1);
                let cr = self.cur_row;
                let cc = self.cur_col;
                self.clear_row_range(cr, cc, cc + n);
            }
            'L' => {
                let n = p(0, 1);
                let cr = self.cur_row;
                let bot = self.scroll_bottom;
                if cr >= self.scroll_top && cr <= bot {
                    self.scroll_down_in_region(cr, bot, n);
                }
            }
            'M' => {
                let n = p(0, 1);
                let cr = self.cur_row;
                let bot = self.scroll_bottom;
                if cr >= self.scroll_top && cr <= bot {
                    self.scroll_up_in_region(cr, bot, n);
                }
            }
            '@' => {
                let n = p(0, 1).min(self.cols - self.cur_col);
                let row = self.cur_row;
                let col = self.cur_col;
                let blank = self.blank_cell();
                let line = &mut self.active_cells()[row];
                for _ in 0..n {
                    line.pop();
                    line.insert(col, blank);
                }
                self.dirty_rows[row] = true;
            }
            'P' => {
                let n = p(0, 1).min(self.cols - self.cur_col);
                let row = self.cur_row;
                let col = self.cur_col;
                let blank = self.blank_cell();
                let line = &mut self.active_cells()[row];
                for _ in 0..n {
                    if col < line.len() {
                        line.remove(col);
                        line.push(blank);
                    }
                }
                self.dirty_rows[row] = true;
            }
            'S' => {
                let n = p(0, 1);
                let (top, bot) = (self.scroll_top, self.scroll_bottom);
                self.scroll_up_in_region(top, bot, n);
            }
            'T' => {
                let n = p(0, 1);
                let (top, bot) = (self.scroll_top, self.scroll_bottom);
                self.scroll_down_in_region(top, bot, n);
            }
            'r' => {
                let top = (p(0, 1) - 1).min(self.rows - 1);
                let bot = (p(1, self.rows) - 1).min(self.rows - 1);
                if top < bot {
                    self.scroll_top = top;
                    self.scroll_bottom = bot;
                } else {
                    self.scroll_top = 0;
                    self.scroll_bottom = self.rows - 1;
                }
                self.dirty_rows[self.cur_row] = true;
                self.cur_row = 0;
                self.dirty_rows[0] = true;
                self.cur_col = 0;
                self.pending_wrap = false;
            }
            'm' => self.set_sgr(params),
            's' => self.esc_dispatch(&[], false, b'7'),
            'u' => self.esc_dispatch(&[], false, b'8'),
            'n' => {
                if p_raw(0, 0) == 6 {
                    let reply = format!("\x1b[{};{}R", self.cur_row + 1, self.cur_col + 1);
                    self.push_reply(reply.as_bytes());
                } else if p_raw(0, 0) == 5 {
                    self.push_reply(b"\x1b[0n");
                }
            }
            'c' => {
                if intermediates.is_empty() {
                    self.push_reply(b"\x1b[?62;c");
                }
            }
            'b' => {
                let n = p(0, 1).min(self.cols * self.rows);
                let ch = self.last_char;
                for _ in 0..n {
                    self.print(ch);
                }
            }
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, _intermediates: &[u8], _ignore: bool, byte: u8) {
        match byte {
            b'7' => {
                let state = (self.cur_col, self.cur_row, self.cur_fg, self.cur_bg, self.cur_flags);
                if self.using_alt {
                    self.alt_saved_cursor = state;
                } else {
                    self.saved_cursor = state;
                }
            }
            b'8' => {
                self.pending_wrap = false;
                let (cc, cr, fg, bg, fl) = if self.using_alt {
                    self.alt_saved_cursor
                } else {
                    self.saved_cursor
                };
                self.dirty_rows[self.cur_row] = true;
                self.cur_col = cc.min(self.cols - 1);
                self.cur_row = cr.min(self.rows - 1);
                self.cur_fg = fg;
                self.cur_bg = bg;
                self.cur_flags = fl;
                self.dirty_rows[self.cur_row] = true;
            }
            b'D' => self.line_feed(),
            b'M' => self.reverse_index(),
            b'E' => {
                self.cur_col = 0;
                self.line_feed();
            }
            b'c' => {
                let (cols, rows) = (self.cols, self.rows);
                *self = Self::new(cols, rows);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_stays_anchored_and_ed3_preserves_screen() {
        let mut grid = TermGrid::new(10, 2);
        let mut parser = vte::Parser::new();
        parser.advance(&mut grid, b"a\r\nb\r\nc");
        grid.scroll_offset = 1;
        parser.advance(&mut grid, b"\r\nd");
        assert_eq!(grid.visible_row(0).unwrap()[0].ch, 'a');
        parser.advance(&mut grid, b"\x1b[3J");
        assert_eq!(grid.total_scrollback_len(), 0);
        assert_eq!(grid.scroll_offset, 0);
        assert_eq!(grid.visible_row(0).unwrap()[0].ch, 'c');
    }

    #[test]
    fn alternate_cursor_save_leaves_main_cursor_intact() {
        let mut grid = TermGrid::new(10, 4);
        vte::Parser::new().advance(&mut grid, b"abc\x1b[?1049h\x1b[2;2H\x1b[s\x1b[?1049l");
        assert_eq!((grid.cur_col, grid.cur_row), (3, 0));
    }

    #[test]
    fn pending_reply_and_title_are_capped() {
        let mut grid = TermGrid::new(80, 24);
        let mut parser = vte::Parser::new();
        let flood = "\x1b[6n".repeat(2000);
        parser.advance(&mut grid, flood.as_bytes());
        assert!(grid.pending_reply.len() <= MAX_PENDING_REPLY);
        assert!(!grid.pending_reply.is_empty());
        assert!(grid.pending_reply.ends_with(b"R"));

        let long_title = "T".repeat(2000);
        let osc = format!("\x1b]2;{long_title}\x07");
        parser.advance(&mut grid, osc.as_bytes());
        assert_eq!(grid.title.chars().count(), MAX_TITLE_CHARS);
        assert!(grid.title_changed);
    }
}
