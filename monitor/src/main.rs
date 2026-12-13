mod charts;
mod sysstat;
mod ui_other;
mod ui_perf;
mod ui_procs;

use rustx_common::app::{AppCursor, AppFrame, AppWindow, WindowEvent};
use rustx_common::gfx::{FontCache, ScaledCanvas};
use rustx_common::ui::{draw_btn, draw_status_bar, Rect};
use std::time::{Duration, Instant};
use sysstat::SysMonitorState;
use x11rb::protocol::Event;

const HEADER: i32 = 44;
const STATUS: i32 = 24;
const SECTIONS: [&str; 4] = ["Performance", "Processes", "Storage", "System"];
const INTERVALS: [(u64, &str); 4] = [(500, "0.5s"), (1000, "1s"), (2000, "2s"), (5000, "5s")];

#[derive(Default)]
struct Shell {
    section: usize,
    collapsed: bool,
    paused: bool,
    pointer: (i32, i32),
    storage_scroll: usize,
    system_scroll: usize,
    perf: ui_perf::Performance,
    procs: ui_procs::Processes,
}

fn nav_width(width: i32, collapsed: bool) -> i32 {
    if collapsed || width < 760 {
        52
    } else {
        172
    }
}

fn nav_row(width: i32, index: usize) -> Rect {
    Rect::new(6, HEADER + 8 + index as i32 * 44, width - 12, 38)
}

fn nav_toggle(width: i32) -> Rect {
    Rect::new(0, 0, width, HEADER)
}

impl Shell {
    fn cursor_at(&self, stats: &SysMonitorState, (w, h): (i32, i32)) -> AppCursor {
        let (x, y) = self.pointer;
        let nav = nav_width(w, self.collapsed);
        let body = Rect::new(nav, HEADER, w - nav, h - HEADER - STATUS);
        if self.section == 1 && self.procs.overlay_open() {
            return self.procs.cursor_at(body, (w, h), self.pointer);
        }
        if nav_toggle(nav).contains(x, y)
            || (0..SECTIONS.len()).any(|i| nav_row(nav, i).contains(x, y))
            || header_controls(w).iter().any(|r| r.contains(x, y))
        {
            return AppCursor::Pointer;
        }
        if body.contains(x, y) {
            match self.section {
                0 if self.perf.has_control_at(stats, body, self.pointer) => {
                    return AppCursor::Pointer
                }
                1 => return self.procs.cursor_at(body, (w, h), self.pointer),
                _ => {}
            }
        }
        AppCursor::Default
    }
}

fn header_controls(width: i32) -> [Rect; 3] {
    [
        Rect::new(width - 230, 8, 62, 28),
        Rect::new(width - 162, 8, 72, 28),
        Rect::new(width - 84, 8, 76, 28),
    ]
}

fn icon(sc: &mut ScaledCanvas, x: i32, y: i32, index: usize, color: u32) {
    let mut line = |a, b, c, d| sc.draw_line(x + a, y + b, x + c, y + d, color, 255);
    match index {
        0 => {
            for ((a, b), (c, d)) in [
                ((0, 10), (4, 10)),
                ((4, 10), (8, 2)),
                ((8, 2), (12, 16)),
                ((12, 16), (16, 8)),
                ((16, 8), (20, 8)),
            ] {
                line(a, b, c, d);
            }
        }
        1 => {
            for dy in [3, 9, 15] {
                line(0, dy, 2, dy);
                line(6, dy, 20, dy);
            }
        }
        2 => {
            for (a, b, c, d) in [
                (0, 3, 20, 3),
                (0, 15, 20, 15),
                (0, 3, 0, 15),
                (20, 3, 20, 15),
                (14, 11, 17, 11),
            ] {
                line(a, b, c, d);
            }
        }
        3 => {
            line(10, 3, 10, 4);
            line(10, 8, 10, 15);
            sc.stroke_rounded_rect(x, y - 1, 21, 21, 10, color, 255);
        }
        _ => {
            for dy in [3, 9, 15] {
                line(0, dy, 20, dy);
            }
        }
    }
}

fn scroll_index(scroll: usize, delta: i32, count: usize, visible: usize) -> usize {
    scroll
        .min(count.saturating_sub(visible))
        .saturating_add_signed(delta as isize)
        .min(count.saturating_sub(visible))
}

fn main() {
    let mut win =
        AppWindow::new("RustX Monitor", "rustx-monitor", 1020, 660).unwrap_or_else(|error| {
            eprintln!("{error}");
            std::process::exit(1);
        });
    let mut canvas = win.init_canvas();
    let mut fonts = FontCache::new();
    let mut shell = Shell {
        pointer: (-1, -1),
        ..Shell::default()
    };
    let mut cursor = AppCursor::Default;
    let mut stats = SysMonitorState::new();
    shell.procs.rebuild(&stats);
    let mut interval = 1;
    let mut frame = AppFrame::with_minimum_size(440, 280);
    let mut last_tick = Instant::now();
    loop {
        let mut refresh = false;
        loop {
            let event = match win.poll_event() {
                Ok(Some(event)) => event,
                Ok(None) => break,
                Err(_) => return,
            };
            match frame.handle_event(&mut win, &mut canvas, &event) {
                WindowEvent::CloseRequested | WindowEvent::Destroyed => return,
                WindowEvent::Unhandled => {}
                _ => continue,
            }
            let (w, h) = win.logical_size(&canvas);
            let nav = nav_width(w, shell.collapsed);
            let body = Rect::new(nav, HEADER, w - nav, h - HEADER - STATUS);
            match event {
                Event::MotionNotify(e) => {
                    shell.pointer = win.to_logical(e.event_x, e.event_y);
                    shell.procs.motion(shell.pointer);
                }
                Event::LeaveNotify(_) => {
                    shell.pointer = (-1, -1);
                    shell.procs.motion(shell.pointer);
                }
                Event::ButtonPress(e) => {
                    let (x, y) = win.to_logical(e.event_x, e.event_y);
                    shell.pointer = (x, y);
                    let controls = header_controls(w);
                    if shell.section == 1 && shell.procs.overlay_open() {
                        shell.procs.click(&stats, body, (w, h), (x, y), e.detail);
                    } else if e.detail == 1 && nav_toggle(nav).contains(x, y) {
                        shell.collapsed = !shell.collapsed;
                    } else if e.detail == 1 && controls[0].contains(x, y) {
                        interval = (interval + 1) % INTERVALS.len();
                    } else if e.detail == 1 && controls[1].contains(x, y) {
                        shell.paused = !shell.paused;
                    } else if e.detail == 1 && controls[2].contains(x, y) {
                        refresh = true;
                    } else if e.detail == 1 && (0..4).any(|i| nav_row(nav, i).contains(x, y)) {
                        shell.section = (0..4).find(|&i| nav_row(nav, i).contains(x, y)).unwrap();
                    } else if body.contains(x, y) {
                        match shell.section {
                            0 => shell.perf.click(&stats, body, (x, y), e.detail),
                            1 => shell.procs.click(&stats, body, (w, h), (x, y), e.detail),
                            2 | 3 if matches!(e.detail, 4 | 5) => {
                                let delta = if e.detail == 4 { -1 } else { 1 };
                                if shell.section == 2 {
                                    shell.storage_scroll = scroll_index(
                                        shell.storage_scroll,
                                        delta,
                                        stats.mounts.len(),
                                        ui_other::mount_rows(body),
                                    );
                                } else {
                                    shell.system_scroll = scroll_index(
                                        shell.system_scroll,
                                        delta,
                                        ui_other::system_rows(&stats).len(),
                                        ui_other::summary_rows(body),
                                    );
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Event::KeyPress(e) if shell.section == 1 => {
                    use x11rb::protocol::xproto::KeyButMask;
                    let (sym, ch) = win
                        .keymap
                        .keycode_to_key(e.detail, e.state.contains(KeyButMask::SHIFT));
                    shell
                        .procs
                        .key(&stats, body, sym, ch, e.state.contains(KeyButMask::CONTROL));
                }
                _ => continue,
            }
            frame.invalidate();
        }
        let period = Duration::from_millis(INTERVALS[interval].0);
        if refresh || (!shell.paused && last_tick.elapsed() >= period) {
            stats.refresh();
            shell.procs.rebuild(&stats);
            last_tick = Instant::now();
            frame.invalidate();
        }
        let next_cursor = shell.cursor_at(&stats, win.logical_size(&canvas));
        if next_cursor != cursor {
            win.set_cursor(next_cursor);
            cursor = next_cursor;
        }
        frame.present(&win, &mut canvas, |canvas| {
            let (w, h) = win.logical_size(canvas);
            let a = win.accent;
            let nav = nav_width(w, shell.collapsed);
            let body = Rect::new(nav, HEADER, w - nav, h - HEADER - STATUS);
            canvas.clear(a.bg_base);
            let mut sc = ScaledCanvas::new(canvas, win.win_scale);
            sc.fill_rect(0, 0, nav, h - STATUS, a.bg_sidebar, 255);
            sc.fill_rect(nav - 1, 0, 1, h - STATUS, a.border_hairline, 255);
            sc.fill_rect(nav, 0, w - nav, HEADER, a.bg_header, 255);
            icon(&mut sc, 16, 12, 4, a.text_primary);
            for (i, label) in SECTIONS.iter().enumerate() {
                let r = nav_row(nav, i);
                let selected = shell.section == i;
                if selected || r.contains(shell.pointer.0, shell.pointer.1) {
                    sc.fill_rounded_rect(
                        r.x,
                        r.y,
                        r.width,
                        r.height,
                        19,
                        if selected {
                            a.soft_bg
                        } else {
                            a.surface_elevated
                        },
                        255,
                    );
                }
                icon(
                    &mut sc,
                    16,
                    r.y + 10,
                    i,
                    if selected {
                        a.primary
                    } else {
                        a.text_secondary
                    },
                );
                if nav > 52 {
                    sc.draw_text(
                        &mut fonts,
                        label,
                        47,
                        r.y + 24,
                        12.0,
                        if selected { a.soft_fg } else { a.text_primary },
                    );
                }
            }
            sc.draw_text_bold(
                &mut fonts,
                SECTIONS[shell.section],
                nav + 12,
                28,
                15.0,
                a.text_primary,
            );
            for (r, (label, active)) in header_controls(w).into_iter().zip([
                (INTERVALS[interval].1, false),
                (if shell.paused { "Resume" } else { "Pause" }, shell.paused),
                ("Refresh", false),
            ]) {
                draw_btn(
                    &mut sc,
                    &mut fonts,
                    r.x,
                    r.y,
                    r.width,
                    r.height,
                    label,
                    r.contains(shell.pointer.0, shell.pointer.1),
                    active,
                    a,
                );
            }
            match shell.section {
                0 => shell
                    .perf
                    .draw(&mut sc, &mut fonts, &stats, body, shell.pointer, a),
                1 => shell.procs.draw(&mut sc, &mut fonts, &stats, body, a),
                2 => ui_other::storage(
                    &mut sc,
                    &mut fonts,
                    &stats.mounts,
                    body,
                    shell.storage_scroll,
                    a,
                ),
                _ => ui_other::system(&mut sc, &mut fonts, &stats, body, shell.system_scroll, a),
            }
            let mut left = format!("{} processes", stats.procs.len());
            if !stats.summary.load_avg.is_empty() {
                left.push_str(&format!("  ·  Load: {}", stats.summary.load_avg));
            }
            let right = [
                (!stats.cpu_hist.is_empty()).then(|| format!("CPU {:.0}%", stats.cpu_pct)),
                (stats.mem.total_kb > 0 && stats.mem.has_available)
                    .then(|| format!("RAM {:.0}%", stats.mem.used_pct())),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("  ·  ");
            draw_status_bar(
                &mut sc,
                &mut fonts,
                w,
                h,
                STATUS,
                shell.procs.status.as_deref().unwrap_or(&left),
                &right,
                a,
            );
            if shell.section == 1 {
                shell.procs.draw_overlay(&mut sc, &mut fonts, (w, h), a);
            }
        });
        let wait = if shell.paused {
            -1
        } else {
            period
                .saturating_sub(last_tick.elapsed())
                .as_millis()
                .max(1) as i32
        };
        if win.wait_for_work(None, wait).is_none() {
            break;
        }
    }
}
