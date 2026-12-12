mod sysstat;

use rustx_common::app::{
    draw_btn, draw_danger_btn, draw_input, draw_pill, draw_primary_btn, draw_status_bar,
    draw_vscrollbar, fmt_bytes, fmt_duration, wait_x11_or_pipe, AppCursor, AppWindow, ContextMenu,
    KEY_BACKSPACE, KEY_ESCAPE,
};
use rustx_common::gfx::{union_expose_rect, Canvas, FontCache, ScaledCanvas};
use rustx_common::theme::{self as th, AccentPalette};
use sysstat::{send_signal, ProcEntry, ProcSort, SysMonitorState};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

const HEADER_H: i32 = 44;
const STATUS_H: i32 = 24;
const ROW_H: i32 = 28;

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
    canvas.clear(th::BG_BASE);
    let mut sc = ScaledCanvas::new(canvas, scale);

    // Header & Tabs
    sc.fill_vgradient_rect(0, 0, win_w, HEADER_H, th::BG_HEADER, th::BG_SIDEBAR, 255);
    sc.fill_rect(0, HEADER_H - 1, win_w, 1, th::BORDER_HAIRLINE, 255);
    let tabs = [
        ("Overview", MonTab::Overview),
        ("Processes", MonTab::Processes),
        ("Storage", MonTab::Storage),
        ("System", MonTab::System),
    ];
    let mut tx = 14;
    for (i, (lbl, t)) in tabs.iter().enumerate() {
        draw_pill(
            &mut sc,
            fonts,
            tx,
            9,
            96,
            26,
            lbl,
            app.tab == *t,
            app.hover == HoverZone::Tab(i),
            accent,
        );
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
        MonTab::Overview => {
            let pad = 16;
            let card_w = (win_w - pad * 5) / 4;
            let cy = HEADER_H + 14;
            let cards = [
                ("CPU Usage", format!("{:.1}%", st.cpu_pct), format!("{} vCPU", st.summary.cores), accent.primary),
                (
                    "Memory",
                    format!("{:.1}%", st.mem.used_pct()),
                    format!("{} / {}", fmt_bytes(st.mem.used_kb() * 1024), fmt_bytes(st.mem.total_kb * 1024)),
                    0x10B981,
                ),
                (
                    "Network",
                    format!("↓ {}/s", fmt_bytes(st.net_rx_bps as u64)),
                    format!("↑ {}/s", fmt_bytes(st.net_tx_bps as u64)),
                    0x06B6D4,
                ),
                (
                    "Disk I/O",
                    format!("R {}/s", fmt_bytes(st.disk_read_bps as u64)),
                    format!("W {}/s", fmt_bytes(st.disk_write_bps as u64)),
                    0xF59E0B,
                ),
            ];
            for (i, (title, val, sub, col)) in cards.iter().enumerate() {
                let cx = pad + (i as i32) * (card_w + pad);
                sc.fill_vgradient_rounded_rect(cx, cy, card_w, 84, 12, th::SURFACE_ELEVATED, th::BG_HEADER, 255);
                sc.stroke_rounded_rect(cx, cy, card_w, 84, 12, th::BORDER_SUBTLE, 255);
                sc.fill_circle(cx + 16, cy + 20, 4.0, *col, 255);
                sc.draw_text(fonts, title, cx + 26, cy + 24, 11.5, th::TEXT_SECONDARY);
                sc.draw_text_bold(fonts, val, cx + 14, cy + 52, 18.0, th::TEXT_PRIMARY);
                let s_sub = sc.truncate_text(fonts, sub, 10.5, card_w - 28);
                sc.draw_text(fonts, &s_sub, cx + 14, cy + 72, 10.5, th::TEXT_MUTED);
            }

            let half_w = (win_w - pad * 3) / 2;
            let chart_y = cy + 98;
            let chart_h = ((win_h - chart_y - STATUS_H - 120) / 1).clamp(130, 210);

            // CPU History Card
            sc.fill_vgradient_rounded_rect(pad, chart_y, half_w, chart_h, 12, th::SURFACE_ELEVATED, th::BG_HEADER, 255);
            sc.stroke_rounded_rect(pad, chart_y, half_w, chart_h, 12, th::BORDER_SUBTLE, 255);
            sc.draw_text_bold(fonts, "CPU Usage History (60s)", pad + 14, chart_y + 24, 13.0, th::TEXT_PRIMARY);
            let cpu_s: Vec<f32> = st.cpu_hist.iter().copied().collect();
            sc.fill_sparkline(pad + 14, chart_y + 38, half_w - 28, chart_h - 52, &cpu_s, 100.0, accent.border, accent.primary);

            // Memory History Card
            let mx = pad * 2 + half_w;
            sc.fill_vgradient_rounded_rect(mx, chart_y, half_w, chart_h, 12, th::SURFACE_ELEVATED, th::BG_HEADER, 255);
            sc.stroke_rounded_rect(mx, chart_y, half_w, chart_h, 12, th::BORDER_SUBTLE, 255);
            sc.draw_text_bold(fonts, "Memory Usage History (60s)", mx + 14, chart_y + 24, 13.0, th::TEXT_PRIMARY);
            let mem_s: Vec<f32> = st.mem_hist.iter().copied().collect();
            sc.fill_sparkline(mx + 14, chart_y + 38, half_w - 28, chart_h - 52, &mem_s, 100.0, 0x34D399, 0x10B981);

            // Per-Core + Swap Card
            let bot_y = chart_y + chart_h + 14;
            let bot_h = (win_h - bot_y - STATUS_H - 12).max(90);
            sc.fill_vgradient_rounded_rect(pad, bot_y, win_w - pad * 2, bot_h, 12, th::SURFACE_ELEVATED, th::BG_HEADER, 255);
            sc.stroke_rounded_rect(pad, bot_y, win_w - pad * 2, bot_h, 12, th::BORDER_SUBTLE, 255);
            sc.draw_text_bold(fonts, "Per-Core Utilization & Swap", pad + 14, bot_y + 24, 13.0, th::TEXT_PRIMARY);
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
            let sw = sc.measure_text(fonts, &swap_lbl, 11.0);
            sc.draw_text(fonts, &swap_lbl, win_w - pad - 14 - sw, bot_y + 24, 11.0, th::TEXT_SECONDARY);

            let cols = st.core_pcts.len().clamp(1, 4);
            let bar_w = ((win_w - pad * 2 - 28 - (cols as i32 - 1) * 14) / cols as i32).max(60);
            for (i, &pct) in st.core_pcts.iter().take(12).enumerate() {
                let c = (i % cols) as i32;
                let r = (i / cols) as i32;
                let bx = pad + 14 + c * (bar_w + 14);
                let by = bot_y + 38 + r * 26;
                if by + 20 > bot_y + bot_h {
                    break;
                }
                sc.draw_text(fonts, &format!("Core {}  {:.0}%", i, pct), bx, by + 11, 10.5, th::TEXT_SECONDARY);
                sc.fill_rounded_rect(bx + 76, by + 3, bar_w - 82, 8, 4, th::BG_BASE, 255);
                let fw = (((bar_w - 82) as f32) * (pct / 100.0).clamp(0.0, 1.0)).round() as i32;
                if fw > 0 {
                    let bcol = if pct > 80.0 { th::DANGER } else { accent.primary };
                    sc.fill_rounded_rect(bx + 76, by + 3, fw.max(4), 8, 4, bcol, 255);
                }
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
            sc.fill_rect(0, hy, win_w, 26, th::BG_HEADER, 255);
            sc.fill_rect(0, hy + 25, win_w, 1, th::BORDER_HAIRLINE, 255);
            sc.draw_text_bold(fonts, "PID", 16, hy + 17, 10.5, th::TEXT_SECONDARY);
            sc.draw_text_bold(fonts, "Process Name", 88, hy + 17, 10.5, th::TEXT_SECONDARY);
            sc.draw_text_bold(fonts, "User", win_w - 300, hy + 17, 10.5, th::TEXT_SECONDARY);
            sc.draw_text_bold(fonts, "State", win_w - 220, hy + 17, 10.5, th::TEXT_SECONDARY);
            sc.draw_text_bold(fonts, "CPU %", win_w - 156, hy + 17, 10.5, th::TEXT_SECONDARY);
            sc.draw_text_bold(fonts, "RAM", win_w - 86, hy + 17, 10.5, th::TEXT_SECONDARY);

            let list_y = hy + 26;
            let vis = MonitorApp::visible_proc_rows(win_h);
            for r in 0..vis {
                let Some(p) = app.sorted_procs.get(app.scroll + r) else { break };
                let ry = list_y + (r as i32) * ROW_H;
                let sel = app.selected_pid == Some(p.pid);
                let hov = app.hover == HoverZone::ProcRow(app.scroll + r);
                if sel {
                    sc.fill_rounded_rect(8, ry + 2, win_w - 24, ROW_H - 4, 6, accent.soft_bg, 255);
                } else if hov {
                    sc.fill_rounded_rect(8, ry + 2, win_w - 24, ROW_H - 4, 6, th::SURFACE_ELEVATED, 255);
                }
                sc.draw_text(fonts, &p.pid.to_string(), 16, ry + 18, 11.0, th::TEXT_MUTED);
                let pname = sc.truncate_text_w(fonts, &p.name, 11.5, (win_w - 396).max(80), sel);
                sc.draw_text_w(fonts, &pname, 88, ry + 18, 11.5, th::TEXT_PRIMARY, sel);
                let usr = sc.truncate_text(fonts, &p.user, 10.5, 72);
                sc.draw_text(fonts, &usr, win_w - 300, ry + 18, 10.5, th::TEXT_SECONDARY);
                sc.draw_text(fonts, &p.state.to_string(), win_w - 210, ry + 18, 10.5, th::TEXT_MUTED);
                let c_col = if p.cpu_pct > 50.0 { th::DANGER_SOFT } else { accent.soft_fg };
                sc.draw_text_bold(fonts, &format!("{:.1}%", p.cpu_pct), win_w - 156, ry + 18, 10.5, c_col);
                sc.draw_text(fonts, &fmt_bytes(p.rss_kb * 1024), win_w - 86, ry + 18, 10.5, th::TEXT_SECONDARY);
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
                sc.fill_vgradient_rounded_rect(16, y, win_w - 32, 58, 10, th::SURFACE_ELEVATED, th::BG_HEADER, 255);
                sc.stroke_rounded_rect(16, y, win_w - 32, 58, 10, th::BORDER_SUBTLE, 255);
                sc.draw_text_bold(fonts, &m.mount, 30, y + 22, 13.0, th::TEXT_PRIMARY);
                let meta = format!("{}  ·  {}", m.device, m.fstype);
                sc.draw_text(fonts, &meta, 30, y + 40, 10.5, th::TEXT_MUTED);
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
                sc.draw_text(fonts, &right_lbl, win_w - 30 - rw, y + 22, 11.0, th::TEXT_SECONDARY);
                let bw = (win_w - 340).max(120);
                let bx = win_w - 30 - bw;
                sc.fill_rounded_rect(bx, y + 34, bw, 8, 4, th::BG_BASE, 255);
                let fw = ((bw as f32) * frac).round() as i32;
                let bar_col = if frac > 0.9 { th::DANGER } else { accent.primary };
                if fw > 0 {
                    sc.fill_rounded_rect(bx, y + 34, fw.max(6), 8, 4, bar_col, 255);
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
            sc.fill_rounded_rect(18, list_y, win_w - 36, lh_tot, 12, th::SURFACE, 255);
            sc.stroke_rounded_rect(18, list_y, win_w - 36, lh_tot, 12, th::BORDER_SUBTLE, 255);
            for (i, (k, v)) in rows.iter().enumerate() {
                let ry = list_y + (i as i32) * rh;
                if i > 0 {
                    sc.fill_rect(32, ry, win_w - 64, 1, th::BORDER_HAIRLINE, 255);
                }
                sc.draw_text(fonts, k, 34, ry + 27, 12.5, th::TEXT_SECONDARY);
                let tv = sc.truncate_text_bold(fonts, v, 12.5, win_w - 230);
                let vw = sc.measure_text_bold(fonts, &tv, 12.5);
                sc.draw_text_bold(fonts, &tv, win_w - vw - 34, ry + 27, 12.5, th::TEXT_PRIMARY);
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
        sc.fill_rect(0, 0, win_w, win_h, 0x040609, 175);
        let (bw, bh) = (390, 156);
        let (bx, by) = ((win_w - bw) / 2, (win_h - bh) / 2);
        sc.fill_vgradient_rounded_rect(bx, by, bw, bh, 12, th::SURFACE_ELEVATED, th::BG_BASE, 255);
        sc.stroke_rounded_rect(bx, by, bw, bh, 12, th::BORDER_STRONG, 255);
        let title = if sig == libc::SIGKILL { "Force Kill Process" } else { "End Process" };
        sc.draw_text_bold(fonts, title, bx + 18, by + 32, 14.5, th::TEXT_PRIMARY);
        sc.draw_text(
            fonts,
            &format!("Send {} to \"{}\" (PID {})?", if sig == libc::SIGKILL { "SIGKILL" } else { "SIGTERM" }, name, pid),
            bx + 18,
            by + 68,
            12.0,
            th::TEXT_SECONDARY,
        );
        let y0 = by + bh - 46;
        draw_btn(&mut sc, fonts, bx + bw - 184, y0, 78, 30, "Cancel", app.hover == HoverZone::ModalCancel, false, accent);
        draw_danger_btn(&mut sc, fonts, bx + bw - 96, y0, 80, 30, "Confirm", app.hover == HoverZone::ModalOk);
    } else if let Some(ref p) = app.details_proc {
        sc.fill_rect(0, 0, win_w, win_h, 0x040609, 175);
        let (bw, bh) = (390, 230);
        let (bx, by) = ((win_w - bw) / 2, (win_h - bh) / 2);
        sc.fill_vgradient_rounded_rect(bx, by, bw, bh, 12, th::SURFACE_ELEVATED, th::BG_BASE, 255);
        sc.stroke_rounded_rect(bx, by, bw, bh, 12, th::BORDER_STRONG, 255);
        sc.draw_text_bold(fonts, "Process Details", bx + 18, by + 30, 14.5, th::TEXT_PRIMARY);
        let rows = [
            ("Name / PID", format!("{} (PID {}, PPID {})", p.name, p.pid, p.ppid)),
            ("User / Threads", format!("{}  ·  {} threads", p.user, p.threads)),
            ("CPU / Memory", format!("{:.1}%  ·  {}", p.cpu_pct, fmt_bytes(p.rss_kb * 1024))),
            ("Command", p.cmdline.clone()),
        ];
        for (i, (k, v)) in rows.iter().enumerate() {
            let ry = by + 58 + (i as i32) * 28;
            sc.draw_text(fonts, k, bx + 18, ry, 11.0, th::TEXT_SECONDARY);
            let tv = sc.truncate_text(fonts, v, 11.0, bw - 135);
            sc.draw_text_bold(fonts, &tv, bx + 115, ry, 11.0, th::TEXT_PRIMARY);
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
                        if app.tab == MonTab::Processes {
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
