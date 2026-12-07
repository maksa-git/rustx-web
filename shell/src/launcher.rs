use crate::apps::{glyph_for_name, ids_match, AppEntry, IconCache, PinnedApp};
use crate::panel::{INPUT_BG, SURFACE_BORDER, SURFACE_BOT, SURFACE_TOP, TEXT_PRIMARY, TEXT_SECONDARY};
use rustx_common::gfx::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
use rustx_common::theme::{self as th, AccentPalette};

pub const LAUNCHER_W: u32 = 580;
pub const LAUNCHER_H: u32 = 464;
pub const PIN_BTN_W: i32 = 72;
pub const PIN_BTN_H: i32 = 26;
pub const PIN_BTN_X: i32 = LAUNCHER_W as i32 - 28 - PIN_BTN_W;

#[allow(clippy::too_many_arguments)]
pub fn draw_launcher(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    scale: f32,
    query: &str,
    filtered: &[&AppEntry],
    selected: usize,
    pinned_apps: &[PinnedApp],
    pin_hover_row: Option<usize>,
    accent: AccentPalette,
) {
    let phys_w = canvas.width as i32;
    let phys_h = canvas.height as i32;
    let b = scale_i32(1, scale).max(1);
    canvas.fill_vgradient_rect(0, 0, phys_w, phys_h, SURFACE_TOP, SURFACE_BOT, 255);
    canvas.fill_rect(0, 0, phys_w, b, SURFACE_BORDER, 255);
    canvas.fill_rect(0, phys_h - b, phys_w, b, SURFACE_BORDER, 255);
    canvas.fill_rect(0, 0, b, phys_h, SURFACE_BORDER, 255);
    canvas.fill_rect(phys_w - b, 0, b, phys_h, SURFACE_BORDER, 255);
    canvas.fill_rect(b, b, (phys_w - b * 2).max(0), 1, 0xFFFFFF, 22);

    let ico_px = scale_u32(32, scale);
    let mut sc = ScaledCanvas::new(canvas, scale);
    let w = LAUNCHER_W as i32;
    let h = LAUNCHER_H as i32;

    sc.fill_rounded_rect(20, 20, w - 40, 44, 12, INPUT_BG, 245);
    sc.stroke_rounded_rect(20, 20, w - 40, 44, 12, accent.primary, 210);
    sc.fill_circle(37, 40, 5.5, TEXT_SECONDARY, 255);
    sc.fill_circle(37, 40, 3.6, INPUT_BG, 255);
    for d in 0i32..=4 {
        sc.draw_stroke_dot(41 + d, 44 + d, TEXT_SECONDARY, 255);
    }

    if query.is_empty() {
        sc.draw_text(fonts, "Search apps & tools...", 54, 47, 14.0, TEXT_SECONDARY);
    } else {
        let display = format!("{}|", query);
        sc.draw_text(fonts, &display, 54, 47, 14.0, TEXT_PRIMARY);
    }

    let row_h = 48i32;
    let start_y = 78i32;
    let max_rows = 7usize;
    let text_max_w = PIN_BTN_X - 72 - 12;

    if filtered.is_empty() {
        sc.draw_text(fonts, "No matching applications", 32, start_y + 28, 14.0, TEXT_SECONDARY);
    } else {
        let scroll = selected.saturating_sub(max_rows - 1);
        for (i, app) in filtered.iter().skip(scroll).take(max_rows).enumerate() {
            let abs_idx = scroll + i;
            let ry = start_y + (i as i32) * row_h;
            let is_selected = abs_idx == selected;
            if is_selected {
                sc.fill_vgradient_rounded_rect(18, ry, w - 36, row_h - 4, 11, accent.primary, accent.dark, 238);
                sc.draw_top_specular(18, ry + 1, w - 36, 11, 0xFFFFFF, 34);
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
            sc.draw_text_bold(fonts, &disp_name, 72, ry + 21, 13.5, if is_selected { 0xFFFFFF } else { TEXT_PRIMARY });
            if !app.comment.is_empty() {
                let short = sc.truncate_text(fonts, &app.comment, 11.0, text_max_w);
                let sub_color = if is_selected { 0xE5E7EB } else { TEXT_SECONDARY };
                sc.draw_text(fonts, &short, 72, ry + 36, 11.0, sub_color);
            }

            let is_pinned = pinned_apps.iter().any(|p| ids_match(&p.id, &app_id));
            let is_pin_hover = pin_hover_row == Some(i);
            let py = ry + 9;

            if is_pinned {
                let (bg, border) = if is_pin_hover {
                    (th::SURFACE_ACTIVE, accent.border)
                } else if is_selected {
                    (accent.dark, accent.border)
                } else {
                    (accent.soft_bg, accent.primary)
                };
                sc.fill_rounded_rect(PIN_BTN_X, py, PIN_BTN_W, PIN_BTN_H, 13, bg, 235);
                sc.stroke_rounded_rect(PIN_BTN_X, py, PIN_BTN_W, PIN_BTN_H, 13, border, 220);
                let dot_col = if is_selected { 0xFFFFFF } else { accent.soft_fg };
                sc.fill_circle(PIN_BTN_X + 12, py + 13, 2.5, dot_col, 255);
                sc.draw_text_bold(fonts, "Pinned", PIN_BTN_X + 19, py + 17, 11.5, 0xFFFFFF);
            } else {
                let (bg, border, txt) = if is_pin_hover {
                    (th::SURFACE_ACTIVE, accent.border, TEXT_PRIMARY)
                } else if is_selected {
                    (accent.dark, accent.border, 0xFFFFFF)
                } else {
                    (th::SURFACE, th::BORDER_STRONG, TEXT_SECONDARY)
                };
                sc.fill_rounded_rect(PIN_BTN_X, py, PIN_BTN_W, PIN_BTN_H, 13, bg, 225);
                sc.stroke_rounded_rect(PIN_BTN_X, py, PIN_BTN_W, PIN_BTN_H, 13, border, 200);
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
    }

    sc.fill_rect(20, h - 40, w - 40, 1, th::BORDER_HAIRLINE, 255);
    sc.draw_text(
        fonts,
        "Type to search   Enter: Launch   Click Pin: Dock   Esc: Close",
        24,
        h - 15,
        11.5,
        TEXT_SECONDARY,
    );
}
