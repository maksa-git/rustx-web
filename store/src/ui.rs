use crate::canvas::{scale_u32, FontCache, ScaledCanvas};
use crate::catalog::{parse_hex_color, Catalog, Category, InstalledPkgMeta, StoreApp};
use crate::icons::IconCache;
use crate::installer::{AptSearchHit, PkgMgr, UpgradablePkg};
use std::collections::{HashMap, HashSet};

pub const BASE_W: u32 = 980;
pub const BASE_H: u32 = 612;

const BG_BASE: u32 = 0x0D1119;
const SIDEBAR_BG: u32 = 0x111623;
const HEADER_BG: u32 = 0x121826;
const CARD_BG: u32 = 0x161D2C;
const CARD_HOVER: u32 = 0x1E273B;
const CARD_QUEUED: u32 = 0x1A2947;
const BORDER_SUBTLE: u32 = 0x253048;
const BORDER_STRONG: u32 = 0x384664;
const INPUT_BG: u32 = 0x0A0E16;
const TEXT_PRIMARY: u32 = 0xF1F5F9;
const TEXT_SECONDARY: u32 = 0x94A3B8;
const TEXT_MUTED: u32 = 0x64748B;
const ACCENT_BLUE: u32 = 0x3B82F6;
const ACCENT_BLUE_DARK: u32 = 0x2563EB;
const DANGER_BG: u32 = 0x351B27;
const DANGER_HOVER: u32 = 0xE11D48;
const DANGER_TEXT: u32 = 0xFDA4AF;

const HEADER_H: i32 = 58;
const SUBBAR_H: i32 = 38;
const SIDEBAR_W: i32 = 224;
const FOOTER_H: i32 = 56;
const LOG_DRAWER_H: i32 = 176;
const GRID_PAD: i32 = 16;
const CARD_H: i32 = 108;
const CARD_GAP: i32 = 12;

#[derive(Clone, PartialEq, Eq)]
pub enum HitZone {
    None,
    SearchBox,
    RefreshBtn,
    Category(usize),
    Bundle(usize),
    SubActionBtn,
    CardToggle(usize),
    CardLaunch(usize),
    CardRemove(usize),
    AptToggle(usize),
    UpdateToggle(usize),
    FooterInstall,
    FooterClear,
    FooterLogs,
    LogClose,
    ScrollbarTrack,
}

pub struct StoreState {
    pub catalog: Catalog,
    pub installed: HashSet<String>,
    pub installed_meta: HashMap<String, InstalledPkgMeta>,
    pub queued: HashSet<String>,
    pub apt_queued: HashSet<String>,
    pub updates_queued: HashSet<String>,
    pub category: Category,
    pub query: String,
    pub search_focused: bool,
    pub apt_results: Vec<AptSearchHit>,
    pub apt_searching: bool,
    pub apt_last_query: String,
    pub updates: Vec<UpgradablePkg>,
    pub updates_checking: bool,
    pub updates_checked_once: bool,
    pub scroll_y: i32,
    pub hover: HitZone,
    pub pkg_mgr: PkgMgr,
    pub busy: bool,
    pub progress_done: usize,
    pub progress_total: usize,
    pub stage: String,
    pub status_msg: Option<(bool, String)>,
    pub logs: Vec<String>,
    pub show_logs: bool,
    pub win_w: i32,
    pub win_h: i32,
}

impl StoreState {
    pub fn new(
        catalog: Catalog,
        installed: HashSet<String>,
        installed_meta: HashMap<String, InstalledPkgMeta>,
        pkg_mgr: PkgMgr,
        win_w: i32,
        win_h: i32,
    ) -> Self {
        Self {
            catalog,
            installed,
            installed_meta,
            queued: HashSet::new(),
            apt_queued: HashSet::new(),
            updates_queued: HashSet::new(),
            category: Category::All,
            query: String::new(),
            search_focused: true,
            apt_results: Vec::new(),
            apt_searching: false,
            apt_last_query: String::new(),
            updates: Vec::new(),
            updates_checking: false,
            updates_checked_once: false,
            scroll_y: 0,
            hover: HitZone::None,
            pkg_mgr,
            busy: false,
            progress_done: 0,
            progress_total: 0,
            stage: String::new(),
            status_msg: None,
            logs: Vec::new(),
            show_logs: false,
            win_w,
            win_h,
        }
    }

    pub fn filtered_indices(&self) -> Vec<usize> {
        let q = self.query.trim().to_lowercase();
        let cat_key = self.category.key();
        let mut out = Vec::new();
        for (idx, app) in self.catalog.apps.iter().enumerate() {
            match self.category {
                Category::Installed => {
                    if !self.installed.contains(&app.id) {
                        continue;
                    }
                }
                Category::AptSearch | Category::Updates => return Vec::new(),
                _ => {
                    if let Some(k) = cat_key {
                        if app.category != k {
                            continue;
                        }
                    }
                }
            }
            if !q.is_empty()
                && !app.name.to_lowercase().contains(&q)
                && !app.desc.to_lowercase().contains(&q)
                && !app.id.to_lowercase().contains(&q)
            {
                continue;
            }
            out.push(idx);
        }
        out
    }

    pub fn category_count(&self, cat: Category) -> usize {
        match cat {
            Category::All => self.catalog.apps.len(),
            Category::Installed => self.catalog.apps.iter().filter(|a| self.installed.contains(&a.id)).count(),
            Category::AptSearch => self.apt_results.len(),
            Category::Updates => self.updates.len(),
            _ => {
                let k = cat.key().unwrap_or("");
                self.catalog.apps.iter().filter(|a| a.category == k).count()
            }
        }
    }

    pub fn total_queued(&self) -> usize {
        self.queued.len() + self.apt_queued.len() + self.updates_queued.len()
    }

    pub fn is_bundle_fully_selected(&self, b_idx: usize) -> bool {
        let Some(b) = self.catalog.bundles.get(b_idx) else {
            return false;
        };
        let mut any_needed = false;
        for aid in &b.apps {
            if !self.installed.contains(aid) {
                any_needed = true;
                if !self.queued.contains(aid) {
                    return false;
                }
            }
        }
        any_needed
    }

    pub fn toggle_bundle(&mut self, b_idx: usize) {
        let Some(b) = self.catalog.bundles.get(b_idx) else {
            return;
        };
        let remove = self.is_bundle_fully_selected(b_idx);
        for aid in &b.apps {
            if self.installed.contains(aid) {
                continue;
            }
            if remove {
                self.queued.remove(aid);
            } else {
                self.queued.insert(aid.clone());
            }
        }
    }

    pub fn content_bottom(&self) -> i32 {
        (self.win_h - FOOTER_H - if self.show_logs { LOG_DRAWER_H } else { 0 }).max(HEADER_H + SUBBAR_H + 60)
    }

    pub fn grid_metrics(&self) -> (i32, i32, i32, i32, usize) {
        let content_y0 = HEADER_H + SUBBAR_H;
        let content_x0 = SIDEBAR_W + GRID_PAD;
        let grid_w = (self.win_w - SIDEBAR_W - GRID_PAD * 2 - 10).max(220);
        let cols = if grid_w >= 920 {
            3
        } else if grid_w >= 540 {
            2
        } else {
            1
        };
        let card_w = (grid_w - CARD_GAP * (cols as i32 - 1)) / cols as i32;
        (content_x0, content_y0, grid_w, card_w, cols)
    }

    pub fn max_scroll(&self) -> i32 {
        let count = match self.category {
            Category::AptSearch => self.apt_results.len(),
            Category::Updates => self.updates.len(),
            _ => self.filtered_indices().len(),
        };
        let (_, content_y0, _, _, cols) = self.grid_metrics();
        let rows = count.div_ceil(cols);
        let content_h = (rows as i32) * (CARD_H + CARD_GAP) + GRID_PAD;
        let view_h = (self.content_bottom() - content_y0).max(1);
        (content_h - view_h).max(0)
    }

    pub fn clamp_scroll(&mut self) {
        self.scroll_y = self.scroll_y.clamp(0, self.max_scroll());
    }
}

fn search_box_rect(win_w: i32) -> (i32, i32, i32, i32) {
    let sx = SIDEBAR_W + 16;
    let sw = (win_w - sx - 116).max(160);
    (sx, 11, sw, 36)
}

fn refresh_btn_rect(win_w: i32) -> (i32, i32, i32, i32) {
    (win_w - 104, 11, 88, 36)
}

fn sub_action_rect(win_w: i32) -> (i32, i32, i32, i32) {
    (win_w - 168, HEADER_H + 6, 152, 26)
}

fn cat_row_rect(idx: usize) -> (i32, i32, i32, i32) {
    let extra = if idx >= 10 { 6 } else { 0 };
    (10, 74 + (idx as i32) * 21 + extra, SIDEBAR_W - 20, 20)
}

fn bundle_row_rect(idx: usize, win_h: i32) -> Option<(i32, i32, i32, i32)> {
    let base_y = 378;
    let h = 42;
    let gap = 6;
    let y = base_y + (idx as i32) * (h + gap);
    if y + h > win_h - 8 {
        return None;
    }
    Some((10, y, SIDEBAR_W - 20, h))
}

pub fn hit_test(state: &StoreState, lx: i32, ly: i32) -> HitZone {
    let w = state.win_w;
    let h = state.win_h;
    if lx < 0 || ly < 0 || lx >= w || ly >= h {
        return HitZone::None;
    }

    // 1. Header bar
    if ly < HEADER_H {
        let (sx, sy, sw, sh) = search_box_rect(w);
        if lx >= sx && lx < sx + sw && ly >= sy && ly < sy + sh {
            return HitZone::SearchBox;
        }
        let (rx, ry, rw, rh) = refresh_btn_rect(w);
        if lx >= rx && lx < rx + rw && ly >= ry && ly < ry + rh {
            return HitZone::RefreshBtn;
        }
        return HitZone::None;
    }

    // 2. Sidebar (Categories + Bundles)
    if lx < SIDEBAR_W {
        for idx in 0..Category::SIDEBAR_LIST.len() {
            let (rx, ry, rw, rh) = cat_row_rect(idx);
            if lx >= rx && lx < rx + rw && ly >= ry && ly < ry + rh {
                return HitZone::Category(idx);
            }
        }
        for b_idx in 0..state.catalog.bundles.len() {
            if let Some((bx, by, bw, bh)) = bundle_row_rect(b_idx, h) {
                if lx >= bx && lx < bx + bw && ly >= by && ly < by + bh {
                    return HitZone::Bundle(b_idx);
                }
            }
        }
        return HitZone::None;
    }

    // 3. Footer bar
    if ly >= h - FOOTER_H {
        if !state.busy && lx >= w - 190 && lx < w - 16 && ly >= h - 46 && ly < h - 10 {
            return HitZone::FooterInstall;
        }
        if !state.busy && state.total_queued() > 0 && lx >= w - 270 && lx < w - 200 && ly >= h - 46 && ly < h - 10 {
            return HitZone::FooterClear;
        }
        let log_x0 = if state.busy {
            w - 96
        } else if state.total_queued() > 0 {
            w - 356
        } else {
            w - 280
        };
        if lx >= log_x0 && lx < log_x0 + 76 && ly >= h - 46 && ly < h - 10 {
            return HitZone::FooterLogs;
        }
        return HitZone::None;
    }

    // 4. Optional Log Drawer
    let content_bot = state.content_bottom();
    if state.show_logs && ly >= content_bot {
        if lx >= w - 82 && lx < w - 16 && ly >= content_bot + 8 && ly < content_bot + 30 {
            return HitZone::LogClose;
        }
        return HitZone::None;
    }

    // 5. Sub-bar
    if ly < HEADER_H + SUBBAR_H {
        let (ax, ay, aw, ah) = sub_action_rect(w);
        if lx >= ax && lx < ax + aw && ly >= ay && ly < ay + ah {
            return HitZone::SubActionBtn;
        }
        return HitZone::None;
    }

    // 6. Scrollbar & Card Grid
    if lx >= w - 14 {
        return HitZone::ScrollbarTrack;
    }

    let (cx0, cy0, _, card_w, cols) = state.grid_metrics();
    if state.category == Category::AptSearch {
        for (i, _hit) in state.apt_results.iter().enumerate() {
            let row = (i / cols) as i32;
            let col = (i % cols) as i32;
            let x = cx0 + col * (card_w + CARD_GAP);
            let y = cy0 + row * (CARD_H + CARD_GAP) - state.scroll_y;
            if y + CARD_H <= cy0 || y >= content_bot {
                continue;
            }
            if lx >= x && lx < x + card_w && ly >= y && ly < y + CARD_H {
                return HitZone::AptToggle(i);
            }
        }
        return HitZone::None;
    }
    if state.category == Category::Updates {
        for (i, _u) in state.updates.iter().enumerate() {
            let row = (i / cols) as i32;
            let col = (i % cols) as i32;
            let x = cx0 + col * (card_w + CARD_GAP);
            let y = cy0 + row * (CARD_H + CARD_GAP) - state.scroll_y;
            if y + CARD_H <= cy0 || y >= content_bot {
                continue;
            }
            if lx >= x && lx < x + card_w && ly >= y && ly < y + CARD_H {
                return HitZone::UpdateToggle(i);
            }
        }
        return HitZone::None;
    }

    let filtered = state.filtered_indices();
    for (vis_idx, &app_idx) in filtered.iter().enumerate() {
        let row = (vis_idx / cols) as i32;
        let col = (vis_idx % cols) as i32;
        let x = cx0 + col * (card_w + CARD_GAP);
        let y = cy0 + row * (CARD_H + CARD_GAP) - state.scroll_y;
        if y + CARD_H <= cy0 || y >= content_bot {
            continue;
        }
        if lx >= x && lx < x + card_w && ly >= y && ly < y + CARD_H {
            let app = &state.catalog.apps[app_idx];
            if state.installed.contains(&app.id) {
                let by = y + 72;
                if ly >= by && ly <= by + 28 {
                    if lx >= x + 14 && lx <= x + 94 {
                        return HitZone::CardLaunch(app_idx);
                    }
                    if lx >= x + card_w - 88 && lx <= x + card_w - 14 {
                        return HitZone::CardRemove(app_idx);
                    }
                }
                return HitZone::None;
            } else {
                return HitZone::CardToggle(app_idx);
            }
        }
    }

    HitZone::None
}

fn draw_app_card(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    ico_px: u32,
    state: &StoreState,
    app: &StoreApp,
    app_idx: usize,
    x: i32,
    y: i32,
    w: i32,
) {
    let is_inst = state.installed.contains(&app.id);
    let is_queued = state.queued.contains(&app.id);
    let card_hover = state.hover == HitZone::CardToggle(app_idx)
        || state.hover == HitZone::CardLaunch(app_idx)
        || state.hover == HitZone::CardRemove(app_idx);

    let (bg, border) = if is_queued {
        (CARD_QUEUED, ACCENT_BLUE)
    } else if card_hover {
        (CARD_HOVER, BORDER_STRONG)
    } else {
        (CARD_BG, BORDER_SUBTLE)
    };

    sc.fill_vgradient_rounded_rect(x, y, w, CARD_H, 12, bg, 0x121824, 255);
    sc.stroke_rounded_rect(x, y, w, CARD_H, 12, border, 230);
    sc.draw_top_specular(x, y + 1, w, 12, 0xFFFFFF, if is_queued { 44 } else { 20 });

    // Real SVG/PNG app icon
    let icon_key = if !app.icon.is_empty() {
        app.icon.as_str()
    } else {
        app.id.as_str()
    };
    if let Some(ico) = icons.get(icon_key, ico_px) {
        sc.blit_rgba_scaled(x + 14, y + 14, ico.width, ico.height, &ico.data);
    } else {
        let badge_col = parse_hex_color(&app.color);
        sc.fill_vgradient_rounded_rect(x + 14, y + 14, 36, 36, 10, badge_col, 0x182030, 255);
        sc.draw_top_specular(x + 14, y + 15, 36, 10, 0xFFFFFF, 34);
        let bw = sc.measure_text(fonts, &app.badge, 12.5);
        sc.draw_text(
            fonts,
            &app.badge,
            x + 14 + (36 - bw) / 2,
            y + 37,
            12.5,
            TEXT_PRIMARY,
        );
    }

    // Status tag (top-right)
    let (tag_txt, tag_bg, tag_fg) = if is_inst {
        ("Installed", 0x12382B, 0x34D399)
    } else if is_queued {
        ("Queued", 0x1E3A6E, 0x93C5FD)
    } else if app.source == "upstream" {
        ("UPSTREAM", 0x26213B, 0xC4B5FD)
    } else {
        ("APT", 0x1D2536, TEXT_SECONDARY)
    };
    let tag_w = sc.measure_text(fonts, tag_txt, 10.5) + 14;
    let tag_x = x + w - 12 - tag_w;
    sc.fill_rounded_rect(tag_x, y + 14, tag_w, 20, 10, tag_bg, 255);
    sc.draw_text(fonts, tag_txt, tag_x + 7, y + 28, 10.5, tag_fg);

    // Name + description
    let title_max = (tag_x - (x + 60) - 8).max(40);
    let disp_name = sc.truncate_text(fonts, &app.name, 13.5, title_max);
    sc.draw_text(fonts, &disp_name, x + 60, y + 28, 13.5, TEXT_PRIMARY);
    let base_cat = if app.terminal { "Terminal / TUI" } else { &app.category };
    let meta_line = if is_inst {
        let meta = if !app.check_pkg.is_empty() {
            state.installed_meta.get(&app.check_pkg)
        } else {
            None
        }
        .or_else(|| app.apt.first().and_then(|p| state.installed_meta.get(p)));
        if let Some(m) = meta {
            let short_v: String = m.version.chars().take(12).collect();
            let mb = (m.size_kb as f32 / 1024.0).max(0.1);
            format!("{} · v{} · {:.1} MB", base_cat, short_v, mb)
        } else {
            base_cat.to_string()
        }
    } else {
        base_cat.to_string()
    };
    let disp_cat = sc.truncate_text(fonts, &meta_line, 10.5, (w - 76).max(40));
    sc.draw_text(fonts, &disp_cat, x + 60, y + 44, 10.5, TEXT_MUTED);

    let desc = sc.truncate_text(fonts, &app.desc, 11.5, w - 28);
    sc.draw_text(fonts, &desc, x + 14, y + 63, 11.5, TEXT_SECONDARY);

    // Bottom buttons
    let by = y + 73;
    if is_inst {
        let l_hover = state.hover == HitZone::CardLaunch(app_idx);
        let l_bg = if l_hover { 0x4F90FA } else { ACCENT_BLUE };
        sc.fill_vgradient_rounded_rect(x + 14, by, 78, 26, 8, l_bg, ACCENT_BLUE_DARK, 255);
        let lw = sc.measure_text(fonts, "Launch", 11.5);
        sc.draw_text(fonts, "Launch", x + 14 + (78 - lw) / 2, by + 17, 11.5, TEXT_PRIMARY);

        let r_hover = state.hover == HitZone::CardRemove(app_idx);
        let (r_bg, r_fg) = if r_hover {
            (DANGER_HOVER, TEXT_PRIMARY)
        } else {
            (DANGER_BG, DANGER_TEXT)
        };
        sc.fill_rounded_rect(x + w - 86, by, 72, 26, 8, r_bg, 255);
        sc.stroke_rounded_rect(x + w - 86, by, 72, 26, 8, 0x7F2B3F, 180);
        let rw = sc.measure_text(fonts, "Remove", 11.5);
        sc.draw_text(fonts, "Remove", x + w - 86 + (72 - rw) / 2, by + 17, 11.5, r_fg);
    } else if is_queued {
        sc.fill_vgradient_rounded_rect(x + 14, by, 114, 26, 8, ACCENT_BLUE, ACCENT_BLUE_DARK, 255);
        let tw = sc.measure_text(fonts, "Selected", 11.5);
        sc.draw_text(fonts, "Selected", x + 14 + (114 - tw) / 2, by + 17, 11.5, TEXT_PRIMARY);
    } else {
        let t_bg = if card_hover { 0x26324B } else { 0x1D2638 };
        sc.fill_rounded_rect(x + 14, by, 114, 26, 8, t_bg, 255);
        sc.stroke_rounded_rect(x + 14, by, 114, 26, 8, BORDER_STRONG, 200);
        let tw = sc.measure_text(fonts, "+ Add to Queue", 11.5);
        sc.draw_text(
            fonts,
            "+ Add to Queue",
            x + 14 + (114 - tw) / 2,
            by + 17,
            11.5,
            TEXT_PRIMARY,
        );
    }
}

fn draw_apt_card(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    ico_px: u32,
    state: &StoreState,
    hit: &AptSearchHit,
    idx: usize,
    x: i32,
    y: i32,
    w: i32,
) {
    let is_queued = state.apt_queued.contains(&hit.pkg);
    let is_hover = state.hover == HitZone::AptToggle(idx);
    let bg = if is_queued {
        CARD_QUEUED
    } else if is_hover {
        CARD_HOVER
    } else {
        CARD_BG
    };
    let border = if is_queued { ACCENT_BLUE } else { BORDER_SUBTLE };

    sc.fill_vgradient_rounded_rect(x, y, w, CARD_H, 12, bg, 0x121824, 255);
    sc.stroke_rounded_rect(x, y, w, CARD_H, 12, border, 230);

    if let Some(ico) = icons.get(&hit.pkg, ico_px) {
        sc.blit_rgba_scaled(x + 14, y + 14, ico.width, ico.height, &ico.data);
    } else if let Some(ico) = icons.get("cat-apt", ico_px) {
        sc.blit_rgba_scaled(x + 14, y + 14, ico.width, ico.height, &ico.data);
    }

    let title = sc.truncate_text(fonts, &hit.pkg, 13.5, w - 144);
    sc.draw_text(fonts, &title, x + 56, y + 29, 13.5, TEXT_PRIMARY);

    let is_inst = hit.desc.starts_with("[Installed]");
    if is_inst {
        let tw = sc.measure_text(fonts, "Installed", 10.5) + 14;
        sc.fill_rounded_rect(x + w - 14 - tw, y + 13, tw, 20, 10, 0x12382B, 255);
        sc.draw_text(fonts, "Installed", x + w - 7 - tw, y + 27, 10.5, 0x34D399);
    }

    let desc = sc.truncate_text(fonts, &hit.desc, 11.5, w - 28);
    sc.draw_text(fonts, &desc, x + 14, y + 60, 11.5, TEXT_SECONDARY);

    let by = y + 73;
    if is_queued {
        sc.fill_vgradient_rounded_rect(x + 14, by, 114, 26, 8, ACCENT_BLUE, ACCENT_BLUE_DARK, 255);
        let lw = sc.measure_text(fonts, "Selected", 11.5);
        sc.draw_text(fonts, "Selected", x + 14 + (114 - lw) / 2, by + 17, 11.5, TEXT_PRIMARY);
    } else {
        sc.fill_rounded_rect(x + 14, by, 114, 26, 8, 0x1D2638, 255);
        sc.stroke_rounded_rect(x + 14, by, 114, 26, 8, BORDER_STRONG, 200);
        let lw = sc.measure_text(fonts, "+ Add Package", 11.5);
        sc.draw_text(
            fonts,
            "+ Add Package",
            x + 14 + (114 - lw) / 2,
            by + 17,
            11.5,
            TEXT_PRIMARY,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_update_card(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    ico_px: u32,
    state: &StoreState,
    upd: &UpgradablePkg,
    idx: usize,
    x: i32,
    y: i32,
    w: i32,
) {
    let is_queued = state.updates_queued.contains(&upd.pkg);
    let is_hover = state.hover == HitZone::UpdateToggle(idx);
    let bg = if is_queued {
        CARD_QUEUED
    } else if is_hover {
        CARD_HOVER
    } else {
        CARD_BG
    };
    let border = if is_queued { ACCENT_BLUE } else { BORDER_SUBTLE };

    sc.fill_vgradient_rounded_rect(x, y, w, CARD_H, 12, bg, 0x121824, 255);
    sc.stroke_rounded_rect(x, y, w, CARD_H, 12, border, 230);

    if let Some(ico) = icons.get(&upd.pkg, ico_px) {
        sc.blit_rgba_scaled(x + 14, y + 14, ico.width, ico.height, &ico.data);
    } else if let Some(ico) = icons.get("preferences-system", ico_px) {
        sc.blit_rgba_scaled(x + 14, y + 14, ico.width, ico.height, &ico.data);
    }

    let title = sc.truncate_text(fonts, &upd.pkg, 13.5, w - 144);
    sc.draw_text(fonts, &title, x + 56, y + 29, 13.5, TEXT_PRIMARY);

    let tw = sc.measure_text(fonts, "Update", 10.5) + 14;
    sc.fill_rounded_rect(x + w - 14 - tw, y + 13, tw, 20, 10, 0x1E2F4D, 255);
    sc.draw_text(fonts, "Update", x + w - 7 - tw, y + 27, 10.5, 0x60A5FA);

    let ver_line = if upd.current_ver.is_empty() {
        format!("Available: {}", upd.new_ver)
    } else {
        format!("{} -> {}", upd.current_ver, upd.new_ver)
    };
    let vdesc = sc.truncate_text(fonts, &ver_line, 11.5, w - 28);
    sc.draw_text(fonts, &vdesc, x + 14, y + 58, 11.5, TEXT_SECONDARY);

    let by = y + 73;
    if is_queued {
        sc.fill_vgradient_rounded_rect(x + 14, by, 126, 26, 8, ACCENT_BLUE, ACCENT_BLUE_DARK, 255);
        let lw = sc.measure_text(fonts, "Queued", 11.5);
        sc.draw_text(fonts, "Queued", x + 14 + (126 - lw) / 2, by + 17, 11.5, TEXT_PRIMARY);
    } else {
        sc.fill_rounded_rect(x + 14, by, 126, 26, 8, 0x1D2638, 255);
        sc.stroke_rounded_rect(x + 14, by, 126, 26, 8, BORDER_STRONG, 200);
        let lw = sc.measure_text(fonts, "+ Queue Update", 11.5);
        sc.draw_text(fonts, "+ Queue Update", x + 14 + (126 - lw) / 2, by + 17, 11.5, TEXT_PRIMARY);
    }
}

pub fn draw_ui(
    canvas: &mut crate::canvas::Canvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    state: &StoreState,
    scale: f32,
) {
    let w = state.win_w;
    let h = state.win_h;
    let content_bot = state.content_bottom();
    let (cx0, cy0, _, card_w, cols) = state.grid_metrics();

    let card_ico_px = scale_u32(36, scale);
    let apt_ico_px = scale_u32(30, scale);
    let cat_ico_px = scale_u32(15, scale);

    let mut sc = ScaledCanvas::new(canvas, scale);

    // 1. Main grid background
    sc.fill_rect(SIDEBAR_W, cy0, w - SIDEBAR_W, content_bot - cy0, BG_BASE, 255);

    // 2. Card grid
    if state.category == Category::AptSearch {
        if state.apt_searching {
            sc.draw_text(fonts, "Searching APT package index...", cx0 + 8, cy0 + 36, 13.5, TEXT_SECONDARY);
        } else if state.apt_results.is_empty() {
            let hint = if state.query.trim().is_empty() {
                "Type a package keyword above and press Enter (or click Search APT)"
            } else {
                "Press Enter or click Search APT to query Debian packages"
            };
            sc.draw_text(fonts, hint, cx0 + 8, cy0 + 36, 13.0, TEXT_SECONDARY);
        } else {
            for (i, hit) in state.apt_results.iter().enumerate() {
                let row = (i / cols) as i32;
                let col = (i % cols) as i32;
                let x = cx0 + col * (card_w + CARD_GAP);
                let y = cy0 + row * (CARD_H + CARD_GAP) - state.scroll_y;
                if y + CARD_H <= cy0 || y >= content_bot {
                    continue;
                }
                draw_apt_card(&mut sc, fonts, icons, apt_ico_px, state, hit, i, x, y, card_w);
            }
        }
    } else if state.category == Category::Updates {
        if state.updates_checking {
            sc.draw_text(fonts, "Checking system repositories for available updates...", cx0 + 8, cy0 + 36, 13.5, TEXT_SECONDARY);
        } else if state.updates.is_empty() {
            let msg = if state.updates_checked_once {
                "All system packages are up to date!"
            } else {
                "Click Check Updates above to scan for upgradable packages"
            };
            sc.draw_text(fonts, msg, cx0 + 8, cy0 + 36, 13.5, TEXT_SECONDARY);
        } else {
            for (i, upd) in state.updates.iter().enumerate() {
                let row = (i / cols) as i32;
                let col = (i % cols) as i32;
                let x = cx0 + col * (card_w + CARD_GAP);
                let y = cy0 + row * (CARD_H + CARD_GAP) - state.scroll_y;
                if y + CARD_H <= cy0 || y >= content_bot {
                    continue;
                }
                draw_update_card(&mut sc, fonts, icons, apt_ico_px, state, upd, i, x, y, card_w);
            }
        }
    } else {
        let filtered = state.filtered_indices();
        if filtered.is_empty() {
            sc.draw_text(fonts, "No matching apps in this category.", cx0 + 8, cy0 + 36, 13.5, TEXT_SECONDARY);
        } else {
            for (vis_idx, &app_idx) in filtered.iter().enumerate() {
                let row = (vis_idx / cols) as i32;
                let col = (vis_idx % cols) as i32;
                let x = cx0 + col * (card_w + CARD_GAP);
                let y = cy0 + row * (CARD_H + CARD_GAP) - state.scroll_y;
                if y + CARD_H <= cy0 || y >= content_bot {
                    continue;
                }
                let app = &state.catalog.apps[app_idx];
                draw_app_card(&mut sc, fonts, icons, card_ico_px, state, app, app_idx, x, y, card_w);
            }
        }
    }

    // Scrollbar
    let max_sc = state.max_scroll();
    if max_sc > 0 {
        let track_h = (content_bot - cy0 - 16).max(32);
        let thumb_h = ((track_h as f32) * (track_h as f32 / (track_h + max_sc) as f32))
            .max(28.0)
            .min(track_h as f32) as i32;
        let thumb_y = cy0 + 8 + ((track_h - thumb_h) as f32 * (state.scroll_y as f32 / max_sc as f32)) as i32;
        sc.fill_rounded_rect(w - 11, cy0 + 8, 5, track_h, 2, 0x1B2334, 255);
        sc.fill_rounded_rect(w - 11, thumb_y, 5, thumb_h, 2, ACCENT_BLUE, 220);
    }

    // 3. Header + Sub-bar (drawn over scrolled grid overflow)
    sc.fill_rect(SIDEBAR_W, 0, w - SIDEBAR_W, cy0, HEADER_BG, 255);
    sc.fill_rect(SIDEBAR_W, HEADER_H - 1, w - SIDEBAR_W, 1, BORDER_SUBTLE, 255);
    sc.fill_rect(SIDEBAR_W, cy0 - 1, w - SIDEBAR_W, 1, BORDER_SUBTLE, 255);

    // Search input
    let (sx, sy, sw, sh) = search_box_rect(w);
    sc.fill_rounded_rect(sx, sy, sw, sh, 10, INPUT_BG, 255);
    sc.stroke_rounded_rect(
        sx,
        sy,
        sw,
        sh,
        10,
        if state.search_focused { ACCENT_BLUE } else { BORDER_STRONG },
        220,
    );
    sc.fill_circle(sx + 16, sy + 17, 5.0, TEXT_SECONDARY, 255);
    sc.fill_circle(sx + 16, sy + 17, 3.2, INPUT_BG, 255);
    for d in 0..=4 {
        sc.fill_rect(sx + 19 + d, sy + 20 + d, 2, 2, TEXT_SECONDARY, 255);
    }
    if state.query.is_empty() {
        let ph = if state.category == Category::AptSearch {
            "Search full Debian APT repository & press Enter..."
        } else {
            "Search 95 apps by name, keyword, or tool..."
        };
        sc.draw_text(fonts, ph, sx + 32, sy + 23, 12.5, TEXT_MUTED);
    } else {
        let disp = sc.truncate_text(fonts, &format!("{}|", state.query), 12.5, sw - 46);
        sc.draw_text(fonts, &disp, sx + 32, sy + 23, 12.5, TEXT_PRIMARY);
    }

    // Refresh button
    let (rx, ry, rw, rh) = refresh_btn_rect(w);
    let r_hov = state.hover == HitZone::RefreshBtn;
    sc.fill_rounded_rect(rx, ry, rw, rh, 10, if r_hov { 0x28344E } else { 0x1C2436 }, 255);
    sc.stroke_rounded_rect(rx, ry, rw, rh, 10, BORDER_STRONG, 210);
    let rtxt = "Refresh";
    let rtw = sc.measure_text(fonts, rtxt, 12.0);
    sc.draw_text(fonts, rtxt, rx + (rw - rtw) / 2, ry + 22, 12.0, TEXT_PRIMARY);

    // Sub-bar label & action
    let sub_title = match state.category {
        Category::AptSearch => {
            if state.apt_last_query.is_empty() {
                "APT Repository Search".to_string()
            } else {
                format!("APT: \"{}\" ({} results)", state.apt_last_query, state.apt_results.len())
            }
        }
        Category::Updates => {
            if state.updates_checking {
                "Checking Updates...".to_string()
            } else {
                format!("System Updates ({} available)", state.updates.len())
            }
        }
        _ => {
            let cnt = state.filtered_indices().len();
            format!("{} ({})", state.category.label(), cnt)
        }
    };
    sc.draw_text(fonts, &sub_title, SIDEBAR_W + 18, HEADER_H + 24, 13.0, TEXT_PRIMARY);

    let (ax, ay, aw, ah) = sub_action_rect(w);
    let sub_hov = state.hover == HitZone::SubActionBtn;
    let sub_btn_label = match state.category {
        Category::AptSearch => "Search APT Index",
        Category::Updates => {
            if state.updates.is_empty() || state.updates_checking {
                "Check Updates"
            } else {
                "Queue All Updates"
            }
        }
        _ => "Queue All Shown",
    };
    sc.fill_rounded_rect(ax, ay, aw, ah, 8, if sub_hov { 0x263450 } else { 0x1A2233 }, 255);
    sc.stroke_rounded_rect(ax, ay, aw, ah, 8, BORDER_STRONG, 200);
    let alw = sc.measure_text(fonts, sub_btn_label, 11.5);
    sc.draw_text(fonts, sub_btn_label, ax + (aw - alw) / 2, ay + 17, 11.5, 0x93C5FD);

    // 4. Sidebar
    sc.fill_rect(0, 0, SIDEBAR_W, h, SIDEBAR_BG, 255);
    sc.fill_rect(SIDEBAR_W - 1, 0, 1, h, BORDER_SUBTLE, 255);
    if let Some(ico) = icons.get("rustx-store", card_ico_px) {
        sc.blit_rgba_scaled(16, 11, ico.width, ico.height, &ico.data);
    }
    sc.draw_text(fonts, "RustX Store", 62, 27, 15.0, TEXT_PRIMARY);
    let sub_pkg = format!("{} · {} apps", state.pkg_mgr.name().split(' ').next().unwrap_or("Linux"), state.catalog.apps.len());
    sc.draw_text(fonts, &sub_pkg, 62, 43, 10.5, TEXT_SECONDARY);
    sc.fill_rect(12, HEADER_H - 1, SIDEBAR_W - 24, 1, BORDER_SUBTLE, 255);

    sc.draw_text(fonts, "CATEGORIES", 16, 68, 10.0, TEXT_MUTED);
    for (idx, &cat) in Category::SIDEBAR_LIST.iter().enumerate() {
        let (bx, by, bw, bh) = cat_row_rect(idx);
        if idx == 10 {
            sc.fill_rect(14, by - 4, SIDEBAR_W - 28, 1, BORDER_SUBTLE, 255);
        }
        let active = state.category == cat;
        let hov = state.hover == HitZone::Category(idx);
        if active {
            sc.fill_vgradient_rounded_rect(bx, by, bw, bh, 7, ACCENT_BLUE, ACCENT_BLUE_DARK, 235);
        } else if hov {
            sc.fill_rounded_rect(bx, by, bw, bh, 7, 0x1E273B, 255);
        }
        if let Some(ico) = icons.get(cat.icon_name(), cat_ico_px) {
            sc.blit_rgba_scaled(bx + 8, by + 2, ico.width, ico.height, &ico.data);
        }
        let col = if active { TEXT_PRIMARY } else { TEXT_SECONDARY };
        sc.draw_text(fonts, cat.label(), bx + 28, by + 14, 11.5, col);
        let cnt = state.category_count(cat);
        if cnt > 0 || (cat != Category::AptSearch && cat != Category::Updates) {
            let cs = cnt.to_string();
            let cw = sc.measure_text(fonts, &cs, 10.5);
            sc.draw_text(
                fonts,
                &cs,
                bx + bw - cw - 8,
                by + 14,
                10.5,
                if active { 0xDBEAFE } else { TEXT_MUTED },
            );
        }
    }

    sc.draw_text(fonts, "1-CLICK BUNDLES", 16, 370, 10.0, TEXT_MUTED);
    for (b_idx, bundle) in state.catalog.bundles.iter().enumerate() {
        let Some((bx, by, bw, bh)) = bundle_row_rect(b_idx, h) else {
            break;
        };
        let active = state.is_bundle_fully_selected(b_idx);
        let hov = state.hover == HitZone::Bundle(b_idx);
        let (bg, brd) = if active {
            (0x1D3359, ACCENT_BLUE)
        } else if hov {
            (0x1E2638, BORDER_STRONG)
        } else {
            (0x151B29, BORDER_SUBTLE)
        };
        sc.fill_rounded_rect(bx, by, bw, bh, 8, bg, 255);
        sc.stroke_rounded_rect(bx, by, bw, bh, 8, brd, 200);
        let bcol = parse_hex_color(&bundle.color);
        sc.fill_circle(bx + 12, by + 15, 3.5, bcol, 255);
        let bname = sc.truncate_text(fonts, &bundle.name, 11.5, bw - 50);
        sc.draw_text(fonts, &bname, bx + 22, by + 18, 11.5, TEXT_PRIMARY);
        let bsub = sc.truncate_text(fonts, &format!("{} apps · {}", bundle.apps.len(), bundle.desc), 10.0, bw - 28);
        sc.draw_text(fonts, &bsub, bx + 22, by + 34, 10.0, TEXT_MUTED);
    }

    // 5. Log drawer (above footer if expanded)
    if state.show_logs {
        let dy = content_bot;
        sc.fill_rect(SIDEBAR_W, dy, w - SIDEBAR_W, LOG_DRAWER_H, 0x090C12, 255);
        sc.fill_rect(SIDEBAR_W, dy, w - SIDEBAR_W, 1, BORDER_STRONG, 255);
        sc.draw_text(fonts, "Install / System Output Log", SIDEBAR_W + 16, dy + 22, 11.5, TEXT_SECONDARY);
        let close_hov = state.hover == HitZone::LogClose;
        sc.fill_rounded_rect(w - 82, dy + 8, 66, 22, 6, if close_hov { 0x2E3B56 } else { 0x1B2334 }, 255);
        let clw = sc.measure_text(fonts, "Hide", 11.0);
        sc.draw_text(fonts, "Hide", w - 82 + (66 - clw) / 2, dy + 23, 11.0, TEXT_PRIMARY);

        let visible_lines = 8usize;
        let skip = state.logs.len().saturating_sub(visible_lines);
        for (i, line) in state.logs.iter().skip(skip).enumerate() {
            let ly = dy + 44 + (i as i32) * 16;
            let disp = sc.truncate_text(fonts, line, 11.0, w - SIDEBAR_W - 32);
            sc.draw_text(fonts, &disp, SIDEBAR_W + 16, ly, 11.0, 0xCBD5E1);
        }
    }

    // 6. Sticky Footer Action Bar
    let fy = h - FOOTER_H;
    sc.fill_rect(SIDEBAR_W, fy, w - SIDEBAR_W, FOOTER_H, HEADER_BG, 255);
    sc.fill_rect(SIDEBAR_W, fy, w - SIDEBAR_W, 1, BORDER_SUBTLE, 255);

    if state.busy {
        let total = state.progress_total.max(1);
        let frac = (state.progress_done as f32 / total as f32).clamp(0.05, 1.0);
        let bar_w = (w - SIDEBAR_W - 140).max(120);
        let stage = sc.truncate_text(fonts, &state.stage, 12.0, bar_w);
        sc.draw_text(fonts, &stage, SIDEBAR_W + 16, fy + 22, 12.0, TEXT_PRIMARY);
        sc.fill_rounded_rect(SIDEBAR_W + 16, fy + 33, bar_w, 8, 4, 0x1D2536, 255);
        sc.fill_rounded_rect(
            SIDEBAR_W + 16,
            fy + 33,
            ((bar_w as f32) * frac).round() as i32,
            8,
            4,
            ACCENT_BLUE,
            255,
        );

        let lhov = state.hover == HitZone::FooterLogs;
        sc.fill_rounded_rect(w - 96, fy + 10, 76, 36, 10, if lhov { 0x2B3854 } else { 0x1D2638 }, 255);
        sc.stroke_rounded_rect(w - 96, fy + 10, 76, 36, 10, BORDER_STRONG, 210);
        let ltxt = if state.show_logs { "Logs v" } else { "Logs ^" };
        let ltw = sc.measure_text(fonts, ltxt, 12.0);
        sc.draw_text(fonts, ltxt, w - 96 + (76 - ltw) / 2, fy + 32, 12.0, TEXT_PRIMARY);
    } else {
        let q_cnt = state.total_queued();
        let (msg, msg_col) = if let Some((ok, ref s)) = state.status_msg {
            (s.clone(), if ok { 0x34D399 } else { DANGER_TEXT })
        } else if q_cnt > 0 {
            (format!("{} app(s) queued for batch install", q_cnt), 0x93C5FD)
        } else {
            (
                format!("{} of {} curated apps installed", state.installed.len(), state.catalog.apps.len()),
                TEXT_SECONDARY,
            )
        };
        let max_msg = (w - SIDEBAR_W - if q_cnt > 0 { 380 } else { 300 }).max(80);
        let disp_msg = sc.truncate_text(fonts, &msg, 12.5, max_msg);
        sc.draw_text(fonts, &disp_msg, SIDEBAR_W + 16, fy + 32, 12.5, msg_col);

        let log_x0 = if q_cnt > 0 { w - 356 } else { w - 280 };
        let lhov = state.hover == HitZone::FooterLogs;
        sc.fill_rounded_rect(log_x0, fy + 10, 76, 36, 10, if lhov { 0x2B3854 } else { 0x1B2334 }, 255);
        sc.stroke_rounded_rect(log_x0, fy + 10, 76, 36, 10, BORDER_SUBTLE, 200);
        let ltw = sc.measure_text(fonts, "Logs", 12.0);
        sc.draw_text(fonts, "Logs", log_x0 + (76 - ltw) / 2, fy + 32, 12.0, TEXT_SECONDARY);

        if q_cnt > 0 {
            let chov = state.hover == HitZone::FooterClear;
            sc.fill_rounded_rect(w - 270, fy + 10, 70, 36, 10, if chov { 0x2B3854 } else { 0x1D2638 }, 255);
            sc.stroke_rounded_rect(w - 270, fy + 10, 70, 36, 10, BORDER_STRONG, 200);
            let ctw = sc.measure_text(fonts, "Clear", 12.0);
            sc.draw_text(fonts, "Clear", w - 270 + (70 - ctw) / 2, fy + 32, 12.0, TEXT_PRIMARY);
        }

        let ihov = state.hover == HitZone::FooterInstall;
        let (itop, ibot, icap) = if q_cnt > 0 {
            (
                if ihov { 0x4F90FA } else { ACCENT_BLUE },
                ACCENT_BLUE_DARK,
                format!("Install Selected ({})", q_cnt),
            )
        } else {
            (0x1D2536, 0x161D2B, "Select Apps to Install".to_string())
        };
        sc.fill_vgradient_rounded_rect(w - 190, fy + 10, 174, 36, 10, itop, ibot, 255);
        if q_cnt == 0 {
            sc.stroke_rounded_rect(w - 190, fy + 10, 174, 36, 10, BORDER_SUBTLE, 200);
        }
        let itw = sc.measure_text(fonts, &icap, 12.5);
        sc.draw_text(
            fonts,
            &icap,
            w - 190 + (174 - itw) / 2,
            fy + 32,
            12.5,
            if q_cnt > 0 { TEXT_PRIMARY } else { TEXT_MUTED },
        );
    }
}
