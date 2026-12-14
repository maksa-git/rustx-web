use crate::{
    charts::{self, History},
    icons::{self, Glyph, Icon},
    scroll_index,
    sysstat::{Device, Kind, SysMonitorState},
    ui_other::{capacity, mount_card},
};
use rustx_common::icons::Symbol;
use rustx_common::{
    app::{fmt_bytes, fmt_duration},
    gfx::{FontCache, ScaledCanvas},
    theme::AccentPalette,
    ui::{draw_tonal_segment, draw_vscrollbar, Rect},
};

#[derive(Default, PartialEq, Eq, Clone)]
enum Resource {
    #[default]
    Cpu,
    Memory,
    Device(Kind, String),
}

impl Resource {
    fn icon(&self) -> Icon {
        match self {
            Self::Cpu => Icon::Cpu,
            Self::Memory => Icon::Memory,
            Self::Device(Kind::Disk, _) => Icon::Disk,
            Self::Device(Kind::Network, _) => Icon::Network,
            Self::Device(Kind::Gpu, _) => Icon::Gpu,
        }
    }
}

#[derive(Default)]
pub struct Performance {
    selected: Resource,
    rail_scroll: usize,
    detail_scroll: usize,
    core_scroll: usize,
    logical: bool,
}

struct Card<'a> {
    key: Resource,
    title: String,
    subtitle: String,
    readout: String,
    history: &'a History,
    labels: &'static [&'static str],
    device: Option<&'a Device>,
}

fn cards(st: &SysMonitorState) -> Vec<Card<'_>> {
    let mut cards = Vec::new();
    if !st.cpu_hist.is_empty() || !st.cores.is_empty() {
        let mut readings = Vec::new();
        if !st.cpu_hist.is_empty() {
            readings.push(format!("{:.0}%", st.cpu_pct));
        }
        if !st.cores.is_empty() {
            readings.push(format!("{} vCPU", st.cores.len()));
        }
        if let Some(ghz) = st.cpu_ghz {
            readings.push(format!("{ghz:.2} GHz"));
        }
        cards.push(Card {
            key: Resource::Cpu,
            title: "CPU".into(),
            subtitle: st.summary.cpu_model.clone(),
            readout: readings.join(" · "),
            history: &st.cpu_hist,
            labels: &["Utilization"],
            device: None,
        });
    }
    if !st.mem_hist.is_empty() {
        cards.push(Card {
            key: Resource::Memory,
            title: "Memory".into(),
            subtitle: fmt_bytes(st.mem.total_kb * 1024),
            readout: format!(
                "{}/{} ({:.0}%)",
                fmt_bytes(st.mem.used_kb() * 1024),
                fmt_bytes(st.mem.total_kb * 1024),
                st.mem.used_pct()
            ),
            history: &st.mem_hist,
            labels: &["Memory"],
            device: None,
        });
    }
    for dev in &st.devices {
        let (title, labels, prefixes): (&str, &'static [&str], _) = match dev.kind {
            Kind::Disk => ("Disk", &["Read", "Write"], ["R", "W"]),
            Kind::Network => ("Network", &["Receive", "Send"], ["↓", "↑"]),
            Kind::Gpu => ("GPU", &["Utilization"], ["", ""]),
        };
        let readout = dev.history.back().map_or_else(String::new, |(_, values)| {
            if dev.kind == Kind::Gpu {
                return format!("{:.0}%", values[0]);
            }
            format!(
                "{} {} · {} {}",
                prefixes[0],
                charts::value(values[0], false),
                prefixes[1],
                charts::value(values[1], false)
            )
        });
        cards.push(Card {
            key: Resource::Device(dev.kind, dev.name.clone()),
            title: if dev.name == "Disk I/O" {
                dev.name.clone()
            } else {
                format!("{title} · {}", dev.name)
            },
            subtitle: dev.name.clone(),
            readout,
            history: &dev.history,
            labels,
            device: Some(dev),
        });
    }
    cards
}

fn panes(body: Rect) -> (Rect, Rect) {
    let rail_width = (body.width / 3).clamp(92, 210);
    (
        Rect::new(body.x, body.y, rail_width, body.height),
        Rect::new(
            body.x + rail_width + 12,
            body.y + 8,
            body.width - rail_width - 24,
            body.height - 16,
        ),
    )
}

fn rail_rows(rail: Rect) -> usize {
    ((rail.height - 12) / 70).max(0) as usize
}

fn rail_card(rail: Rect, index: usize) -> Rect {
    Rect::new(
        rail.x + 7,
        rail.y + 6 + index as i32 * 70,
        rail.width - 19,
        64,
    )
}

fn toggles(detail: Rect) -> [Rect; 2] {
    [
        Rect::new(detail.x, detail.y + 39, 84, 26),
        Rect::new(
            detail.x + 86,
            detail.y + 39,
            (detail.width - 86).clamp(0, 140),
            26,
        ),
    ]
}

fn chart_rect(detail: Rect, cpu: bool) -> Rect {
    let y = detail.y + if cpu { 82 } else { 54 };
    Rect::new(
        detail.x,
        y,
        detail.width,
        ((detail.height - (y - detail.y) - 72) / 2).clamp(30, 250),
    )
}

fn core_grid(detail: Rect, count: usize) -> (usize, usize, Rect) {
    let cols = (detail.width / 118).clamp(1, 6) as usize;
    let height = (detail.height - 74).max(0);
    let grid = Rect::new(
        detail.x,
        detail.y + 70,
        detail.width - 9,
        (height / 2).max(54).min(height),
    );
    (cols.min(count.max(1)), (grid.height / 54) as usize, grid)
}

#[test]
fn logical_processors_fit_in_short_windows() {
    let (_, detail) = panes(Rect::new(52, 44, 418, 232));
    let (cols, rows, grid) = core_grid(detail, 48);
    assert!(cols >= 1 && rows >= 1);
    assert!(grid.y + rows as i32 * 54 <= detail.y + detail.height);
}

fn fields(st: &SysMonitorState, card: &Card<'_>) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    let bytes = |kb: u64| fmt_bytes(kb.saturating_mul(1024));
    match &card.key {
        Resource::Cpu => {
            if !st.cpu_hist.is_empty() {
                rows.push(("Utilization", format!("{:.1}%", st.cpu_pct)));
            }
            rows.push(("Processes", st.procs.len().to_string()));
            if st.procs.iter().any(|p| p.threads > 0) {
                rows.push((
                    "Threads",
                    st.procs
                        .iter()
                        .map(|p| u64::from(p.threads))
                        .sum::<u64>()
                        .to_string(),
                ));
            }
            if !st.summary.load_avg.is_empty() {
                rows.push(("Load average (1m / 5m / 15m)", st.summary.load_avg.clone()));
            }
            if let Some(secs) = st.summary.uptime_secs {
                rows.push(("Uptime", fmt_duration(secs)));
            }
            for (label, rate) in ["Context switches/s", "Interrupts/s"]
                .into_iter()
                .zip(st.event_rates)
            {
                if let Some(rate) = rate {
                    rows.push((label, format!("{rate:.0}")));
                }
            }
            if !st.cores.is_empty() {
                rows.push(("vCPUs", st.cores.len().to_string()));
            }
            rows.extend(
                st.cpu_ghz
                    .map(|v| ("Current frequency", format!("{v:.2} GHz"))),
            );
            rows.extend(st.temp_c.map(|v| ("Temperature", format!("{v:.1} °C"))));
            rows.extend(st.summary.cache.clone().map(|v| ("Cache size", v)));
            rows.extend(st.summary.environment.clone().map(|v| ("Environment", v)));
        }
        Resource::Memory => {
            let mem = &st.mem;
            rows.extend([
                ("In use", bytes(mem.used_kb())),
                ("Available", bytes(mem.avail_kb)),
            ]);
            if mem.has_cache {
                rows.push(("Cached", bytes(mem.cached_kb)));
            }
            if mem.has_buffers {
                rows.push(("Buffers", bytes(mem.buffers_kb)));
            }
            rows.extend(mem.shared_kb.map(|v| ("Shared", bytes(v))));
            rows.extend(mem.slab_kb.map(|v| ("Slab", bytes(v))));
            if mem.swap_total_kb > 0 && mem.has_swap_free {
                rows.push((
                    "Swap used / total",
                    format!(
                        "{} / {}",
                        bytes(mem.swap_used_kb()),
                        bytes(mem.swap_total_kb)
                    ),
                ));
            }
            rows.extend(
                st.memory_limit
                    .map(|v| ("Container memory limit", fmt_bytes(v))),
            );
        }
        Resource::Device(kind, _) => {
            if let Some(dev) = card.device {
                if *kind == Kind::Gpu {
                    rows.push(("Utilization", card.readout.clone()));
                } else {
                    let names = if *kind == Kind::Disk {
                        ["Read speed", "Write speed", "Total read", "Total written"]
                    } else {
                        ["Receive rate", "Send rate", "Total received", "Total sent"]
                    };
                    if let Some((_, rate)) = dev.history.back() {
                        rows.extend([
                            (names[0], charts::value(rate[0], false)),
                            (names[1], charts::value(rate[1], false)),
                        ]);
                    }
                    rows.extend([
                        (names[2], fmt_bytes(dev.totals[0])),
                        (names[3], fmt_bytes(dev.totals[1])),
                    ]);
                }
                rows.extend(dev.fields.iter().cloned());
            }
        }
    }
    rows
}

fn memory_sections(st: &SysMonitorState) -> (bool, bool) {
    (
        st.mem.free_kb.is_some() && st.mem.has_cache && st.mem.has_buffers,
        st.mem.swap_total_kb > 0 && st.mem.has_swap_free,
    )
}

fn details_top(st: &SysMonitorState, card: &Card<'_>, detail: Rect, logical: bool) -> i32 {
    if card.key == Resource::Cpu && logical {
        let (_, _, grid) = core_grid(detail, st.cores.len());
        return grid.y + grid.height + 4;
    }
    let chart = chart_rect(detail, card.key == Resource::Cpu);
    chart.y + chart.height + 25
}

fn stat_columns(detail: Rect) -> usize {
    (detail.width / 145).clamp(1, 3) as usize
}

// Use one scroll unit per grid row or mount card. Keep a full mount card visible when possible.
fn detail_layout(
    detail: Rect,
    top: i32,
    fields: usize,
    mounts: usize,
    (composition, swap): (bool, bool),
) -> (Vec<i32>, i32) {
    let mut heights = Vec::new();
    if composition {
        heights.push(56);
    }
    if swap {
        heights.push(38);
    }
    heights.extend(std::iter::repeat_n(
        42,
        fields.div_ceil(stat_columns(detail)),
    ));
    heights.extend(std::iter::repeat_n(66, mounts));
    (heights, (detail.y + detail.height - top).max(0))
}

fn visible_rows(heights: &[i32], start: usize, room: i32) -> usize {
    heights
        .iter()
        .skip(start)
        .scan(room, |left, &height| {
            *left -= height;
            (*left >= 0).then_some(())
        })
        .count()
}

fn last_start(heights: &[i32], room: i32) -> usize {
    let mut remaining = room;
    let mut start = heights.len();
    for &height in heights.iter().rev() {
        if height > remaining {
            break;
        }
        remaining -= height;
        start -= 1;
    }
    start.min(heights.len().saturating_sub(1))
}

impl Performance {
    pub fn has_control_at(&self, st: &SysMonitorState, body: Rect, (x, y): (i32, i32)) -> bool {
        let (rail, detail) = panes(body);
        let over_rail = rail.contains(x, y);
        if !over_rail && !toggles(detail).iter().any(|r| r.contains(x, y)) {
            return false;
        }
        let cards = cards(st);
        if over_rail {
            let visible = rail_rows(rail);
            let first = self.rail_scroll.min(cards.len().saturating_sub(visible));
            return (0..visible.min(cards.len() - first))
                .any(|i| rail_card(rail, i).contains(x, y));
        }
        cards
            .iter()
            .find(|card| card.key == self.selected)
            .or(cards.first())
            .is_some_and(|card| card.key == Resource::Cpu)
    }

    pub fn click(&mut self, st: &SysMonitorState, body: Rect, (x, y): (i32, i32), button: u8) {
        let cards = cards(st);
        let (rail, detail) = panes(body);
        let visible = rail_rows(rail);
        let first = self.rail_scroll.min(cards.len().saturating_sub(visible));
        let delta = if button == 4 { -1 } else { 1 };
        if rail.contains(x, y) {
            if matches!(button, 4 | 5) {
                self.rail_scroll = scroll_index(first, delta, cards.len(), visible);
            } else if button == 1 {
                for (i, card) in cards.iter().skip(first).take(visible).enumerate() {
                    if rail_card(rail, i).contains(x, y) {
                        self.selected = card.key.clone();
                        self.detail_scroll = 0;
                        break;
                    }
                }
            }
            return;
        }
        let Some(card) = cards
            .iter()
            .find(|c| c.key == self.selected)
            .or(cards.first())
        else {
            return;
        };
        if card.key == Resource::Cpu {
            if button == 1 {
                for (i, r) in toggles(detail).into_iter().enumerate() {
                    if r.contains(x, y) {
                        self.logical = i == 1;
                        self.detail_scroll = 0;
                    }
                }
            }
            if self.logical && matches!(button, 4 | 5) {
                let (cols, rows, grid) = core_grid(detail, st.cores.len());
                if grid.contains(x, y) {
                    self.core_scroll =
                        scroll_index(self.core_scroll, delta, st.cores.len().div_ceil(cols), rows);
                    return;
                }
            }
        }
        if matches!(button, 4 | 5) {
            let top = details_top(st, card, detail, self.logical);
            let (heights, room) = detail_layout(
                detail,
                top,
                fields(st, card).len(),
                card.device.map_or(0, |d| d.mounts.len()),
                if card.key == Resource::Memory {
                    memory_sections(st)
                } else {
                    (false, false)
                },
            );
            let max = last_start(&heights, room);
            self.detail_scroll = scroll_index(self.detail_scroll, delta, max + 1, 1);
        }
    }

    pub fn draw(
        &self,
        sc: &mut ScaledCanvas,
        fonts: &mut FontCache,
        st: &SysMonitorState,
        body: Rect,
        pointer: (i32, i32),
        a: AccentPalette,
    ) {
        let cards = cards(st);
        let Some(selected) = cards
            .iter()
            .find(|c| c.key == self.selected)
            .or(cards.first())
        else {
            return;
        };
        let (rail, detail) = panes(body);
        let visible = rail_rows(rail);
        let first = self.rail_scroll.min(cards.len().saturating_sub(visible));
        for (i, card) in cards.iter().skip(first).take(visible).enumerate() {
            let r = rail_card(rail, i);
            let active = card.key == selected.key;
            let hovered = r.contains(pointer.0, pointer.1);
            sc.fill_rounded_rect(
                r.x,
                r.y,
                r.width,
                r.height,
                15,
                if active {
                    a.soft_bg
                } else if hovered {
                    a.surface_elevated
                } else {
                    a.surface
                },
                255,
            );
            if active {
                sc.fill_rounded_rect(r.x + 3, r.y + 13, 3, r.height - 26, 1, a.primary, 255);
            }
            icons::badge(
                sc,
                Rect::new(r.x + 9, r.y + 6, 24, 24),
                card.key.icon(),
                active,
                if active {
                    a.surface_elevated
                } else {
                    a.bg_sidebar
                },
                if active { a.primary } else { a.text_secondary },
                14,
            );
            let spark = (r.width / 3).clamp(22, 58);
            let title =
                sc.truncate_text_bold(fonts, &card.title, 11.5, (r.width - spark - 47).max(0));
            sc.draw_text_bold(fonts, &title, r.x + 38, r.y + 23, 11.5, a.text_primary);
            let readout = sc.truncate_text(fonts, &card.readout, 10., (r.width - 21).max(0));
            sc.draw_text(fonts, &readout, r.x + 11, r.y + 53, 10., a.text_secondary);
            if !card.history.is_empty() {
                charts::draw(
                    sc,
                    fonts,
                    Rect::new(r.x + r.width - spark - 8, r.y + 8, spark, 26),
                    card.history,
                    card.labels,
                    None,
                    a,
                );
            }
        }
        draw_vscrollbar(
            sc,
            rail.x + rail.width - 9,
            rail.y + 6,
            rail.height - 12,
            cards.len() as i32,
            visible as i32,
            first as i32,
            a,
        );
        icons::badge(
            sc,
            Rect::new(detail.x, detail.y, 36, 36),
            selected.key.icon(),
            true,
            a.soft_bg,
            a.primary,
            20,
        );
        let title = sc.truncate_text_bold(
            fonts,
            &selected.title,
            23.,
            (detail.width * 2 / 3 - 44).max(0),
        );
        sc.draw_text_bold(
            fonts,
            &title,
            detail.x + 44,
            detail.y + 25,
            23.,
            a.text_primary,
        );
        let title_width = sc.measure_text_bold(fonts, &title, 23.);
        let subtitle = sc.truncate_text(
            fonts,
            &selected.subtitle,
            11.,
            (detail.width - title_width - 56).max(0),
        );
        let sw = sc.measure_text(fonts, &subtitle, 11.);
        sc.draw_text(
            fonts,
            &subtitle,
            detail.x + detail.width - sw,
            detail.y + 24,
            11.,
            a.text_secondary,
        );
        let cpu = selected.key == Resource::Cpu;
        if cpu {
            for (i, (r, label)) in toggles(detail)
                .into_iter()
                .zip(["Overall", "Logical Processors"])
                .enumerate()
            {
                let fg = draw_tonal_segment(
                    sc,
                    r,
                    if i == 0 { (13, 5) } else { (5, 13) },
                    r.contains(pointer.0, pointer.1),
                    self.logical == (i == 1),
                    a,
                );
                icons::label(
                    sc,
                    fonts,
                    r,
                    label,
                    if i == 0 {
                        Glyph::Custom(Icon::Activity)
                    } else {
                        Glyph::Shared(Symbol::Grid)
                    },
                    self.logical == (i == 1),
                    fg,
                );
            }
        }
        if cpu && self.logical {
            self.draw_cores(sc, fonts, st, detail, a);
        } else {
            let chart = chart_rect(detail, cpu);
            if !selected.history.is_empty()
                && chart.y + chart.height + 20 <= detail.y + detail.height
            {
                charts::draw(
                    sc,
                    fonts,
                    chart,
                    selected.history,
                    selected.labels,
                    Some(pointer),
                    a,
                );
            }
        }
        let fields = fields(st, selected);
        let mounts = selected.device.map_or(&[][..], |d| d.mounts.as_slice());
        let top = details_top(st, selected, detail, self.logical);
        let memory = if selected.key == Resource::Memory {
            memory_sections(st)
        } else {
            (false, false)
        };
        let (heights, room) = detail_layout(detail, top, fields.len(), mounts.len(), memory);
        let start = self.detail_scroll.min(last_start(&heights, room));
        let shown = visible_rows(&heights, start, room);
        let cols = stat_columns(detail);
        let width = (detail.width - 10) / cols as i32;
        let field_rows = fields.len().div_ceil(cols);
        let memory_rows = usize::from(memory.0) + usize::from(memory.1);
        let mut y = top;
        for (row, &height) in heights.iter().enumerate().skip(start).take(shown) {
            if row < memory_rows {
                draw_memory(
                    sc,
                    fonts,
                    st,
                    Rect::new(detail.x, y, detail.width - 10, height),
                    memory.0 && row == 0,
                    a,
                );
            } else if row < field_rows + memory_rows {
                for (i, (label, value)) in fields
                    .iter()
                    .skip((row - memory_rows) * cols)
                    .take(cols)
                    .enumerate()
                {
                    let x = detail.x + width * i as i32;
                    let label = sc.truncate_text(fonts, label, 10., (width - 14).max(0));
                    let value = sc.truncate_text_bold(fonts, value, 13., (width - 14).max(0));
                    sc.draw_text(fonts, &label, x, y + 13, 10., a.text_secondary);
                    sc.draw_text_bold(fonts, &value, x, y + 31, 13., a.text_primary);
                }
            } else {
                mount_card(
                    sc,
                    fonts,
                    &mounts[row - field_rows - memory_rows],
                    Rect::new(detail.x, y, detail.width - 12, 62),
                    a,
                );
            }
            y += height;
        }
        draw_vscrollbar(
            sc,
            detail.x + detail.width - 6,
            top,
            room,
            heights.len() as i32,
            shown as i32,
            start as i32,
            a,
        );
    }

    fn draw_cores(
        &self,
        sc: &mut ScaledCanvas,
        fonts: &mut FontCache,
        st: &SysMonitorState,
        detail: Rect,
        a: AccentPalette,
    ) {
        let (cols, rows, grid) = core_grid(detail, st.cores.len());
        let total = st.cores.len().div_ceil(cols);
        let first = self.core_scroll.min(total.saturating_sub(rows));
        let width = grid.width / cols as i32;
        for (i, core) in st
            .cores
            .iter()
            .skip(first * cols)
            .take(rows * cols)
            .enumerate()
        {
            let Some((_, values)) = core.history.back() else {
                continue;
            };
            let x = grid.x + (i % cols) as i32 * width;
            let y = grid.y + (i / cols) as i32 * 54;
            let color = if values[0] > 80. { a.danger } else { a.primary };
            sc.fill_rounded_rect(x, y, width - 6, 49, 13, a.surface_elevated, 255);
            if values[0] > 80. {
                sc.stroke_rounded_rect(x, y, width - 6, 49, 13, a.danger, 115);
            }
            sc.draw_text(
                fonts,
                &format!("CPU {}", core.id),
                x + 8,
                y + 15,
                10.,
                a.text_secondary,
            );
            let usage = format!("{:.0}%", values[0]);
            let tw = sc.measure_text(fonts, &usage, 10.);
            sc.draw_text(fonts, &usage, x + width - tw - 14, y + 15, 10., color);
            charts::draw(
                sc,
                fonts,
                Rect::new(x + 7, y + 21, width - 20, 21),
                &core.history,
                &["Utilization"],
                None,
                a,
            );
        }
        draw_vscrollbar(
            sc,
            grid.x + grid.width + 2,
            grid.y,
            grid.height,
            total as i32,
            rows as i32,
            first as i32,
            a,
        );
    }
}

fn draw_memory(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    st: &SysMonitorState,
    detail: Rect,
    composition: bool,
    a: AccentPalette,
) {
    let mem = &st.mem;
    let y = detail.y;
    if composition {
        let free = mem.free_kb.unwrap_or_default().min(mem.total_kb);
        let buffers = mem.buffers_kb.min(mem.total_kb - free);
        let cached = mem.cached_kb.min(mem.total_kb - free - buffers);
        // Account for every byte once; the kernel's Active counter also includes page cache.
        let active = mem.total_kb - free - buffers - cached;
        let parts = [
            ("In use", active, a.primary),
            ("Buffers", buffers, a.success),
            ("Cached", cached, a.tertiary),
            ("Free", free, a.border_strong),
        ];
        sc.draw_text(
            fonts,
            "Memory composition",
            detail.x,
            y + 10,
            11.,
            a.text_secondary,
        );
        let mut x = detail.x;
        let mut sum = 0;
        let mut lx = detail.x;
        for (label, size, color) in parts {
            sum += size;
            let end =
                detail.x + (sum as f64 / mem.total_kb as f64 * detail.width as f64).round() as i32;
            if end > x {
                sc.fill_rect(x, y + 16, end - x, 11, color, 255);
            }
            x = end;
            sc.fill_circle(lx + 3, y + 39, 3., color, 255);
            sc.draw_text(fonts, label, lx + 10, y + 43, 10., a.text_secondary);
            lx += sc.measure_text(fonts, label, 10.) + 19;
        }
    } else {
        sc.draw_text(fonts, "Swap", detail.x, y + 11, 11., a.text_secondary);
        capacity(
            sc,
            Rect::new(detail.x, y + 17, detail.width, 9),
            mem.swap_used_kb() as f32 / mem.swap_total_kb as f32,
            a,
        );
    }
}
