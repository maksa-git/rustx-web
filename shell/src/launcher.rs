use crate::apps::{glyph_for_name, ids_match, AppEntry, IconCache, PinnedApp};
use crate::glass::BackdropBlur;
use crate::panel::{TEXT_PRIMARY, TEXT_SECONDARY};
use rustx_common::gfx::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
use rustx_common::theme::{self as th, AccentPalette};

pub const LAUNCHER_W: u32 = 600;
pub const LAUNCHER_H: u32 = 476;
pub const LAUNCHER_RADIUS: i32 = 16;
pub const LAUNCHER_MAX_ROWS: usize = 7;
pub const LAUNCHER_ROW_H: i32 = 48;
pub const LAUNCHER_LIST_Y: i32 = 78;
pub const SB_X: i32 = LAUNCHER_W as i32 - 14;
pub const SB_W: i32 = 5;
pub const PIN_BTN_W: i32 = 74;
pub const PIN_BTN_H: i32 = 26;
pub const PIN_BTN_X: i32 = LAUNCHER_W as i32 - 30 - PIN_BTN_W;

/// Returns `(thumb_y, thumb_h)` in logical pixels for the launcher's right-hand scrollbar.
pub fn launcher_scrollbar_thumb(total: usize, scroll: usize) -> Option<(i32, i32)> {
    if total <= LAUNCHER_MAX_ROWS {
        return None;
    }
    let track_y = LAUNCHER_LIST_Y + 2;
    let track_h = (LAUNCHER_MAX_ROWS as i32) * LAUNCHER_ROW_H - 8;
    let thumb_h = ((LAUNCHER_MAX_ROWS as i32 * track_h) / total as i32)
        .max(24)
        .min(track_h);
    let max_scroll = (total - LAUNCHER_MAX_ROWS).max(1);
    let clamped = scroll.min(max_scroll);
    let thumb_y = track_y + ((track_h - thumb_h) * clamped as i32) / max_scroll as i32;
    Some((thumb_y, thumb_h))
}

#[allow(clippy::too_many_arguments)]
pub fn draw_launcher(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    backdrop: &BackdropBlur,
    win_x: i32,
    win_y: i32,
    scale: f32,
    query: &str,
    filtered: &[&AppEntry],
    selected: usize,
    scroll: usize,
    sb_active: bool,
    pinned_apps: &[PinnedApp],
    pin_hover_row: Option<usize>,
    accent: AccentPalette,
) {
    backdrop.fill_frosted_panel(
        canvas,
        win_x,
        win_y,
        scale_i32(LAUNCHER_RADIUS, scale),
        0x161B28,
        0x0E121B,
        226,
        0xFFFFFF,
        44,
        38,
    );

    let ico_px = scale_u32(32, scale);
    let mut sc = ScaledCanvas::new(canvas, scale);
    let w = LAUNCHER_W as i32;
    let h = LAUNCHER_H as i32;

    sc.fill_rounded_rect(20, 20, w - 40, 44, 12, 0x080B12, 185);
    sc.stroke_rounded_rect(20, 20, w - 40, 44, 12, accent.primary, 175);
    sc.fill_circle(37, 40, 5.5, TEXT_SECONDARY, 255);
    sc.fill_circle(37, 40, 3.6, 0x0A0D14, 255);
    for d in 0i32..=4 {
        sc.draw_stroke_dot(41 + d, 44 + d, TEXT_SECONDARY, 255);
    }

    if query.is_empty() {
        sc.draw_text(fonts, "Search apps & tools...", 54, 47, 14.0, TEXT_SECONDARY);
    } else {
        let display = format!("{}|", query);
        sc.draw_text(fonts, &display, 54, 47, 14.0, TEXT_PRIMARY);
    }

    let row_h = LAUNCHER_ROW_H;
    let start_y = LAUNCHER_LIST_Y;
    let max_rows = LAUNCHER_MAX_ROWS;
    let text_max_w = PIN_BTN_X - 72 - 12;

    if filtered.is_empty() {
        sc.draw_text(fonts, "No matching applications", 32, start_y + 28, 14.0, TEXT_SECONDARY);
    } else {
        let max_scroll = filtered.len().saturating_sub(max_rows);
        let eff_scroll = scroll.min(max_scroll);
        for (i, app) in filtered.iter().skip(eff_scroll).take(max_rows).enumerate() {
            let abs_idx = eff_scroll + i;
            let ry = start_y + (i as i32) * row_h;
            let is_selected = abs_idx == selected;
            if is_selected {
                sc.fill_rounded_rect(18, ry, w - 40, row_h - 4, 12, accent.primary, 54);
                sc.stroke_rounded_rect(18, ry, w - 40, row_h - 4, 12, accent.border, 155);
                sc.fill_rounded_rect(20, ry + 7, 3, row_h - 18, 1, accent.primary, 255);
            }

            let app_id = app.app_id();
            if let Some(ico) = icons.get_first(&[&app.icon_name, &app_id, "application-x-executable"], ico_px) {
                sc.blit_rgba_scaled(28, ry + 6, ico.width, ico.height, &ico.data);
            } else {
                let initial = glyph_for_name(&app.name, &app.icon_name);
                sc.fill_rounded_rect(28, ry + 6, 32, 32, 10, app.color, 255);
                let iw = sc.measure_text_bold(fonts, &initial, 14.0);
                sc.draw_text_bold(fonts, &initial, 28 + (32 - iw) / 2, ry + 27, 14.0, TEXT_PRIMARY);
            }

            let disp_name = sc.truncate_text_bold(fonts, &app.name, 13.5, text_max_w);
            sc.draw_text_bold(fonts, &disp_name, 72, ry + 21, 13.5, if is_selected { 0xF9FAFB } else { TEXT_PRIMARY });
            if !app.comment.is_empty() {
                let short = sc.truncate_text(fonts, &app.comment, 11.0, text_max_w);
                let sub_color = if is_selected { 0xD1D5DB } else { TEXT_SECONDARY };
                sc.draw_text(fonts, &short, 72, ry + 36, 11.0, sub_color);
            }

            let is_pinned = pinned_apps.iter().any(|p| ids_match(&p.id, &app_id));
            let is_pin_hover = pin_hover_row == Some(i);
            let py = ry + 9;

            if is_pinned {
                let (bg, alpha, border) = if is_pin_hover {
                    (0xFFFFFF, 46, accent.border)
                } else if is_selected {
                    (accent.primary, 75, accent.border)
                } else {
                    (accent.primary, 40, accent.primary)
                };
                sc.fill_rounded_rect(PIN_BTN_X, py, PIN_BTN_W, PIN_BTN_H, 13, bg, alpha);
                sc.stroke_rounded_rect(PIN_BTN_X, py, PIN_BTN_W, PIN_BTN_H, 13, border, 200);
                let dot_col = if is_selected { 0xFFFFFF } else { accent.soft_fg };
                sc.fill_circle(PIN_BTN_X + 12, py + 13, 2.5, dot_col, 255);
                sc.draw_text_bold(fonts, "Pinned", PIN_BTN_X + 19, py + 17, 11.5, 0xFFFFFF);
            } else {
                let (bg, alpha, border, txt) = if is_pin_hover {
                    (0xFFFFFF, 44, accent.border, TEXT_PRIMARY)
                } else if is_selected {
                    (0xFFFFFF, 28, accent.border, 0xFFFFFF)
                } else {
                    (0xFFFFFF, 16, th::BORDER_STRONG, TEXT_SECONDARY)
                };
                sc.fill_rounded_rect(PIN_BTN_X, py, PIN_BTN_W, PIN_BTN_H, 13, bg, alpha);
                sc.stroke_rounded_rect(PIN_BTN_X, py, PIN_BTN_W, PIN_BTN_H, 13, border, 150);
                let label = if is_pin_hover { "+ Pin" } else { "Pin" };
                let lw = sc.measure_text(fonts, label, 11.5);
                sc.draw_text(
                    fonts,
                    label,
                    PIN_BTN_X + (PIN_BTN_W - lw) / 2,
                    py + 17,
                    11.5,
                    txt,
                );
            }
        }

        if let Some((thumb_y, thumb_h)) = launcher_scrollbar_thumb(filtered.len(), eff_scroll) {
            let track_h = (max_rows as i32) * row_h - 8;
            sc.fill_rounded_rect(SB_X, start_y + 2, SB_W, track_h, 2, 0xFFFFFF, 18);
            let (tcol, talpha) = if sb_active {
                (accent.primary, 235)
            } else {
                (0x94A3B8, 165)
            };
            sc.fill_rounded_rect(SB_X, thumb_y, SB_W, thumb_h, 2, tcol, talpha);
        }
    }

    sc.fill_rect(20, h - 40, w - 40, 1, 0xFFFFFF, 22);
    sc.draw_text(
        fonts,
        "Type to search   Enter: Launch   Click Pin: Dock   Esc: Close",
        24,
        h - 15,
        11.5,
        TEXT_SECONDARY,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrollbar_thumb_bounds_and_visibility() {
        assert_eq!(launcher_scrollbar_thumb(5, 0), None);
        assert_eq!(launcher_scrollbar_thumb(7, 0), None);
        let (y0, h0) = launcher_scrollbar_thumb(28, 0).unwrap();
        assert_eq!(y0, LAUNCHER_LIST_Y + 2);
        assert!(h0 >= 24);
        let (y_end, h_end) = launcher_scrollbar_thumb(28, 100).unwrap();
        assert_eq!(h0, h_end);
        let track_h = (LAUNCHER_MAX_ROWS as i32) * LAUNCHER_ROW_H - 8;
        assert_eq!(y_end + h_end, LAUNCHER_LIST_Y + 2 + track_h);
    }
}
