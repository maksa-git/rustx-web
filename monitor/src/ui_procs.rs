use crate::{
    scroll_index,
    sysstat::{send_signal, ProcEntry, ProcSort, SysMonitorState},
};
use rustx_common::icons::{
    draw_icon_badge, draw_icon_btn, draw_icon_input, draw_icon_label, draw_symbol_state, Symbol,
};
use rustx_common::{
    app::*,
    gfx::{FontCache, ScaledCanvas},
    motion::{SpringPool, SNAPPY},
    theme::adwaita,
    theme::AccentPalette,
    ui::{
        draw_btn, draw_danger_btn, draw_modal_surface, draw_primary_btn,
        draw_vscrollbar, ContextMenu, Rect,
    },
};

use std::{
    collections::{HashMap, HashSet},
    fs,
    sync::mpsc,
    time::{Duration, Instant},
};

pub const SP_PROC_VIEW: u64 = 20;
pub const SP_DIALOG: u64 = 21;

const ROW: i32 = 28;
const SORTS: [ProcSort; 6] = [
    ProcSort::Pid,
    ProcSort::Name,
    ProcSort::User,
    ProcSort::State,
    ProcSort::Cpu,
    ProcSort::Mem,
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Identity(i32, u64);

impl From<&ProcEntry> for Identity {
    fn from(p: &ProcEntry) -> Self {
        Self(p.pid, p.start)
    }
}

struct Row {
    index: usize,
    depth: usize,
    branch: bool,
}

fn tree(list: &[ProcEntry], collapsed: &HashSet<Identity>) -> Vec<Row> {
    let indices: HashMap<_, _> = list.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
    let mut children = vec![Vec::new(); list.len()];
    let mut roots = Vec::new();
    for (i, p) in list.iter().enumerate() {
        if let Some(&parent) = indices
            .get(&p.ppid)
            .filter(|&&j| j != i && list[j].start <= p.start)
        {
            children[parent].push(i);
        } else {
            roots.push(i);
        }
    }
    let mut result = Vec::new();
    let mut visited = HashSet::new();
    // The final pass handles races in /proc snapshots that leave a cycle without a root.
    for root in roots.into_iter().chain(0..list.len()) {
        if visited.contains(&root) {
            continue;
        }
        let mut stack = vec![(root, 0, false)];
        while let Some((index, depth, hidden)) = stack.pop() {
            if !visited.insert(index) {
                continue;
            }
            if !hidden {
                result.push(Row {
                    index,
                    depth,
                    branch: !children[index].is_empty(),
                });
            }
            let hide_children = hidden || collapsed.contains(&Identity::from(&list[index]));
            stack.extend(
                children[index]
                    .iter()
                    .rev()
                    .map(|&child| (child, depth + 1, hide_children)),
            );
        }
    }
    result
}

struct Layout {
    search: Rect,
    view: [Rect; 2],
    actions: [Rect; 2],
    columns: [Rect; 6],
    list: Rect,
}

impl Layout {
    fn new(body: Rect) -> Self {
        let right = body.x + body.width - 8;
        let compact = body.width < 625;
        let y = body.y + 8;
        let search_right = if compact { right } else { right - 360 };
        let action_y = y + if compact { 33 } else { 0 };
        let view_x = if compact { body.x + 8 } else { right - 352 };
        let header_y = action_y + 34;
        let x = body.x + 8;
        let table_width = (right - 6 - x).max(0);
        let edges = [0, 13, 46, 61, 71, 85, 100].map(|fraction| x + table_width * fraction / 100);
        let columns =
            std::array::from_fn(|i| Rect::new(edges[i], header_y, edges[i + 1] - edges[i], 27));
        Self {
            search: Rect::new(x, y, (search_right - x).max(0), 28),
            view: [
                Rect::new(view_x, action_y, 62, 28),
                Rect::new(view_x + 64, action_y, 62, 28),
            ],
            actions: [
                Rect::new(right - 216, action_y, 106, 28),
                Rect::new(right - 104, action_y, 104, 28),
            ],
            columns,
            list: Rect::new(
                x,
                header_y + 27,
                table_width,
                (body.y + body.height - header_y - 27).max(0),
            ),
        }
    }

    fn column_at(&self, (x, y): (i32, i32)) -> Option<usize> {
        self.columns.iter().position(|r| r.contains(x, y))
    }

    fn visible(&self) -> usize {
        (self.list.height.max(0) / ROW) as usize
    }
}

struct Details {
    fields: Vec<(&'static str, String)>,
    command: std::sync::Arc<str>,
    scroll: usize,
}

pub struct Processes {
    filter: String,
    focused: bool,
    tree: bool,
    collapsed: HashSet<Identity>,
    sort: ProcSort,
    ascending: bool,
    list: Vec<ProcEntry>,
    rows: Vec<Row>,
    selected: Option<Identity>,
    last_click: Option<(Identity, Instant)>,
    scroll: usize,
    pointer: (i32, i32),
    menu: Option<ContextMenu>,
    confirm: Option<(ProcEntry, i32)>,
    details: Option<Details>,
    pending_details: Option<(Identity, mpsc::Receiver<Option<Vec<(&'static str, String)>>>)>,
    pub status: Option<String>,
}

impl Default for Processes {
    fn default() -> Self {
        Self {
            filter: String::new(),
            focused: false,
            tree: false,
            collapsed: HashSet::new(),
            sort: ProcSort::Cpu,
            ascending: false,
            list: Vec::new(),
            rows: Vec::new(),
            selected: None,
            last_click: None,
            scroll: 0,
            pointer: (-1, -1),
            menu: None,
            confirm: None,
            details: None,
            pending_details: None,
            status: None,
        }
    }
}

fn modal(size: (i32, i32), details: bool) -> Rect {
    let (w, h) = if details { (480, 320) } else { (390, 156) };
    Rect::centered(size, (w.min((size.0 - 16).max(0)), h.min((size.1 - 16).max(0))))
}

fn modal_buttons(r: Rect) -> [Rect; 2] {
    [
        Rect::new(r.x + r.width - 184, r.y + r.height - 45, 78, 30),
        Rect::new(r.x + r.width - 96, r.y + r.height - 45, 80, 30),
    ]
}

impl Processes {
    pub fn overlay_open(&self) -> bool {
        self.menu.is_some() || self.confirm.is_some() || self.details.is_some()
    }

    pub fn rebuild(&mut self, st: &SysMonitorState) {
        let query = self.filter.trim().to_lowercase();
        self.list = st
            .procs
            .iter()
            .filter(|p| {
                query.is_empty()
                    || p.name.to_lowercase().contains(&query)
                    || p.cmdline.to_lowercase().contains(&query)
                    || p.user.to_lowercase().contains(&query)
                    || p.pid.to_string().contains(&query)
            })
            .cloned()
            .collect();
        self.list.sort_by(|a, b| {
            let order = match self.sort {
                ProcSort::Pid => a.pid.cmp(&b.pid),
                ProcSort::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                ProcSort::User => a.user.to_lowercase().cmp(&b.user.to_lowercase()),
                ProcSort::State => a.state.cmp(&b.state),
                ProcSort::Cpu => a.cpu_pct.total_cmp(&b.cpu_pct),
                ProcSort::Mem => a.rss_kb.cmp(&b.rss_kb),
            };
            (if self.ascending {
                order
            } else {
                order.reverse()
            })
            .then_with(|| a.pid.cmp(&b.pid))
        });
        if !self.collapsed.is_empty() {
            let live: HashSet<_> = st.procs.iter().map(Identity::from).collect();
            self.collapsed.retain(|id| live.contains(id));
        }
        self.rows = if self.tree {
            tree(&self.list, &self.collapsed)
        } else {
            (0..self.list.len())
                .map(|index| Row {
                    index,
                    depth: 0,
                    branch: false,
                })
                .collect()
        };
        if self.selected_index().is_none() {
            self.selected = None;
            self.menu = None;
        }
    }

    fn selected_index(&self) -> Option<usize> {
        let id = self.selected?;
        self.rows
            .iter()
            .position(|r| Identity::from(&self.list[r.index]) == id)
    }

    fn selected(&self) -> Option<&ProcEntry> {
        self.selected_index()
            .map(|i| &self.list[self.rows[i].index])
    }

    fn first(&self, layout: &Layout) -> usize {
        self.scroll
            .min(self.rows.len().saturating_sub(layout.visible()))
    }

    fn row_at(&self, layout: &Layout, (x, y): (i32, i32)) -> Option<&Row> {
        if !layout.list.contains(x, y) {
            return None;
        }
        let offset = ((y - layout.list.y) / ROW) as usize;
        if offset >= layout.visible() {
            return None;
        }
        self.rows.get(self.first(layout) + offset)
    }

    pub fn cursor_at(&self, body: Rect, size: (i32, i32), pointer: (i32, i32)) -> AppCursor {
        let (x, y) = pointer;
        let clickable = if self.confirm.is_some() || self.details.is_some() {
            let [cancel, ok] = modal_buttons(modal(size, self.details.is_some()));
            ok.contains(x, y) || (self.confirm.is_some() && cancel.contains(x, y))
        } else if let Some(menu) = &self.menu {
            menu.hit(x, y).is_some()
        } else {
            let layout = Layout::new(body);
            if layout.search.contains(x, y) {
                return AppCursor::Text;
            }
            layout.view.iter().any(|r| r.contains(x, y))
                || layout.column_at(pointer).is_some()
                || self.row_at(&layout, pointer).is_some()
                || (layout.actions.iter().any(|r| r.contains(x, y))
                    && self.selected().is_some_and(ProcEntry::can_signal))
        };
        if clickable {
            AppCursor::Pointer
        } else {
            AppCursor::Default
        }
    }

    pub fn motion(&mut self, pointer: (i32, i32)) {
        self.pointer = pointer;
        if let Some(menu) = &mut self.menu {
            menu.set_hover(pointer.0, pointer.1);
        }
    }

    fn signal(&mut self, p: &ProcEntry, signal: i32) {
        self.status = Some(match send_signal(p, signal) {
            Ok(()) => format!("Signaled {} (PID {})", p.name, p.pid),
            Err(error) => error,
        });
    }

    fn poll_details(&mut self) {
        let Some((id, rx)) = self.pending_details.as_ref() else {
            return;
        };
        let pid = id.0;
        match rx.try_recv() {
            Ok(Some(extra)) => {
                if let Some(details) = &mut self.details {
                    details.fields.extend(extra);
                }
                self.pending_details = None;
            }
            Ok(None) => {
                self.details = None;
                self.pending_details = None;
                self.status = Some(format!("PID {pid} has exited or changed"));
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending_details = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    fn action(&mut self, st: &SysMonitorState, action: usize, springs: &mut SpringPool) {
        let Some(p) = self.selected().cloned() else {
            return;
        };
        match action {
            1 | 2 if p.can_signal() => {
                self.confirm = Some((
                    p,
                    if action == 1 {
                        libc::SIGTERM
                    } else {
                        libc::SIGKILL
                    },
                ));
                springs.snap(SP_DIALOG, 8.0);
                springs.set_target(SP_DIALOG, 0.0, SNAPPY);
            }
            3 => {
                let details = process_details(st, &p);
                let id = Identity(p.pid, p.start);
                let (tx, rx) = mpsc::channel();
                let _ = std::thread::Builder::new()
                    .name("proc-details".into())
                    .spawn(move || {
                        let data = p.is_current().then(|| read_proc_io_and_fds(p.pid));
                        let _ = tx.send(data);
                    });
                self.details = Some(details);
                self.pending_details = Some((id, rx));
                springs.snap(SP_DIALOG, 8.0);
                springs.set_target(SP_DIALOG, 0.0, SNAPPY);
            }
            4 if p.can_signal() => self.signal(
                &p,
                if matches!(p.state, 'T' | 't') {
                    libc::SIGCONT
                } else {
                    libc::SIGSTOP
                },
            ),
            _ => {}
        }
    }

    fn branch_x(column: Rect, depth: usize) -> i32 {
        column.x + 5 + (depth as i32 * 12).min((column.width - 32).max(0))
    }

    pub fn click(
        &mut self,
        st: &SysMonitorState,
        body: Rect,
        size: (i32, i32),
        pointer: (i32, i32),
        button: u8,
        springs: &mut SpringPool,
    ) {
        let (x, y) = pointer;
        self.motion(pointer);
        if self.confirm.is_some() || self.details.is_some() {
            let r = modal(size, self.details.is_some());
            let buttons = modal_buttons(r);
            if button == 1 && buttons[1].contains(x, y) {
                if let Some((p, sig)) = self.confirm.take() {
                    self.signal(&p, sig);
                }
                self.details = None;
                self.pending_details = None;
            } else if button == 1 && buttons[0].contains(x, y) {
                self.confirm = None;
            } else if let Some(details) = &mut self.details {
                if button == 4 {
                    details.scroll = details.scroll.saturating_sub(3);
                }
                if button == 5 {
                    details.scroll = details.scroll.saturating_add(3);
                }
            }
            return;
        }
        if let Some(menu) = self.menu.take() {
            if let Some(action) = menu.hit(x, y).filter(|_| button == 1) {
                self.action(st, action, springs);
            }
            return;
        }
        self.status = None;
        let layout = Layout::new(body);
        if matches!(button, 4 | 5) {
            self.scroll = scroll_index(
                self.scroll,
                if button == 4 { -3 } else { 3 },
                self.rows.len(),
                layout.visible(),
            );
            return;
        }
        if button == 1 {
            self.focused = layout.search.contains(x, y);
            if let Some(i) = layout.view.iter().position(|r| r.contains(x, y)) {
                self.tree = i == 1;
                self.scroll = 0;
                springs.set_target(SP_PROC_VIEW, if self.tree { 1.0 } else { 0.0 }, SNAPPY);
                self.rebuild(st);
            } else if let Some(i) = layout.actions.iter().position(|r| r.contains(x, y)) {
                self.action(st, i + 1, springs);
            } else if let Some(i) = layout.column_at(pointer) {
                let sort = SORTS[i];
                self.ascending = if self.sort == sort {
                    !self.ascending
                } else {
                    i < 4
                };
                self.sort = sort;
                self.scroll = 0;
                self.rebuild(st);
            }
        }
        if !matches!(button, 1 | 3) {
            return;
        }
        let Some(row) = self.row_at(&layout, pointer) else {
            return;
        };
        let (branch, depth) = (row.branch, row.depth);
        let p = &self.list[row.index];
        let id = Identity::from(p);
        self.selected = Some(id);
        if button == 3 {
            let paused = matches!(p.state, 'T' | 't');
            self.menu = Some(ContextMenu::open(
                vec![
                    ("End Process (SIGTERM)".into(), 1, p.can_signal()),
                    ("Force Kill (SIGKILL)".into(), 2, p.can_signal()),
                    (
                        if paused {
                            "Resume Process (SIGCONT)".into()
                        } else {
                            "Pause Process (SIGSTOP)".into()
                        },
                        4,
                        p.can_signal(),
                    ),
                    ("Process Details".into(), 3, true),
                ],
                x,
                y,
                size.0,
                size.1,
            ));
            self.last_click = None;
        } else if branch
            && (Self::branch_x(layout.columns[1], depth)
                ..Self::branch_x(layout.columns[1], depth) + 13)
                .contains(&x)
        {
            if !self.collapsed.insert(id) {
                self.collapsed.remove(&id);
            }
            self.rebuild(st);
            self.last_click = None;
        } else if self.last_click.is_some_and(|(previous, at)| {
            previous == id && at.elapsed() <= Duration::from_millis(350)
        }) {
            self.action(st, 3, springs);
            self.last_click = None;
        } else {
            self.last_click = Some((id, Instant::now()));
        }
    }

    pub fn key(
        &mut self,
        st: &SysMonitorState,
        body: Rect,
        sym: u32,
        ch: Option<char>,
        control: bool,
        springs: &mut SpringPool,
    ) {
        if self.overlay_open() {
            if sym == KEY_ESCAPE {
                self.menu = None;
                self.details = None;
                self.pending_details = None;
                self.confirm = None;
            }
            return;
        }
        if control && matches!(sym, 0x66 | 0x46) {
            self.focused = true;
            return;
        }
        if sym == KEY_ESCAPE {
            self.filter.clear();
            self.focused = false;
            self.scroll = 0;
            self.rebuild(st);
            return;
        }
        if self.focused {
            match (sym, ch) {
                (KEY_RETURN | KEY_KP_ENTER, _) => self.focused = false,
                (KEY_BACKSPACE, _) => {
                    self.filter.pop();
                }
                (_, Some(c)) if !control && !c.is_control() => self.filter.push(c),
                _ => return,
            }
            self.scroll = 0;
            self.rebuild(st);
            return;
        }
        match sym {
            KEY_RETURN | KEY_KP_ENTER => self.action(st, 3, springs),
            KEY_DELETE => self.action(st, 1, springs),
            KEY_UP | KEY_DOWN | KEY_PAGE_UP | KEY_PAGE_DOWN | KEY_HOME | KEY_END => {
                let layout = Layout::new(body);
                let visible = layout.visible().max(1);
                let last = self.rows.len().saturating_sub(1);
                let current = self.selected_index();
                let target = match sym {
                    KEY_HOME => 0,
                    KEY_END => last,
                    KEY_UP => current.map_or(self.first(&layout), |i| i.saturating_sub(1)),
                    KEY_DOWN => current.map_or(self.first(&layout), |i| i + 1),
                    KEY_PAGE_UP => current
                        .unwrap_or(self.first(&layout))
                        .saturating_sub(visible),
                    _ => current.unwrap_or(self.first(&layout)) + visible,
                }
                .min(last);
                if let Some(row) = self.rows.get(target) {
                    self.selected = Some(Identity::from(&self.list[row.index]));
                    self.scroll = self
                        .first(&layout)
                        .clamp((target + 1).saturating_sub(visible), target);
                }
            }
            _ => {}
        }
    }

    pub fn draw(
        &self,
        sc: &mut ScaledCanvas,
        fonts: &mut FontCache,
        st: &SysMonitorState,
        body: Rect,
        springs: &SpringPool,
        a: AccentPalette,
    ) {
        let layout = Layout::new(body);
        draw_icon_input(
            sc,
            fonts,
            layout.search,
            &self.filter,
            "Search name, command, PID, user",
            Symbol::Search,
            self.focused,
            a,
        );
        let hovered = |r: Rect| r.contains(self.pointer.0, self.pointer.1);
        let shade = if a.is_light() { 0x000000 } else { 0xFFFFFF };
        let seg_track = rustx_common::theme::state_layer(a.bg_base, shade, 8);
        let seg_active = rustx_common::theme::state_layer(a.bg_base, shade, 16);
        let [v0, v1] = layout.view;
        let vw = (v1.x + v1.width - v0.x).max(0);
        sc.fill_rounded_rect(v0.x, v0.y, vw, v0.height, adwaita::RADIUS_SM, seg_track, 255);
        let t = springs.get_or(SP_PROC_VIEW, if self.tree { 1.0 } else { 0.0 }).clamp(0.0, 1.0);
        let pill_x = v0.x as f32 + (v1.x - v0.x) as f32 * t;
        let lr = if t < 0.1 { adwaita::RADIUS_SM } else { 3 };
        let rr = if t > 0.9 { adwaita::RADIUS_SM } else { 3 };
        sc.fill_rounded_rect_corners(
            pill_x.round() as i32,
            v0.y,
            v0.width,
            v0.height,
            lr,
            rr,
            rr,
            lr,
            seg_active,
            255,
        );
        for (i, (r, label)) in layout.view.into_iter().zip(["Flat", "Tree"]).enumerate() {
            let active = self.tree == (i == 1);
            if !active && hovered(r) {
                let (lr, rr) = if i == 0 { (adwaita::RADIUS_SM, 0) } else { (0, adwaita::RADIUS_SM) };
                sc.fill_rounded_rect_corners(r.x, r.y, r.width, r.height, lr, rr, rr, lr, rustx_common::theme::state_layer(seg_track, shade, 6), 255);
            }
            let fg = if active { a.text_primary } else { a.text_secondary };
            draw_icon_label(
                sc,
                fonts,
                r,
                label,
                if i == 0 { Symbol::Flat } else { Symbol::Tree },
                active,
                fg,
            );
        }
        let enabled = self.selected().is_some_and(ProcEntry::can_signal);
        for (i, (r, label)) in layout
            .actions
            .into_iter()
            .zip(["End Process", "Force Kill"])
            .enumerate()
        {
            if !enabled {
                sc.fill_rounded_rect(r.x, r.y, r.width, r.height, adwaita::RADIUS_SM, a.surface, 155);
                sc.stroke_rounded_rect(r.x, r.y, r.width, r.height, adwaita::RADIUS_SM, a.border_hairline, 140);
                draw_icon_label(
                    sc,
                    fonts,
                    r,
                    label,
                    if i == 0 { Symbol::Stop } else { Symbol::Kill },
                    false,
                    a.text_muted,
                );
            } else if i == 1 {
                draw_danger_btn(sc, fonts, r.x, r.y, r.width, r.height, "", hovered(r));
                draw_icon_label(
                    sc,
                    fonts,
                    r,
                    label,
                    Symbol::Kill,
                    false,
                    rustx_common::theme::DANGER_TEXT,
                );
            } else {
                draw_icon_btn(sc, fonts, r, label, Symbol::Stop, hovered(r), false, a);
            }
        }
        let cpu = if st.cpu_hist.is_empty() {
            "CPU %".into()
        } else {
            format!("CPU {:.0}%", st.cpu_pct)
        };
        let mem = if st.mem_hist.is_empty() {
            "RAM".into()
        } else {
            format!("RAM {:.0}%", st.mem.used_pct())
        };
        for (i, (r, label)) in layout
            .columns
            .into_iter()
            .zip(["PID", "Process Name", "User", "State", &cpu, &mem])
            .enumerate()
        {
            let active = SORTS[i] == self.sort;
            sc.fill_rect(
                r.x,
                r.y,
                r.width,
                r.height,
                if hovered(r) {
                    a.surface_active
                } else {
                    a.bg_header
                },
                255,
            );
            sc.fill_rect(r.x, r.y + r.height - 1, r.width, 1, a.border_hairline, 255);
            let reserve = if active { 14 } else { 0 };
            let text = sc.truncate_text_bold(fonts, label, 10.5, (r.width - reserve - 8).max(0));
            sc.draw_text_bold(fonts, &text, r.x + 4, r.y + 18, 10.5, a.text_secondary);
            if active {
                draw_symbol_state(
                    sc,
                    if self.ascending {
                        Symbol::ChevronUp
                    } else {
                        Symbol::ChevronDown
                    },
                    false,
                    r.x + r.width - 7,
                    r.y + r.height / 2,
                    12,
                    a.primary,
                );
            }
        }
        let first = self.first(&layout);
        if self.rows.is_empty() {
            let cx = layout.list.x + layout.list.width / 2;
            let cy = layout.list.y + (layout.list.height / 2).min(120);
            draw_icon_badge(
                sc,
                Rect::new(cx - 22, cy - 46, 44, 44),
                Symbol::Search,
                false,
                a.surface_elevated,
                a.text_muted,
                22,
            );
            let title = "No Matching Processes";
            let tw = sc.measure_text_bold(fonts, title, 14.0);
            sc.draw_text_bold(fonts, title, cx - tw / 2, cy + 18, 14.0, a.text_primary);
            let hint = "Try clearing the search filter";
            let hw = sc.measure_text(fonts, hint, 11.5);
            sc.draw_text(fonts, hint, cx - hw / 2, cy + 36, 11.5, a.text_secondary);
        }
        for (i, row) in self
            .rows
            .iter()
            .skip(first)
            .take(layout.visible())
            .enumerate()
        {
            let p = &self.list[row.index];
            let id = Identity::from(p);
            let y = layout.list.y + i as i32 * ROW;
            let r = Rect::new(layout.list.x, y + 1, layout.list.width, ROW - 2);
            let selected = self.selected == Some(id);
            if selected || hovered(r) {
                sc.fill_rounded_rect(
                    r.x,
                    r.y,
                    r.width,
                    r.height,
                    adwaita::RADIUS_XS,
                    if selected {
                        rustx_common::theme::state_layer(a.bg_base, shade, 11)
                    } else {
                        rustx_common::theme::state_layer(a.bg_base, shade, 6)
                    },
                    255,
                );
            }
            let readings = [
                p.pid.to_string(),
                p.name.clone(),
                p.user.clone(),
                p.state.to_string(),
                if p.sampled_cpu {
                    format!("{:.1}%", p.cpu_pct)
                } else {
                    String::new()
                },
                if p.has_rss {
                    fmt_bytes(p.rss_kb.saturating_mul(1024))
                } else {
                    String::new()
                },
            ];
            let ram_pct = if st.mem.total_kb > 0 && p.has_rss {
                p.rss_kb as f32 * 100. / st.mem.total_kb as f32
            } else {
                0.
            };
            for (i, (cell, text)) in layout.columns.into_iter().zip(readings).enumerate() {
                let heat = match i {
                    4 if p.sampled_cpu => p.cpu_pct,
                    5 => ram_pct * 3.,
                    _ => 0.,
                };
                if heat >= 3. {
                    sc.fill_rounded_rect(
                        cell.x + 1,
                        y + 3,
                        cell.width - 2,
                        ROW - 6,
                        adwaita::RADIUS_XS,
                        if heat >= 45. { a.danger } else { a.primary },
                        if heat >= 45. { 60 } else { 32 },
                    );
                }
                let mut x = cell.x + 4;
                if i == 1 && self.tree {
                    let bx = Self::branch_x(cell, row.depth);
                    if row.depth > 0 {
                        sc.draw_line(bx - 3, y + 5, bx - 3, y + 14, a.border_strong, 160);
                        sc.draw_line(bx - 3, y + 14, bx + 2, y + 14, a.border_strong, 160);
                    }
                    if row.branch {
                        draw_symbol_state(
                            sc,
                            if self.collapsed.contains(&id) {
                                Symbol::ChevronRight
                            } else {
                                Symbol::ChevronDown
                            },
                            false,
                            bx + 6,
                            y + 14,
                            12,
                            a.primary,
                        );
                    }
                    x = bx + 13;
                }
                let text =
                    sc.truncate_text(fonts, &text, 11., (cell.x + cell.width - x - 4).max(0));
                sc.draw_text(
                    fonts,
                    &text,
                    x,
                    y + 18,
                    11.,
                    a.text_primary,
                );
            }
        }
        draw_vscrollbar(
            sc,
            layout.list.x + layout.list.width + 3,
            layout.list.y,
            layout.list.height,
            self.rows.len() as i32,
            layout.visible() as i32,
            first as i32,
            a,
        );
    }

    pub fn draw_overlay(
        &mut self,
        sc: &mut ScaledCanvas,
        fonts: &mut FontCache,
        size: (i32, i32),
        springs: &SpringPool,
        a: AccentPalette,
    ) {
        self.poll_details();
        if let Some(menu) = &self.menu {
            menu.draw(sc, fonts, a);
        }
        let hover = |r: Rect| r.contains(self.pointer.0, self.pointer.1);
        let dy = springs.get(SP_DIALOG).round() as i32;
        if let Some((p, sig)) = &self.confirm {
            let mut r = modal(size, false);
            r.y += dy;
            draw_modal_surface(sc, size, r, a);
            let (title, signal) = if *sig == libc::SIGKILL {
                ("Force Kill Process", "SIGKILL")
            } else {
                ("End Process", "SIGTERM")
            };
            draw_icon_badge(
                sc,
                Rect::new(r.x + 16, r.y + 8, 32, 32),
                Symbol::Alert,
                true,
                a.danger_bg,
                a.danger,
                18,
            );
            sc.draw_text_bold(fonts, title, r.x + 56, r.y + 30, 15., a.text_primary);
            let message = format!("Send {signal} to {} (PID {})?", p.name, p.pid);
            let text = sc.truncate_text(fonts, &message, 12., r.width - 32);
            sc.draw_text(fonts, &text, r.x + 16, r.y + 65, 12., a.text_secondary);
            let [cancel, ok] = modal_buttons(r);
            draw_btn(
                sc,
                fonts,
                cancel.x,
                cancel.y,
                cancel.width,
                cancel.height,
                "Cancel",
                hover(cancel),
                false,
                a,
            );
            draw_danger_btn(
                sc,
                fonts,
                ok.x,
                ok.y,
                ok.width,
                ok.height,
                "Confirm",
                hover(ok),
            );
        } else if let Some(details) = &mut self.details {
            let mut r = modal(size, true);
            r.y += dy;
            draw_modal_surface(sc, size, r, a);
            draw_icon_badge(
                sc,
                Rect::new(r.x + 16, r.y + 7, 32, 32),
                Symbol::Info,
                true,
                a.soft_bg,
                a.soft_fg,
                18,
            );
            sc.draw_text_bold(
                fonts,
                "Process Details",
                r.x + 56,
                r.y + 28,
                15.,
                a.text_primary,
            );
            let [_, ok] = modal_buttons(r);
            let mut lines: Vec<_> = details
                .fields
                .iter()
                .map(|(label, value)| (Some(*label), value.clone()))
                .collect();
            if !details.command.is_empty() {
                lines.push((Some("Command"), String::new()));
                lines.extend(
                    wrap(sc, fonts, &details.command, r.width - 42)
                        .into_iter()
                        .map(|line| (None, line)),
                );
            }
            let visible = ((r.height - 83) / 17).max(0) as usize;
            let scroll = details.scroll.min(lines.len().saturating_sub(visible));
            details.scroll = scroll;
            for (i, (label, value)) in lines.iter().skip(scroll).take(visible).enumerate() {
                let y = r.y + 49 + i as i32 * 17;
                if let Some(label) = label {
                    sc.draw_text(fonts, label, r.x + 16, y, 11., a.text_secondary);
                }
                let offset = if label.is_some() { 125 } else { 16 };
                let value = sc.truncate_text(fonts, value, 11., (r.width - offset - 24).max(0));
                sc.draw_text(fonts, &value, r.x + offset, y, 11., a.text_primary);
            }
            draw_vscrollbar(
                sc,
                r.x + r.width - 12,
                r.y + 37,
                visible as i32 * 17,
                lines.len() as i32,
                visible as i32,
                scroll as i32,
                a,
            );
            draw_primary_btn(
                sc,
                fonts,
                ok.x,
                ok.y,
                ok.width,
                ok.height,
                "Close",
                hover(ok),
                a,
            );
        }
    }
}

fn wrap(sc: &mut ScaledCanvas, fonts: &mut FontCache, text: &str, width: i32) -> Vec<String> {
    let mut remaining = text;
    let mut lines = Vec::new();
    while !remaining.is_empty() {
        let mut end = 0;
        let mut space = 0;
        for (i, c) in remaining.char_indices() {
            let next = i + c.len_utf8();
            if end > 0 && sc.measure_text(fonts, &remaining[..next], 11.) > width {
                break;
            }
            if c.is_whitespace() {
                space = i;
            }
            end = next;
        }
        if end < remaining.len() && space > 0 {
            end = space;
        }
        lines.push(remaining[..end].trim_end().to_owned());
        remaining = remaining[end..].trim_start();
    }
    lines
}

fn process_details(st: &SysMonitorState, p: &ProcEntry) -> Details {
    let parent = st
        .procs
        .iter()
        .find(|parent| parent.pid == p.ppid && parent.start <= p.start);
    let mut fields = vec![
        ("Name", p.name.clone()),
        ("PID", p.pid.to_string()),
        (
            "PPID",
            parent.map_or_else(
                || p.ppid.to_string(),
                |parent| format!("{} · {}", p.ppid, parent.name),
            ),
        ),
        ("State", p.state.to_string()),
    ];
    if !p.user.is_empty() {
        fields.push(("User", p.user.clone()));
    }
    if p.threads > 0 {
        fields.push(("Threads", p.threads.to_string()));
    }
    if p.sampled_cpu {
        fields.push(("CPU", format!("{:.1}%", p.cpu_pct)));
    }
    if p.has_rss {
        fields.push(("RSS", fmt_bytes(p.rss_kb.saturating_mul(1024))));
    }
    Details {
        fields,
        command: p.cmdline.clone(),
        scroll: 0,
    }
}

fn read_proc_io_and_fds(pid: i32) -> Vec<(&'static str, String)> {
    let mut fields = Vec::new();
    if let Ok(raw) = fs::read_to_string(format!("/proc/{pid}/io")) {
        for (key, label) in [
            ("read_bytes:", "Read bytes"),
            ("write_bytes:", "Write bytes"),
        ] {
            if let Some(bytes) = raw
                .lines()
                .find_map(|line| line.strip_prefix(key)?.trim().parse::<u64>().ok())
            {
                fields.push((label, fmt_bytes(bytes)));
            }
        }
    }
    if let Ok(count) = fs::read_dir(format!("/proc/{pid}/fd"))
        .and_then(|mut entries| entries.try_fold(0usize, |count, entry| entry.map(|_| count + 1)))
    {
        fields.push(("Open file descriptors", count.to_string()));
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_hits_match_drawn_boundaries() {
        for width in [418, 800] {
            let layout = Layout::new(Rect::new(52, 44, width, 280));
            for (index, rect) in layout.columns.iter().enumerate() {
                for x in [rect.x, rect.x + rect.width - 1] {
                    assert_eq!(layout.column_at((x, rect.y)), Some(index));
                }
                assert_eq!(layout.column_at((rect.x, rect.y + rect.height)), None);
            }
        }
    }

    fn process(pid: i32, ppid: i32) -> ProcEntry {
        ProcEntry {
            pid,
            ppid,
            start: 1,
            name: String::new(),
            user: String::new(),
            cmdline: "".into(),
            state: 'S',
            cpu_pct: 0.,
            rss_kb: 0,
            threads: 1,
            sampled_cpu: false,
            has_rss: false,
        }
    }

    #[test]
    fn tree_handles_collapsed_ancestors_missing_parents_and_cycles() {
        let list = [
            process(3, 2),
            process(2, 1),
            process(1, 0),
            process(4, 99),
            process(5, 6),
            process(6, 5),
        ];
        let ids = |rows: Vec<Row>| {
            rows.into_iter()
                .map(|r| (list[r.index].pid, r.depth))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(tree(&list, &HashSet::new())),
            [(1, 0), (2, 1), (3, 2), (4, 0), (5, 0), (6, 1)]
        );
        assert_eq!(
            ids(tree(&list, &HashSet::from([Identity(2, 1)]))),
            [(1, 0), (2, 1), (4, 0), (5, 0), (6, 1)]
        );
    }
}
