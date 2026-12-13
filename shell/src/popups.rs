use crate::apps::IconCache;
use crate::glass::BackdropBlur;
use crate::wm::{SnapZone, SwitcherEntry};
use chrono::{Datelike, Local, NaiveDate};
use rustx_common::gfx::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
use rustx_common::theme::{self as th, AccentPalette};
use x11rb::protocol::xproto::Window;

pub const POPUP_RADIUS: i32 = 14;
pub const CAL_W: i32 = 276;
pub const CAL_H: i32 = 290;
pub const SW_W: i32 = 344;
pub const SW_ROW_H: i32 = 42;
pub const SW_HEAD_H: i32 = 38;
pub const SW_FOOT_H: i32 = 44;
pub const POW_W: i32 = 212;
pub const POW_ROW_H: i32 = 34;
pub const KBD_POPUP_W: i32 = 232;
pub const KBD_HEAD_H: i32 = 32;
pub const KBD_ROW_H: i32 = 34;
pub const KBD_FOOT_H: i32 = 38;
pub const WINMENU_W: i32 = 204;
pub const WINMENU_ROW_H: i32 = 28;
pub const WINMENU_HEAD_H: i32 = 32;

pub enum TopPopup {
    None,
    Calendar {
        year: i32,
        month: u32,
        hover_prev: bool,
        hover_next: bool,
        hover_today: bool,
    },
    Switcher {
        entries: Vec<SwitcherEntry>,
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
        hover: Option<usize>,
    },
    WinMenu {
        client: Window,
        title: String,
        hover: Option<usize>,
    },
}

pub const POWER_ITEMS: [(&str, bool); 5] = [
    ("RustX Settings", false),
    ("RustX Store", false),
    ("Reload Desktop", false),
    ("Restart Session", false),
    ("Reboot Container", true),
];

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

pub fn popup_logical_size(popup: &TopPopup) -> (i32, i32) {
    match popup {
        TopPopup::None => (1, 1),
        TopPopup::Calendar { .. } => (CAL_W, CAL_H),
        TopPopup::Switcher { entries, .. } => {
            let rows = entries.len().clamp(1, 8) as i32;
            (SW_W, SW_HEAD_H + rows * SW_ROW_H + SW_FOOT_H + 8)
        }
        TopPopup::Keyboard { layouts, .. } => {
            let rows = layouts.len().clamp(1, 10) as i32;
            (KBD_POPUP_W, KBD_HEAD_H + rows * KBD_ROW_H + KBD_FOOT_H + 8)
        }
        TopPopup::Power { .. } => (POW_W, 14 + (POWER_ITEMS.len() as i32) * POW_ROW_H),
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
    win_x: i32,
    win_y: i32,
    popup: &TopPopup,
    scale: f32,
    accent: AccentPalette,
) {
    backdrop.fill_frosted_panel(
        canvas,
        win_x,
        win_y,
        scale_i32(POPUP_RADIUS, scale),
        0x161B28,
        0x0E121B,
        226,
        0xFFFFFF,
        44,
        38,
    );

    let (lw, lh) = popup_logical_size(popup);
    let ico_px = scale_u32(20, scale);
    let mut sc = ScaledCanvas::new(canvas, scale);

    match popup {
        TopPopup::None => {}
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
            sc.draw_text_bold(fonts, &title, (lw - tw) / 2, 29, 14.0, th::TEXT_PRIMARY);

            // Prev / Next buttons
            sc.fill_rounded_rect(14, 10, 28, 24, 8, 0xFFFFFF, if *hover_prev { 38 } else { 18 });
            sc.stroke_rounded_rect(14, 10, 28, 24, 8, 0xFFFFFF, 42);
            sc.draw_text(fonts, "<", 24, 27, 13.0, th::TEXT_PRIMARY);

            sc.fill_rounded_rect(lw - 42, 10, 28, 24, 8, 0xFFFFFF, if *hover_next { 38 } else { 18 });
            sc.stroke_rounded_rect(lw - 42, 10, 28, 24, 8, 0xFFFFFF, 42);
            sc.draw_text(fonts, ">", lw - 32, 27, 13.0, th::TEXT_PRIMARY);

            sc.fill_rect(14, 42, lw - 28, 1, 0xFFFFFF, 22);

            let dows = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
            let cell_w = (lw - 24) / 7;
            for (i, d) in dows.iter().enumerate() {
                let cx = 12 + (i as i32) * cell_w;
                let dw = sc.measure_text(fonts, d, 11.0);
                sc.draw_text(fonts, d, cx + (cell_w - dw) / 2, 62, 11.0, th::TEXT_MUTED);
            }

            let first_offset = NaiveDate::from_ymd_opt(*year, *month, 1)
                .map(|d| d.weekday().num_days_from_monday() as i32)
                .unwrap_or(0);
            let total_days = days_in_month(*year, *month) as i32;
            let row_h = 30;
            let grid_y0 = 72;

            for day in 1..=total_days {
                let cell_idx = first_offset + (day - 1);
                let col = cell_idx % 7;
                let row = cell_idx / 7;
                let cx = 12 + col * cell_w;
                let cy = grid_y0 + row * row_h;
                let is_today = *year == now.year() && *month == now.month() && day as u32 == now.day();
                if is_today {
                    sc.fill_vgradient_rounded_rect(cx + 3, cy + 1, cell_w - 6, row_h - 4, 8, accent.primary, accent.dark, 255);
                }
                let s = day.to_string();
                let sw = sc.measure_text_w(fonts, &s, 12.0, is_today);
                sc.draw_text_w(
                    fonts,
                    &s,
                    cx + (cell_w - sw) / 2,
                    cy + 19,
                    12.0,
                    if is_today { 0xFFFFFF } else { th::TEXT_PRIMARY },
                    is_today,
                );
            }

            sc.fill_rect(14, lh - 38, lw - 28, 1, 0xFFFFFF, 22);
            let tlabel = now.format("Today: %a %b %-d, %Y").to_string();
            let tlw = sc.measure_text(fonts, &tlabel, 11.5);
            let bx = 14;
            sc.fill_rounded_rect(bx, lh - 31, lw - 28, 24, 8, 0xFFFFFF, if *hover_today { 36 } else { 16 });
            sc.draw_text(fonts, &tlabel, bx + (lw - 28 - tlw) / 2, lh - 15, 11.5, accent.soft_fg);
        }
        TopPopup::Switcher {
            entries,
            hover_row,
            hover_close,
            hover_launcher,
        } => {
            sc.draw_text_bold(fonts, "Open Windows", 14, 24, 13.0, th::TEXT_PRIMARY);
            let cnt = format!("{}", entries.len());
            let cw = sc.measure_text_bold(fonts, &cnt, 11.0);
            sc.fill_rounded_rect(lw - 36, 10, 22, 18, 9, accent.primary, 60);
            sc.draw_text_bold(fonts, &cnt, lw - 36 + (22 - cw) / 2, 23, 11.0, accent.soft_fg);
            sc.fill_rect(10, SW_HEAD_H - 1, lw - 20, 1, 0xFFFFFF, 22);

            if entries.is_empty() {
                sc.draw_text(fonts, "No open windows across workspaces", 18, SW_HEAD_H + 26, 12.0, th::TEXT_MUTED);
            } else {
                for (i, ent) in entries.iter().take(8).enumerate() {
                    let ry = SW_HEAD_H + 4 + (i as i32) * SW_ROW_H;
                    let is_hov = *hover_row == Some(i);
                    if ent.active || is_hov {
                        let (bg, alpha, bd) = if is_hov {
                            (0xFFFFFF, 34, 0xFFFFFF)
                        } else {
                            (accent.primary, 46, accent.border)
                        };
                        sc.fill_rounded_rect(8, ry + 2, lw - 16, SW_ROW_H - 4, 10, bg, alpha);
                        sc.stroke_rounded_rect(8, ry + 2, lw - 16, SW_ROW_H - 4, 10, bd, if ent.active { 170 } else { 52 });
                    }

                    let ikey = if ent.icon_name.is_empty() {
                        "application-x-executable"
                    } else {
                        &ent.icon_name
                    };
                    if let Some(ico) = icons.get(ikey, ico_px) {
                        sc.blit_rgba_scaled(16, ry + 11, ico.width, ico.height, &ico.data);
                    }
                    let title = truncate_width(fonts, &ent.title, 12.5 * scale, scale_i32(lw - 134, scale), false);
                    sc.draw_text(fonts, &title, 44, ry + 25, 12.5, if ent.minimized { th::TEXT_MUTED } else { th::TEXT_PRIMARY });

                    // Workspace badge
                    let ws_lbl = format!("W{}", ent.workspace + 1);
                    sc.fill_rounded_rect(lw - 74, ry + 11, 28, 20, 6, accent.primary, 52);
                    sc.draw_text(fonts, &ws_lbl, lw - 69, ry + 25, 10.5, accent.soft_fg);

                    // Close X button
                    let c_hov = *hover_close == Some(i);
                    sc.fill_rounded_rect(
                        lw - 40,
                        ry + 10,
                        22,
                        22,
                        7,
                        if c_hov { th::DANGER } else { 0xFFFFFF },
                        if c_hov { 235 } else { 20 },
                    );
                    for d in -3i32..=3 {
                        let col = if c_hov { 0xFFFFFF } else { th::TEXT_SECONDARY };
                        sc.draw_stroke_dot(lw - 29 + d, ry + 21 + d, col, 255);
                        sc.draw_stroke_dot(lw - 29 + d, ry + 21 - d, col, 255);
                    }
                }
            }

            let fy = lh - SW_FOOT_H + 4;
            sc.fill_rect(10, fy - 4, lw - 20, 1, 0xFFFFFF, 22);
            if *hover_launcher {
                sc.fill_vgradient_rounded_rect(10, fy + 2, lw - 20, 32, 10, accent.primary, accent.dark, 245);
                sc.draw_top_specular(10, fy + 3, lw - 20, 10, 0xFFFFFF, 34);
                sc.stroke_rounded_rect(10, fy + 2, lw - 20, 32, 10, accent.border, 190);
            } else {
                sc.fill_rounded_rect(10, fy + 2, lw - 20, 32, 10, 0xFFFFFF, 22);
                sc.stroke_rounded_rect(10, fy + 2, lw - 20, 32, 10, 0xFFFFFF, 44);
            }
            let lbl = "Open App Launcher";
            let lbw = sc.measure_text_bold(fonts, lbl, 12.5);
            sc.draw_text_bold(fonts, lbl, (lw - lbw) / 2, fy + 22, 12.5, 0xFFFFFF);
        }
        TopPopup::Keyboard {
            layouts,
            active,
            hover,
            hover_settings,
        } => {
            sc.draw_text_bold(fonts, "Keyboard Layout", 14, 22, 12.5, th::TEXT_PRIMARY);
            sc.fill_rect(10, KBD_HEAD_H - 1, lw - 20, 1, 0xFFFFFF, 22);

            for (i, code) in layouts.iter().take(10).enumerate() {
                let ry = KBD_HEAD_H + 4 + (i as i32) * KBD_ROW_H;
                let is_active = active.eq_ignore_ascii_case(code);
                let is_hov = *hover == Some(i);
                if is_active || is_hov {
                    let (bg, alpha, bd) = if is_hov {
                        (0xFFFFFF, 30, 0xFFFFFF)
                    } else {
                        (accent.primary, 42, accent.border)
                    };
                    sc.fill_rounded_rect(7, ry + 1, lw - 14, KBD_ROW_H - 3, 9, bg, alpha);
                    sc.stroke_rounded_rect(7, ry + 1, lw - 14, KBD_ROW_H - 3, 9, bd, if is_active { 170 } else { 52 });
                }

                let short = crate::settings::keyboard_short_code(code);
                sc.fill_rounded_rect(14, ry + 7, 32, 20, 6, 0x0B0F18, 175);
                let sw_t = sc.measure_text_bold(fonts, &short, 10.5);
                sc.draw_text_bold(fonts, &short, 14 + (32 - sw_t) / 2, ry + 20, 10.5, accent.soft_fg);

                let lbl = crate::settings::keyboard_layout_label(code);
                let max_lw = if i == 0 { lw - 122 } else { lw - 76 };
                let disp = truncate_width(fonts, lbl, 12.0 * scale, scale_i32(max_lw, scale), is_active);
                sc.draw_text_w(
                    fonts,
                    &disp,
                    54,
                    ry + 21,
                    12.0,
                    if is_active { 0xFFFFFF } else { th::TEXT_PRIMARY },
                    is_active,
                );

                if i == 0 {
                    sc.fill_rounded_rect(lw - 64, ry + 8, 46, 17, 8, accent.primary, 44);
                    let pw_t = sc.measure_text(fonts, "Primary", 9.5);
                    sc.draw_text(fonts, "Primary", lw - 64 + (46 - pw_t) / 2, ry + 20, 9.5, accent.soft_fg);
                } else if is_active {
                    sc.fill_circle(lw - 18, ry + 17, 3.2, th::SUCCESS, 255);
                }
            }

            let fy = lh - KBD_FOOT_H + 2;
            sc.fill_rect(10, fy - 4, lw - 20, 1, 0xFFFFFF, 22);
            sc.fill_rounded_rect(
                8,
                fy + 2,
                lw - 16,
                28,
                8,
                if *hover_settings { accent.primary } else { 0xFFFFFF },
                if *hover_settings { 64 } else { 18 },
            );
            sc.stroke_rounded_rect(
                8,
                fy + 2,
                lw - 16,
                28,
                8,
                if *hover_settings { accent.border } else { 0xFFFFFF },
                if *hover_settings { 180 } else { 36 },
            );
            let flbl = "Language Settings...";
            let fw = sc.measure_text(fonts, flbl, 12.0);
            sc.draw_text(fonts, flbl, (lw - fw) / 2, fy + 20, 12.0, accent.soft_fg);
        }
        TopPopup::Power { hover } => {
            for (i, &(label, danger)) in POWER_ITEMS.iter().enumerate() {
                let ry = 7 + (i as i32) * POW_ROW_H;
                let is_hov = *hover == Some(i);
                if is_hov {
                    if danger {
                        sc.fill_rounded_rect(7, ry + 1, lw - 14, POW_ROW_H - 4, 9, th::DANGER, 220);
                        sc.stroke_rounded_rect(7, ry + 1, lw - 14, POW_ROW_H - 4, 9, th::DANGER_SOFT, 180);
                    } else {
                        sc.fill_rounded_rect(7, ry + 1, lw - 14, POW_ROW_H - 4, 9, 0xFFFFFF, 32);
                        sc.stroke_rounded_rect(7, ry + 1, lw - 14, POW_ROW_H - 4, 9, 0xFFFFFF, 48);
                    }
                }
                let ic = if danger {
                    if is_hov { 0xFFFFFF } else { th::DANGER_SOFT }
                } else if is_hov {
                    th::TEXT_PRIMARY
                } else {
                    th::TEXT_SECONDARY
                };
                let (ix, iy) = (21, ry + 17);
                match i {
                    0 => {
                        // Settings sliders emblem
                        sc.fill_rect(ix - 5, iy - 3, 10, 2, ic, 220);
                        sc.fill_circle(ix - 1, iy - 2, 2.2, accent.soft_fg, 255);
                        sc.fill_rect(ix - 5, iy + 2, 10, 2, ic, 220);
                        sc.fill_circle(ix + 2, iy + 3, 2.2, accent.soft_fg, 255);
                    }
                    1 => {
                        // Store bag emblem
                        sc.fill_rounded_rect(ix - 5, iy - 2, 10, 7, 2, ic, 235);
                        sc.stroke_rounded_rect(ix - 3, iy - 5, 6, 4, 2, ic, 235);
                        sc.fill_rect(ix - 3, iy + 1, 6, 1, accent.soft_fg, 220);
                    }
                    2 => {
                        // Reload Desktop hollow ring + notch accent
                        sc.stroke_ring_arc(ix, iy, 3.0, 5.0, false, true, ic, 240);
                        sc.fill_rect(ix + 2, iy - 5, 3, 2, accent.soft_fg, 255);
                    }
                    3 => {
                        // Restart Session chevron play
                        for d in 0i32..=3 {
                            sc.draw_stroke_dot(ix - 2 + d, iy - 3 + d, ic, 255);
                            sc.draw_stroke_dot(ix - 2 + d, iy + 3 - d, ic, 255);
                        }
                    }
                    _ => {
                        // Power off hollow emblem
                        sc.stroke_ring_arc(ix, iy, 3.0, 5.0, true, false, ic, 255);
                        sc.fill_rect(ix - 1, iy - 6, 2, 5, ic, 255);
                    }
                }
                let col = if danger && !is_hov { th::DANGER_TEXT } else { th::TEXT_PRIMARY };
                sc.draw_text(fonts, label, 38, ry + 21, 12.5, col);
            }
        }
        TopPopup::WinMenu { title, hover, .. } => {
            let short = truncate_width(fonts, title, 11.5 * scale, scale_i32(lw - 24, scale), true);
            sc.draw_text_bold(fonts, &short, 14, 21, 11.5, th::TEXT_SECONDARY);
            sc.fill_rect(10, WINMENU_HEAD_H - 1, lw - 20, 1, 0xFFFFFF, 22);
            for (i, &(label, danger)) in WINMENU_ITEMS.iter().enumerate() {
                let ry = WINMENU_HEAD_H + 4 + (i as i32) * WINMENU_ROW_H;
                let is_hov = *hover == Some(i);
                if is_hov {
                    if danger {
                        sc.fill_rounded_rect(6, ry + 1, lw - 12, WINMENU_ROW_H - 2, 7, th::DANGER, 220);
                        sc.stroke_rounded_rect(6, ry + 1, lw - 12, WINMENU_ROW_H - 2, 7, th::DANGER_SOFT, 180);
                    } else {
                        sc.fill_rounded_rect(6, ry + 1, lw - 12, WINMENU_ROW_H - 2, 7, 0xFFFFFF, 32);
                        sc.stroke_rounded_rect(6, ry + 1, lw - 12, WINMENU_ROW_H - 2, 7, 0xFFFFFF, 48);
                    }
                }
                let col = if danger && !is_hov { th::DANGER_TEXT } else { th::TEXT_PRIMARY };
                sc.draw_text(fonts, label, 16, ry + 19, 12.0, col);
            }
        }
    }
}
