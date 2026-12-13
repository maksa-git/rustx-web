mod sysstat;

use rustx_common::app::{
    draw_btn, draw_danger_btn, draw_input, draw_primary_btn, draw_status_bar, draw_vscrollbar,
    fmt_bytes, fmt_duration, wait_x11_or_pipe, AppCursor, AppWindow, ContextMenu, KEY_BACKSPACE,
    KEY_ESCAPE,
};
use rustx_common::gfx::{union_expose_rect, Canvas, FontCache, ScaledCanvas};
use rustx_common::theme::AccentPalette;
use sysstat::{send_signal, ProcEntry, ProcSort, SysMonitorState};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

const HEADER_H: i32 = 44;
const STATUS_H: i32 = 24;
const ROW_H: i32 = 28;
const OVERVIEW_CORES_Y: i32 = HEADER_H + 112;
const CORE_ROW_H: i32 = 58;
const CORE_TILE_H: i32 = CORE_ROW_H - 6;
const CORE_TILE_GAP: i32 = 8;
const CORE_TILE_PAD: i32 = 8;

fn overview_core_grid(w: i32, h: i32, count: usize) -> (i32, usize, usize) {
    let available = h - OVERVIEW_CORES_Y - STATUS_H - 12;
    let chart_h = if available >= 38 + CORE_ROW_H + 14 + 65 {
        (available / 3).clamp(65, 170)
    } else {
        0
    };
    let chart_space = if chart_h > 0 { chart_h + 14 } else { 0 };
    let cols = (((w - 64) / 150).clamp(1, 6) as usize).min(count.max(1));
    let rows = ((available - chart_space - 38) / CORE_ROW_H).max(0);
    (chart_h, cols, rows as usize)
}

#[test]
fn overview_keeps_cpu_graphs_visible_in_a_short_window() {
    let (chart_h, cols, rows) = overview_core_grid(470, 300, 48);
    assert_eq!(chart_h, 0);
    assert_eq!(cols, 2);
    assert!(rows >= 1);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MonTab {
    Overview,
    Processes,
    Storage,
    System,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverZone {
    None,
    Tab(usize),
    PauseBtn,
    RefreshBtn,
    SearchInput,
    EndProcBtn,
    KillProcBtn,
    ColHead(usize),
    ProcRow(usize),
    ModalCancel,
    ModalOk,
}

struct MonitorApp {
    tab: MonTab,
    stats: SysMonitorState,
    paused: bool,
    filter: String,
    filter_focused: bool,
    sort: ProcSort,
    sort_asc: bool,
    sorted_procs: Vec<ProcEntry>,
    selected_pid: Option<i32>,
    scroll: usize,
    core_scroll: usize,
    status_msg: Option<String>,
    hover: HoverZone,
    ctx_menu: Option<ContextMenu>,
    confirm_sig: Option<(i32, String, i32)>, // (pid, name, signal)
    details_proc: Option<ProcEntry>,
}

impl MonitorApp {
    fn rebuild_procs(&mut self) {
        let q = self.filter.trim().to_lowercase();
        let mut list: Vec<ProcEntry> = self
            .stats
            .procs
            .iter()
            .filter(|p| {
                q.is_empty()
                    || p.name.to_lowercase().contains(&q)
                    || p.cmdline.to_lowercase().contains(&q)
                    || p.pid.to_string().contains(&q)
                    || p.user.to_lowercase().contains(&q)
            })
            .cloned()
            .collect();
        list.sort_by(|a, b| {
            let ord = match self.sort {
                ProcSort::Cpu => a
                    .cpu_pct
                    .partial_cmp(&b.cpu_pct)
                    .unwrap_or(std::cmp::Ordering::Equal),
                ProcSort::Mem => a.rss_kb.cmp(&b.rss_kb),
                ProcSort::Pid => a.pid.cmp(&b.pid),
                ProcSort::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            };
            if self.sort_asc {
                ord
            } else {
                ord.reverse()
            }
        });
        self.sorted_procs = list;
        let max_s = self.sorted_procs.len().saturating_sub(1);
        if self.scroll > max_s {
            self.scroll = max_s;
        }
    }

    fn selected_proc(&self) -> Option<&ProcEntry> {
        let pid = self.selected_pid?;
        self.sorted_procs.iter().find(|p| p.pid == pid)
    }

    fn visible_proc_rows(win_h: i32) -> usize {
        ((win_h - HEADER_H - 42 - 26 - STATUS_H) / ROW_H).max(4) as usize
    }

    fn hit_test(&self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> HoverZone {
        if self.confirm_sig.is_some() || self.details_proc.is_some() {
            let bw = 390;
            let bh = if self.details_proc.is_some() { 230 } else { 156 };
            let (bx, by) = ((win_w - bw) / 2, (win_h - bh) / 2);
            let y0 = by + bh - 46;
            if ly >= y0 && ly <= y0 + 30 {
                if lx >= bx + bw - 96 && lx <= bx + bw - 16 {
                    return HoverZone::ModalOk;
                }
                if self.confirm_sig.is_some() && lx >= bx + bw - 184 && lx <= bx + bw - 106 {
                    return HoverZone::ModalCancel;
                }
            }
            return HoverZone::None;
        }

        if ly < HEADER_H {
            let mut tx = 14;
            for i in 0..4 {
                let w = 96;
                if lx >= tx && lx <= tx + w && ly >= 8 && ly <= 34 {
                    return HoverZone::Tab(i);
                }
                tx += w + 6;
            }
            if lx >= win_w - 156 && lx <= win_w - 90 && ly >= 8 && ly <= 34 {
                return HoverZone::PauseBtn;
            }
            if lx >= win_w - 82 && lx <= win_w - 14 && ly >= 8 && ly <= 34 {
                return HoverZone::RefreshBtn;
            }
            return HoverZone::None;
        }

        if self.tab == MonTab::Processes {
            let bar_y = HEADER_H + 8;
            if lx >= 14 && lx <= win_w - 230 && ly >= bar_y && ly <= bar_y + 28 {
                return HoverZone::SearchInput;
            }
            if lx >= win_w - 220 && lx <= win_w - 118 && ly >= bar_y && ly <= bar_y + 28 {
                return HoverZone::EndProcBtn;
            }
            if lx >= win_w - 110 && lx <= win_w - 14 && ly >= bar_y && ly <= bar_y + 28 {
                return HoverZone::KillProcBtn;
            }
            let hy = bar_y + 34;
            if ly >= hy && ly < hy + 26 {
                if lx < 88 {
                    return HoverZone::ColHead(0);
                } else if lx < win_w - 300 {
                    return HoverZone::ColHead(1);
                } else if lx < win_w - 120 {
                    return HoverZone::ColHead(2);
                } else {
                    return HoverZone::ColHead(3);
                }
            }
            let list_y = hy + 26;
            let vis = Self::visible_proc_rows(win_h);
            if ly >= list_y && ly < win_h - STATUS_H {
                let r = ((ly - list_y) / ROW_H) as usize;
                if r < vis && self.scroll + r < self.sorted_procs.len() {
                    return HoverZone::ProcRow(self.scroll + r);
                }
            }
        }

        HoverZone::None
    }
}

fn draw_app(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    app: &MonitorApp,
    win_w: i32,
    win_h: i32,
    scale: f32,
    accent: AccentPalette,
) {
    canvas.clear(accent.bg_base);
    let mut sc = ScaledCanvas::new(canvas, scale);

    // Header & M3 Expressive Connected Segmented Tabs
    sc.fill_rect(0, 0, win_w, HEADER_H, accent.bg_header, 255);
    sc.fill_rect(0, HEADER_H - 1, win_w, 1, accent.border_hairline, 255);
    let tabs = [
        ("Overview", MonTab::Overview),
        ("Processes", MonTab::Processes),
        ("Storage", MonTab::Storage),
        ("System", MonTab::System),
    ];
    let mut tx = 14;
    for (i, (lbl, t)) in tabs.iter().enumerate() {
        let act = app.tab == *t;
        let hov = app.hover == HoverZone::Tab(i);
        let (rl, rr) = match i {
            0 => (13, 5),
            3 => (5, 13),
            _ => (5, 5),
        };
        let bg = if act {
            if hov { accent.hover } else { accent.primary }
        } else if hov {
            accent.surface_elevated
        } else {
            accent.surface
        };
        let fg = if act {
            accent.on_primary
        } else if hov {
            accent.text_primary
        } else {
            accent.text_secondary
        };
        sc.fill_rounded_rect_corners(tx, 9, 96, 26, rl, rr, rr, rl, bg, 255);
        if !act {
            sc.stroke_rounded_rect(tx, 9, 96, 26, 6, accent.border_hairline, 150);
        }
        let tw = sc.measure_text_w(fonts, lbl, 11.5, act);
        sc.draw_text_w(fonts, lbl, tx + (96 - tw) / 2, 26, 11.5, fg, act);
        tx += 102;
    }
    draw_btn(
        &mut sc,
        fonts,
        win_w - 156,
        9,
        66,
        26,
        if app.paused { "Resume" } else { "Pause" },
        app.hover == HoverZone::PauseBtn,
        app.paused,
        accent,
    );
    draw_btn(
        &mut sc,
        fonts,
        win_w - 82,
        9,
        68,
        26,
        "Refresh",
        app.hover == HoverZone::RefreshBtn,
        false,
        accent,
    );

    let st = &app.stats;
    match app.tab {
        MonTab::Overview => 'overview: {
            let pad = 16;
            let card_w = (win_w - pad * 5) / 4;
            let cy = HEADER_H + 14;
            let cards = [
                ("CPU Usage", format!("{:.1}%", st.cpu_pct), format!("{} available vCPU", st.cores.len()), accent.primary),
                (
                    "Memory",
                    format!("{:.1}%", st.mem.used_pct()),
                    format!("{} / {}", fmt_bytes(st.mem.used_kb() * 1024), fmt_bytes(st.mem.total_kb * 1024)),
                    accent.tertiary,
                ),
                (
                    "Network",
                    format!("↓ {}/s", fmt_bytes(st.net_rx_bps as u64)),
                    format!("↑ {}/s", fmt_bytes(st.net_tx_bps as u64)),
                    accent.success,
                ),
                (
                    "Disk I/O",
                    format!("R {}/s", fmt_bytes(st.disk_read_bps as u64)),
                    format!("W {}/s", fmt_bytes(st.disk_write_bps as u64)),
                    accent.soft_fg,
                ),
            ];
            for (i, (title, val, sub, col)) in cards.iter().enumerate() {
                let cx = pad + (i as i32) * (card_w + pad);
                sc.fill_rounded_rect(cx, cy, card_w, 84, 20, accent.surface, 255);
                sc.stroke_rounded_rect(cx, cy, card_w, 84, 20, accent.border_hairline, 200);
                sc.fill_circle(cx + 16, cy + 20, 4.5, *col, 255);
                sc.draw_text(fonts, title, cx + 27, cy + 24, 11.5, accent.text_secondary);
                sc.draw_text_bold(fonts, val, cx + 14, cy + 52, 18.0, accent.text_primary);
                let s_sub = sc.truncate_text(fonts, sub, 10.5, card_w - 28);
                sc.draw_text(fonts, &s_sub, cx + 14, cy + 72, 10.5, accent.text_muted);
            }

            let half_w = (win_w - pad * 3) / 2;
            let (chart_h, cols, rows) = overview_core_grid(win_w, win_h, st.cores.len());
            let chart_y = win_h - STATUS_H - 12 - chart_h;

            if chart_h > 0 {
                // CPU History Card
                sc.fill_rounded_rect(pad, chart_y, half_w, chart_h, 20, accent.surface, 255);
                sc.stroke_rounded_rect(pad, chart_y, half_w, chart_h, 20, accent.border_hairline, 200);
                sc.draw_text_bold(fonts, "CPU Usage History (60s)", pad + 16, chart_y + 24, 13.0, accent.text_primary);
                let cpu_s: Vec<f32> = st.cpu_hist.iter().copied().collect();
                sc.fill_sparkline(pad + 16, chart_y + 38, half_w - 32, chart_h - 52, &cpu_s, 100.0, accent.hover, accent.primary);

                // Memory History Card
                let mx = pad * 2 + half_w;
                sc.fill_rounded_rect(mx, chart_y, half_w, chart_h, 20, accent.surface, 255);
                sc.stroke_rounded_rect(mx, chart_y, half_w, chart_h, 20, accent.border_hairline, 200);
                sc.draw_text_bold(fonts, "Memory Usage History (60s)", mx + 16, chart_y + 24, 13.0, accent.text_primary);
                let mem_s: Vec<f32> = st.mem_hist.iter().copied().collect();
                sc.fill_sparkline(mx + 16, chart_y + 38, half_w - 32, chart_h - 52, &mem_s, 100.0, accent.tertiary, accent.tertiary_fg);
            }

            // Per-Core + Swap Card
            let bot_y = OVERVIEW_CORES_Y;
            let bot_h = chart_y - bot_y - if chart_h > 0 { 14 } else { 0 };
            if bot_h < 38 {
                break 'overview;
            }
            sc.fill_rounded_rect(pad, bot_y, win_w - pad * 2, bot_h, 20, accent.surface, 255);
            sc.stroke_rounded_rect(pad, bot_y, win_w - pad * 2, bot_h, 20, accent.border_hairline, 200);
            let total_rows = st.cores.len().div_ceil(cols);
            let first_row = app.core_scroll.min(total_rows.saturating_sub(rows));
            let title = if st.cores.is_empty() {
                "Per-CPU History: no CPU data"
            } else if rows == 0 {
                "Per-CPU History: enlarge the window to see graphs"
            } else if total_rows > rows {
                "Per-CPU History (scroll for more)"
            } else {
                "Per-CPU History"
            };
            sc.draw_text_bold(fonts, title, pad + 16, bot_y + 24, 13.0, accent.text_primary);
            let swap_lbl = if st.mem.swap_total_kb > 0 {
                format!(
                    "Swap: {} / {}  ·  Cached: {}",
                    fmt_bytes(st.mem.swap_used_kb() * 1024),
                    fmt_bytes(st.mem.swap_total_kb * 1024),
                    fmt_bytes(st.mem.cached_kb * 1024)
                )
            } else {
                format!("Cached: {}", fmt_bytes(st.mem.cached_kb * 1024))
            };
            let swap_lbl = sc.truncate_text(fonts, &swap_lbl, 11.0, (win_w - 320).max(0));
            let sw = sc.measure_text(fonts, &swap_lbl, 11.0);
            sc.draw_text(fonts, &swap_lbl, win_w - pad - 16 - sw, bot_y + 24, 11.0, accent.text_secondary);

            let cell_w = (win_w - pad * 2 - 40) / cols as i32;
            let tile_w = cell_w - CORE_TILE_GAP;
            for (i, core) in st.cores.iter().skip(first_row * cols).take(rows * cols).enumerate() {
                let c = (i % cols) as i32;
                let r = (i / cols) as i32;
                let bx = pad + 16 + c * cell_w;
                let by = bot_y + 38 + r * CORE_ROW_H;
                sc.fill_rounded_rect(bx, by, tile_w, CORE_TILE_H, 10, accent.bg_deep, 255);
                sc.stroke_rounded_rect(bx, by, tile_w, CORE_TILE_H, 10, accent.border_hairline, 255);

                let label = format!("CPU {}", core.id);
                let usage = format!("{:.0}%", core.history.back().copied().unwrap_or_default());
                let usage_w = sc.measure_text(fonts, &usage, 10.5);
                sc.draw_text(
                    fonts, &label, bx + CORE_TILE_PAD, by + 14, 10.5, accent.text_secondary,
                );
                sc.draw_text(
                    fonts, &usage, bx + tile_w - CORE_TILE_PAD - usage_w, by + 14, 10.5,
                    accent.text_primary,
                );

                let samples: Vec<_> = core.history.iter().copied().collect();
                sc.fill_sparkline(
                    bx + CORE_TILE_PAD,
                    by + 20,
                    tile_w - CORE_TILE_PAD * 2,
                    CORE_TILE_H - 20 - CORE_TILE_PAD,
                    &samples,
                    100.0,
                    accent.hover,
                    accent.primary,
                );
            }
            if rows > 0 && total_rows > rows {
                draw_vscrollbar(&mut sc, win_w - pad - 10, bot_y + 38, rows as i32 * CORE_ROW_H - 4,
                    total_rows as i32, rows as i32, first_row as i32, accent);
            }
        }
        MonTab::Processes => {
            let bar_y = HEADER_H + 8;
            draw_input(
                &mut sc,
                fonts,
                14,
                bar_y,
                win_w - 244,
                28,
                &app.filter,
                "Search processes by name, PID, or user...",
                app.filter_focused,
                accent,
            );
            draw_btn(
                &mut sc,
                fonts,
                win_w - 220,
                bar_y,
                102,
                28,
                "End Process",
                app.hover == HoverZone::EndProcBtn,
                false,
                accent,
            );
            draw_danger_btn(
                &mut sc,
                fonts,
                win_w - 110,
                bar_y,
                96,
                28,
                "Force Kill",
                app.hover == HoverZone::KillProcBtn,
            );

            let hy = bar_y + 34;
            sc.fill_rect(0, hy, win_w, 26, accent.bg_header, 255);
            sc.fill_rect(0, hy + 25, win_w, 1, accent.border_hairline, 255);
            sc.draw_text_bold(fonts, "PID", 16, hy + 17, 10.5, accent.text_secondary);
            sc.draw_text_bold(fonts, "Process Name", 88, hy + 17, 10.5, accent.text_secondary);
            sc.draw_text_bold(fonts, "User", win_w - 300, hy + 17, 10.5, accent.text_secondary);
            sc.draw_text_bold(fonts, "State", win_w - 220, hy + 17, 10.5, accent.text_secondary);
            sc.draw_text_bold(fonts, "CPU %", win_w - 156, hy + 17, 10.5, accent.text_secondary);
            sc.draw_text_bold(fonts, "RAM", win_w - 86, hy + 17, 10.5, accent.text_secondary);

            let list_y = hy + 26;
            let vis = MonitorApp::visible_proc_rows(win_h);
            for r in 0..vis {
                let Some(p) = app.sorted_procs.get(app.scroll + r) else { break };
                let ry = list_y + (r as i32) * ROW_H;
                let sel = app.selected_pid == Some(p.pid);
                let hov = app.hover == HoverZone::ProcRow(app.scroll + r);
                if sel {
                    sc.fill_rounded_rect(8, ry + 2, win_w - 24, ROW_H - 4, 14, accent.soft_bg, 255);
                    sc.stroke_rounded_rect(8, ry + 2, win_w - 24, ROW_H - 4, 14, accent.primary, 175);
                } else if hov {
                    sc.fill_rounded_rect(8, ry + 2, win_w - 24, ROW_H - 4, 14, accent.surface_elevated, 255);
                }
                sc.draw_text(fonts, &p.pid.to_string(), 16, ry + 18, 11.0, if sel { accent.soft_fg } else { accent.text_muted });
                let pname = sc.truncate_text_w(fonts, &p.name, 11.5, (win_w - 396).max(80), sel);
                sc.draw_text_w(fonts, &pname, 88, ry + 18, 11.5, if sel { accent.soft_fg } else { accent.text_primary }, sel);
                let usr = sc.truncate_text(fonts, &p.user, 10.5, 72);
                sc.draw_text(fonts, &usr, win_w - 300, ry + 18, 10.5, accent.text_secondary);
                sc.draw_text(fonts, &p.state.to_string(), win_w - 210, ry + 18, 10.5, accent.text_muted);
                let c_col = if p.cpu_pct > 50.0 { accent.danger } else { accent.soft_fg };
                sc.draw_text_bold(fonts, &format!("{:.1}%", p.cpu_pct), win_w - 156, ry + 18, 10.5, c_col);
                sc.draw_text(fonts, &fmt_bytes(p.rss_kb * 1024), win_w - 86, ry + 18, 10.5, accent.text_secondary);
            }

            draw_vscrollbar(
                &mut sc,
                win_w - 9,
                list_y + 2,
                (vis as i32) * ROW_H - 4,
                app.sorted_procs.len() as i32,
                vis as i32,
                app.scroll as i32,
                accent,
            );
        }
        MonTab::Storage => {
            let mut y = HEADER_H + 16;
            for m in &st.mounts {
                if y + 64 > win_h - STATUS_H {
                    break;
                }
                sc.fill_rounded_rect(16, y, win_w - 32, 58, 18, accent.surface, 255);
                sc.stroke_rounded_rect(16, y, win_w - 32, 58, 18, accent.border_hairline, 200);
                sc.draw_text_bold(fonts, &m.mount, 30, y + 22, 13.0, accent.text_primary);
                let meta = format!("{}  ·  {}", m.device, m.fstype);
                sc.draw_text(fonts, &meta, 30, y + 40, 10.5, accent.text_muted);
                let used = m.total_bytes.saturating_sub(m.avail_bytes);
                let frac = (used as f32 / m.total_bytes.max(1) as f32).clamp(0.0, 1.0);
                let right_lbl = format!(
                    "{} / {} ({:.0}% used · {} free)",
                    fmt_bytes(used),
                    fmt_bytes(m.total_bytes),
                    frac * 100.0,
                    fmt_bytes(m.avail_bytes)
                );
                let rw = sc.measure_text(fonts, &right_lbl, 11.0);
                sc.draw_text(fonts, &right_lbl, win_w - 30 - rw, y + 22, 11.0, accent.text_secondary);
                let bw = (win_w - 340).max(120);
                let bx = win_w - 30 - bw;
                sc.fill_rounded_rect(bx, y + 33, bw, 10, 5, accent.bg_deep, 255);
                let fw = ((bw as f32) * frac).round() as i32;
                let bar_col = if frac > 0.9 { accent.danger } else { accent.primary };
                if fw > 0 {
                    sc.fill_rounded_rect(bx, y + 33, fw.max(6), 10, 5, bar_col, 255);
                }
                y += 68;
            }
        }
        MonTab::System => {
            let s = &st.summary;
            let rows = [
                ("Hostname", s.hostname.clone()),
                ("Operating System", s.os_name.clone()),
                ("Kernel", s.kernel.clone()),
                ("Processor", format!("{} ({} vCPU)", s.cpu_model, s.cores)),
                ("Memory", format!("{} Total · {} Available", fmt_bytes(st.mem.total_kb * 1024), fmt_bytes(st.mem.avail_kb * 1024))),
                ("Load Average", s.load_avg.clone()),
                ("System Uptime", fmt_duration(s.uptime_secs as f64)),
            ];
            let list_y = HEADER_H + 18;
            let rh = 44;
            let lh_tot = (rows.len() as i32) * rh;
            sc.fill_rounded_rect(18, list_y, win_w - 36, lh_tot, 20, accent.surface, 255);
            sc.stroke_rounded_rect(18, list_y, win_w - 36, lh_tot, 20, accent.border_hairline, 200);
            for (i, (k, v)) in rows.iter().enumerate() {
                let ry = list_y + (i as i32) * rh;
                if i > 0 {
                    sc.fill_rect(32, ry, win_w - 64, 1, accent.border_hairline, 255);
                }
                sc.draw_text(fonts, k, 34, ry + 27, 12.5, accent.text_secondary);
                let tv = sc.truncate_text_bold(fonts, v, 12.5, win_w - 230);
                let vw = sc.measure_text_bold(fonts, &tv, 12.5);
                sc.draw_text_bold(fonts, &tv, win_w - vw - 34, ry + 27, 12.5, accent.text_primary);
            }
        }
    }

    let left = app
        .status_msg
        .clone()
        .unwrap_or_else(|| format!("{} processes  ·  Load: {}", st.procs.len(), st.summary.load_avg));
    let right = format!(
        "CPU {:.0}%  ·  RAM {:.0}%",
        st.cpu_pct,
        st.mem.used_pct()
    );
    draw_status_bar(&mut sc, fonts, win_w, win_h, STATUS_H, &left, &right, accent);

    if let Some(ref menu) = app.ctx_menu {
        menu.draw(&mut sc, fonts, accent);
    }
    if let Some((pid, ref name, sig)) = app.confirm_sig {
        sc.fill_rect(0, 0, win_w, win_h, accent.bg_deep, 175);
        let (bw, bh) = (390, 156);
        let (bx, by) = ((win_w - bw) / 2, (win_h - bh) / 2);
        sc.fill_rounded_rect(bx, by, bw, bh, 22, accent.surface_elevated, 255);
        sc.stroke_rounded_rect(bx, by, bw, bh, 22, accent.border_subtle, 235);
        let title = if sig == libc::SIGKILL { "Force Kill Process" } else { "End Process" };
        sc.draw_text_bold(fonts, title, bx + 18, by + 32, 14.5, accent.text_primary);
        sc.draw_text(
            fonts,
            &format!("Send {} to \"{}\" (PID {})?", if sig == libc::SIGKILL { "SIGKILL" } else { "SIGTERM" }, name, pid),
            bx + 18,
            by + 68,
            12.0,
            accent.text_secondary,
        );
        let y0 = by + bh - 46;
        draw_btn(&mut sc, fonts, bx + bw - 184, y0, 78, 30, "Cancel", app.hover == HoverZone::ModalCancel, false, accent);
        draw_danger_btn(&mut sc, fonts, bx + bw - 96, y0, 80, 30, "Confirm", app.hover == HoverZone::ModalOk);
    } else if let Some(ref p) = app.details_proc {
        sc.fill_rect(0, 0, win_w, win_h, accent.bg_deep, 175);
        let (bw, bh) = (390, 230);
        let (bx, by) = ((win_w - bw) / 2, (win_h - bh) / 2);
        sc.fill_rounded_rect(bx, by, bw, bh, 22, accent.surface_elevated, 255);
        sc.stroke_rounded_rect(bx, by, bw, bh, 22, accent.border_subtle, 235);
        sc.draw_text_bold(fonts, "Process Details", bx + 18, by + 30, 14.5, accent.text_primary);
        let rows = [
            ("Name / PID", format!("{} (PID {}, PPID {})", p.name, p.pid, p.ppid)),
            ("User / Threads", format!("{}  ·  {} threads", p.user, p.threads)),
            ("CPU / Memory", format!("{:.1}%  ·  {}", p.cpu_pct, fmt_bytes(p.rss_kb * 1024))),
            ("Command", p.cmdline.clone()),
        ];
        for (i, (k, v)) in rows.iter().enumerate() {
            let ry = by + 58 + (i as i32) * 28;
            sc.draw_text(fonts, k, bx + 18, ry, 11.0, accent.text_secondary);
            let tv = sc.truncate_text(fonts, v, 11.0, bw - 135);
            sc.draw_text_bold(fonts, &tv, bx + 115, ry, 11.0, accent.text_primary);
        }
        let y0 = by + bh - 46;
        draw_primary_btn(&mut sc, fonts, bx + bw - 96, y0, 80, 30, "Close", app.hover == HoverZone::ModalOk, accent);
    }
}

fn main() {
    let mut win = match AppWindow::new("RustX Monitor", "rustx-monitor", 940, 620) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };
    let mut canvas = win.init_canvas();
    let mut fonts = FontCache::new();

    let mut app = MonitorApp {
        tab: MonTab::Overview,
        stats: SysMonitorState::new(),
        paused: false,
        filter: String::new(),
        filter_focused: false,
        sort: ProcSort::Cpu,
        sort_asc: false,
        sorted_procs: Vec::new(),
        selected_pid: None,
        scroll: 0,
        core_scroll: 0,
        status_msg: None,
        hover: HoverZone::None,
        ctx_menu: None,
        confirm_sig: None,
        details_proc: None,
    };
    app.rebuild_procs();

    let mut dirty = true;
    let mut expose_rect: Option<(i32, i32, i32, i32)> = None;
    let mut last_tick = std::time::Instant::now();

    loop {
        let mut x11_broken = false;
        let mut should_exit = false;
        loop {
            let ev = match win.conn.poll_for_event() {
                Ok(v) => v,
                Err(_) => {
                    x11_broken = true;
                    break;
                }
            };
            let Some(event) = ev else { break };
            match event {
                Event::Expose(e) => {
                    expose_rect = union_expose_rect(
                        expose_rect,
                        e.x as i32,
                        e.y as i32,
                        e.width as i32,
                        e.height as i32,
                    );
                }
                Event::ConfigureNotify(e) => {
                    let nw = e.width as u32;
                    let nh = e.height as u32;
                    if nw != canvas.width || nh != canvas.height {
                        canvas.resize(nw, nh);
                        dirty = true;
                    }
                }
                Event::PropertyNotify(e) if e.window == win.screen.root => {
                    if win.refresh_scale_and_accent() {
                        dirty = true;
                    }
                }
                Event::ClientMessage(e) if win.is_close_msg(&e) => {
                    should_exit = true;
                    break;
                }
                Event::DestroyNotify(e) if e.window == win.win => {
                    should_exit = true;
                    break;
                }
                Event::MotionNotify(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);
                    if let Some(ref mut menu) = app.ctx_menu {
                        if menu.set_hover(lx, ly) {
                            dirty = true;
                        }
                        continue;
                    }
                    let nh = app.hit_test(lx, ly, lw, lh);
                    if nh != app.hover {
                        app.hover = nh;
                        win.set_cursor(match nh {
                            HoverZone::SearchInput => AppCursor::Text,
                            HoverZone::None => AppCursor::Default,
                            _ => AppCursor::Pointer,
                        });
                        dirty = true;
                    }
                }
                Event::ButtonPress(e) => {
                    let (lx, ly) = win.to_logical(e.event_x, e.event_y);
                    let (lw, lh) = win.logical_size(&canvas);

                    if e.detail == 4 || e.detail == 5 {
                        if app.tab == MonTab::Overview {
                            let count = app.stats.cores.len();
                            let (_, cols, rows) = overview_core_grid(lw, lh, count);
                            let max_scroll = count.div_ceil(cols).saturating_sub(rows);
                            let current = app.core_scroll.min(max_scroll);
                            app.core_scroll = if e.detail == 4 {
                                current.saturating_sub(1)
                            } else {
                                (current + 1).min(max_scroll)
                            };
                            dirty = true;
                        } else if app.tab == MonTab::Processes {
                            let vis = MonitorApp::visible_proc_rows(lh);
                            let max_s = app.sorted_procs.len().saturating_sub(vis);
                            let next = if e.detail == 4 {
                                app.scroll.saturating_sub(3)
                            } else {
                                (app.scroll + 3).min(max_s)
                            };
                            if next != app.scroll {
                                app.scroll = next;
                                dirty = true;
                            }
                        }
                        continue;
                    }

                    if let Some(menu) = app.ctx_menu.take() {
                        if let Some(act) = menu.hit(lx, ly) {
                            if let Some(p) = app.selected_proc().cloned() {
                                match act {
                                    1 => app.confirm_sig = Some((p.pid, p.name, libc::SIGTERM)),
                                    2 => app.confirm_sig = Some((p.pid, p.name, libc::SIGKILL)),
                                    3 => app.details_proc = Some(p),
                                    _ => {}
                                }
                            }
                            dirty = true;
                            continue;
                        }
                        dirty = true;
                        if menu.contains(lx, ly) {
                            continue;
                        }
                    }

                    if e.detail == 3 && app.tab == MonTab::Processes {
                        if let HoverZone::ProcRow(r) = app.hit_test(lx, ly, lw, lh) {
                            if let Some(p) = app.sorted_procs.get(r) {
                                app.selected_pid = Some(p.pid);
                                app.ctx_menu = Some(ContextMenu::open(
                                    vec![
                                        ("End Process (SIGTERM)".into(), 1, true),
                                        ("Force Kill (SIGKILL)".into(), 2, true),
                                        ("Process Details".into(), 3, true),
                                    ],
                                    lx,
                                    ly,
                                    lw,
                                    lh,
                                ));
                                dirty = true;
                            }
                        }
                        continue;
                    }

                    if e.detail == 1 {
                        app.status_msg = None;
                        let hit = app.hit_test(lx, ly, lw, lh);
                        app.filter_focused = hit == HoverZone::SearchInput;
                        match hit {
                            HoverZone::ModalCancel => {
                                app.confirm_sig = None;
                                app.details_proc = None;
                            }
                            HoverZone::ModalOk => {
                                if let Some((pid, name, sig)) = app.confirm_sig.take() {
                                    match send_signal(pid, sig) {
                                        Ok(()) => {
                                            app.status_msg = Some(format!("Signaled {} (PID {})", name, pid));
                                            app.stats.refresh();
                                            app.rebuild_procs();
                                        }
                                        Err(err) => app.status_msg = Some(err),
                                    }
                                } else {
                                    app.details_proc = None;
                                }
                            }
                            HoverZone::Tab(i) => {
                                app.tab = match i {
                                    0 => MonTab::Overview,
                                    1 => MonTab::Processes,
                                    2 => MonTab::Storage,
                                    _ => MonTab::System,
                                };
                            }
                            HoverZone::PauseBtn => {
                                app.paused = !app.paused;
                            }
                            HoverZone::RefreshBtn => {
                                app.stats.refresh();
                                app.rebuild_procs();
                                last_tick = std::time::Instant::now();
                            }
                            HoverZone::EndProcBtn => {
                                if let Some(p) = app.selected_proc().cloned() {
                                    app.confirm_sig = Some((p.pid, p.name, libc::SIGTERM));
                                }
                            }
                            HoverZone::KillProcBtn => {
                                if let Some(p) = app.selected_proc().cloned() {
                                    app.confirm_sig = Some((p.pid, p.name, libc::SIGKILL));
                                }
                            }
                            HoverZone::ColHead(c) => {
                                let ns = match c {
                                    0 => ProcSort::Pid,
                                    1 => ProcSort::Name,
                                    2 => ProcSort::Cpu,
                                    _ => ProcSort::Mem,
                                };
                                if app.sort == ns {
                                    app.sort_asc = !app.sort_asc;
                                } else {
                                    app.sort = ns;
                                    app.sort_asc = matches!(ns, ProcSort::Pid | ProcSort::Name);
                                }
                                app.rebuild_procs();
                            }
                            HoverZone::ProcRow(r) => {
                                if let Some(p) = app.sorted_procs.get(r) {
                                    app.selected_pid = Some(p.pid);
                                }
                            }
                            HoverZone::SearchInput | HoverZone::None => {}
                        }
                        dirty = true;
                    }
                }
                Event::KeyPress(e) => {
                    let shift = e.state.contains(KeyButMask::SHIFT);
                    let (sym, ch) = win.keymap.keycode_to_key(e.detail, shift);
                    if app.confirm_sig.is_some() || app.details_proc.is_some() {
                        if sym == KEY_ESCAPE {
                            app.confirm_sig = None;
                            app.details_proc = None;
                            dirty = true;
                        }
                        continue;
                    }
                    if app.filter_focused {
                        if sym == KEY_ESCAPE {
                            app.filter.clear();
                            app.filter_focused = false;
                            app.rebuild_procs();
                        } else if sym == KEY_BACKSPACE {
                            app.filter.pop();
                            app.rebuild_procs();
                        } else if let Some(c) = ch {
                            if !c.is_control() {
                                app.filter.push(c);
                                app.rebuild_procs();
                            }
                        }
                        dirty = true;
                    }
                }
                _ => {}
            }
        }

        if !app.paused && last_tick.elapsed().as_millis() >= 1000 {
            app.stats.refresh();
            app.rebuild_procs();
            last_tick = std::time::Instant::now();
            dirty = true;
        }

        if x11_broken || should_exit {
            break;
        }
        if dirty {
            let (lw, lh) = win.logical_size(&canvas);
            draw_app(&mut canvas, &mut fonts, &app, lw, lh, win.win_scale, win.accent);
        }
        if dirty || expose_rect.is_some() {
            win.present(&canvas, dirty, expose_rect);
            dirty = false;
            expose_rect = None;
        }

        let timeout = if app.paused { -1 } else { 1000 };
        let (_, _, x_err) = wait_x11_or_pipe(win.x11_fd, -1, timeout);
        if x_err {
            break;
        }
    }
}
