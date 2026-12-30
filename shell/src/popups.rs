use crate::apps::IconCache;
use crate::glass::{desktop_tint_alpha_for, BackdropBlur};
use rustx_common::icons::{draw_symbol, Symbol};
use crate::wm::{SnapZone, SwitcherEntry};
use chrono::{Datelike, Local, NaiveDate};
use rustx_common::gfx::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
use rustx_common::theme::{self as th, adwaita, AccentPalette};
use x11rb::protocol::xproto::Window;

pub const POPUP_RADIUS: i32 = 16;
pub const QS_RADIUS: i32 = 24;

// Disjoint spring key namespace 0x04__ reserved for popups.rs
pub const KEY_POPUP_OPEN: u64 = 0x0400_0000_0000_0000;
pub const KEY_POPUP_HOVER_Y: u64 = 0x0401_0000_0000_0000;
pub const KEY_POPUP_HOVER_A: u64 = 0x0402_0000_0000_0000;

#[derive(Clone, Copy, Debug)]
pub struct PopupAnim {
    pub open_t: f32,
    pub hover_y: f32,
    pub hover_alpha: f32,
}

impl Default for PopupAnim {
    fn default() -> Self {
        Self {
            open_t: 1.0,
            hover_y: 0.0,
            hover_alpha: 0.0,
        }
    }
}
pub const CAL_W: i32 = 276;
pub const CAL_H: i32 = 290;
pub const SW_W: i32 = 344;
pub const SW_ROW_H: i32 = 42;
pub const SW_HEAD_H: i32 = 38;
pub const SW_FOOT_H: i32 = 44;
pub const SW_ROWS: usize = 8;

pub fn switcher_page_button(x: i32, y: i32) -> Option<bool> {
    if !(6..32).contains(&y) {
        return None;
    }
    if (SW_W - 68..SW_W - 42).contains(&x) {
        Some(false)
    } else if (SW_W - 38..SW_W - 12).contains(&x) {
        Some(true)
    } else {
        None
    }
}

pub fn switcher_row(y: i32, offset: usize, count: usize) -> Option<usize> {
    let y = y - SW_HEAD_H - 4;
    if !(0..SW_ROW_H * SW_ROWS as i32).contains(&y) {
        return None;
    }
    let index = offset + (y / SW_ROW_H) as usize;
    (index < count).then_some(index)
}

#[test]
fn switcher_hit_test_only_selects_visible_entries() {
    let start = SW_HEAD_H + 4;
    assert_eq!(switcher_row(start - 1, 0, 12), None);
    assert_eq!(switcher_row(start, 4, 12), Some(4));
    assert_eq!(switcher_row(start + 7 * SW_ROW_H, 4, 12), Some(11));
    assert_eq!(switcher_row(start + 8 * SW_ROW_H, 0, 12), None);
    assert_eq!(switcher_row(start, 0, 0), None);
}
pub const POW_W: i32 = 312;
pub const POW_H: i32 = 214;
pub const KBD_POPUP_W: i32 = 232;
pub const KBD_HEAD_H: i32 = 32;
pub const KBD_ROW_H: i32 = 34;
pub const KBD_FOOT_H: i32 = 38;
pub const WINMENU_W: i32 = 204;
pub const WINMENU_ROW_H: i32 = 28;
pub const WINMENU_HEAD_H: i32 = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum QsHit {
    Screenshot,
    Settings,
    Restart,
    Reboot,
    ScaleSettings,
    ToggleTransparency,
    ToggleMotion,
    ToggleDark,
    Store,
}

pub fn quick_settings_hit(x: i32, y: i32) -> Option<QsHit> {
    if (14..48).contains(&y) {
        if (16..50).contains(&x) {
            return Some(QsHit::Screenshot);
        }
        if (58..92).contains(&x) {
            return Some(QsHit::Settings);
        }
        if (220..254).contains(&x) {
            return Some(QsHit::Restart);
        }
        if (262..296).contains(&x) {
            return Some(QsHit::Reboot);
        }
    }
    if (58..90).contains(&y) && (16..298).contains(&x) {
        return Some(QsHit::ScaleSettings);
    }
    if (104..146).contains(&y) {
        if (16..151).contains(&x) {
            return Some(QsHit::ToggleTransparency);
        }
        if (161..296).contains(&x) {
            return Some(QsHit::ToggleMotion);
        }
    }
    if (156..198).contains(&y) {
        if (16..151).contains(&x) {
            return Some(QsHit::ToggleDark);
        }
        if (161..296).contains(&x) {
            return Some(QsHit::Store);
        }
    }
    None
}

pub enum TopPopup {
    None,
    Clipboard,
    Calendar {
        year: i32,
        month: u32,
        hover_prev: bool,
        hover_next: bool,
        hover_today: bool,
    },
    Switcher {
        entries: Vec<SwitcherEntry>,
        offset: usize,
        hover_row: Option<usize>,
        hover_close: Option<usize>,
        hover_launcher: bool,
    },
    Keyboard {
        layouts: Vec<String>,
        active: String,
        hover: Option<usize>,
        hover_settings: bool,
    },
    Power {
        hover: Option<QsHit>,
        transparency: bool,
        smooth_motion: bool,
        is_dark: bool,
        scale_frac: f32,
    },
    WinMenu {
        client: Window,
        title: String,
        hover: Option<usize>,
    },
}

pub const WINMENU_ITEMS: [(&str, bool); 13] = [
    ("Snap Left Half", false),
    ("Snap Right Half", false),
    ("Snap Top-Left", false),
    ("Snap Top-Right", false),
    ("Snap Bottom-Left", false),
    ("Snap Bottom-Right", false),
    ("Maximize / Restore", false),
    ("Minimize", false),
    ("Move to Workspace 1", false),
    ("Move to Workspace 2", false),
    ("Move to Workspace 3", false),
    ("Move to Workspace 4", false),
    ("Close Window", true),
];

pub fn winmenu_snap_for_row(row: usize) -> Option<SnapZone> {
    match row {
        0 => Some(SnapZone::Left),
        1 => Some(SnapZone::Right),
        2 => Some(SnapZone::TopLeft),
        3 => Some(SnapZone::TopRight),
        4 => Some(SnapZone::BottomLeft),
        5 => Some(SnapZone::BottomRight),
        _ => None,
    }
}

pub fn popup_radius(popup: &TopPopup) -> i32 {
    match popup {
        TopPopup::Clipboard => crate::clipboard::RADIUS,
        TopPopup::Power { .. } => QS_RADIUS,
        TopPopup::Calendar { .. } => 20,
        _ => POPUP_RADIUS,
    }
}

pub fn popup_logical_size(popup: &TopPopup) -> (i32, i32) {
    match popup {
        TopPopup::None => (1, 1),
        TopPopup::Clipboard => (crate::clipboard::WIDTH, crate::clipboard::HEIGHT),
        TopPopup::Calendar { .. } => (CAL_W, CAL_H),
        TopPopup::Switcher { entries, .. } => {
            let rows = entries.len().clamp(1, SW_ROWS) as i32;
            (SW_W, SW_HEAD_H + rows * SW_ROW_H + SW_FOOT_H + 8)
        }
        TopPopup::Keyboard { layouts, .. } => {
            let rows = layouts.len().max(1) as i32;
            (KBD_POPUP_W, KBD_HEAD_H + rows * KBD_ROW_H + KBD_FOOT_H + 8)
        }
        TopPopup::Power { .. } => (POW_W, POW_H),
        TopPopup::WinMenu { .. } => {
            (WINMENU_W, WINMENU_HEAD_H + 8 + (WINMENU_ITEMS.len() as i32) * WINMENU_ROW_H)
        }
    }
}

fn month_name(m: u32) -> &'static str {
    match m {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let (ny, nm) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    NaiveDate::from_ymd_opt(ny, nm, 1)
        .and_then(|d| d.pred_opt())
        .map(|d| d.day())
        .unwrap_or(30)
}

fn truncate_width(fonts: &mut FontCache, text: &str, px: f32, max_px: i32, bold: bool) -> String {
    if fonts.measure_text_w(text, px, bold) <= max_px {
        return text.to_string();
    }
    let mut out = String::new();
    for ch in text.chars() {
        out.push(ch);
        let test = format!("{}…", out);
        if fonts.measure_text_w(&test, px, bold) > max_px {
            out.pop();
            out.push('…');
            return out;
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub fn draw_popup(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    backdrop: &BackdropBlur,
    transparency: bool,
    win_x: i32,
    win_y: i32,
    popup: &TopPopup,
    scale: f32,
    accent: AccentPalette,
    anim: PopupAnim,
) {
    let is_light = accent.is_light();
    let pop_bg = if is_light { accent.bg_header } else { 0x2A2A2E };
    let rim_col = if is_light { 0x000000 } else { 0xFFFFFF };
    let hov_fill = if is_light { accent.surface_active } else { 0x3A3A3E };
    let div_col = rim_col;
    backdrop.fill_frosted_panel(
        canvas,
        win_x,
        win_y,
        scale_i32(popup_radius(popup), scale),
        pop_bg,
        pop_bg,
        if matches!(popup, TopPopup::Calendar { .. } | TopPopup::Clipboard) {
            desktop_tint_alpha_for(transparency, is_light)
        } else {
            250
        },
        rim_col,
        if is_light { 28 } else { 26 },
        0,
    );

    let (lw, lh) = popup_logical_size(popup);
    let ico_px = scale_u32(20, scale);
    let mut sc = ScaledCanvas::new(canvas, scale);
    let open_t = anim.open_t.clamp(0.0, 1.0);
    let dy = ((1.0 - open_t) * -5.0).round() as i32;
    let hover_a = (anim.hover_alpha.clamp(0.0, 1.0) * 240.0).round() as u8;

    match popup {
        TopPopup::None | TopPopup::Clipboard => {}
        TopPopup::Calendar {
            year,
            month,
            hover_prev,
            hover_next,
            hover_today,
        } => {
            let now = Local::now().date_naive();
            let title = format!("{} {}", month_name(*month), year);
            let tw = sc.measure_text_bold(fonts, &title, 14.0);
            sc.draw_text_bold(fonts, &title, (lw - tw) / 2, 29 + dy, 14.0, accent.text_primary);

            // Prev / Next buttons
            sc.fill_rounded_rect(14, 10 + dy, 28, 24, adwaita::RADIUS_SM, if *hover_prev { accent.surface_active } else { accent.surface_elevated }, 220);
            draw_symbol(&mut sc, Symbol::Back, 28, 22 + dy, 15, accent.secondary_fg);

            sc.fill_rounded_rect(lw - 42, 10 + dy, 28, 24, adwaita::RADIUS_SM, if *hover_next { accent.surface_active } else { accent.surface_elevated }, 220);
            draw_symbol(&mut sc, Symbol::Forward, lw - 28, 22 + dy, 15, accent.secondary_fg);

            sc.fill_rect(14, 42 + dy, lw - 28, 1, accent.border_hairline, 180);

            let dows = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
            let cell_w = (lw - 24) / 7;
            for (i, d) in dows.iter().enumerate() {
                let cx = 12 + (i as i32) * cell_w;
                let dw = sc.measure_text(fonts, d, 11.0);
                sc.draw_text(fonts, d, cx + (cell_w - dw) / 2, 62 + dy, 11.0, accent.text_secondary);
            }

            let first_offset = NaiveDate::from_ymd_opt(*year, *month, 1)
                .map(|d| d.weekday().num_days_from_monday() as i32)
                .unwrap_or(0);
            let total_days = days_in_month(*year, *month) as i32;
            let row_h = 30;
            let grid_y0 = 72 + dy;

            for day in 1..=total_days {
                let cell_idx = first_offset + (day - 1);
                let col = cell_idx % 7;
                let row = cell_idx / 7;
                let cx = 12 + col * cell_w;
                let cy = grid_y0 + row * row_h;
                let is_today = *year == now.year() && *month == now.month() && day as u32 == now.day();
                if is_today {
                    sc.fill_rounded_rect(cx + 3, cy + 1, cell_w - 6, row_h - 4, adwaita::RADIUS_SM, accent.primary, 255);
                }
                let s = day.to_string();
                let sw = sc.measure_text_w(fonts, &s, 12.0, is_today);
                sc.draw_text_w(
                    fonts,
                    &s,
                    cx + (cell_w - sw) / 2,
                    cy + 19,
                    12.0,
                    if is_today { accent.on_primary } else { accent.text_primary },
                    is_today,
                );
            }

            sc.fill_rect(14, lh - 38 + dy, lw - 28, 1, accent.border_hairline, 180);
            let tlabel = now.format("Today: %a %b %-d, %Y").to_string();
            let tlw = sc.measure_text(fonts, &tlabel, 11.5);
            let bx = 14;
            sc.fill_rounded_rect(bx, lh - 31 + dy, lw - 28, 24, adwaita::RADIUS_SM, if *hover_today { accent.surface_active } else { accent.secondary_bg }, 255);
            sc.draw_text_bold(fonts, &tlabel, bx + (lw - 28 - tlw) / 2, lh - 15 + dy, 11.5, accent.secondary_fg);
        }
        TopPopup::Switcher {
            entries,
            offset,
            hover_row,
            hover_close,
            hover_launcher,
        } => {
            sc.draw_text_bold(fonts, "Open Windows", 16, 24 + dy, 13.0, accent.text_primary);
            if entries.len() > SW_ROWS {
                let end = (*offset + SW_ROWS).min(entries.len());
                let range = format!("{}–{} of {}", offset + 1, end, entries.len());
                let cw = sc.measure_text(fonts, &range, 11.0);
                sc.draw_text(fonts, &range, lw - 76 - cw, 23 + dy, 11.0, accent.text_secondary);
                for (x, icon, enabled) in [
                    (lw - 55, Symbol::Back, *offset != 0),
                    (lw - 25, Symbol::Forward, end < entries.len()),
                ] {
                    sc.fill_circle(x, 19 + dy, 12.0, accent.surface_active, if enabled { 180 } else { 70 });
                    draw_symbol(&mut sc, icon, x, 19 + dy, 14, if enabled { accent.text_primary } else { accent.text_muted });
                }
            } else {
                let cnt = entries.len().to_string();
                let cw = sc.measure_text_bold(fonts, &cnt, 11.0);
                sc.fill_rounded_rect(lw - 38, 10 + dy, 24, 18, adwaita::RADIUS_XS, accent.soft_bg, 255);
                sc.draw_text_bold(fonts, &cnt, lw - 38 + (24 - cw) / 2, 23 + dy, 11.0, accent.soft_fg);
            }
            sc.fill_rect(12, SW_HEAD_H - 1 + dy, lw - 24, 1, accent.border_hairline, 180);

            if entries.is_empty() {
                sc.draw_text(fonts, "No open windows across workspaces", 18, SW_HEAD_H + 26 + dy, 12.0, accent.text_muted);
            } else {
                if hover_a > 5 {
                    let hy = anim.hover_y.round() as i32 + dy;
                    sc.fill_rounded_rect(8, hy, lw - 16, SW_ROW_H - 4, adwaita::RADIUS_SM, hov_fill, hover_a);
                }
                for (i, ent) in entries.iter().enumerate().skip(*offset).take(SW_ROWS) {
                    let ry = SW_HEAD_H + 4 + ((i - offset) as i32) * SW_ROW_H + dy;
                    let is_hov = *hover_row == Some(i);
                    if ent.active && !is_hov {
                        sc.fill_rounded_rect(8, ry + 2, lw - 16, SW_ROW_H - 4, adwaita::RADIUS_SM, div_col, 24);
                    } else if is_hov && hover_a <= 5 {
                        sc.fill_rounded_rect(8, ry + 2, lw - 16, SW_ROW_H - 4, adwaita::RADIUS_SM, hov_fill, 245);
                    }

                    let ikey = if ent.icon_name.is_empty() {
                        "application-x-executable"
                    } else {
                        &ent.icon_name
                    };
                    if let Some(ico) = icons.get(ikey, ico_px) {
                        sc.blit_rgba_scaled(16, ry + 11, ico.width, ico.height, &ico.data);
                    }
                    let title = truncate_width(fonts, &ent.title, 12.5 * scale, scale_i32(lw - 134, scale), ent.active);
                    let fg = if ent.minimized && !ent.active {
                        accent.text_muted
                    } else {
                        accent.text_primary
                    };
                    sc.draw_text_w(fonts, &title, 44, ry + 25, 12.5, fg, ent.active);

                    // Workspace badge
                    let ws_lbl = format!("W{}", ent.workspace + 1);
                    sc.fill_rounded_rect(lw - 74, ry + 11, 28, 20, adwaita::RADIUS_XS, div_col, 22);
                    sc.draw_text(fonts, &ws_lbl, lw - 69, ry + 25, 10.5, accent.text_secondary);

                    // Close X flat monochrome circular button
                    let c_hov = *hover_close == Some(i);
                    if c_hov {
                        sc.fill_circle(lw - 29, ry + 21, 11.0, if is_light { accent.surface_active } else { 0x4A4A4F }, 255);
                    }
                    draw_symbol(&mut sc, Symbol::Close, lw - 29, ry + 21, 12, if c_hov { accent.text_primary } else { accent.text_secondary });
                }
            }

            let fy = lh - SW_FOOT_H + 4 + dy;
            sc.fill_rect(12, fy - 4, lw - 24, 1, accent.border_hairline, 180);
            let fbg = if *hover_launcher { accent.hover } else { accent.primary };
            sc.fill_rounded_rect(10, fy + 2, lw - 20, 32, adwaita::RADIUS_SM, fbg, 255);
            let lbl = "Open App Launcher";
            let lbw = sc.measure_text_bold(fonts, lbl, 12.5);
            sc.draw_text_bold(fonts, lbl, (lw - lbw) / 2, fy + 22, 12.5, accent.on_primary);
        }
        TopPopup::Keyboard {
            layouts,
            active,
            hover,
            hover_settings,
        } => {
            sc.draw_text_bold(fonts, "Keyboard Layout", 16, 22 + dy, 12.5, accent.text_primary);
            sc.fill_rect(12, KBD_HEAD_H - 1 + dy, lw - 24, 1, accent.border_hairline, 180);

            if hover_a > 5 {
                let hy = anim.hover_y.round() as i32 + dy;
                sc.fill_rounded_rect(7, hy, lw - 14, KBD_ROW_H - 3, adwaita::RADIUS_SM, hov_fill, hover_a);
            }
            for (i, code) in layouts.iter().enumerate() {
                let ry = KBD_HEAD_H + 4 + (i as i32) * KBD_ROW_H + dy;
                let is_active = active.eq_ignore_ascii_case(code);
                let is_hov = *hover == Some(i);
                if is_active && !is_hov {
                    sc.fill_rounded_rect(7, ry + 1, lw - 14, KBD_ROW_H - 3, adwaita::RADIUS_SM, div_col, 24);
                } else if is_hov && hover_a <= 5 {
                    sc.fill_rounded_rect(7, ry + 1, lw - 14, KBD_ROW_H - 3, adwaita::RADIUS_SM, hov_fill, 245);
                }

                let short = crate::settings::keyboard_short_code(code);
                sc.fill_rounded_rect(14, ry + 7, 32, 20, adwaita::RADIUS_XS, div_col, 22);
                let sw_t = sc.measure_text_bold(fonts, &short, 10.5);
                sc.draw_text_bold(fonts, &short, 14 + (32 - sw_t) / 2, ry + 20, 10.5, accent.text_primary);

                let lbl = crate::settings::keyboard_layout_label(code);
                let max_lw = if i == 0 { lw - 122 } else { lw - 76 };
                let disp = truncate_width(fonts, lbl, 12.0 * scale, scale_i32(max_lw, scale), is_active);
                sc.draw_text_w(
                    fonts,
                    &disp,
                    54,
                    ry + 21,
                    12.0,
                    accent.text_primary,
                    is_active,
                );

                if i == 0 {
                    sc.fill_rounded_rect(lw - 64, ry + 8, 46, 17, 9, if is_light { accent.surface_active } else { 0x454549 }, 255);
                    let pw_t = sc.measure_text_bold(fonts, "Primary", 9.5);
                    sc.draw_text_bold(fonts, "Primary", lw - 64 + (46 - pw_t) / 2, ry + 20, 9.5, accent.text_primary);
                } else if is_active {
                    sc.fill_circle(lw - 18, ry + 17, 4.0, accent.primary, 255);
                }
            }

            let fy = lh - KBD_FOOT_H + 2 + dy;
            sc.fill_rect(12, fy - 4, lw - 24, 1, div_col, 20);
            let fbg = if *hover_settings { hov_fill } else { div_col };
            let fa = if *hover_settings { 255 } else { 18 };
            sc.fill_rounded_rect(8, fy + 2, lw - 16, 28, 14, fbg, fa);
            let flbl = "Language Settings...";
            let fw = sc.measure_text_bold(fonts, flbl, 12.0);
            sc.draw_text_bold(fonts, flbl, (lw - fw) / 2, fy + 20, 12.0, accent.text_primary);
        }
        TopPopup::Power {
            hover,
            transparency,
            smooth_motion,
            is_dark,
            scale_frac,
        } => {
            // GNOME 47/48 Quick Settings card (Ref 4): 24px radius #2a2a2e card, circular 34px buttons,
            // thin WHITE-filled slider with white knob + chevron, 2×2 full-pill quick toggles.
            let btn_bg = if is_light { th::state_layer(pop_bg, 0x000000, 9) } else { 0x3A3A3E };
            let btn_hov = if is_light { th::state_layer(pop_bg, 0x000000, 16) } else { 0x48484C };
            let act_hov = th::state_layer(accent.primary, 0xFFFFFF, 10);

            // Top row: circular 34px icon buttons (screenshot + settings left, restart + power right)
            for (cx, target, sym) in [
                (33, QsHit::Screenshot, Symbol::Camera),
                (75, QsHit::Settings, Symbol::Cog),
                (237, QsHit::Restart, Symbol::Refresh),
                (279, QsHit::Reboot, Symbol::Power),
            ] {
                let bg = if *hover == Some(target) { btn_hov } else { btn_bg };
                sc.fill_circle(cx, 31 + dy, 17.0, bg, 255);
                draw_symbol(&mut sc, sym, cx, 31 + dy, 15, accent.text_primary);
            }

            // Slider row: display icon + thin WHITE-filled slider + white knob + › chevron
            let s_hov = *hover == Some(QsHit::ScaleSettings);
            if s_hov {
                sc.fill_rounded_rect(14, 58 + dy, lw - 28, 32, 16, div_col, 14);
            }
            let sc_cy = 74 + dy;
            draw_symbol(&mut sc, Symbol::Display, 30, sc_cy, 15, accent.text_primary);
            let sl_x = 52;
            let sl_w = 212;
            let frac = scale_frac.clamp(0.0, 1.0);
            let fill_w = ((sl_w - 14) as f32 * frac).round() as i32;
            sc.fill_rounded_rect(sl_x, sc_cy - 2, sl_w, 4, 2, div_col, 55);
            let active_sl_col = if is_light { accent.text_primary } else { 0xFFFFFF };
            sc.fill_rounded_rect(sl_x, sc_cy - 2, (7 + fill_w).min(sl_w), 4, 2, active_sl_col, 255);
            sc.fill_circle(sl_x + 7 + fill_w, sc_cy, 7.0, active_sl_col, 255);
            draw_symbol(&mut sc, Symbol::ChevronRight, 282, sc_cy, 14, accent.text_secondary);

            // 2×2 full-pill quick toggles (#3584e4 active with split divider before ›, #3a3a3e inactive)
            let tiles = [
                (16, 104, QsHit::ToggleTransparency, Symbol::Palette, "Glass", *transparency, true),
                (161, 104, QsHit::ToggleMotion, Symbol::Activity, "Motion", *smooth_motion, true),
                (16, 156, QsHit::ToggleDark, Symbol::Display, "Dark Style", *is_dark, true),
                (161, 156, QsHit::Store, Symbol::Bag, "App Store", false, false),
            ];
            for (tx, ty, target, sym, label, active, split) in tiles {
                let ty = ty + dy;
                let tw = 135;
                let th_p = 42;
                let hov = *hover == Some(target);
                let bg = if active {
                    if hov { act_hov } else { accent.primary }
                } else if hov {
                    btn_hov
                } else {
                    btn_bg
                };
                let fg = if active { 0xFFFFFF } else { accent.text_primary };
                sc.fill_rounded_rect(tx, ty, tw, th_p, th_p / 2, bg, 255);
                draw_symbol(&mut sc, sym, tx + 22, ty + 21, 15, fg);
                sc.draw_text_w(fonts, label, tx + 38, ty + 25, 11.5, fg, active);
                if split {
                    let sep_x = tx + tw - 28;
                    sc.fill_rect(sep_x, ty + 11, 1, 20, fg, if active { 75 } else { 32 });
                    draw_symbol(&mut sc, Symbol::ChevronRight, tx + tw - 14, ty + 21, 11, fg);
                }
            }
        }
        TopPopup::WinMenu { title, hover, .. } => {
            let short = truncate_width(fonts, title, 11.5 * scale, scale_i32(lw - 24, scale), true);
            sc.draw_text_bold(fonts, &short, 14, 21 + dy, 11.5, accent.text_secondary);
            sc.fill_rect(12, WINMENU_HEAD_H - 1 + dy, lw - 24, 1, accent.border_hairline, 180);
            if hover_a > 5 {
                let is_danger_hov = hover
                    .and_then(|h_idx| WINMENU_ITEMS.get(h_idx))
                    .is_some_and(|it| it.1);
                if !is_danger_hov {
                    let hy = anim.hover_y.round() as i32 + dy;
                    sc.fill_rounded_rect(7, hy, lw - 14, WINMENU_ROW_H - 2, adwaita::RADIUS_SM, hov_fill, hover_a);
                }
            }
            for (i, &(label, danger)) in WINMENU_ITEMS.iter().enumerate() {
                let ry = WINMENU_HEAD_H + 4 + (i as i32) * WINMENU_ROW_H + dy;
                let is_hov = *hover == Some(i);
                if is_hov && danger {
                    sc.fill_rounded_rect(7, ry + 1, lw - 14, WINMENU_ROW_H - 2, adwaita::RADIUS_SM, accent.danger_solid, 240);
                } else if is_hov && hover_a <= 5 {
                    sc.fill_rounded_rect(7, ry + 1, lw - 14, WINMENU_ROW_H - 2, adwaita::RADIUS_SM, hov_fill, 255);
                }
                let col = if danger {
                    if is_hov { th::DANGER_TEXT } else { accent.danger_fg }
                } else {
                    accent.text_primary
                };
                sc.draw_text_w(fonts, label, 16, ry + 19, 12.0, col, is_hov);
                if matches!(i, 5 | 7 | 11) {
                    sc.fill_rect(12, ry + WINMENU_ROW_H - 1, lw - 24, 1, div_col, 20);
                }
            }
        }
    }
}
