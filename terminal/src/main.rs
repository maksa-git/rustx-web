mod grid;
mod pty;

use fontdue::{Font, FontSettings};
use grid::{Cell, TermGrid, CURSOR_BG, DEFAULT_BG, FLAG_BOLD, FLAG_DIM, FLAG_INVERSE, FLAG_UNDERLINE, SELECTION_BG};
use pty::Pty;
use std::collections::HashMap;
use std::os::unix::io::AsRawFd;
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
const SCROLLBAR_W: i32 = 4;

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

const POLLIN: i16 = 0x0001;
const POLLERR: i16 = 0x0008;
const POLLHUP: i16 = 0x0010;
const POLLNVAL: i16 = 0x0020;

extern "C" {
    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
}

struct FontAtlas {
    reg: Font,
    bold: Font,
    px: f32,
    cell_w: i32,
    cell_h: i32,
    baseline: i32,
    glyphs: HashMap<(char, bool), (fontdue::Metrics, Vec<u8>)>,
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
        self.glyphs.entry((ch, bold)).or_insert_with(|| font.rasterize(ch, px))
    }
}

struct KeymapCache {
    min_kc: u8,
    max_kc: u8,
    per: usize,
    syms: Vec<u32>,
}

impl KeymapCache {
    fn load(conn: &RustConnection) -> Self {
        let min_kc = conn.setup().min_keycode;
        let max_kc = conn.setup().max_keycode;
        let count = max_kc.saturating_sub(min_kc).saturating_add(1);
        let reply = conn
            .get_keyboard_mapping(min_kc, count)
            .ok()
            .and_then(|c| c.reply().ok());
        if let Some(r) = reply {
            Self {
                min_kc,
                max_kc,
                per: r.keysyms_per_keycode as usize,
                syms: r.keysyms,
            }
        } else {
            Self {
                min_kc,
                max_kc,
                per: 0,
                syms: Vec::new(),
            }
        }
    }

    fn lookup(&self, kc: u8, shift: bool) -> u32 {
        if kc < self.min_kc || kc > self.max_kc || self.per == 0 {
            return 0;
        }
        let base = (kc - self.min_kc) as usize * self.per;
        let s0 = self.syms.get(base).copied().unwrap_or(0);
        let s1 = if self.per > 1 {
            self.syms.get(base + 1).copied().unwrap_or(0)
        } else {
            0
        };
        if shift && s1 != 0 {
            s1
        } else {
            s0
        }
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
    ) {
        if self.win_w <= 0 || self.win_h <= 0 {
            return;
        }
        let w = self.win_w as usize;
        let ch = atlas.cell_h as usize;
        let cw = atlas.cell_w as usize;

        if grid.full_redraw {
            let _ = conn.change_gc(gc, &ChangeGCAux::new().foreground(DEFAULT_BG));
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
        }

        let needed = w * ch * 4;
        if self.row_buf.len() != needed {
            self.row_buf.resize(needed, 0);
        }

        let norm_sel = sel.map(|(a, b)| if a <= b { (a, b) } else { (b, a) });
        let sb_len = grid.scrollback.len();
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
            Self::fill_strip(&mut self.row_buf, w, 0, w, 0, ch, DEFAULT_BG);

            let Some(row_cells) = grid.visible_row(r).map(|s| s.to_vec()) else {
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
                if cell.flags & FLAG_DIM != 0 {
                    fg = dim_color(fg);
                }
                if is_sel {
                    bg = SELECTION_BG;
                }
                if is_cursor && focused {
                    bg = CURSOR_BG;
                    fg = 0x090D14;
                }

                if bg != DEFAULT_BG {
                    Self::fill_strip(&mut self.row_buf, w, x0, x0 + cw, 0, ch, bg);
                }

                if cell.ch != ' ' && cell.ch != '\0' {
                    let is_bold = cell.flags & FLAG_BOLD != 0;
                    let (metrics, bitmap) = {
                        let entry = atlas.get(cell.ch, is_bold);
                        (entry.0, entry.1.clone())
                    };
                    let gx = (x0 as i32) + metrics.xmin;
                    let gy = atlas.baseline - metrics.height as i32 - metrics.ymin;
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

                if cell.flags & FLAG_UNDERLINE != 0 {
                    let uy = (atlas.baseline + 2).clamp(0, ch as i32 - 1) as usize;
                    Self::fill_strip(&mut self.row_buf, w, x0, x0 + cw, uy, uy + 1, fg);
                }

                if is_cursor && !focused {
                    // Crisp hollow cursor box when unfocused
                    Self::fill_strip(&mut self.row_buf, w, x0, x0 + cw, 0, 1, CURSOR_BG);
                    Self::fill_strip(&mut self.row_buf, w, x0, x0 + cw, ch - 1, ch, CURSOR_BG);
                    Self::fill_strip(&mut self.row_buf, w, x0, x0 + 1, 0, ch, CURSOR_BG);
                    Self::fill_strip(&mut self.row_buf, w, x0 + cw - 1, x0 + cw, 0, ch, CURSOR_BG);
                }
            }

            if let Some((ty0, ty1)) = sb_thumb {
                let row_top = r * ch;
                let row_bot = row_top + ch;
                let ov0 = ty0.max(row_top);
                let ov1 = ty1.min(row_bot);
                if ov0 < ov1 && w > SCROLLBAR_W as usize + 4 {
                    let sx0 = w - SCROLLBAR_W as usize - 3;
                    Self::fill_strip(
                        &mut self.row_buf,
                        w,
                        sx0,
                        sx0 + SCROLLBAR_W as usize,
                        ov0 - row_top,
                        ov1 - row_top,
                        0x3B82F6,
                    );
                }
            }

            let y_off = (PAD_Y + (r as i32) * atlas.cell_h) as i16;
            Self::put_chunked(conn, win, gc, depth, self.win_w as u16, y_off, atlas.cell_h as u16, &self.row_buf);
        }
    }
}

#[inline]
fn dim_color(col: u32) -> u32 {
    let r = (((col >> 16) & 0xFF) * 65 / 100) as u32;
    let g = (((col >> 8) & 0xFF) * 65 / 100) as u32;
    let b = ((col & 0xFF) * 65 / 100) as u32;
    (r << 16) | (g << 8) | b
}

#[allow(dead_code)]
fn _unused_cell(_: Cell) {}

fn calc_dims(win_w: i32, win_h: i32, atlas: &FontAtlas) -> (usize, usize) {
    let cols = ((win_w - PAD_X * 2 - 8).max(atlas.cell_w * 2) / atlas.cell_w) as usize;
    let rows = ((win_h - PAD_Y * 2).max(atlas.cell_h * 2) / atlas.cell_h) as usize;
    (cols.max(2), rows.max(2))
}

fn encode_key(sym: u32, state: u16, app_cursor: bool) -> Vec<u8> {
    let ctrl = state & u16::from(KeyButMask::CONTROL) != 0;
    let alt = state & u16::from(KeyButMask::MOD1) != 0;
    let shift = state & u16::from(KeyButMask::SHIFT) != 0;

    let mut out = Vec::new();
    match sym {
        0xFF0D | 0xFF8D => out.push(b'\r'),
        0xFF08 => out.push(0x7F),
        0xFF09 => out.push(b'\t'),
        0xFE20 => out.extend_from_slice(b"\x1b[Z"), // ISO_Left_Tab
        0xFF1B => out.push(0x1B),
        0xFF51 => out.extend_from_slice(if app_cursor { b"\x1bOD" } else { b"\x1b[D" }), // Left
        0xFF52 => out.extend_from_slice(if app_cursor { b"\x1bOA" } else { b"\x1b[A" }), // Up
        0xFF53 => out.extend_from_slice(if app_cursor { b"\x1bOC" } else { b"\x1b[C" }), // Right
        0xFF54 => out.extend_from_slice(if app_cursor { b"\x1bOB" } else { b"\x1b[B" }), // Down
        0xFF50 => out.extend_from_slice(b"\x1b[H"), // Home
        0xFF57 => out.extend_from_slice(b"\x1b[F"), // End
        0xFF63 => out.extend_from_slice(b"\x1b[2~"), // Insert
        0xFFFF => out.extend_from_slice(b"\x1b[3~"), // Delete
        0xFF55 => out.extend_from_slice(b"\x1b[5~"), // PageUp
        0xFF56 => out.extend_from_slice(b"\x1b[6~"), // PageDown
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

fn wait_fds(x11_fd: i32, pty_fd: i32) -> (bool, bool, bool) {
    let mut fds = [
        PollFd { fd: x11_fd, events: POLLIN, revents: 0 },
        PollFd { fd: pty_fd, events: POLLIN, revents: 0 },
    ];
    let rc = unsafe { poll(fds.as_mut_ptr(), 2, -1) };
    if rc <= 0 {
        return (false, false, false);
    }
    let x_err = (fds[0].revents & (POLLERR | POLLHUP | POLLNVAL)) != 0;
    let x_in = (fds[0].revents & POLLIN) != 0;
    let p_in = (fds[1].revents & (POLLIN | POLLHUP | POLLERR)) != 0;
    (x_in, p_in, x_err)
}

fn read_ui_scale(conn: &RustConnection, root: Window) -> f32 {
    if let Ok(cookie) = conn.get_property(
        false,
        root,
        AtomEnum::RESOURCE_MANAGER,
        AtomEnum::STRING,
        0,
        65536,
    ) {
        if let Ok(reply) = cookie.reply() {
            let txt = String::from_utf8_lossy(&reply.value);
            for line in txt.lines() {
                if let Some(val) = line.trim().strip_prefix("Xft.dpi:") {
                    if let Ok(dpi) = val.trim().parse::<f32>() {
                        if dpi.is_finite() && dpi >= 48.0 {
                            return (dpi / 96.0).clamp(0.75, 2.5);
                        }
                    }
                }
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let cfg = format!("{}/.config/rustx-shell/settings.conf", home);
        if let Ok(content) = std::fs::read_to_string(cfg) {
            for line in content.lines() {
                if let Some(val) = line.trim().strip_prefix("SCALE=") {
                    if let Ok(sc) = val.trim().parse::<f32>() {
                        if sc.is_finite() {
                            return sc.clamp(0.75, 2.5);
                        }
                    }
                }
            }
        }
    }
    if let Ok(val) = std::env::var("RUSTX_SCALE") {
        if let Ok(sc) = val.trim().parse::<f32>() {
            if sc.is_finite() {
                return sc.clamp(0.75, 2.5);
            }
        }
    }
    1.0
}

fn pixel_to_cell(px: i16, py: i16, atlas: &FontAtlas, grid: &TermGrid) -> (usize, usize) {
    let c = ((px as i32 - PAD_X).max(0) / atlas.cell_w) as usize;
    let r = ((py as i32 - PAD_Y).max(0) / atlas.cell_h) as usize;
    (r.min(grid.rows - 1), c.min(grid.cols - 1))
}

fn main() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let mut custom_title: Option<String> = None;
    let mut exec_args: Option<Vec<String>> = None;
    let mut i = 0;
    while i < raw_args.len() {
        match raw_args[i].as_str() {
            "-e" | "--" => {
                if i + 1 < raw_args.len() {
                    exec_args = Some(raw_args[i + 1..].to_vec());
                }
                break;
            }
            "-T" | "--title" => {
                if i + 1 < raw_args.len() {
                    custom_title = Some(raw_args[i + 1].clone());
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

    let pty = match Pty::spawn(init_cols as u16, init_rows as u16, exec_args.as_deref()) {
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
            .background_pixel(DEFAULT_BG)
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
    let mut pty_buf = [0u8; 65536];
    let mut carry_over: Option<Event> = None;

    loop {
        // 1. Drain X11 events
        let mut x11_broken = false;
        let mut should_exit = false;
        loop {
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
                Event::Expose(e) if e.count == 0 => {
                    grid.mark_all_dirty();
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
                        should_exit = true;
                        break;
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
                }
                Event::DestroyNotify(e) if e.window == win => {
                    should_exit = true;
                    break;
                }
                Event::SelectionRequest(e) => {
                    let mut prop = x11rb::NONE;
                    if e.target == targets_atom {
                        let targets = [targets_atom, utf8_string, AtomEnum::STRING.into()];
                        let _ = conn.change_property32(PropMode::REPLACE, e.requestor, e.property, AtomEnum::ATOM, &targets);
                        prop = e.property;
                    } else if e.target == utf8_string || e.target == AtomEnum::STRING.into() {
                        let _ = conn.change_property8(
                            PropMode::REPLACE,
                            e.requestor,
                            e.property,
                            e.target,
                            clipboard_text.as_bytes(),
                        );
                        prop = e.property;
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
                Event::SelectionNotify(e) => {
                    if e.property != x11rb::NONE {
                        if let Ok(c) = conn.get_property(true, win, e.property, AtomEnum::ANY, 0, 1024 * 64) {
                            if let Ok(rep) = c.reply() {
                                if !rep.value.is_empty() {
                                    if grid.bracketed_paste {
                                        pty.write_all(b"\x1b[200~");
                                    }
                                    pty.write_all(&rep.value);
                                    if grid.bracketed_paste {
                                        pty.write_all(b"\x1b[201~");
                                    }
                                }
                            }
                        }
                    }
                }
                Event::ButtonPress(e) => {
                    if e.detail == 1 {
                        let pos = pixel_to_cell(e.event_x, e.event_y, &atlas, &grid);
                        sel_active = true;
                        sel_start = Some(pos);
                        sel_end = Some(pos);
                        grid.mark_all_dirty();
                    } else if e.detail == 2 {
                        let _ = conn.convert_selection(win, AtomEnum::PRIMARY.into(), utf8_string, rx_sel_prop, e.time);
                    } else if e.detail == 4 {
                        if grid.using_alt {
                            pty.write_all(b"\x1b[A\x1b[A\x1b[A");
                        } else {
                            let max_off = grid.scrollback.len();
                            let next = (grid.scroll_offset + 3).min(max_off);
                            if next != grid.scroll_offset {
                                grid.scroll_offset = next;
                                grid.mark_all_dirty();
                            }
                        }
                    } else if e.detail == 5 {
                        if grid.using_alt {
                            pty.write_all(b"\x1b[B\x1b[B\x1b[B");
                        } else if grid.scroll_offset > 0 {
                            grid.scroll_offset = grid.scroll_offset.saturating_sub(3);
                            grid.mark_all_dirty();
                        }
                    }
                }
                Event::MotionNotify(e) if sel_active => {
                    let pos = pixel_to_cell(e.event_x, e.event_y, &atlas, &grid);
                    if sel_end != Some(pos) {
                        sel_end = Some(pos);
                        grid.mark_all_dirty();
                    }
                }
                Event::ButtonRelease(e) if e.detail == 1 && sel_active => {
                    sel_active = false;
                    if let (Some(a), Some(b)) = (sel_start, sel_end) {
                        if a != b {
                            clipboard_text = grid.extract_selection(a, b);
                            let _ = conn.set_selection_owner(win, AtomEnum::PRIMARY.into(), e.time);
                        } else {
                            sel_start = None;
                            sel_end = None;
                            grid.mark_all_dirty();
                        }
                    }
                }
                Event::KeyPress(e) => {
                    let state = u16::from(e.state);
                    let ctrl = state & u16::from(KeyButMask::CONTROL) != 0;
                    let shift = state & u16::from(KeyButMask::SHIFT) != 0;
                    let sym = keymap.lookup(e.detail, shift);

                    // Font zoom: Ctrl + =/+/-/0
                    if ctrl && !shift && (sym == 0x003D || sym == 0x002B || sym == 0xFFAB) {
                        atlas.set_size(atlas.px + 1.5);
                        let (nc, nr) = calc_dims(renderer.win_w, renderer.win_h, &atlas);
                        grid.resize(nc, nr);
                        pty.resize(nc as u16, nr as u16);
                        grid.mark_all_dirty();
                        continue;
                    }
                    if ctrl && (sym == 0x002D || sym == 0xFFAD) {
                        atlas.set_size(atlas.px - 1.5);
                        let (nc, nr) = calc_dims(renderer.win_w, renderer.win_h, &atlas);
                        grid.resize(nc, nr);
                        pty.resize(nc as u16, nr as u16);
                        grid.mark_all_dirty();
                        continue;
                    }
                    if ctrl && sym == 0x0030 {
                        atlas.set_size(14.5 * ui_scale);
                        let (nc, nr) = calc_dims(renderer.win_w, renderer.win_h, &atlas);
                        grid.resize(nc, nr);
                        pty.resize(nc as u16, nr as u16);
                        grid.mark_all_dirty();
                        continue;
                    }

                    // Copy: Ctrl + Shift + C
                    if ctrl && shift && (sym == 0x0043 || sym == 0x0063) {
                        if let (Some(a), Some(b)) = (sel_start, sel_end) {
                            let text = grid.extract_selection(a, b);
                            if !text.is_empty() {
                                clipboard_text = text;
                                let _ = conn.set_selection_owner(win, clipboard_atom, e.time);
                                let _ = conn.set_selection_owner(win, AtomEnum::PRIMARY.into(), e.time);
                            }
                        }
                        continue;
                    }

                    // Paste: Ctrl + Shift + V or Shift + Insert
                    if (ctrl && shift && (sym == 0x0056 || sym == 0x0076)) || (shift && sym == 0xFF63) {
                        let _ = conn.convert_selection(win, clipboard_atom, utf8_string, rx_sel_prop, e.time);
                        continue;
                    }

                    // Scrollback keys: Shift + PageUp / PageDown
                    if shift && sym == 0xFF55 {
                        let max_off = grid.scrollback.len();
                        grid.scroll_offset = (grid.scroll_offset + grid.rows / 2).min(max_off);
                        grid.mark_all_dirty();
                        continue;
                    }
                    if shift && sym == 0xFF56 {
                        grid.scroll_offset = grid.scroll_offset.saturating_sub(grid.rows / 2);
                        grid.mark_all_dirty();
                        continue;
                    }

                    let bytes = encode_key(sym, state, grid.app_cursor_keys);
                    if !bytes.is_empty() {
                        if sel_start.is_some() {
                            sel_start = None;
                            sel_end = None;
                            grid.mark_all_dirty();
                        }
                        grid.scroll_offset = 0;
                        pty.write_all(&bytes);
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
                Ok(n) => {
                    parser.advance(&mut grid, &pty_buf[..n]);
                }
                Err(true) => {
                    pty_closed = true;
                    break;
                }
                Err(false) => break,
            }
        }
        if !grid.pending_reply.is_empty() {
            let reply = std::mem::take(&mut grid.pending_reply);
            pty.write_all(&reply);
        }
        if pty_closed {
            break;
        }

        if grid.title_changed && custom_title.is_none() {
            set_window_title(&conn, win, net_wm_name, utf8_string, &grid.title);
            grid.title_changed = false;
        }

        // 3. Incrementally repaint dirty rows and flush X11
        let sel = match (sel_start, sel_end) {
            (Some(a), Some(b)) if a != b => Some((a, b)),
            _ => None,
        };
        renderer.render_dirty(&conn, win, gc, depth, &mut grid, &mut atlas, focused, sel);
        let _ = conn.flush();

        // Check carry-over buffered X11 events before blocking on poll()
        match conn.poll_for_event() {
            Ok(Some(ev)) => {
                carry_over = Some(ev);
                continue;
            }
            Ok(None) => {}
            Err(_) => break,
        }

        let (_, _, x_err) = wait_fds(x11_fd, pty.master_fd);
        if x_err {
            break;
        }
    }
}
