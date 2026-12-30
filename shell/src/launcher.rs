use crate::apps::{glyph_for_name, ids_match, AppEntry, IconCache, PinnedApp};
use crate::glass::{desktop_tint_alpha_for, BackdropBlur};
use rustx_common::gfx::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
use rustx_common::icons::{draw_symbol, draw_symbol_state, Symbol};
use rustx_common::theme::{adwaita, AccentPalette, BADGE_INK, BADGE_PASTELS};

pub const LAUNCHER_W: u32 = 600;
pub const LAUNCHER_H: u32 = 542;
pub const LAUNCHER_RADIUS: i32 = 20;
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

// Disjoint spring key namespace 0x03__ reserved for launcher.rs
pub const KEY_LAUNCHER_OPEN: u64 = 0x0300_0000_0000_0000;
pub const KEY_LAUNCHER_SEL_Y: u64 = 0x0301_0000_0000_0000;

#[derive(Clone, Copy, Debug)]
pub struct LauncherAnim {
    pub sel_y: f32,
    pub open_t: f32,
}

impl Default for LauncherAnim {
    fn default() -> Self {
        Self {
            sel_y: LAUNCHER_LIST_Y as f32,
            open_t: 1.0,
        }
    }
}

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
    anim: LauncherAnim,
) {
    let is_light = accent.is_light();
    let card_bg = if is_light { accent.bg_header } else { 0x242428 };
    let rim_col = if is_light { 0x000000 } else { 0xFFFFFF };
    let search_bg = if is_light { accent.input_bg } else { 0x3A3A3E };
    backdrop.fill_frosted_panel(
        canvas,
        win_x,
        win_y,
        scale_i32(LAUNCHER_RADIUS, scale),
        card_bg,
        card_bg,
        desktop_tint_alpha_for(transparency, is_light),
        rim_col,
        if is_light { 28 } else { 22 },
        0,
    );

    let ico_px = scale_u32(20, scale);
    let mut sc = ScaledCanvas::new(canvas, scale);
    let w = LAUNCHER_W as i32;
    let h = LAUNCHER_H as i32;
    let open_t = anim.open_t.clamp(0.0, 1.0);
    let dy = ((1.0 - open_t) * -6.0).round() as i32;

    // GNOME 47/48 centered pill search bar (Ref 4)
    let entry_y = 20 + dy;
    let entry_r = 22;
    let entry_w = w - 120;
    let entry_x = (w - entry_w) / 2;
    sc.fill_rounded_rect(entry_x, entry_y, entry_w, 44, entry_r, search_bg, 255);
    if !query.is_empty() {
        sc.stroke_rounded_rect(entry_x, entry_y, entry_w, 44, entry_r, accent.primary, 185);
    } else {
        sc.stroke_rounded_rect(entry_x, entry_y, entry_w, 44, entry_r, rim_col, 20);
    }

    if query.is_empty() {
        let placeholder = "Type to search";
        let tw = sc.measure_text(fonts, placeholder, 13.5);
        let group_w = 16 + 8 + tw;
        let gx = entry_x + (entry_w - group_w) / 2;
        draw_symbol(&mut sc, Symbol::Search, gx + 8, entry_y + 22, 16, accent.text_secondary);
        sc.draw_text(fonts, placeholder, gx + 24, entry_y + 27, 13.5, accent.text_muted);
    } else {
        draw_symbol(&mut sc, Symbol::Search, entry_x + 20, entry_y + 22, 16, accent.text_secondary);
        let max_q_w = entry_w - 54;
        let display = tail_fit_query(fonts, query, 13.5 * scale, scale_i32(max_q_w, scale));
        sc.draw_text(fonts, &display, entry_x + 36, entry_y + 27, 13.5, accent.text_primary);
    }

    let row_h = LAUNCHER_ROW_H;
    let start_y = LAUNCHER_LIST_Y + dy;
    let max_rows = LAUNCHER_MAX_ROWS;
    let text_max_w = PIN_BTN_X - 72 - 12;

    if filtered.is_empty() {
        sc.draw_text(fonts, "No matching applications", 32, start_y + 28, 14.0, accent.text_secondary);
    } else {
        let max_scroll = filtered.len().saturating_sub(max_rows);
        let eff_scroll = scroll.min(max_scroll);

        // Single sliding GNOME 47/48 neutral translucent selection pill
        if selected >= eff_scroll && selected < (eff_scroll + max_rows).min(filtered.len()) {
            let sel_y = (anim.sel_y.round() as i32 + dy).clamp(
                start_y - 2,
                start_y + ((max_rows as i32) - 1) * row_h + 2,
            );
            let sel_col = if is_light { 0x000000 } else { 0xFFFFFF };
            let sel_alpha = if is_light { 22 } else { 28 };
            sc.fill_rounded_rect(18, sel_y, w - 40, LAUNCHER_CARD_H, adwaita::RADIUS_MD, sel_col, sel_alpha);
        }

        for (i, app) in filtered.iter().skip(eff_scroll).take(max_rows).enumerate() {
            let abs_idx = eff_scroll + i;
            let ry = start_y + (i as i32) * row_h;
            let is_selected = abs_idx == selected;

            let app_id = app.app_id();
            let symbol = match app_id.as_str() {
                "__rustx_settings__" => Some(Symbol::Cog),
                "rustx-store" => Some(Symbol::Bag),
                "rustx-files" => Some(Symbol::Folder),
                "rustx-notepad" | "rustx-documents" => Some(Symbol::FileText),
                "rustx-shot" => Some(Symbol::Camera),
                "rustx-calc" => Some(Symbol::Calc),
                "rustx-terminal" => Some(Symbol::Terminal),
                "rustx-monitor" => Some(Symbol::Activity),
                "rustx-archive" => Some(Symbol::Archive),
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
            sc.draw_text_bold(
                fonts,
                &disp_name,
                74,
                ry + 26,
                13.5,
                accent.text_primary,
            );
            if !app.comment.is_empty() {
                let short = sc.truncate_text(fonts, &app.comment, 11.0, text_max_w);
                sc.draw_text(fonts, &short, 74, ry + 42, 11.0, accent.text_secondary);
            }

            let is_pinned = pinned_apps.iter().any(|p| ids_match(&p.id, &app_id));
            let is_pin_hover = pin_hover_row == Some(i);
            let py = ry + PIN_BTN_Y;

            if is_pinned {
                let bg = if is_pin_hover { accent.hover } else { accent.primary };
                sc.fill_rounded_rect(PIN_BTN_X, py, PIN_BTN_W, PIN_BTN_H, PIN_BTN_H / 2, bg, 255);
                sc.fill_circle(PIN_BTN_X + 12, py + 13, 2.5, accent.on_primary, 255);
                sc.draw_text_bold(fonts, "Pinned", PIN_BTN_X + 19, py + 17, 11.5, accent.on_primary);
            } else {
                let (bg, txt) = if is_pin_hover {
                    (if is_light { accent.surface_active } else { 0x4A4A4F }, accent.text_primary)
                } else {
                    (if is_light { accent.surface_elevated } else { 0x3A3A3E }, accent.text_secondary)
                };
                sc.fill_rounded_rect(PIN_BTN_X, py, PIN_BTN_W, PIN_BTN_H, PIN_BTN_H / 2, bg, 255);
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
            let (tcol, talpha) = if sb_active {
                (accent.text_secondary, 210)
            } else {
                (accent.text_muted, 155)
            };
            sc.fill_rounded_rect(SB_X, thumb_y + dy, SB_W, thumb_h, 2, tcol, talpha);
        }
    }

    sc.fill_rect(20, h - 40, w - 40, 1, rim_col, 20);
    sc.draw_text(
        fonts,
        "Type to search   Enter: Launch   Click Pin: Dock   Esc: Close",
        24,
        h - 15,
        11.5,
        accent.text_secondary,
    );
}

fn tail_fit_query(fonts: &mut FontCache, query: &str, size_px: f32, max_w_px: i32) -> String {
    let full = format!("{}|", query);
    if max_w_px <= 0 || fonts.measure_text_w(&full, size_px, false) <= max_w_px {
        return full;
    }
    let chars: Vec<char> = query.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi) / 2;
        let tail: String = chars[mid..].iter().collect();
        let cand = format!("…{}|", tail);
        if fonts.measure_text_w(&cand, size_px, false) <= max_w_px {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    if lo >= chars.len() {
        "|".to_string()
    } else {
        let tail: String = chars[lo..].iter().collect();
        format!("…{}|", tail)
    }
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

    #[test]
    fn tail_fit_query_keeps_cursor_inside_search_entry() {
        let mut fonts = FontCache::new();
        let max_w = (LAUNCHER_W as i32 - 40) - (58 - 20) - 16;
        let short = tail_fit_query(&mut fonts, "files", 14.0, max_w);
        assert_eq!(short, "files|");
        let long = "W".repeat(120) + "end";
        let fitted = tail_fit_query(&mut fonts, &long, 14.0, max_w);
        assert!(fitted.ends_with("end|"), "expected trailing cursor and end text, got {fitted}");
        assert!(fitted.starts_with('…'), "expected leading ellipsis, got {fitted}");
        let measured = fonts.measure_text_w(&fitted, 14.0, false);
        assert!(measured <= max_w, "fitted query {measured}px > {max_w}px");
    }
}
