use rustx_common::gfx::{scale_u32, Canvas, FontCache, ScaledCanvas};
use rustx_common::icons::{draw_icon_badge, draw_icon_btn, draw_icon_input, draw_symbol_state, Symbol};
use rustx_common::motion::{load_reduced_motion, SpringPool};
use rustx_common::theme::{self as th, adwaita, AccentPalette};
use rustx_common::ui::{
    draw_btn, draw_danger_btn, draw_modal_surface, draw_primary_btn, draw_progress_bar,
    draw_spinner, Rect,
};
use crate::catalog::{parse_hex_color, Catalog, Category, InstalledPkgMeta, StoreApp};
use crate::icons::IconCache;
use crate::installer::{AptSearchHit, PkgMgr, UpgradablePkg};
use std::collections::{HashMap, HashSet};

pub const BASE_W: u32 = 980;
pub const BASE_H: u32 = 612;

pub const SP_CAT_IND_Y: u64 = 1;
pub const SP_LOG_DRAWER_T: u64 = 2;
pub const SP_MODAL_POP: u64 = 3;
pub const SP_BTN_PRESS: u64 = 4;

const HEADER_H: i32 = 64;
const SUBBAR_H: i32 = 44;
const SIDEBAR_W: i32 = 224;
const FOOTER_H: i32 = 56;
const LOG_DRAWER_H: i32 = 176;
const GRID_PAD: i32 = 16;
const CARD_H: i32 = 128;
const CARD_GAP: i32 = 12;
const CARD_PAD: i32 = 18;
const CARD_ACTION_Y: i32 = 82;
const CARD_ACTION_H: i32 = 28;
const BUNDLES_Y: i32 = 452;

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
    CancelRemove,
    ConfirmRemove,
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
    pub pending_remove: Option<StoreApp>,
    pub progress_done: usize,
    pub progress_total: usize,
    pub stage: String,
    pub status_msg: Option<(bool, String)>,
    pub logs: Vec<String>,
    pub show_logs: bool,
    pub accent: AccentPalette,
    pub win_w: i32,
    pub win_h: i32,
    pub pressed: HitZone,
    pub springs: SpringPool,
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
            pending_remove: None,
            progress_done: 0,
            progress_total: 0,
            stage: String::new(),
            status_msg: None,
            logs: Vec::new(),
            show_logs: false,
            accent: th::load_active_theme(None),
            win_w,
            win_h,
            pressed: HitZone::None,
            springs: {
                let mut sp = SpringPool::with_reduced_motion(load_reduced_motion());
                let (_, by, _, _) = cat_row_rect(0);
                sp.snap(SP_CAT_IND_Y, by as f32);
                sp.snap(SP_LOG_DRAWER_T, 0.0);
                sp.snap(SP_MODAL_POP, 1.0);
                sp.snap(SP_BTN_PRESS, 0.0);
                sp
            },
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
    let (rx, _, _, _) = refresh_btn_rect(win_w);
    let area_x = SIDEBAR_W + 16;
    let avail = (rx - area_x - 12).max(0);
    let sw = avail.min(440);
    let sx = area_x + (avail - sw) / 2;
    (sx, 14, sw, 36)
}

fn refresh_btn_rect(win_w: i32) -> (i32, i32, i32, i32) {
    let right = (win_w - 16).max(0);
    let width = (right - SIDEBAR_W).clamp(0, 88);
    (right - width, 14, width, 36)
}

fn sub_action_rect(win_w: i32) -> (i32, i32, i32, i32) {
    let right = (win_w - 16).max(0);
    let width = (right - SIDEBAR_W).clamp(0, 152);
    (right - width, HEADER_H + 8, width, 28)
}

pub fn cat_row_rect(idx: usize) -> (i32, i32, i32, i32) {
    let extra = if idx >= 10 { 8 } else { 0 };
    (12, 86 + (idx as i32) * 25 + extra, SIDEBAR_W - 24, 23)
}

fn bundle_row_rect(idx: usize, win_h: i32) -> Option<(i32, i32, i32, i32)> {
    let h = 44;
    let gap = 6;
    let y = BUNDLES_Y + (idx as i32) * (h + gap);
    if y + h > win_h - 8 {
        return None;
    }
    Some((10, y, SIDEBAR_W - 20, h))
}

fn remove_dialog(w: i32, h: i32) -> (Rect, Rect, Rect) {
    let r = Rect::centered((w, h), ((w - 16).clamp(210, 420), 154));
    let cancel = Rect::new(r.x + r.width - 192, r.y + 108, 80, 30);
    let confirm = Rect::new(r.x + r.width - 100, r.y + 108, 84, 30);
    (r, cancel, confirm)
}

pub fn hit_test(state: &StoreState, lx: i32, ly: i32) -> HitZone {
    let w = state.win_w;
    let h = state.win_h;
    if lx < 0 || ly < 0 || lx >= w || ly >= h {
        return HitZone::None;
    }
    if state.pending_remove.is_some() {
        let (_, cancel, confirm) = remove_dialog(w, h);
        return if cancel.contains(lx, ly) {
            HitZone::CancelRemove
        } else if confirm.contains(lx, ly) {
            HitZone::ConfirmRemove
        } else {
            HitZone::None
        };
    }

    // 1. Header bar
    if ly < HEADER_H {
        let (sx, sy, sw, sh) = search_box_rect(w);
        if lx >= sx && lx < sx + sw && ly >= sy && ly < sy + sh {
            return HitZone::SearchBox;
        }
        let (rx, ry, rw, rh) = refresh_btn_rect(w);
        if !state.busy && lx >= rx && lx < rx + rw && ly >= ry && ly < ry + rh {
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
            if state.busy { break; }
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
        if !state.busy && !state.updates_checking && state.total_queued() > 0 && lx >= w - 190 && lx < w - 16 && ly >= h - 46 && ly < h - 10 {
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
    if state.busy
        || (state.category == Category::AptSearch && state.apt_searching)
        || (state.category == Category::Updates && state.updates_checking)
    {
        return HitZone::None;
    }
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
                let by = y + CARD_ACTION_Y;
                if (by..by + CARD_ACTION_H).contains(&ly) {
                    if (x + CARD_PAD..x + CARD_PAD + 78).contains(&lx) {
                        return HitZone::CardLaunch(app_idx);
                    }
                    if !state.updates_checking && (x + card_w - CARD_PAD - 72..x + card_w - CARD_PAD).contains(&lx) {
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
    let accent = state.accent;
    let is_inst = state.installed.contains(&app.id);
    let is_queued = state.queued.contains(&app.id);
    let card_hover = state.hover == HitZone::CardToggle(app_idx)
        || state.hover == HitZone::CardLaunch(app_idx)
        || state.hover == HitZone::CardRemove(app_idx);

    let shade = if accent.is_light() { 0x000000 } else { 0xFFFFFF };
    let card_bg = accent.surface_elevated;
    if is_queued {
        sc.fill_rounded_rect(x, y, w, CARD_H, adwaita::RADIUS_MD, accent.soft_bg, 255);
        sc.stroke_rounded_rect(x, y, w, CARD_H, adwaita::RADIUS_MD, accent.primary, 175);
    } else if card_hover {
        sc.fill_rounded_rect(
            x,
            y,
            w,
            CARD_H,
            adwaita::RADIUS_MD,
            th::state_layer(card_bg, shade, 4),
            255,
        );
        sc.stroke_rounded_rect(x, y, w, CARD_H, adwaita::RADIUS_MD, shade, 26);
    } else {
        sc.fill_rounded_rect(x, y, w, CARD_H, adwaita::RADIUS_MD, card_bg, 255);
        sc.stroke_rounded_rect(x, y, w, CARD_H, adwaita::RADIUS_MD, shade, 18);
    }

    // Real SVG/PNG app icon
    let icon_key = if !app.icon.is_empty() {
        app.icon.as_str()
    } else {
        app.id.as_str()
    };
    if let Some(ico) = icons.get(icon_key, ico_px) {
        sc.blit_rgba_scaled(x + CARD_PAD, y + 16, ico.width, ico.height, &ico.data);
    } else {
        let badge_col = parse_hex_color(&app.color);
        let badge_ink = if th::relative_luminance(badge_col) > 0.20 {
            th::BADGE_INK
        } else {
            adwaita::dark::ACCENT_FG_COLOR
        };
        sc.fill_rounded_rect(x + CARD_PAD, y + 16, 36, 36, adwaita::RADIUS_SM, badge_col, 255);
        let bw = sc.measure_text_bold(fonts, &app.badge, 12.5);
        sc.draw_text_bold(
            fonts,
            &app.badge,
            x + CARD_PAD + (36 - bw) / 2,
            y + 39,
            12.5,
            badge_ink,
        );
    }

    // Subtle status pill (top-right)
    let success_bg = if accent.is_light() {
        th::adwaita::light::SUCCESS_SUBTLE_BG
    } else {
        th::adwaita::dark::SUCCESS_SUBTLE_BG
    };
    let (tag_txt, tag_bg, tag_fg, dot_col, tag_brd) = if is_inst {
        ("Installed", success_bg, accent.success, Some(accent.success), false)
    } else if is_queued {
        ("Queued", accent.secondary_bg, accent.secondary_fg, Some(accent.secondary_fg), false)
    } else if app.source == "upstream" {
        ("Upstream", accent.bg_sidebar, accent.text_secondary, None, true)
    } else {
        ("APT", accent.bg_sidebar, accent.text_secondary, None, true)
    };
    let dot_pad = if dot_col.is_some() { 9 } else { 0 };
    let tag_w = sc.measure_text(fonts, tag_txt, 10.0) + 14 + dot_pad;
    let tag_x = x + w - CARD_PAD - tag_w;
    sc.fill_rounded_rect(tag_x, y + 14, tag_w, 20, adwaita::RADIUS_XS, tag_bg, 255);
    if tag_brd {
        sc.stroke_rounded_rect(tag_x, y + 14, tag_w, 20, adwaita::RADIUS_XS, accent.border_hairline, 200);
    }
    if let Some(dcol) = dot_col {
        sc.fill_circle(tag_x + 9, y + 24, 2.6, dcol, 255);
    }
    sc.draw_text(fonts, tag_txt, tag_x + 7 + dot_pad, y + 28, 10.0, tag_fg);

    // Name + description
    let title_max = (tag_x - (x + 64) - 8).max(0);
    let disp_name = sc.truncate_text_bold(fonts, &app.name, 16.0, title_max);
    sc.draw_text_bold(fonts, &disp_name, x + 64, y + 31, 16.0, accent.text_primary);
    let base_cat = if app.terminal { "Terminal / TUI" } else { &app.category };
    let meta_line = if is_inst {
        let meta = crate::installer::package_meta(app, state.pkg_mgr, &state.installed_meta);
        if let Some(m) = meta {
            let short_v: String = m.version.chars().take(12).collect();
            if m.size_kb == 0 {
                format!("{base_cat} · v{short_v}")
            } else {
                let mb = (m.size_kb as f32 / 1024.0).max(0.1);
                format!("{} · v{} · {:.1} MB", base_cat, short_v, mb)
            }
        } else {
            base_cat.to_string()
        }
    } else {
        base_cat.to_string()
    };
    let disp_cat = sc.truncate_text(fonts, &meta_line, 11.0, (w - 64 - CARD_PAD).max(40));
    sc.draw_text(fonts, &disp_cat, x + 64, y + 48, 11.0, accent.text_muted);

    let desc = sc.truncate_text(fonts, &app.desc, 12.0, (w - CARD_PAD * 2).max(40));
    sc.draw_text(fonts, &desc, x + CARD_PAD, y + 70, 12.0, accent.text_secondary);

    // Bottom flat action buttons
    let press_dy = (state.springs.get(SP_BTN_PRESS).clamp(0.0, 1.0) * 1.5).round() as i32;
    let by = y + CARD_ACTION_Y;
    let bx = x + CARD_PAD;
    if is_inst {
        let l_hover = state.hover == HitZone::CardLaunch(app_idx);
        let ly = if state.pressed == HitZone::CardLaunch(app_idx) { by + press_dy } else { by };
        draw_primary_btn(sc, fonts, bx, ly, 78, CARD_ACTION_H, "Launch", l_hover, accent);

        let r_hover = state.hover == HitZone::CardRemove(app_idx);
        let rx = x + w - CARD_PAD - 72;
        let ry = if state.pressed == HitZone::CardRemove(app_idx) { by + press_dy } else { by };
        draw_danger_btn(sc, fonts, rx, ry, 72, CARD_ACTION_H, "Remove", r_hover);
    } else if is_queued {
        let ty = if state.pressed == HitZone::CardToggle(app_idx) { by + press_dy } else { by };
        draw_primary_btn(sc, fonts, bx, ty, 114, CARD_ACTION_H, "Selected", state.hover == HitZone::CardToggle(app_idx), accent);
    } else {
        let ty = if state.pressed == HitZone::CardToggle(app_idx) { by + press_dy } else { by };
        draw_primary_btn(sc, fonts, bx, ty, 114, CARD_ACTION_H, "+ Add to Queue", state.hover == HitZone::CardToggle(app_idx), accent);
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
    let accent = state.accent;
    let is_queued = state.apt_queued.contains(&hit.pkg);
    let is_hover = state.hover == HitZone::AptToggle(idx);
    let shade = if accent.is_light() { 0x000000 } else { 0xFFFFFF };
    let card_bg = accent.surface_elevated;
    if is_queued {
        sc.fill_rounded_rect(x, y, w, CARD_H, adwaita::RADIUS_MD, accent.soft_bg, 255);
        sc.stroke_rounded_rect(x, y, w, CARD_H, adwaita::RADIUS_MD, accent.primary, 175);
    } else if is_hover {
        sc.fill_rounded_rect(
            x,
            y,
            w,
            CARD_H,
            adwaita::RADIUS_MD,
            th::state_layer(card_bg, shade, 4),
            255,
        );
        sc.stroke_rounded_rect(x, y, w, CARD_H, adwaita::RADIUS_MD, shade, 26);
    } else {
        sc.fill_rounded_rect(x, y, w, CARD_H, adwaita::RADIUS_MD, card_bg, 255);
        sc.stroke_rounded_rect(x, y, w, CARD_H, adwaita::RADIUS_MD, shade, 18);
    }

    if let Some(ico) = icons.get(&hit.pkg, ico_px) {
        sc.blit_rgba_scaled(x + CARD_PAD, y + 16, ico.width, ico.height, &ico.data);
    } else if let Some(ico) = icons.get("cat-apt", ico_px) {
        sc.blit_rgba_scaled(x + CARD_PAD, y + 16, ico.width, ico.height, &ico.data);
    }

    let title = sc.truncate_text_bold(fonts, &hit.pkg, 16.0, (w - 144).max(40));
    sc.draw_text_bold(fonts, &title, x + 60, y + 35, 16.0, accent.text_primary);

    let is_inst = hit.desc.starts_with("[Installed]");
    if is_inst {
        let success_bg = if accent.is_light() {
            th::adwaita::light::SUCCESS_SUBTLE_BG
        } else {
            th::adwaita::dark::SUCCESS_SUBTLE_BG
        };
        let tw = sc.measure_text(fonts, "Installed", 10.0) + 23;
        let tx = x + w - 14 - tw;
        sc.fill_rounded_rect(tx, y + 13, tw, 20, adwaita::RADIUS_XS, success_bg, 255);
        sc.fill_circle(tx + 9, y + 23, 2.6, accent.success, 255);
        sc.draw_text(fonts, "Installed", tx + 16, y + 27, 10.0, accent.success);
    }

    let desc = sc.truncate_text(fonts, &hit.desc, 12.0, (w - CARD_PAD * 2).max(40));
    sc.draw_text(fonts, &desc, x + CARD_PAD, y + 66, 12.0, accent.text_secondary);

    let label = if is_queued { "Selected" } else { "+ Add Package" };
    let press_dy = (state.springs.get(SP_BTN_PRESS).clamp(0.0, 1.0) * 1.5).round() as i32;
    let by = y + CARD_ACTION_Y + if state.pressed == HitZone::AptToggle(idx) { press_dy } else { 0 };
    draw_primary_btn(sc, fonts, x + CARD_PAD, by, 114, CARD_ACTION_H, label, is_hover, accent);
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
    let accent = state.accent;
    let is_queued = state.updates_queued.contains(&upd.pkg);
    let is_hover = state.hover == HitZone::UpdateToggle(idx);
    let shade = if accent.is_light() { 0x000000 } else { 0xFFFFFF };
    let card_bg = accent.surface_elevated;
    if is_queued {
        sc.fill_rounded_rect(x, y, w, CARD_H, adwaita::RADIUS_MD, accent.soft_bg, 255);
        sc.stroke_rounded_rect(x, y, w, CARD_H, adwaita::RADIUS_MD, accent.primary, 175);
    } else if is_hover {
        sc.fill_rounded_rect(
            x,
            y,
            w,
            CARD_H,
            adwaita::RADIUS_MD,
            th::state_layer(card_bg, shade, 4),
            255,
        );
        sc.stroke_rounded_rect(x, y, w, CARD_H, adwaita::RADIUS_MD, shade, 26);
    } else {
        sc.fill_rounded_rect(x, y, w, CARD_H, adwaita::RADIUS_MD, card_bg, 255);
        sc.stroke_rounded_rect(x, y, w, CARD_H, adwaita::RADIUS_MD, shade, 18);
    }

    if let Some(ico) = icons.get(&upd.pkg, ico_px) {
        sc.blit_rgba_scaled(x + CARD_PAD, y + 16, ico.width, ico.height, &ico.data);
    } else if let Some(ico) = icons.get("preferences-system", ico_px) {
        sc.blit_rgba_scaled(x + CARD_PAD, y + 16, ico.width, ico.height, &ico.data);
    }

    let title = sc.truncate_text_bold(fonts, &upd.pkg, 16.0, (w - 144).max(40));
    sc.draw_text_bold(fonts, &title, x + 60, y + 35, 16.0, accent.text_primary);

    let tw = sc.measure_text(fonts, "Update", 10.0) + 14;
    let tx = x + w - CARD_PAD - tw;
    sc.fill_rounded_rect(tx, y + 16, tw, 20, adwaita::RADIUS_XS, accent.tertiary_bg, 255);
    sc.draw_text(fonts, "Update", tx + 7, y + 30, 10.0, accent.tertiary_fg);

    let ver_line = if upd.current_ver.is_empty() {
        format!("Available: {}", upd.new_ver)
    } else {
        format!("{} -> {}", upd.current_ver, upd.new_ver)
    };
    let vdesc = sc.truncate_text(fonts, &ver_line, 12.0, (w - CARD_PAD * 2).max(40));
    sc.draw_text(fonts, &vdesc, x + CARD_PAD, y + 66, 12.0, accent.text_secondary);

    let label = if is_queued { "Queued" } else { "+ Queue Update" };
    let press_dy = (state.springs.get(SP_BTN_PRESS).clamp(0.0, 1.0) * 1.5).round() as i32;
    let by = y + CARD_ACTION_Y + if state.pressed == HitZone::UpdateToggle(idx) { press_dy } else { 0 };
    draw_primary_btn(sc, fonts, x + CARD_PAD, by, 126, CARD_ACTION_H, label, is_hover, accent);
}

pub fn draw_ui(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    state: &StoreState,
    scale: f32,
    progress_phase: f32,
) {
    let accent = state.accent;
    let w = state.win_w;
    let h = state.win_h;
    let content_bot = state.content_bottom();
    let (cx0, cy0, _, card_w, cols) = state.grid_metrics();

    let card_ico_px = scale_u32(36, scale);
    let apt_ico_px = scale_u32(30, scale);

    let mut sc = ScaledCanvas::new(canvas, scale);

    // 1. Main grid background
    sc.fill_rect(SIDEBAR_W, cy0, w - SIDEBAR_W, content_bot - cy0, accent.bg_base, 255);

    // 2. Card grid
    if state.category == Category::AptSearch {
        if state.apt_searching {
            draw_spinner(&mut sc, cx0 + 20, cy0 + 31, 9.0, progress_phase, accent);
            sc.draw_text(fonts, "Searching APT package index...", cx0 + 38, cy0 + 36, 13.5, accent.text_secondary);
        } else if state.apt_results.is_empty() {
            let hint = if state.query.trim().is_empty() {
                "Type a package keyword above and press Enter (or click Search APT)"
            } else {
                "Press Enter or click Search APT to query Debian packages"
            };
            draw_empty_state(&mut sc, fonts, SIDEBAR_W, cy0, w - SIDEBAR_W, content_bot - cy0, Symbol::Search, "Search APT Repositories", hint, accent);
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
            draw_spinner(&mut sc, cx0 + 20, cy0 + 31, 9.0, progress_phase, accent);
            sc.draw_text(fonts, "Checking system repositories for available updates...", cx0 + 38, cy0 + 36, 13.5, accent.text_secondary);
        } else if state.updates.is_empty() {
            let (title, msg) = if state.updates_checked_once {
                ("System Is Up to Date", "All installed packages are at their latest version")
            } else {
                ("Check for Updates", "Click Check Updates above to scan for upgradable packages")
            };
            draw_empty_state(&mut sc, fonts, SIDEBAR_W, cy0, w - SIDEBAR_W, content_bot - cy0, Symbol::Check, title, msg, accent);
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
            draw_empty_state(&mut sc, fonts, SIDEBAR_W, cy0, w - SIDEBAR_W, content_bot - cy0, Symbol::Grid, "No Matching Apps", "Try a different keyword or select another category", accent);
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

    // Slim 4px Scrollbar
    let max_sc = state.max_scroll();
    if max_sc > 0 {
        let track_h = (content_bot - cy0 - 16).max(32);
        let thumb_h = ((track_h as f32) * (track_h as f32 / (track_h + max_sc) as f32))
            .max(28.0)
            .min(track_h as f32) as i32;
        let thumb_y = cy0 + 8 + ((track_h - thumb_h) as f32 * (state.scroll_y as f32 / max_sc as f32)) as i32;
        sc.fill_rounded_rect(w - 10, cy0 + 8, 4, track_h, 2, accent.bg_sidebar, 255);
        let thumb_col = if state.hover == HitZone::ScrollbarTrack {
            accent.primary
        } else {
            accent.border_subtle
        };
        sc.fill_rounded_rect(w - 10, thumb_y, 4, thumb_h, 2, thumb_col, 235);
    }

    // 3. Seamless flat headerbar + sub-bar
    sc.fill_rect(SIDEBAR_W, 0, w - SIDEBAR_W, cy0, accent.bg_base, 255);

    // Centered GtkSearchEntry
    let (sx, sy, sw, sh) = search_box_rect(w);
    if sw > 0 {
        let placeholder = if state.category == Category::AptSearch {
            "Search full Debian APT repository & press Enter...".to_string()
        } else {
            format!("Search {} apps by name, keyword, or tool...", state.catalog.apps.len())
        };
        draw_icon_input(&mut sc, fonts, Rect::new(sx, sy, sw, sh), &state.query, &placeholder, Symbol::Search, state.search_focused, accent);
    }

    // Refresh button
    let (rx, ry, rw, rh) = refresh_btn_rect(w);
    let r_hov = state.hover == HitZone::RefreshBtn;
    draw_icon_btn(&mut sc, fonts, Rect::new(rx, ry, rw, rh), "Refresh", Symbol::Refresh, r_hov, false, accent);

    // Sub-bar label & bordered action button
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
    let (ax, ay, aw, ah) = sub_action_rect(w);
    let sub_x = SIDEBAR_W + CARD_PAD;
    let sub_title = sc.truncate_text_bold(fonts, &sub_title, 18.0, (ax - sub_x - 12).max(0));
    sc.draw_text_bold(fonts, &sub_title, sub_x, HEADER_H + 27, 18.0, accent.text_primary);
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
    if aw > 12 {
        let label = sc.truncate_text(fonts, sub_btn_label, 11.5, aw - 12);
        draw_btn(&mut sc, fonts, ax, ay, aw, ah, &label, sub_hov, false, accent);
    }

    // 4. Full-height minimal navigation sidebar
    let shade = if accent.is_light() { 0x000000 } else { 0xFFFFFF };
    sc.fill_rect(0, 0, SIDEBAR_W, h, accent.bg_sidebar, 255);
    sc.fill_rect(SIDEBAR_W - 1, 0, 1, h, shade, 18);
    // Integrated sidebar headerbar: store icon left, bold centered title
    if let Some(ico) = icons.get("rustx-store", scale_u32(28, scale)) {
        sc.blit_rgba_scaled(16, 18, ico.width, ico.height, &ico.data);
    }
    let store_t = "Store";
    let stw = sc.measure_text_bold(fonts, store_t, 14.5);
    sc.draw_text_bold(fonts, store_t, (SIDEBAR_W - stw) / 2, 37, 14.5, accent.text_primary);
    let sub_pkg = format!("{} apps", state.catalog.apps.len());
    let spw = sc.measure_text(fonts, &sub_pkg, 10.5);
    sc.draw_text(fonts, &sub_pkg, SIDEBAR_W - spw - 14, 36, 10.5, accent.text_muted);

    // Subtle horizontal section divider below header & before Installed/APT/Updates
    sc.draw_text_bold(fonts, "Categories", 18, 78, 12.0, accent.text_secondary);
    let ind_y = state.springs.get_or(SP_CAT_IND_Y, cat_row_rect(0).1 as f32).round() as i32;
    let clamped_ind_y = ind_y.clamp(86, cat_row_rect(Category::SIDEBAR_LIST.len().saturating_sub(1)).1);
    let sel_row_bg = th::state_layer(accent.bg_sidebar, shade, 8);
    sc.fill_rounded_rect(12, clamped_ind_y, SIDEBAR_W - 24, 23, adwaita::RADIUS_SM, sel_row_bg, 255);
    let div_y = cat_row_rect(10).1 - 5;
    sc.fill_rect(14, div_y, SIDEBAR_W - 28, 1, shade, 18);

    for (idx, &cat) in Category::SIDEBAR_LIST.iter().enumerate() {
        let (bx, by, bw, bh) = cat_row_rect(idx);
        let active = state.category == cat;
        let hov = state.hover == HitZone::Category(idx);
        if !active && hov {
            let hov_bg = th::state_layer(accent.bg_sidebar, shade, 5);
            sc.fill_rounded_rect(bx, by, bw, bh, adwaita::RADIUS_SM, hov_bg, 255);
        }
        let symbol = match cat {
            Category::All => Symbol::Grid,
            Category::Browsers => Symbol::Globe,
            Category::Dev => Symbol::Code,
            Category::Files => Symbol::Folder,
            Category::System => Symbol::Display,
            Category::Media => Symbol::Play,
            Category::Graphics => Symbol::Palette,
            Category::Office => Symbol::New,
            Category::Comms => Symbol::Chat,
            Category::Security => Symbol::Shield,
            Category::Installed => Symbol::Check,
            Category::AptSearch => Symbol::Search,
            Category::Updates => Symbol::Refresh,
        };
        let fg = if active { accent.text_primary } else { accent.text_secondary };
        draw_symbol_state(&mut sc, symbol, active, bx + 14, by + 11, 14, fg);
        sc.draw_text_w(fonts, cat.label(), bx + 30, by + 16, 12.0, accent.text_primary, active);
        let cnt = state.category_count(cat);
        if cnt > 0 || (cat != Category::AptSearch && cat != Category::Updates) {
            let cs = cnt.to_string();
            let cw = sc.measure_text_w(fonts, &cs, 10.5, active);
            sc.draw_text_w(
                fonts,
                &cs,
                bx + bw - cw - 8,
                by + 16,
                10.5,
                if active { accent.text_secondary } else { accent.text_muted },
                active,
            );
        }
    }

    sc.fill_rect(14, BUNDLES_Y - 26, SIDEBAR_W - 28, 1, shade, 18);
    sc.draw_text_bold(fonts, "1-click bundles", 18, BUNDLES_Y - 8, 12.0, accent.text_secondary);
    let bundle_bg = accent.surface_elevated;
    for (b_idx, bundle) in state.catalog.bundles.iter().enumerate() {
        let Some((bx, by, bw, bh)) = bundle_row_rect(b_idx, h) else {
            break;
        };
        let active = state.is_bundle_fully_selected(b_idx);
        let hov = state.hover == HitZone::Bundle(b_idx);
        if active {
            sc.fill_rounded_rect(bx, by, bw, bh, adwaita::RADIUS_MD, accent.soft_bg, 255);
            sc.stroke_rounded_rect(bx, by, bw, bh, adwaita::RADIUS_MD, accent.primary, 175);
        } else if hov {
            sc.fill_rounded_rect(bx, by, bw, bh, adwaita::RADIUS_MD, th::state_layer(bundle_bg, shade, 4), 255);
            sc.stroke_rounded_rect(bx, by, bw, bh, adwaita::RADIUS_MD, shade, 24);
        } else {
            sc.fill_rounded_rect(bx, by, bw, bh, adwaita::RADIUS_MD, bundle_bg, 255);
            sc.stroke_rounded_rect(bx, by, bw, bh, adwaita::RADIUS_MD, shade, 16);
        }
        let bcol = parse_hex_color(&bundle.color);
        sc.fill_circle(bx + 12, by + 14, 3.5, bcol, 255);
        let bname = sc.truncate_text_bold(fonts, &bundle.name, 12.5, bw - 30);
        sc.draw_text_bold(fonts, &bname, bx + 22, by + 18, 12.5, accent.text_primary);
        let bsub = sc.truncate_text(fonts, &format!("{} apps · {}", bundle.apps.len(), bundle.desc), 10.0, bw - 28);
        sc.draw_text(fonts, &bsub, bx + 22, by + 32, 10.0, accent.text_muted);
    }

    // 5. Collapsible Log Drawer (animated spring slide)
    let drawer_t = state.springs.get(SP_LOG_DRAWER_T).clamp(0.0, 1.0);
    let drawer_h = (LOG_DRAWER_H as f32 * drawer_t).round() as i32;
    if drawer_h > 2 {
        let dy = h - FOOTER_H - drawer_h;
        sc.fill_rect(SIDEBAR_W, dy, w - SIDEBAR_W, drawer_h, accent.bg_deep, 255);
        sc.fill_rect(SIDEBAR_W, dy, w - SIDEBAR_W, 1, accent.border_subtle, 255);
        if drawer_h >= 34 {
            sc.draw_text_bold(fonts, "Install / System Output Log", SIDEBAR_W + 16, dy + 22, 11.5, accent.text_secondary);
            let close_hov = state.hover == HitZone::LogClose;
            draw_btn(&mut sc, fonts, w - 82, dy + 6, 66, 24, "Hide", close_hov, false, accent);
        }
        let visible_lines = ((drawer_h - 44).max(0) / 16) as usize;
        if visible_lines > 0 {
            let skip = state.logs.len().saturating_sub(visible_lines);
            for (i, line) in state.logs.iter().skip(skip).enumerate() {
                let ly = dy + 44 + (i as i32) * 16;
                let disp = sc.truncate_text(fonts, line, 11.0, (w - SIDEBAR_W - 32).max(40));
                sc.draw_text(fonts, &disp, SIDEBAR_W + 16, ly, 11.0, accent.text_primary);
            }
        }
    }

    // 6. Sticky Footer Action Bar (seamless bg_base with subtle hairline)
    let fy = h - FOOTER_H;
    sc.fill_rect(SIDEBAR_W, fy, w - SIDEBAR_W, FOOTER_H, accent.bg_base, 255);
    sc.fill_rect(SIDEBAR_W, fy, w - SIDEBAR_W, 1, shade, 18);

    let press_dy = (state.springs.get(SP_BTN_PRESS).clamp(0.0, 1.0) * 1.5).round() as i32;
    if state.busy {
        let total = state.progress_total.max(1);
        let frac = (state.progress_done as f32 / total as f32).clamp(0.0, 1.0);
        let bar_w = (w - SIDEBAR_W - 140).max(120);
        let stage = sc.truncate_text_bold(fonts, &state.stage, 12.0, bar_w);
        sc.draw_text_bold(fonts, &stage, SIDEBAR_W + 16, fy + 22, 12.0, accent.text_primary);
        draw_progress_bar(&mut sc, SIDEBAR_W + 16, fy + 37, bar_w, frac, accent);

        let lhov = state.hover == HitZone::FooterLogs;
        let ltxt = if state.show_logs { "Logs v" } else { "Logs ^" };
        draw_btn(&mut sc, fonts, w - 96, fy + 10, 76, 36, ltxt, lhov, state.show_logs, accent);
    } else {
        let q_cnt = state.total_queued();
        let (msg, msg_col) = if let Some((ok, ref s)) = state.status_msg {
            (s.clone(), if ok { accent.success } else { accent.danger_fg })
        } else if q_cnt > 0 {
            (format!("{} app(s) queued for batch install", q_cnt), accent.soft_fg)
        } else {
            (
                format!("{} of {} curated apps installed", state.installed.len(), state.catalog.apps.len()),
                accent.text_secondary,
            )
        };
        let max_msg = (w - SIDEBAR_W - if q_cnt > 0 { 380 } else { 300 }).max(80);
        let disp_msg = sc.truncate_text(fonts, &msg, 12.5, max_msg);
        sc.draw_text(fonts, &disp_msg, SIDEBAR_W + 16, fy + 32, 12.5, msg_col);

        let log_x0 = if q_cnt > 0 { w - 356 } else { w - 280 };
        let lhov = state.hover == HitZone::FooterLogs;
        draw_btn(&mut sc, fonts, log_x0, fy + 10, 76, 36, "Logs", lhov, state.show_logs, accent);

        if q_cnt > 0 {
            let chov = state.hover == HitZone::FooterClear;
            draw_btn(&mut sc, fonts, w - 270, fy + 10, 70, 36, "Clear", chov, false, accent);
        }

        let ihov = state.hover == HitZone::FooterInstall;
        let iy = if state.pressed == HitZone::FooterInstall { fy + 10 + press_dy } else { fy + 10 };
        if state.updates_checking {
            let rx = w - 190;
            sc.fill_rounded_rect(rx, iy, 174, 36, adwaita::RADIUS_SM, accent.bg_sidebar, 255);
            sc.stroke_rounded_rect(rx, iy, 174, 36, adwaita::RADIUS_SM, accent.border_hairline, 120);
            let lbl = "Checking updates…";
            let tw = sc.measure_text_bold(fonts, lbl, 11.5);
            sc.draw_text_bold(fonts, lbl, rx + (174 - tw) / 2, iy + 22, 11.5, accent.text_muted);
        } else if q_cnt > 0 {
            let icap = format!("Install Selected ({})", q_cnt);
            draw_primary_btn(&mut sc, fonts, w - 190, iy, 174, 36, &icap, ihov, accent);
        } else {
            let rx = w - 190;
            sc.fill_rounded_rect(rx, iy, 174, 36, adwaita::RADIUS_SM, accent.bg_sidebar, 255);
            sc.stroke_rounded_rect(rx, iy, 174, 36, adwaita::RADIUS_SM, accent.border_hairline, 120);
            let lbl = "Select Apps to Install";
            let tw = sc.measure_text_bold(fonts, lbl, 11.5);
            sc.draw_text_bold(fonts, lbl, rx + (174 - tw) / 2, iy + 22, 11.5, accent.text_muted);
        }
    }
    if let Some(app) = &state.pending_remove {
        let modal_t = state.springs.get(SP_MODAL_POP).clamp(0.0, 1.0);
        let dy = ((1.0 - modal_t) * 8.0).round() as i32;
        let (mut r, mut cancel, mut confirm) = remove_dialog(w, h);
        r.y += dy;
        cancel.y += dy;
        confirm.y += dy;
        draw_modal_surface(&mut sc, (w, h), r, accent);
        let title = sc.truncate_text_bold(fonts, &format!("Remove {}?", app.name), 15., r.width - 32);
        sc.draw_text_bold(fonts, &title, r.x + 16, r.y + 32, 15., accent.text_primary);
        let description = sc.truncate_text(fonts, "This may also remove dependent packages.", 12., r.width - 32);
        sc.draw_text(fonts, &description, r.x + 16, r.y + 67, 12., accent.text_secondary);
        draw_btn(&mut sc, fonts, cancel.x, cancel.y, cancel.width, cancel.height, "Cancel",
            state.hover == HitZone::CancelRemove, false, accent);
        draw_danger_btn(&mut sc, fonts, confirm.x, confirm.y, confirm.width, confirm.height,
            "Remove", state.hover == HitZone::ConfirmRemove);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_empty_state(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    symbol: Symbol,
    title: &str,
    subtitle: &str,
    accent: AccentPalette,
) {
    let cx = x + w / 2;
    let cy = y + (h / 2).min(180);
    draw_icon_badge(
        sc,
        Rect::new(cx - 24, cy - 52, 48, 48),
        symbol,
        false,
        accent.surface_elevated,
        accent.text_muted,
        24,
    );
    let tw = sc.measure_text_bold(fonts, title, 15.0);
    sc.draw_text_bold(fonts, title, cx - tw / 2, cy + 20, 15.0, accent.text_primary);
    let sub = sc.truncate_text(fonts, subtitle, 12.0, (w - 48).max(40));
    let sw = sc.measure_text(fonts, &sub, 12.0);
    sc.draw_text(fonts, &sub, cx - sw / 2, cy + 40, 12.0, accent.text_secondary);
}

#[test]
fn confirmation_and_loading_block_underlying_actions() {
    let mut state = StoreState::new(crate::catalog::embedded_catalog(), HashSet::new(),
        HashMap::new(), PkgMgr::Apt, 980, 612);
    let (x, y, ..) = state.grid_metrics();
    assert!(matches!(hit_test(&state, x, y), HitZone::CardToggle(0)));
    state.pending_remove = Some(state.catalog.apps[0].clone());
    assert!(hit_test(&state, x, y) == HitZone::None);
    let (_, cancel, confirm) = remove_dialog(980, 612);
    assert!(hit_test(&state, cancel.x, cancel.y) == HitZone::CancelRemove);
    assert!(hit_test(&state, confirm.x, confirm.y) == HitZone::ConfirmRemove);
    state.pending_remove = None;
    state.category = Category::AptSearch;
    state.apt_results.push(AptSearchHit { pkg: "app".into(), desc: String::new() });
    assert!(hit_test(&state, x, y) == HitZone::AptToggle(0));
    state.apt_searching = true;
    assert!(hit_test(&state, x, y) == HitZone::None);
}
