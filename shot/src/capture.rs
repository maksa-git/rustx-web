use crate::annotate::sample_pixel_hex;
use rustx_common::app::{KeymapCache, KEY_ESCAPE, KEY_KP_ENTER, KEY_RETURN};
use rustx_common::gfx::{Canvas, FontCache};
use rustx_common::theme::{adwaita, AccentPalette};
use rustx_media::image_decode::DecodedImage;
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::ConnectionExt as XFixesExt;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

const HUD_BG: u32 = 0x232327;
const HUD_BTN: u32 = 0x2A2A2F;
const HUD_BTN_HOV: u32 = 0x34343A;

#[derive(Clone, Debug)]
pub struct CapturedWindowInfo {
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionOutcome {
    Edit(u32, u32, u32, u32),
    Copy(u32, u32, u32, u32),
    Save(u32, u32, u32, u32),
    Cancelled,
}

struct ColorMask {
    mask: u32,
    shift: u32,
    max_val: u32,
}

impl ColorMask {
    fn from_mask(mask: u32, default_shift: u32) -> Self {
        if mask == 0 {
            return Self {
                mask: 0xFF << default_shift,
                shift: default_shift,
                max_val: 255,
            };
        }
        let shift = mask.trailing_zeros();
        let max_val = (mask >> shift).max(1);
        Self { mask, shift, max_val }
    }

    #[inline]
    fn extract(&self, px: u32) -> u8 {
        let raw = (px & self.mask) >> self.shift;
        if self.max_val == 255 {
            raw as u8
        } else {
            ((raw * 255 + self.max_val / 2) / self.max_val).min(255) as u8
        }
    }
}

fn root_visual_masks(screen: &Screen) -> (ColorMask, ColorMask, ColorMask) {
    for d in &screen.allowed_depths {
        for v in &d.visuals {
            if v.visual_id == screen.root_visual {
                return (
                    ColorMask::from_mask(v.red_mask, 16),
                    ColorMask::from_mask(v.green_mask, 8),
                    ColorMask::from_mask(v.blue_mask, 0),
                );
            }
        }
    }
    (
        ColorMask::from_mask(0x00FF0000, 16),
        ColorMask::from_mask(0x0000FF00, 8),
        ColorMask::from_mask(0x000000FF, 0),
    )
}

pub fn capture_root_region(
    conn: &RustConnection,
    screen: &Screen,
    rx: i32,
    ry: i32,
    rw: u32,
    rh: u32,
    include_cursor: bool,
) -> Result<DecodedImage, String> {
    let sw = screen.width_in_pixels as i32;
    let sh = screen.height_in_pixels as i32;
    let x0 = rx.clamp(0, (sw - 1).max(0));
    let y0 = ry.clamp(0, (sh - 1).max(0));
    let w = (rw as i32).min(sw - x0).max(1) as u32;
    let h = (rh as i32).min(sh - y0).max(1) as u32;

    let (rm, gm, bm) = root_visual_masks(screen);
    let msb_first = conn.setup().image_byte_order == ImageOrder::MSB_FIRST;
    let bpp_bytes = {
        let fmt = conn
            .setup()
            .pixmap_formats
            .iter()
            .find(|f| f.depth == screen.root_depth);
        (fmt.map(|f| f.bits_per_pixel).unwrap_or(32) / 8).max(3) as usize
    };

    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
    let strip_h = 256u32;
    let mut y_off = 0u32;

    while y_off < h {
        let cur_h = strip_h.min(h - y_off);
        let reply = conn
            .get_image(
                ImageFormat::Z_PIXMAP,
                screen.root,
                x0 as i16,
                (y0 + y_off as i32) as i16,
                w as u16,
                cur_h as u16,
                !0u32,
            )
            .map_err(|e| format!("X11 GetImage failed: {}", e))?
            .reply()
            .map_err(|e| format!("X11 GetImage reply failed: {}", e))?;

        let raw = &reply.data;
        let row_bytes = (raw.len() / (cur_h as usize).max(1)).max((w as usize) * bpp_bytes);
        for row in 0..cur_h {
            let src_row = (row as usize) * row_bytes;
            let dst_row = (((y_off + row) * w) as usize) * 4;
            for col in 0..w {
                let s = src_row + (col as usize) * bpp_bytes;
                let px_u32 = if bpp_bytes >= 4 && s + 3 < raw.len() {
                    if msb_first {
                        u32::from_be_bytes([raw[s], raw[s + 1], raw[s + 2], raw[s + 3]])
                    } else {
                        u32::from_le_bytes([raw[s], raw[s + 1], raw[s + 2], raw[s + 3]])
                    }
                } else if s + 2 < raw.len() {
                    if msb_first {
                        ((raw[s] as u32) << 16) | ((raw[s + 1] as u32) << 8) | (raw[s + 2] as u32)
                    } else {
                        (raw[s] as u32) | ((raw[s + 1] as u32) << 8) | ((raw[s + 2] as u32) << 16)
                    }
                } else {
                    0
                };
                let d = dst_row + (col as usize) * 4;
                rgba[d] = rm.extract(px_u32);
                rgba[d + 1] = gm.extract(px_u32);
                rgba[d + 2] = bm.extract(px_u32);
                rgba[d + 3] = 255;
            }
        }
        y_off += cur_h;
    }

    if include_cursor {
        let _ = conn.xfixes_query_version(4, 0);
        if let Some(c_rep) = conn.xfixes_get_cursor_image().ok().and_then(|c| c.reply().ok()) {
            let cx0 = c_rep.x as i32 - c_rep.xhot as i32 - x0;
            let cy0 = c_rep.y as i32 - c_rep.yhot as i32 - y0;
            for py in 0..c_rep.height as i32 {
                let dy = cy0 + py;
                if dy < 0 || dy >= h as i32 {
                    continue;
                }
                for px in 0..c_rep.width as i32 {
                    let dx = cx0 + px;
                    if dx < 0 || dx >= w as i32 {
                        continue;
                    }
                    let idx = (py as usize)
                        .checked_mul(c_rep.width as usize)
                        .and_then(|row| row.checked_add(px as usize));
                    let Some(&argb) = idx.and_then(|i| c_rep.cursor_image.get(i)) else {
                        continue;
                    };
                    let a = (argb >> 24) & 0xFF;
                    if a == 0 {
                        continue;
                    }
                    let sr = (argb >> 16) & 0xFF;
                    let sg = (argb >> 8) & 0xFF;
                    let sb = argb & 0xFF;
                    let di = ((dy as u32 * w + dx as u32) * 4) as usize;
                    let inv = 255 - a;
                    rgba[di] = (sr + (rgba[di] as u32 * inv) / 255).min(255) as u8;
                    rgba[di + 1] = (sg + (rgba[di + 1] as u32 * inv) / 255).min(255) as u8;
                    rgba[di + 2] = (sb + (rgba[di + 2] as u32 * inv) / 255).min(255) as u8;
                    rgba[di + 3] = 255;
                }
            }
        }
    }

    Ok(DecodedImage {
        width: w,
        height: h,
        rgba,
        format: "PNG".into(),
        file_bytes: (w as u64) * (h as u64) * 4,
    })
}

fn intern(conn: &RustConnection, name: &[u8]) -> Atom {
    conn.intern_atom(false, name)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.atom)
        .unwrap_or(0)
}

fn read_str_prop(conn: &RustConnection, win: Window, prop: Atom) -> Option<String> {
    if prop == 0 {
        return None;
    }
    let rep = conn
        .get_property(false, win, prop, AtomEnum::ANY, 0, 1024)
        .ok()?
        .reply()
        .ok()?;
    if rep.value.is_empty() {
        return None;
    }
    Some(String::from_utf8_lossy(&rep.value).trim_end_matches('\0').to_string())
}

pub fn list_capture_windows(
    conn: &RustConnection,
    screen: &Screen,
    exclude_win: Window,
) -> Vec<CapturedWindowInfo> {
    let sw = screen.width_in_pixels as i32;
    let sh = screen.height_in_pixels as i32;
    let stacking = intern(conn, b"_NET_CLIENT_LIST_STACKING");
    let net_name = intern(conn, b"_NET_WM_NAME");

    let mut ids: Vec<Window> = if stacking != 0 {
        conn.get_property(false, screen.root, stacking, AtomEnum::WINDOW, 0, 1024)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|it| it.collect()))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    if ids.is_empty() {
        if let Ok(tree) = conn.query_tree(screen.root).ok().and_then(|c| c.reply().ok()).ok_or(()) {
            ids = tree.children;
        }
    }
    // Highest stacking window first
    ids.reverse();

    let mut out = Vec::new();
    for wid in ids {
        if wid == exclude_win || wid == screen.root {
            continue;
        }
        let Ok(attrs) = conn.get_window_attributes(wid).ok().and_then(|c| c.reply().ok()).ok_or(()) else {
            continue;
        };
        if attrs.map_state != MapState::VIEWABLE {
            continue;
        }
        let Ok(geom) = conn.get_geometry(wid).ok().and_then(|c| c.reply().ok()).ok_or(()) else {
            continue;
        };
        let Ok(tr) = conn.translate_coordinates(wid, screen.root, 0, 0).ok().and_then(|c| c.reply().ok()).ok_or(()) else {
            continue;
        };
        let x0 = (tr.dst_x as i32).clamp(0, sw);
        let y0 = (tr.dst_y as i32).clamp(0, sh);
        let x1 = (tr.dst_x as i32 + geom.width as i32).clamp(0, sw);
        let y1 = (tr.dst_y as i32 + geom.height as i32).clamp(0, sh);
        let w = (x1 - x0) as u32;
        let h = (y1 - y0) as u32;
        if w < 24 || h < 24 {
            continue;
        }
        let class = read_str_prop(conn, wid, AtomEnum::WM_CLASS.into())
            .unwrap_or_default()
            .split('\0')
            .find(|s| !s.is_empty())
            .unwrap_or("")
            .to_string();
        if class.eq_ignore_ascii_case("rustx-shell") {
            continue;
        }
        let title = read_str_prop(conn, wid, net_name)
            .or_else(|| read_str_prop(conn, wid, AtomEnum::WM_NAME.into()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if class.is_empty() {
                    format!("Window 0x{:x}", wid)
                } else {
                    class.clone()
                }
            });
        out.push(CapturedWindowInfo {
            title,
            x: x0,
            y: y0,
            w,
            h,
        });
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DragAction {
    None,
    Drawing(i32, i32),
    Move(i32, i32),
    Resize(i32, i32), // corner mask: bits (-1..1, -1..1) encoded
}

fn make_overlay_window(
    conn: &RustConnection,
    screen: &Screen,
    cursor_glyph: u16,
    cursor_name: &[u8],
) -> Result<(Window, Gcontext, KeymapCache), String> {
    struct TempCursor<'a> {
        conn: &'a RustConnection,
        font: Font,
        cursor: Cursor,
    }
    impl Drop for TempCursor<'_> {
        fn drop(&mut self) {
            if self.cursor != 0 {
                let _ = self.conn.free_cursor(self.cursor);
            }
            let _ = self.conn.close_font(self.font);
        }
    }

    let cur_font = conn.generate_id().map_err(|e| e.to_string())?;
    let _ = conn.open_font(cur_font, b"cursor");
    let cur = conn.generate_id().unwrap_or(0);
    let temp_cursor = TempCursor {
        conn,
        font: cur_font,
        cursor: cur,
    };
    if cur != 0 {
        let _ = conn.create_glyph_cursor(
            cur,
            cur_font,
            cur_font,
            cursor_glyph,
            cursor_glyph + 1,
            65535,
            65535,
            65535,
            0,
            0,
            0,
        );
        let _ = conn.xfixes_set_cursor_name(cur, cursor_name);
    }

    let win = conn.generate_id().map_err(|e| e.to_string())?;
    conn.create_window(
        screen.root_depth,
        win,
        screen.root,
        0,
        0,
        screen.width_in_pixels,
        screen.height_in_pixels,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .override_redirect(1)
            .background_pixel(0)
            .cursor(cur)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::KEY_PRESS
                    | EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::POINTER_MOTION,
            ),
    )
    .map_err(|e| format!("Overlay window failed: {}", e))?;

    // X11 keeps the cursor glyph alive for the window after FreeCursor/CloseFont.
    drop(temp_cursor);

    let gc = conn.generate_id().map_err(|e| e.to_string())?;
    let _ = conn.create_gc(gc, win, &CreateGCAux::new());
    let _ = conn.map_window(win);
    let _ = conn.set_input_focus(InputFocus::PARENT, win, x11rb::CURRENT_TIME);
    let _ = conn.flush();
    let keymap = KeymapCache::load(conn);
    Ok((win, gc, keymap))
}

fn blit_dimmed_frozen(canvas: &mut Canvas, frozen: &DecodedImage, sel: Option<(i32, i32, i32, i32)>) {
    let cw = canvas.width.min(frozen.width) as usize;
    let ch = canvas.height.min(frozen.height) as usize;
    let (sx0, sy0, sx1, sy1) = match sel {
        Some((x, y, w, h)) if w > 0 && h > 0 => (x, y, x + w, y + h),
        _ => (-1, -1, -1, -1),
    };
    for y in 0..ch {
        let in_y = (y as i32) >= sy0 && (y as i32) < sy1;
        for x in 0..cw {
            let si = (y * (frozen.width as usize) + x) * 4;
            let di = (y * (canvas.width as usize) + x) * 4;
            let inside = in_y && (x as i32) >= sx0 && (x as i32) < sx1;
            if inside {
                canvas.data[di] = frozen.rgba[si + 2];
                canvas.data[di + 1] = frozen.rgba[si + 1];
                canvas.data[di + 2] = frozen.rgba[si];
                canvas.data[di + 3] = 255;
            } else {
                canvas.data[di] = ((frozen.rgba[si + 2] as u16 * 135) / 255) as u8;
                canvas.data[di + 1] = ((frozen.rgba[si + 1] as u16 * 135) / 255) as u8;
                canvas.data[di + 2] = ((frozen.rgba[si] as u16 * 135) / 255) as u8;
                canvas.data[di + 3] = 255;
            }
        }
    }
}

fn draw_loupe(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    frozen: &DecodedImage,
    mx: i32,
    my: i32,
    accent: AccentPalette,
) {
    let Some(expected) = (frozen.width as usize)
        .checked_mul(frozen.height as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return;
    };
    if frozen.width == 0 || frozen.height == 0 || frozen.rgba.len() < expected {
        return;
    }
    let max_x = (frozen.width - 1).min(i32::MAX as u32) as i32;
    let max_y = (frozen.height - 1).min(i32::MAX as u32) as i32;

    let lw = 112;
    let lh = 136;
    let lx = if mx + 24 + lw > canvas.width as i32 - 8 {
        mx - 20 - lw
    } else {
        mx + 20
    }
    .max(8);
    let ly = if my + 24 + lh > canvas.height as i32 - 8 {
        my - 20 - lh
    } else {
        my + 20
    }
    .max(8);

    canvas.fill_rounded_rect(lx - 2, ly - 2, lw + 4, lh + 4, adwaita::RADIUS_MD, HUD_BG, 244);
    canvas.stroke_rounded_rect(lx - 2, ly - 2, lw + 4, lh + 4, adwaita::RADIUS_MD, accent.primary, 255);

    // 4x zoom of 26x26 pixels around cursor
    let box_sz = 104;
    let bx = lx + 4;
    let by = ly + 4;
    for dy in 0..box_sz {
        let sy = (my - 13 + dy / 4).clamp(0, max_y) as u32;
        for dx in 0..box_sz {
            let sx = (mx - 13 + dx / 4).clamp(0, max_x) as u32;
            let idx = ((sy * frozen.width + sx) * 4) as usize;
            canvas.blend_pixel(
                bx + dx,
                by + dy,
                frozen.rgba[idx],
                frozen.rgba[idx + 1],
                frozen.rgba[idx + 2],
                255,
            );
        }
    }
    canvas.stroke_rounded_rect(bx + 50, by + 50, 5, 5, 0, 0xFFFFFF, 220);
    let sx = mx.clamp(0, max_x) as u32;
    let sy = my.clamp(0, max_y) as u32;
    let (r, g, b, hex) = sample_pixel_hex(frozen, sx, sy);
    let sw_col = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
    canvas.fill_rounded_rect(lx + 6, ly + 113, 16, 16, 8, sw_col, 255);
    canvas.stroke_rounded_rect(lx + 6, ly + 113, 16, 16, 8, 0xFFFFFF, 90);
    canvas.draw_text_bold(fonts, &hex, lx + 28, ly + 125, 11.5, 0xFFFFFF);
}

fn action_bar_rect(sx: i32, sy: i32, sw: i32, sh: i32, cw: i32, ch: i32) -> (i32, i32, i32, i32) {
    let bw = 252;
    let bh = 36;
    let bx = (sx + sw - bw).clamp(8, (cw - bw - 8).max(8));
    let by = if sy + sh + 10 + bh <= ch - 8 {
        sy + sh + 10
    } else if sy - bh - 10 >= 8 {
        sy - bh - 10
    } else {
        (sy + sh - bh - 10).max(8)
    };
    (bx, by, bw, bh)
}

pub fn run_region_selector_overlay(
    frozen: &DecodedImage,
    accent: AccentPalette,
) -> Result<RegionOutcome, String> {
    let (conn, screen_num) = x11rb::connect(None).map_err(|e| format!("X11 connect failed: {}", e))?;
    let screen = conn.setup().roots[screen_num].clone();
    let (ov_win, gc, keymap) = make_overlay_window(&conn, &screen, 34, b"crosshair")?;

    let mut canvas = Canvas::new(frozen.width, frozen.height);
    let mut fonts = FontCache::new();
    let mut sel: Option<(i32, i32, i32, i32)> = None;
    let mut drag = DragAction::None;
    let mut mouse = ((frozen.width / 2) as i32, (frozen.height / 2) as i32);
    let mut hover_btn: Option<usize> = None;
    let mut dirty = true;
    let mut outcome = RegionOutcome::Cancelled;

    'evloop: loop {
        if dirty {
            blit_dimmed_frozen(&mut canvas, frozen, sel);

            if let Some((sx, sy, sw, sh)) = sel {
                canvas.stroke_rounded_rect(sx, sy, sw, sh, 0, accent.primary, 255);
                canvas.stroke_rounded_rect(sx + 1, sy + 1, (sw - 2).max(1), (sh - 2).max(1), 0, 0xFFFFFF, 210);
                // 8 corner/edge handles
                for (hx, hy) in [
                    (sx, sy),
                    (sx + sw / 2, sy),
                    (sx + sw, sy),
                    (sx + sw, sy + sh / 2),
                    (sx + sw, sy + sh),
                    (sx + sw / 2, sy + sh),
                    (sx, sy + sh),
                    (sx, sy + sh / 2),
                ] {
                    canvas.fill_rounded_rect(hx - 4, hy - 4, 8, 8, 2, 0xFFFFFF, 255);
                    canvas.stroke_rounded_rect(hx - 4, hy - 4, 8, 8, 2, accent.primary, 255);
                }

                let badge = format!("{} × {}  ({}, {})", sw, sh, sx, sy);
                let py = (sy - 28).max(8);
                let bw = fonts.measure_text_bold(&badge, 11.5) + 20;
                let bx = sx.clamp(8, (canvas.width as i32 - bw - 8).max(8));
                canvas.fill_rounded_rect(bx, py, bw, 22, adwaita::RADIUS_SM, HUD_BG, 242);
                canvas.stroke_rounded_rect(bx, py, bw, 22, adwaita::RADIUS_SM, 0xFFFFFF, 20);
                canvas.draw_text_bold(&mut fonts, &badge, bx + 10, py + 15, 11.5, 0xF4F4F5);

                if drag == DragAction::None && sw >= 16 && sh >= 16 {
                    let (ax, ay, aw, ah) = action_bar_rect(sx, sy, sw, sh, canvas.width as i32, canvas.height as i32);
                    // Flat minimal 10px floating HUD bar
                    canvas.fill_rounded_rect(ax, ay, aw, ah, adwaita::RADIUS_MD, HUD_BG, 244);
                    canvas.stroke_rounded_rect(ax, ay, aw, ah, adwaita::RADIUS_MD, 0xFFFFFF, 20);
                    let labels = ["Edit", "Copy", "Save", "Cancel"];
                    for (i, lbl) in labels.iter().enumerate() {
                        let bx = ax + 6 + (i as i32) * 61;
                        let hov = hover_btn == Some(i);
                        let (bg, fg) = if i == 0 {
                            (if hov { accent.hover } else { accent.primary }, accent.on_primary)
                        } else if hov {
                            (HUD_BTN_HOV, 0xF4F4F5)
                        } else {
                            (HUD_BTN, 0xF4F4F5)
                        };
                        canvas.fill_rounded_rect(bx, ay + 5, 57, 26, adwaita::RADIUS_XS, bg, 255);
                        let tw = fonts.measure_text_bold(lbl, 11.0);
                        canvas.draw_text_bold(&mut fonts, lbl, bx + (57 - tw) / 2, ay + 22, 11.0, fg);
                    }
                }
            } else {
                let banner = "Drag to select region · Click right button or Esc to cancel";
                let bw = 380.min((canvas.width as i32 - 16).max(120));
                let bx = (canvas.width as i32 - bw) / 2;
                canvas.fill_rounded_rect(bx, 20, bw, 30, adwaita::RADIUS_SM, HUD_BG, 242);
                canvas.stroke_rounded_rect(bx, 20, bw, 30, adwaita::RADIUS_SM, 0xFFFFFF, 20);
                let mut bt = banner.to_string();
                let max_tw = (bw - 20).max(60);
                if fonts.measure_text_bold(&bt, 11.5) > max_tw {
                    while !bt.is_empty() && fonts.measure_text_bold(&format!("{bt}…"), 11.5) > max_tw {
                        bt.pop();
                    }
                    bt.push('…');
                }
                let tw = fonts.measure_text_bold(&bt, 11.5);
                canvas.draw_text_bold(&mut fonts, &bt, bx + (bw - tw) / 2, 39, 11.5, 0xFFFFFF);
            }

            if drag != DragAction::None || sel.is_none() {
                draw_loupe(&mut canvas, &mut fonts, frozen, mouse.0, mouse.1, accent);
            }

            canvas.put_to_x11(&conn, ov_win, gc, screen.root_depth);
            dirty = false;
        }

        let ev = match conn.wait_for_event() {
            Ok(e) => e,
            Err(_) => break,
        };
        match ev {
            Event::Expose(_) => {
                canvas.put_to_x11(&conn, ov_win, gc, screen.root_depth);
            }
            Event::MotionNotify(e) => {
                mouse = (e.event_x as i32, e.event_y as i32);
                match drag {
                    DragAction::Drawing(ax, ay) => {
                        let x0 = ax.min(mouse.0).max(0);
                        let y0 = ay.min(mouse.1).max(0);
                        let x1 = ax.max(mouse.0).min(canvas.width as i32);
                        let y1 = ay.max(mouse.1).min(canvas.height as i32);
                        sel = Some((x0, y0, (x1 - x0).max(1), (y1 - y0).max(1)));
                        dirty = true;
                    }
                    DragAction::Move(off_x, off_y) => {
                        if let Some((_, _, sw, sh)) = sel {
                            let nx = (mouse.0 - off_x).clamp(0, canvas.width as i32 - sw);
                            let ny = (mouse.1 - off_y).clamp(0, canvas.height as i32 - sh);
                            sel = Some((nx, ny, sw, sh));
                            dirty = true;
                        }
                    }
                    DragAction::Resize(ax, ay) => {
                        let x0 = ax.min(mouse.0).max(0);
                        let y0 = ay.min(mouse.1).max(0);
                        let x1 = ax.max(mouse.0).min(canvas.width as i32);
                        let y1 = ay.max(mouse.1).min(canvas.height as i32);
                        sel = Some((x0, y0, (x1 - x0).max(8), (y1 - y0).max(8)));
                        dirty = true;
                    }
                    DragAction::None => {
                        let next_hov = if let Some((sx, sy, sw, sh)) = sel {
                            let (ax, ay, aw, ah) = action_bar_rect(sx, sy, sw, sh, canvas.width as i32, canvas.height as i32);
                            if mouse.0 >= ax && mouse.0 < ax + aw && mouse.1 >= ay && mouse.1 < ay + ah {
                                Some(((mouse.0 - ax - 6) / 61).clamp(0, 3) as usize)
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        if next_hov != hover_btn || sel.is_none() {
                            hover_btn = next_hov;
                            dirty = true;
                        }
                    }
                }
            }
            Event::ButtonPress(e) => {
                if e.detail == 3 {
                    outcome = RegionOutcome::Cancelled;
                    break 'evloop;
                }
                if e.detail == 1 {
                    let mx = e.event_x as i32;
                    let my = e.event_y as i32;
                    if let Some((sx, sy, sw, sh)) = sel {
                        let (ax, ay, aw, ah) = action_bar_rect(sx, sy, sw, sh, canvas.width as i32, canvas.height as i32);
                        if mx >= ax && mx < ax + aw && my >= ay && my < ay + ah {
                            let btn = ((mx - ax - 6) / 61).clamp(0, 3);
                            outcome = match btn {
                                0 => RegionOutcome::Edit(sx as u32, sy as u32, sw as u32, sh as u32),
                                1 => RegionOutcome::Copy(sx as u32, sy as u32, sw as u32, sh as u32),
                                2 => RegionOutcome::Save(sx as u32, sy as u32, sw as u32, sh as u32),
                                _ => RegionOutcome::Cancelled,
                            };
                            break 'evloop;
                        }
                        // Near a corner for resize?
                        let corners = [
                            (sx, sy, sx + sw, sy + sh),
                            (sx + sw, sy, sx, sy + sh),
                            (sx, sy + sh, sx + sw, sy),
                            (sx + sw, sy + sh, sx, sy),
                        ];
                        if let Some(&(_, _, anchor_x, anchor_y)) = corners
                            .iter()
                            .find(|(cx, cy, _, _)| (mx - cx).abs() <= 10 && (my - cy).abs() <= 10)
                        {
                            drag = DragAction::Resize(anchor_x, anchor_y);
                            continue;
                        }
                        if mx >= sx && mx <= sx + sw && my >= sy && my <= sy + sh {
                            drag = DragAction::Move(mx - sx, my - sy);
                            continue;
                        }
                    }
                    drag = DragAction::Drawing(mx, my);
                    sel = Some((mx, my, 1, 1));
                    dirty = true;
                }
            }
            Event::ButtonRelease(e) => {
                if e.detail == 1 && drag != DragAction::None {
                    drag = DragAction::None;
                    if let Some((_, _, sw, sh)) = sel {
                        if sw < 6 || sh < 6 {
                            sel = None;
                        }
                    }
                    dirty = true;
                }
            }
            Event::KeyPress(e) => {
                let (sym, _) = keymap.keycode_to_key(e.detail, e.state.contains(KeyButMask::SHIFT));
                if sym == KEY_ESCAPE {
                    outcome = RegionOutcome::Cancelled;
                    break 'evloop;
                } else if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                    if let Some((sx, sy, sw, sh)) = sel {
                        if sw >= 6 && sh >= 6 {
                            outcome = RegionOutcome::Edit(sx as u32, sy as u32, sw as u32, sh as u32);
                            break 'evloop;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let _ = conn.destroy_window(ov_win);
    let _ = conn.free_gc(gc);
    let _ = conn.flush();
    Ok(outcome)
}

pub fn run_window_picker_overlay(
    frozen: &DecodedImage,
    windows: &[CapturedWindowInfo],
    accent: AccentPalette,
) -> Result<Option<CapturedWindowInfo>, String> {
    if windows.is_empty() {
        return Ok(None);
    }
    let (conn, screen_num) = x11rb::connect(None).map_err(|e| format!("X11 connect failed: {}", e))?;
    let screen = conn.setup().roots[screen_num].clone();
    let (ov_win, gc, keymap) = make_overlay_window(&conn, &screen, 60, b"hand2")?;

    let mut canvas = Canvas::new(frozen.width, frozen.height);
    let mut fonts = FontCache::new();
    let mut hovered_idx: Option<usize> = Some(0);
    let mut dirty = true;
    let mut chosen: Option<CapturedWindowInfo> = None;

    'evloop: loop {
        if dirty {
            let sel_rect = hovered_idx.and_then(|i| windows.get(i)).map(|w| (w.x, w.y, w.w as i32, w.h as i32));
            blit_dimmed_frozen(&mut canvas, frozen, sel_rect);
            if let Some(w) = hovered_idx.and_then(|i| windows.get(i)) {
                canvas.stroke_rounded_rect(w.x, w.y, w.w as i32, w.h as i32, 0, accent.primary, 255);
                canvas.stroke_rounded_rect(w.x + 1, w.y + 1, (w.w as i32 - 2).max(1), (w.h as i32 - 2).max(1), 0, accent.primary, 255);
                let label = format!("Click to capture: {} ({}×{})", w.title, w.w, w.h);
                let bw = 420.min((canvas.width as i32 - 24).max(120));
                let bx = (w.x + (w.w as i32 - bw) / 2).clamp(12, (canvas.width as i32 - bw - 12).max(12));
                let by = (w.y + 14).clamp(12, (canvas.height as i32 - 44).max(12));
                canvas.fill_rounded_rect(bx, by, bw, 32, adwaita::RADIUS_SM, HUD_BG, 242);
                canvas.stroke_rounded_rect(bx, by, bw, 32, adwaita::RADIUS_SM, accent.primary, 255);
                let max_lw = (bw - 28).max(40);
                let shown = if fonts.measure_text_bold(&label, 12.0) <= max_lw {
                    label
                } else {
                    let mut s = label;
                    while !s.is_empty() && fonts.measure_text_bold(&format!("{s}…"), 12.0) > max_lw {
                        s.pop();
                    }
                    format!("{s}…")
                };
                canvas.draw_text_bold(&mut fonts, &shown, bx + 14, by + 21, 12.0, 0xF4F4F5);
            } else {
                canvas.fill_rounded_rect(24, 24, 340, 32, adwaita::RADIUS_SM, HUD_BG, 242);
                canvas.stroke_rounded_rect(24, 24, 340, 32, adwaita::RADIUS_SM, 0xFFFFFF, 20);
                canvas.draw_text_bold(&mut fonts, "Hover any window and click · Esc to cancel", 38, 45, 11.5, 0xFFFFFF);
            }
            canvas.put_to_x11(&conn, ov_win, gc, screen.root_depth);
            dirty = false;
        }

        let ev = match conn.wait_for_event() {
            Ok(e) => e,
            Err(_) => break,
        };
        match ev {
            Event::Expose(_) => canvas.put_to_x11(&conn, ov_win, gc, screen.root_depth),
            Event::MotionNotify(e) => {
                let mx = e.event_x as i32;
                let my = e.event_y as i32;
                let next = windows
                    .iter()
                    .position(|w| mx >= w.x && mx < w.x + w.w as i32 && my >= w.y && my < w.y + w.h as i32);
                if next != hovered_idx {
                    hovered_idx = next;
                    dirty = true;
                }
            }
            Event::ButtonPress(e) => {
                if e.detail == 3 {
                    chosen = None;
                    break 'evloop;
                }
                if e.detail == 1 {
                    let mx = e.event_x as i32;
                    let my = e.event_y as i32;
                    chosen = windows
                        .iter()
                        .find(|w| mx >= w.x && mx < w.x + w.w as i32 && my >= w.y && my < w.y + w.h as i32)
                        .cloned();
                    break 'evloop;
                }
            }
            Event::KeyPress(e) => {
                let (sym, _) = keymap.keycode_to_key(e.detail, e.state.contains(KeyButMask::SHIFT));
                if sym == KEY_ESCAPE {
                    chosen = None;
                    break 'evloop;
                } else if sym == KEY_RETURN || sym == KEY_KP_ENTER {
                    chosen = hovered_idx.and_then(|i| windows.get(i).cloned());
                    break 'evloop;
                }
            }
            _ => {}
        }
    }

    let _ = conn.destroy_window(ov_win);
    let _ = conn.free_gc(gc);
    let _ = conn.flush();
    Ok(chosen)
}
