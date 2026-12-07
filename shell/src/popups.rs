use crate::apps::IconCache;
use crate::wm::{SnapZone, SwitcherEntry};
use chrono::{Datelike, Local, NaiveDate};
use rustx_common::gfx::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
use x11rb::protocol::xproto::Window;

pub const CAL_W: i32 = 276;
pub const CAL_H: i32 = 290;
pub const SW_W: i32 = 344;
pub const SW_ROW_H: i32 = 42;
pub const SW_HEAD_H: i32 = 38;
pub const SW_FOOT_H: i32 = 44;
pub const POW_W: i32 = 196;
pub const POW_ROW_H: i32 = 34;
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

fn truncate_width(fonts: &mut FontCache, text: &str, px: f32, max_px: i32) -> String {
    if fonts.measure_text(text, px) <= max_px {
        return text.to_string();
    }
    let mut out = String::new();
    for ch in text.chars() {
        out.push(ch);
        let test = format!("{}…", out);
        if fonts.measure_text(&test, px) > max_px {
            out.pop();
            out.push('…');
            return out;
        }
    }
    out
}

pub fn draw_popup(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    popup: &TopPopup,
    scale: f32,
) {
    let phys_w = canvas.width as i32;
    let phys_h = canvas.height as i32;
    let b = scale_i32(1, scale).max(1);
    canvas.fill_vgradient_rect(0, 0, phys_w, phys_h, 0x1B202E, 0x121620, 255);
    canvas.fill_rect(0, 0, phys_w, b, 0x35405A, 255);
    canvas.fill_rect(0, phys_h - b, phys_w, b, 0x35405A, 255);
    canvas.fill_rect(0, 0, b, phys_h, 0x35405A, 255);
    canvas.fill_rect(phys_w - b, 0, b, phys_h, 0x35405A, 255);
    canvas.fill_rect(b, b, (phys_w - b * 2).max(0), 1, 0xFFFFFF, 26);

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
            let tw = sc.measure_text(fonts, &title, 14.0);
            sc.draw_text(fonts, &title, (lw - tw) / 2, 29, 14.0, 0xF8FAFC);

            // Prev / Next buttons
            sc.fill_rounded_rect(14, 10, 28, 24, 8, if *hover_prev { 0x2A3650 } else { 0x1A202E }, 255);
            sc.stroke_rounded_rect(14, 10, 28, 24, 8, 0x35405A, 200);
            sc.draw_text(fonts, "<", 24, 27, 13.0, 0xF1F5F9);

            sc.fill_rounded_rect(lw - 42, 10, 28, 24, 8, if *hover_next { 0x2A3650 } else { 0x1A202E }, 255);
            sc.stroke_rounded_rect(lw - 42, 10, 28, 24, 8, 0x35405A, 200);
            sc.draw_text(fonts, ">", lw - 32, 27, 13.0, 0xF1F5F9);

            sc.fill_rect(14, 42, lw - 28, 1, 0x263046, 255);

            let dows = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
            let cell_w = (lw - 24) / 7;
            for (i, d) in dows.iter().enumerate() {
                let cx = 12 + (i as i32) * cell_w;
                let dw = sc.measure_text(fonts, d, 11.0);
                sc.draw_text(fonts, d, cx + (cell_w - dw) / 2, 62, 11.0, 0x64748B);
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
                    sc.fill_vgradient_rounded_rect(cx + 3, cy + 1, cell_w - 6, row_h - 4, 8, 0x3B82F6, 0x2563EB, 255);
                }
                let s = day.to_string();
                let sw = sc.measure_text(fonts, &s, 12.0);
                sc.draw_text(
                    fonts,
                    &s,
                    cx + (cell_w - sw) / 2,
                    cy + 19,
                    12.0,
                    if is_today { 0xFFFFFF } else { 0xCBD5E1 },
                );
            }

            sc.fill_rect(14, lh - 38, lw - 28, 1, 0x263046, 255);
            let tlabel = now.format("Today: %a %b %-d, %Y").to_string();
            let tlw = sc.measure_text(fonts, &tlabel, 11.5);
            let bx = 14;
            sc.fill_rounded_rect(bx, lh - 31, lw - 28, 24, 8, if *hover_today { 0x27324B } else { 0x182030 }, 255);
            sc.draw_text(fonts, &tlabel, bx + (lw - 28 - tlw) / 2, lh - 15, 11.5, 0x93C5FD);
        }
        TopPopup::Switcher {
            entries,
            hover_row,
            hover_close,
            hover_launcher,
        } => {
            sc.draw_text(fonts, "Open Windows", 14, 24, 13.0, 0x94A3B8);
            let cnt = format!("{}", entries.len());
            let cw = sc.measure_text(fonts, &cnt, 11.0);
            sc.fill_rounded_rect(lw - 36, 10, 22, 18, 9, 0x162238, 255);
            sc.draw_text(fonts, &cnt, lw - 36 + (22 - cw) / 2, 23, 11.0, 0x60A5FA);
            sc.fill_rect(10, SW_HEAD_H - 1, lw - 20, 1, 0x263046, 255);

            if entries.is_empty() {
                sc.draw_text(fonts, "No open windows across workspaces", 18, SW_HEAD_H + 26, 12.0, 0x64748B);
            } else {
                for (i, ent) in entries.iter().take(8).enumerate() {
                    let ry = SW_HEAD_H + 4 + (i as i32) * SW_ROW_H;
                    let is_hov = *hover_row == Some(i);
                    if ent.active || is_hov {
                        let bg = if is_hov { 0x2A3650 } else { 0x1D2842 };
                        sc.fill_rounded_rect(8, ry + 2, lw - 16, SW_ROW_H - 4, 9, bg, 240);
                        sc.stroke_rounded_rect(8, ry + 2, lw - 16, SW_ROW_H - 4, 9, if ent.active { 0x3B82F6 } else { 0x475569 }, 190);
                    }

                    let ikey = if ent.icon_name.is_empty() {
                        "application-x-executable"
                    } else {
                        &ent.icon_name
                    };
                    if let Some(ico) = icons.get(ikey, ico_px) {
                        sc.blit_rgba_scaled(16, ry + 11, ico.width, ico.height, &ico.data);
                    }
                    let title = truncate_width(fonts, &ent.title, 12.5 * scale, scale_i32(lw - 134, scale));
                    sc.draw_text(fonts, &title, 44, ry + 25, 12.5, if ent.minimized { 0x94A3B8 } else { 0xF1F5F9 });

                    // Workspace badge
                    let ws_lbl = format!("W{}", ent.workspace + 1);
                    sc.fill_rounded_rect(lw - 74, ry + 11, 28, 20, 6, 0x162238, 255);
                    sc.draw_text(fonts, &ws_lbl, lw - 69, ry + 25, 10.5, 0x93C5FD);

                    // Close X button
                    let c_hov = *hover_close == Some(i);
                    sc.fill_rounded_rect(lw - 40, ry + 10, 22, 22, 7, if c_hov { 0xE11D48 } else { 0x232B3E }, 255);
                    for d in -3i32..=3 {
                        let col = if c_hov { 0xFFFFFF } else { 0x94A3B8 };
                        sc.draw_stroke_dot(lw - 29 + d, ry + 21 + d, col, 255);
                        sc.draw_stroke_dot(lw - 29 + d, ry + 21 - d, col, 255);
                    }
                }
            }

            let fy = lh - SW_FOOT_H + 4;
            sc.fill_rect(10, fy - 4, lw - 20, 1, 0x263046, 255);
            let (bt, bb) = if *hover_launcher { (0x3B82F6, 0x2563EB) } else { (0x1E293B, 0x172030) };
            sc.fill_vgradient_rounded_rect(10, fy + 2, lw - 20, 32, 9, bt, bb, 255);
            sc.stroke_rounded_rect(10, fy + 2, lw - 20, 32, 9, 0x3B82F6, 170);
            let lbl = "Open App Launcher";
            let lbw = sc.measure_text(fonts, lbl, 12.5);
            sc.draw_text(fonts, lbl, (lw - lbw) / 2, fy + 22, 12.5, 0xF8FAFC);
        }
        TopPopup::Power { hover } => {
            for (i, &(label, danger)) in POWER_ITEMS.iter().enumerate() {
                let ry = 7 + (i as i32) * POW_ROW_H;
                let is_hov = *hover == Some(i);
                if is_hov {
                    let (bg, bd) = if danger { (0xE11D48, 0xFB7185) } else { (0x2A3650, 0x475569) };
                    sc.fill_rounded_rect(7, ry + 1, lw - 14, POW_ROW_H - 4, 8, bg, 235);
                    sc.stroke_rounded_rect(7, ry + 1, lw - 14, POW_ROW_H - 4, 8, bd, 175);
                }
                let col = if danger && !is_hov { 0xFDA4AF } else { 0xF1F5F9 };
                sc.draw_text(fonts, label, 18, ry + 21, 12.5, col);
            }
        }
        TopPopup::WinMenu { title, hover, .. } => {
            let short = truncate_width(fonts, title, 11.5 * scale, scale_i32(lw - 24, scale));
            sc.draw_text(fonts, &short, 14, 21, 11.5, 0x94A3B8);
            sc.fill_rect(10, WINMENU_HEAD_H - 1, lw - 20, 1, 0x263046, 255);
            for (i, &(label, danger)) in WINMENU_ITEMS.iter().enumerate() {
                let ry = WINMENU_HEAD_H + 4 + (i as i32) * WINMENU_ROW_H;
                let is_hov = *hover == Some(i);
                if is_hov {
                    let (bg, bd) = if danger { (0xE11D48, 0xFB7185) } else { (0x2A3650, 0x475569) };
                    sc.fill_rounded_rect(6, ry + 1, lw - 12, WINMENU_ROW_H - 2, 7, bg, 235);
                    sc.stroke_rounded_rect(6, ry + 1, lw - 12, WINMENU_ROW_H - 2, 7, bd, 175);
                }
                let col = if danger && !is_hov { 0xFDA4AF } else { 0xF1F5F9 };
                sc.draw_text(fonts, label, 16, ry + 19, 12.0, col);
            }
        }
    }
}
