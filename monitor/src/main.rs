mod charts;
mod sysstat;
mod ui_other;
mod ui_perf;
mod ui_procs;

use rustx_common::app::{AppCursor, AppFrame, AppWindow, WindowEvent};
use rustx_common::gfx::{FontCache, ScaledCanvas};
use rustx_common::icons::{draw_icon_label, draw_symbol_state, Symbol};
use rustx_common::motion::{load_reduced_motion, SpringPool, PRESS, SNAPPY};
use rustx_common::theme::adwaita;
use rustx_common::ui::{draw_flat_btn, draw_status_bar, Rect};
use std::time::{Duration, Instant};
use sysstat::SysMonitorState;
use x11rb::protocol::Event;

const HEADER: i32 = 46;
const STATUS: i32 = 24;
const SECTIONS: [&str; 4] = ["Performance", "Processes", "Storage", "System"];
const SECTION_ICONS: [Symbol; 4] = [
    Symbol::Activity,
    Symbol::Processes,
    Symbol::Disk,
    Symbol::System,
];
const INTERVALS: [(u64, &str); 4] = [(500, "0.5s"), (1000, "1s"), (2000, "2s"), (5000, "5s")];

const SP_TAB_IND: u64 = 1;
const SP_PAUSE_BTN: u64 = 2;
const SP_REFRESH_BTN: u64 = 3;

#[derive(Default)]
struct Shell {
    section: usize,
    paused: bool,
    pointer: (i32, i32),
    storage_scroll: usize,
    system_scroll: usize,
    perf: ui_perf::Performance,
    procs: ui_procs::Processes,
    springs: SpringPool,
}

fn header_controls(width: i32) -> [Rect; 3] {
    if width < 680 {
        // Compact controls on narrow windows so tabs never collide at 440px.
        let r_ref = Rect::new(width - 40, 9, 30, 28);
        let r_pause = Rect::new(r_ref.x - 34, 9, 30, 28);
        let r_int = Rect::new(r_pause.x - 50, 9, 46, 28);
        [r_int, r_pause, r_ref]
    } else {
        let r_ref = Rect::new(width - 82, 9, 72, 28);
        let r_pause = Rect::new(r_ref.x - 76, 9, 72, 28);
        let r_int = Rect::new(r_pause.x - 58, 9, 54, 28);
        [r_int, r_pause, r_ref]
    }
}

fn switcher_rects(width: i32) -> ([Rect; 4], bool) {
    let controls = header_controls(width);
    let compact = width < 760;
    let max_right = controls[0].x - 10;
    let avail = (max_right - 10).max(160);
    let gap = 2;
    let tab_w = if compact {
        ((avail - gap * 3) / 4).clamp(36, 48)
    } else {
        ((avail - gap * 3) / 4).clamp(84, 108)
    };
    let total_w = tab_w * 4 + gap * 3;
    let ideal_x = (width - total_w) / 2;
    let start_x = ideal_x.min(max_right - total_w).max(8);
    let rects = std::array::from_fn(|i| Rect::new(start_x + i as i32 * (tab_w + gap), 8, tab_w, 30));
    (rects, compact)
}

impl Shell {
    fn cursor_at(&self, stats: &SysMonitorState, (w, h): (i32, i32)) -> AppCursor {
        let (x, y) = self.pointer;
        let body = Rect::new(0, HEADER, w, h - HEADER - STATUS);
        if self.section == 1 && self.procs.overlay_open() {
            return self.procs.cursor_at(body, (w, h), self.pointer);
        }
        let (tabs, _) = switcher_rects(w);
        if tabs.iter().any(|r| r.contains(x, y))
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
        springs: SpringPool::with_reduced_motion(load_reduced_motion()),
        ..Shell::default()
    };
    let mut cursor = AppCursor::Default;
    let mut stats = SysMonitorState::new();
    shell.procs.rebuild(&stats);
    let mut interval = 1;
    let mut frame = AppFrame::with_minimum_size(440, 280);
    let mut last_tick = Instant::now();
    {
        let (w, h) = win.logical_size(&canvas);
        let (tabs, _) = switcher_rects(w);
        shell.springs.snap(SP_TAB_IND, tabs[shell.section].x as f32);
        shell.springs.snap(SP_PAUSE_BTN, 0.0);
        shell.springs.snap(SP_REFRESH_BTN, 0.0);
        let body = Rect::new(0, HEADER, w, h - HEADER - STATUS);
        shell.perf.sync_springs(&stats, body, &mut shell.springs, true);
    }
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
                WindowEvent::SettingsChanged => {
                    shell.springs.set_reduced_motion(load_reduced_motion());
                    frame.invalidate();
                    continue;
                }
                WindowEvent::Resized => {
                    let (w, h) = win.logical_size(&canvas);
                    let (tabs, _) = switcher_rects(w);
                    shell.springs.snap(SP_TAB_IND, tabs[shell.section].x as f32);
                    let body = Rect::new(0, HEADER, w, h - HEADER - STATUS);
                    shell.perf.sync_springs(&stats, body, &mut shell.springs, true);
                    frame.invalidate();
                    continue;
                }
                WindowEvent::Unhandled => {}
                _ => continue,
            }
            let (w, h) = win.logical_size(&canvas);
            let body = Rect::new(0, HEADER, w, h - HEADER - STATUS);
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
                    let (tabs, _) = switcher_rects(w);
                    if shell.section == 1 && shell.procs.overlay_open() {
                        shell.procs.click(&stats, body, (w, h), (x, y), e.detail, &mut shell.springs);
                    } else if e.detail == 1 && controls[0].contains(x, y) {
                        interval = (interval + 1) % INTERVALS.len();
                    } else if e.detail == 1 && controls[1].contains(x, y) {
                        shell.paused = !shell.paused;
                        shell.springs.snap(SP_PAUSE_BTN, 1.0);
                        shell.springs.set_target(SP_PAUSE_BTN, 0.0, PRESS);
                    } else if e.detail == 1 && controls[2].contains(x, y) {
                        refresh = true;
                        shell.springs.snap(SP_REFRESH_BTN, 1.0);
                        shell.springs.set_target(SP_REFRESH_BTN, 0.0, PRESS);
                    } else if let Some(idx) = (e.detail == 1)
                        .then(|| tabs.iter().position(|r| r.contains(x, y)))
                        .flatten()
                    {
                        shell.section = idx;
                        shell.springs.set_target(SP_TAB_IND, tabs[idx].x as f32, SNAPPY);
                        if idx == 0 {
                            shell.perf.sync_springs(&stats, body, &mut shell.springs, true);
                        }
                    } else if body.contains(x, y) {
                        match shell.section {
                            0 => shell.perf.click(&stats, body, (x, y), e.detail, &mut shell.springs),
                            1 => shell.procs.click(&stats, body, (w, h), (x, y), e.detail, &mut shell.springs),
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
                    shell.procs.key(
                        &stats,
                        body,
                        sym,
                        ch,
                        e.state.contains(KeyButMask::CONTROL),
                        &mut shell.springs,
                    );
                }
                _ => continue,
            }
            frame.invalidate();
        }
        let period = Duration::from_millis(INTERVALS[interval].0);
        if refresh || (!shell.paused && last_tick.elapsed() >= period) {
            stats.refresh();
            shell.procs.rebuild(&stats);
            let (w, h) = win.logical_size(&canvas);
            let body = Rect::new(0, HEADER, w, h - HEADER - STATUS);
            shell.perf.sync_springs(&stats, body, &mut shell.springs, false);
            last_tick = Instant::now();
            frame.invalidate();
        }
        let was_anim = shell.springs.any_active();
        let still_anim = shell.springs.tick();
        if was_anim || still_anim {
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
            let body = Rect::new(0, HEADER, w, h - HEADER - STATUS);
            canvas.clear(a.bg_base);
            let mut sc = ScaledCanvas::new(canvas, win.win_scale);
            let shade = if a.is_light() { 0x000000 } else { 0xFFFFFF };
            // Seamless content headerbar (same #222226 bg_base — no divider line or gradient!)
            sc.fill_rect(0, 0, w, HEADER, a.bg_base, 255);

            // Centered 4-tab neutral AdwViewSwitcher (NO blue fill, NO heavy borders!)
            let (tabs, compact_tabs) = switcher_rects(w);
            let sw_x = tabs[0].x - 2;
            let sw_w = tabs[3].x + tabs[3].width - tabs[0].x + 4;
            let sw_track = rustx_common::theme::state_layer(a.bg_base, shade, 8);
            let sw_active = rustx_common::theme::state_layer(a.bg_base, shade, 16);
            sc.fill_rounded_rect(sw_x, 6, sw_w, 34, adwaita::RADIUS_SM, sw_track, 255);
            let ind_x = shell
                .springs
                .get_or(SP_TAB_IND, tabs[shell.section].x as f32)
                .round() as i32;
            let clamped_ind = ind_x.clamp(tabs[0].x, tabs[3].x);
            sc.fill_rounded_rect(clamped_ind, 8, tabs[0].width, 30, adwaita::RADIUS_SM - 2, sw_active, 255);
            for (i, (&r, (&label, icon))) in tabs
                .iter()
                .zip(SECTIONS.iter().zip(SECTION_ICONS))
                .enumerate()
            {
                let selected = shell.section == i;
                let hovered = r.contains(shell.pointer.0, shell.pointer.1);
                if !selected && hovered {
                    sc.fill_rounded_rect(r.x, r.y, r.width, r.height, adwaita::RADIUS_SM - 2, a.surface_active, 110);
                }
                let fg = if selected { a.text_primary } else { a.text_secondary };
                if compact_tabs {
                    draw_symbol_state(
                        &mut sc,
                        icon,
                        selected,
                        r.x + r.width / 2,
                        r.y + r.height / 2,
                        16,
                        if selected { a.text_primary } else { fg },
                    );
                } else {
                    draw_icon_label(
                        &mut sc,
                        &mut fonts,
                        r,
                        label,
                        icon,
                        selected,
                        if selected { a.text_primary } else { a.text_secondary },
                    );
                }
            }

            // Right-side header controls (flat/linked style)
            let controls = header_controls(w);
            let narrow = w < 680;
            let pause_press = shell.springs.get(SP_PAUSE_BTN).clamp(0.0, 1.0);
            let refresh_press = shell.springs.get(SP_REFRESH_BTN).clamp(0.0, 1.0);

            // Interval button (borderless tonal pill)
            let r_int = controls[0];
            draw_flat_btn(
                &mut sc,
                &mut fonts,
                r_int.x,
                r_int.y,
                r_int.width,
                r_int.height,
                INTERVALS[interval].1,
                r_int.contains(shell.pointer.0, shell.pointer.1),
                false,
                a,
            );

            // Pause / Resume & Refresh
            for (i, (r, (label, active, icon))) in [controls[1], controls[2]]
                .into_iter()
                .zip([
                    (
                        if shell.paused { "Resume" } else { "Pause" },
                        shell.paused,
                        if shell.paused {
                            Symbol::Play
                        } else {
                            Symbol::Pause
                        },
                    ),
                    ("Refresh", false, Symbol::Refresh),
                ])
                .enumerate()
            {
                let p = if i == 0 { pause_press } else { refresh_press };
                let ry = r.y + (p * 1.5).round() as i32;
                let draw_r = Rect::new(r.x, ry, r.width, r.height);
                draw_flat_btn(
                    &mut sc,
                    &mut fonts,
                    draw_r.x,
                    draw_r.y,
                    draw_r.width,
                    draw_r.height,
                    "",
                    r.contains(shell.pointer.0, shell.pointer.1),
                    active,
                    a,
                );
                let fg = a.text_primary;
                if narrow {
                    draw_symbol_state(
                        &mut sc,
                        icon,
                        active,
                        draw_r.x + draw_r.width / 2,
                        draw_r.y + draw_r.height / 2,
                        15,
                        fg,
                    );
                } else {
                    draw_icon_label(&mut sc, &mut fonts, draw_r, label, icon, active, fg);
                }
            }

            match shell.section {
                0 => shell.perf.draw(
                    &mut sc,
                    &mut fonts,
                    &stats,
                    body,
                    shell.pointer,
                    &shell.springs,
                    a,
                ),
                1 => shell
                    .procs
                    .draw(&mut sc, &mut fonts, &stats, body, &shell.springs, a),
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
                if shell.section == 1 {
                    shell.procs.status.as_deref().unwrap_or(&left)
                } else {
                    &left
                },
                &right,
                a,
            );
            if shell.section == 1 {
                shell
                    .procs
                    .draw_overlay(&mut sc, &mut fonts, (w, h), &shell.springs, a);
            }
        });
        let idle_ms = if shell.paused {
            -1
        } else {
            period
                .saturating_sub(last_tick.elapsed())
                .as_millis()
                .max(1) as i32
        };
        let wait = shell.springs.next_timeout_ms(idle_ms);
        if win.wait_for_work(None, wait).is_none() {
            break;
        }
    }
}
