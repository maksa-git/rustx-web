use crate::apps::{glyph_for_name, ids_match, AppEntry, IconCache, PinnedApp};
use crate::glass::{desktop_tint_alpha, BackdropBlur, GLASS_RIM, GLASS_RIM_ALPHA};
use rustx_common::gfx::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
use rustx_common::icons::{draw_symbol, draw_symbol_state, Symbol};
use rustx_common::theme::{m3e, AccentPalette, BADGE_INK, BADGE_PASTELS};

pub const LAUNCHER_W: u32 = 600;
pub const LAUNCHER_H: u32 = 542;
pub const LAUNCHER_RADIUS: i32 = m3e::SHAPE_EXTRA_LARGE;
pub const LAUNCHER_MAX_ROWS: usize = 7;
pub const LAUNCHER_ROW_H: i32 = 58;
pub const LAUNCHER_CARD_H: i32 = LAUNCHER_ROW_H - 4;
pub const LAUNCHER_LIST_Y: i32 = 78;
pub const SB_X: i32 = LAUNCHER_W as i32 - 14;
pub const SB_W: i32 = 5;
pub const PIN_BTN_W: i32 = 74;
pub const PIN_BTN_H: i32 = 26;
pub const PIN_BTN_Y: i32 = 15;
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
    transparency: bool,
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
        accent.bg_header,
        accent.bg_deep,
        desktop_tint_alpha(transparency),
        GLASS_RIM,
        GLASS_RIM_ALPHA,
        0,
    );

    let ico_px = scale_u32(20, scale);
    let mut sc = ScaledCanvas::new(canvas, scale);
    let w = LAUNCHER_W as i32;
    let h = LAUNCHER_H as i32;

    sc.fill_rounded_rect(20, 20, w - 40, 44, 22, accent.input_bg, 255);
    draw_symbol(&mut sc, Symbol::Search, 41, 42, 18, accent.text_secondary);

    if query.is_empty() {
        sc.draw_text(fonts, "Search apps & tools...", 58, 47, 14.0, accent.text_muted);
    } else {
        let display = format!("{}|", query);
        sc.draw_text(fonts, &display, 58, 47, 14.0, accent.text_primary);
    }

    let row_h = LAUNCHER_ROW_H;
    let start_y = LAUNCHER_LIST_Y;
    let max_rows = LAUNCHER_MAX_ROWS;
    let text_max_w = PIN_BTN_X - 72 - 12;

    if filtered.is_empty() {
        sc.draw_text(fonts, "No matching applications", 32, start_y + 28, 14.0, accent.text_secondary);
    } else {
        let max_scroll = filtered.len().saturating_sub(max_rows);
        let eff_scroll = scroll.min(max_scroll);
        for (i, app) in filtered.iter().skip(eff_scroll).take(max_rows).enumerate() {
            let abs_idx = eff_scroll + i;
            let ry = start_y + (i as i32) * row_h;
            let is_selected = abs_idx == selected;
            let top = if i == 0 { m3e::SHAPE_LARGE_INCREASED } else { m3e::SHAPE_EXTRA_SMALL };
            let last = i + 1 == max_rows || abs_idx + 1 == filtered.len();
            let bottom = if last { m3e::SHAPE_LARGE_INCREASED } else { m3e::SHAPE_EXTRA_SMALL };
            let fill = if is_selected { accent.secondary_bg } else { accent.surface_elevated };
            sc.fill_rounded_rect_corners(18, ry, w - 40, LAUNCHER_CARD_H, top, top, bottom, bottom, fill, 230);

            let app_id = app.app_id();
            let symbol = match app_id.as_str() {
                "__rustx_settings__" => Some(Symbol::Palette),
                "rustx-store" => Some(Symbol::Bag),
                "rustx-files" => Some(Symbol::Folder),
                "rustx-notepad" | "rustx-documents" => Some(Symbol::New),
                "rustx-shot" => Some(Symbol::Camera),
                "rustx-calc" => Some(Symbol::Calc),
                "rustx-terminal" => Some(Symbol::Code),
                "rustx-monitor" => Some(Symbol::Display),
                "rustx-archive" => Some(Symbol::Layers),
                "rustx-video" => Some(Symbol::Play),
                "rustx-photo" => Some(Symbol::Photo),
                "rustx-audio" => Some(Symbol::Music),
                _ => None,
            };
            let badge = app_id.bytes().map(usize::from).sum::<usize>() % BADGE_PASTELS.len();
            sc.fill_circle(46, ry + 27, 16.0, BADGE_PASTELS[badge], 255);
            if let Some(symbol) = symbol {
                draw_symbol_state(&mut sc, symbol, is_selected, 46, ry + 27, 20, BADGE_INK);
            } else if let Some(ico) = icons.get_first(&[&app.icon_name, &app_id], ico_px) {
                sc.blit_rgba_scaled(36, ry + 17, ico.width, ico.height, &ico.data);
            } else {
                let initial = glyph_for_name(&app.name, &app.icon_name);
                let iw = sc.measure_text_bold(fonts, &initial, 14.0);
                sc.draw_text_bold(fonts, &initial, 46 - iw / 2, ry + 32, 14.0, BADGE_INK);
            }

            let disp_name = sc.truncate_text_bold(fonts, &app.name, 13.5, text_max_w);
            sc.draw_text_bold(fonts, &disp_name, 74, ry + 26, 13.5, if is_selected { accent.secondary_fg } else { accent.text_primary });
            if !app.comment.is_empty() {
                let short = sc.truncate_text(fonts, &app.comment, 11.0, text_max_w);
                let sub_color = accent.text_secondary;
                sc.draw_text(fonts, &short, 74, ry + 42, 11.0, sub_color);
            }

            let is_pinned = pinned_apps.iter().any(|p| ids_match(&p.id, &app_id));
            let is_pin_hover = pin_hover_row == Some(i);
            let py = ry + PIN_BTN_Y;

            if is_pinned {
                let bg = if is_pin_hover { accent.hover } else { accent.primary };
                sc.fill_rounded_rect(PIN_BTN_X, py, PIN_BTN_W, PIN_BTN_H, 13, bg, 255);
                sc.fill_circle(PIN_BTN_X + 12, py + 13, 2.5, accent.on_primary, 255);
                sc.draw_text_bold(fonts, "Pinned", PIN_BTN_X + 19, py + 17, 11.5, accent.on_primary);
            } else {
                let (bg, txt) = if is_pin_hover {
                    (accent.surface_active, accent.text_primary)
                } else {
                    (accent.surface_active, accent.text_secondary)
                };
                sc.fill_rounded_rect(PIN_BTN_X, py, PIN_BTN_W, PIN_BTN_H, 13, bg, 220);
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
            sc.fill_rounded_rect(SB_X, start_y + 2, SB_W, track_h, 2, accent.surface_elevated, 140);
            let tcol = if sb_active { accent.primary } else { accent.border_strong };
            sc.fill_rounded_rect(SB_X, thumb_y, SB_W, thumb_h, 2, tcol, 235);
        }
    }

    sc.fill_rect(20, h - 40, w - 40, 1, accent.border_hairline, 180);
    sc.draw_text(
        fonts,
        "Type to search   Enter: Launch   Click Pin: Dock   Esc: Close",
        24,
        h - 15,
        11.5,
        accent.text_secondary,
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
