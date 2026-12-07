use crate::apps::{
    color_for_name, command_exists, exec_binary_name, glyph_for_name, ids_match, AppEntry,
    IconCache, PinnedApp,
};
use crate::wm::WindowManager;
use rustx_common::gfx::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
use rustx_common::theme::{self as th, AccentPalette};
use x11rb::protocol::xproto::Window;

pub const TOP_BAR_TOP: u32 = th::BG_HEADER;
pub const TOP_BAR_BOT: u32 = th::BG_DEEP;
pub const TOP_BAR_BORDER: u32 = th::BORDER_HAIRLINE;
pub const PILL_BG: u32 = th::SURFACE;
pub const PILL_HOVER: u32 = th::SURFACE_ACTIVE;
pub const PILL_BORDER: u32 = th::BORDER_SUBTLE;
pub const SURFACE_TOP: u32 = th::SURFACE_ELEVATED;
pub const SURFACE_BOT: u32 = th::BG_SIDEBAR;
pub const SURFACE_BORDER: u32 = th::BORDER_STRONG;
pub const INPUT_BG: u32 = th::INPUT_BG;
pub const TEXT_PRIMARY: u32 = th::TEXT_PRIMARY;
pub const TEXT_SECONDARY: u32 = th::TEXT_SECONDARY;
pub const ACCENT_GREEN: u32 = th::SUCCESS;
pub const DANGER_RED: u32 = th::DANGER;

pub const TOP_BAR_H: u32 = 34;
pub const TOP_POW_W: i32 = 30;
pub const TOP_APPS_W: i32 = 34;
pub const TOP_TERM_W: i32 = 34;
pub const DOCK_H: u32 = 56;
pub const DOCK_TILE: i32 = 38;
pub const DOCK_PAD_X: i32 = 12;
pub const DOCK_GAP: i32 = 8;
pub const DOCK_DIV_GAP: i32 = 15;
pub const CTX_W: i32 = 204;
pub const CTX_HEADER_H: i32 = 33;
pub const CTX_ROW_H: i32 = 34;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BarHit {
    None,
    Activities,
    Workspace(u8),
    Restore,
    Clock,
    Term,
    Apps,
    Power,
}

#[derive(Clone, PartialEq, Eq)]
pub enum DockSlotKind {
    App,
    Launcher,
}

#[derive(Clone, PartialEq, Eq)]
pub struct DockSlot {
    pub id: String,
    pub name: String,
    pub glyph: String,
    pub icon_name: String,
    pub color: u32,
    pub exec: Option<String>,
    pub terminal: bool,
    pub pinned: bool,
    pub kind: DockSlotKind,
    pub windows: Vec<Window>,
    pub has_focused: bool,
    pub all_minimized: bool,
}

pub struct DockLayout {
    pub item_xs: Vec<Option<i32>>,
    pub dividers: Vec<i32>,
}

#[derive(Clone)]
pub enum CtxAction {
    FocusOrRestore(Window),
    Minimize(Window),
    NewWindow,
    TogglePin,
    CloseAll,
}

pub struct CtxMenuItem {
    pub label: String,
    pub action: CtxAction,
    pub danger: bool,
}

pub struct CtxMenuState {
    pub slot: DockSlot,
    pub items: Vec<CtxMenuItem>,
    pub w: u32,
    pub h: u32,
    pub scale: f32,
    pub hover: Option<usize>,
}

fn capitalize_label(raw: &str) -> String {
    let clean = raw.replace(['-', '_'], " ");
    let mut chars = clean.chars();
    match chars.next() {
        Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
        None => "Application".to_string(),
    }
}

fn slot_matches_client(
    slot: &DockSlot,
    wm_class: Option<&str>,
    wm_instance: Option<&str>,
    matched_app: Option<&AppEntry>,
) -> bool {
    if slot.kind != DockSlotKind::App || slot.id == "__rustx_settings__" {
        return false;
    }
    if let Some(app) = matched_app {
        if ids_match(&app.app_id(), &slot.id) {
            return true;
        }
    }
    for wkey in [wm_class, wm_instance].into_iter().flatten() {
        if ids_match(wkey, &slot.id) {
            return true;
        }
    }
    if let Some(exec) = &slot.exec {
        let bin = exec_binary_name(exec);
        if !bin.is_empty()
            && !matches!(
                bin.as_str(),
                "sh" | "bash" | "dash" | "env" | "flatpak" | "python" | "python3"
            )
        {
            for wkey in [wm_class, wm_instance].into_iter().flatten() {
                if ids_match(wkey, &bin) {
                    return true;
                }
            }
        }
    }
    false
}

pub fn build_dock_slots(pinned: &[PinnedApp], all_apps: &[AppEntry], wm: &WindowManager) -> Vec<DockSlot> {
    let mut slots: Vec<DockSlot> = pinned
        .iter()
        .map(|p| DockSlot {
            id: p.id.clone(),
            name: p.name.clone(),
            glyph: glyph_for_name(&p.name, &p.icon_name),
            icon_name: p.icon_name.clone(),
            color: p.color,
            exec: Some(p.exec.clone()),
            terminal: p.terminal,
            pinned: true,
            kind: DockSlotKind::App,
            windows: Vec::new(),
            has_focused: false,
            all_minimized: false,
        })
        .collect();

    for c in &wm.clients {
        if c.hidden || c.workspace != wm.current_workspace {
            continue;
        }
        if c.is_internal_settings {
            if let Some(slot) = slots.iter_mut().find(|s| {
                s.kind == DockSlotKind::App
                    && (s.id == "__rustx_settings__"
                        || s.exec.as_deref() == Some("__rustx_settings__"))
            }) {
                slot.windows.push(c.client);
            } else {
                slots.push(DockSlot {
                    id: "__rustx_settings__".to_string(),
                    name: "RustX Settings".to_string(),
                    glyph: "S".to_string(),
                    icon_name: "preferences-system".to_string(),
                    color: 0x5E5C64,
                    exec: Some("__rustx_settings__".to_string()),
                    terminal: false,
                    pinned: false,
                    kind: DockSlotKind::App,
                    windows: vec![c.client],
                    has_focused: false,
                    all_minimized: false,
                });
            }
            continue;
        }

        let matched_app = all_apps.iter().find(|a| {
            a.matches_window(c.wm_class.as_deref(), c.wm_instance.as_deref(), &c.title)
        });
        let wcls = c.wm_class.as_deref();
        let winst = c.wm_instance.as_deref();

        if let Some(slot) = slots
            .iter_mut()
            .find(|s| slot_matches_client(s, wcls, winst, matched_app))
        {
            slot.windows.push(c.client);
        } else if let Some(app) = matched_app {
            slots.push(DockSlot {
                id: app.app_id(),
                name: app.name.clone(),
                glyph: glyph_for_name(&app.name, &app.icon_name),
                icon_name: app.icon_name.clone(),
                color: app.color,
                exec: Some(app.exec.clone()),
                terminal: app.terminal,
                pinned: false,
                kind: DockSlotKind::App,
                windows: vec![c.client],
                has_focused: false,
                all_minimized: false,
            });
        } else {
            let key = c.wm_class.clone().or_else(|| c.wm_instance.clone());
            let id = key.clone().unwrap_or_else(|| format!("win:{}", c.client));
            let name = if !c.title.is_empty() && c.title != "Application" {
                c.title.clone()
            } else if let Some(k) = &key {
                capitalize_label(k)
            } else {
                "Application".to_string()
            };
            let icon_name = key.clone().unwrap_or_default();
            let exec = key
                .as_deref()
                .filter(|k| command_exists(k))
                .map(|k| k.to_string());
            slots.push(DockSlot {
                id,
                glyph: glyph_for_name(&name, &icon_name),
                color: color_for_name(&name),
                name,
                icon_name,
                exec,
                terminal: false,
                pinned: false,
                kind: DockSlotKind::App,
                windows: vec![c.client],
                has_focused: false,
                all_minimized: false,
            });
        }
    }

    for slot in &mut slots {
        if slot.windows.is_empty() {
            continue;
        }
        slot.windows.sort_unstable();
        slot.has_focused = wm.active.is_some_and(|a| slot.windows.contains(&a));
        slot.all_minimized = slot.windows.iter().all(|w| {
            wm.clients
                .iter()
                .find(|c| c.client == *w)
                .map(|c| c.minimized)
                .unwrap_or(false)
        });
    }

    slots.push(DockSlot {
        id: "__rustx_launcher__".to_string(),
        name: "Applications".to_string(),
        glyph: ":::".to_string(),
        icon_name: String::new(),
        color: 0x3B82F6,
        exec: None,
        terminal: false,
        pinned: false,
        kind: DockSlotKind::Launcher,
        windows: Vec::new(),
        has_focused: false,
        all_minimized: false,
    });

    slots
}

pub fn compute_dock_layout(slots: &[DockSlot], sw: u32, scale: f32) -> DockLayout {
    let mut item_xs = vec![None; slots.len()];
    let mut dividers = Vec::new();
    let app_count = slots.len().saturating_sub(1);
    let log_sw = ((sw as f32) / scale).floor() as i32;
    let max_content_w = (log_sw - DOCK_PAD_X * 2).max(DOCK_TILE);
    let launcher_reserve = DOCK_DIV_GAP + DOCK_TILE;

    let mut x = 0i32;
    let mut last_was_app = false;
    let mut last_pinned = false;

    for idx in 0..app_count {
        let needs_pin_div = last_was_app && last_pinned && !slots[idx].pinned;
        let adv = if !last_was_app {
            0
        } else if needs_pin_div {
            DOCK_DIV_GAP
        } else {
            DOCK_GAP
        };
        if x + adv + DOCK_TILE + launcher_reserve > max_content_w {
            break;
        }
        if needs_pin_div {
            dividers.push(x + 7);
        }
        x += adv;
        item_xs[idx] = Some(x);
        x += DOCK_TILE;
        last_was_app = true;
        last_pinned = slots[idx].pinned;
    }

    if let Some(last_idx) = slots.len().checked_sub(1) {
        if last_was_app {
            dividers.push(x + 7);
            x += DOCK_DIV_GAP;
        }
        item_xs[last_idx] = Some(x);
        x += DOCK_TILE;
    }

    let offset = ((log_sw - x) / 2).max(DOCK_PAD_X);
    for slot_x in item_xs.iter_mut().flatten() {
        *slot_x += offset;
    }
    for div_x in &mut dividers {
        *div_x += offset;
    }

    DockLayout { item_xs, dividers }
}

pub fn hit_dock_slot(layout: &DockLayout, mx: i32) -> Option<usize> {
    layout
        .item_xs
        .iter()
        .enumerate()
        .find_map(|(idx, ox)| ox.filter(|&x| (x - 4..=x + DOCK_TILE + 4).contains(&mx)).map(|_| idx))
}

fn top_bar_act_w(fonts: &mut FontCache, scale: f32) -> i32 {
    let tw = ((fonts.measure_text_bold("Activities", 12.5 * scale) as f32) / scale).round() as i32;
    (25 + tw + 13).clamp(88, 114)
}

pub fn top_bar_hit(
    fonts: &mut FontCache,
    scale: f32,
    log_sw: i32,
    clock_str: &str,
    min_count: usize,
    lx: i32,
) -> BarHit {
    let act_w = top_bar_act_w(fonts, scale);
    if (8..8 + act_w).contains(&lx) {
        return BarHit::Activities;
    }
    let ws_x0 = 8 + act_w + 8;
    for ws in 0..4u8 {
        let wx = ws_x0 + 3 + (ws as i32) * 24;
        if (wx..wx + 24).contains(&lx) {
            return BarHit::Workspace(ws);
        }
    }
    let ws_end = ws_x0 + 102;
    if min_count > 0 {
        let lbl = format!("Restore ({})", min_count);
        let rw = ((fonts.measure_text(&lbl, 12.0 * scale) as f32) / scale).round() as i32 + 18;
        if (ws_end + 6..ws_end + 6 + rw).contains(&lx) {
            return BarHit::Restore;
        }
    }

    let cw = ((fonts.measure_text_bold(clock_str, 13.0 * scale) as f32) / scale).round() as i32;
    let clock_pill_w = cw + 26;
    let clock_pill_x = (log_sw - clock_pill_w) / 2;
    if (clock_pill_x..clock_pill_x + clock_pill_w).contains(&lx) {
        return BarHit::Clock;
    }

    let pow_x = log_sw - 8 - TOP_POW_W;
    if (pow_x..pow_x + TOP_POW_W).contains(&lx) {
        return BarHit::Power;
    }
    let apps_x = pow_x - 6 - TOP_APPS_W;
    if (apps_x..apps_x + TOP_APPS_W).contains(&lx) {
        return BarHit::Apps;
    }
    let term_x = apps_x - 6 - TOP_TERM_W;
    if (term_x..term_x + TOP_TERM_W).contains(&lx) {
        return BarHit::Term;
    }
    BarHit::None
}

#[allow(clippy::too_many_arguments)]
pub fn draw_top_bar(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    scale: f32,
    hover: BarHit,
    launcher_open: bool,
    switcher_open: bool,
    cal_open: bool,
    power_open: bool,
    cur_ws: u8,
    ws_occ: [bool; 4],
    clock_str: &str,
    ram_str: &str,
    active_title: Option<&str>,
    active_icon: Option<&str>,
    minimized_count: usize,
    accent: AccentPalette,
) {
    let phys_w = canvas.width as i32;
    let phys_h = canvas.height as i32;
    let border_h = scale_i32(1, scale).max(1);
    canvas.fill_vgradient_rect(0, 0, phys_w, phys_h - border_h, TOP_BAR_TOP, TOP_BAR_BOT, 255);
    canvas.fill_rect(0, phys_h - border_h, phys_w, border_h, TOP_BAR_BORDER, 255);

    let act_w = top_bar_act_w(fonts, scale);
    let w = ((canvas.width as f32) / scale).round() as i32;
    let mut sc = ScaledCanvas::new(canvas, scale);

    let (act_top, act_bot, act_border) = if switcher_open {
        (accent.primary, accent.dark, accent.border)
    } else if hover == BarHit::Activities {
        (PILL_HOVER, th::SURFACE_ELEVATED, th::BORDER_STRONG)
    } else {
        (PILL_BG, th::BG_HEADER, PILL_BORDER)
    };
    sc.fill_vgradient_rounded_rect(8, 5, act_w, 24, 12, act_top, act_bot, 255);
    sc.stroke_rounded_rect(8, 5, act_w, 24, 12, act_border, 200);
    sc.fill_circle(21, 17, 3.4, if switcher_open { 0xFFFFFF } else { accent.primary }, 255);
    sc.draw_text_bold(fonts, "Activities", 31, 21, 12.5, if switcher_open { 0xFFFFFF } else { TEXT_PRIMARY });

    // Segmented Workspace Capsule (Workspaces 1-4)
    let ws_x0 = 8 + act_w + 8;
    let ws_group_w = 102;
    sc.fill_rounded_rect(ws_x0, 5, ws_group_w, 24, 12, INPUT_BG, 255);
    sc.stroke_rounded_rect(ws_x0, 5, ws_group_w, 24, 12, TOP_BAR_BORDER, 220);
    for ws in 0..4u8 {
        let wx = ws_x0 + 3 + (ws as i32) * 24;
        let is_cur = ws == cur_ws;
        if is_cur {
            sc.fill_vgradient_rounded_rect(wx + 1, 7, 22, 20, 9, accent.primary, accent.dark, 255);
            sc.draw_top_specular(wx + 1, 8, 22, 9, 0xFFFFFF, 34);
        } else {
            if hover == BarHit::Workspace(ws) {
                sc.fill_rounded_rect(wx + 1, 7, 22, 20, 9, PILL_HOVER, 255);
            }
            if ws_occ[ws as usize] {
                sc.fill_circle(wx + 19, 10, 2.0, ACCENT_GREEN, 255);
            }
        }
        let num = (ws + 1).to_string();
        let nw = sc.measure_text_w(fonts, &num, 11.5, is_cur);
        sc.draw_text_w(
            fonts,
            &num,
            wx + 1 + (22 - nw) / 2,
            21,
            11.5,
            if is_cur { 0xFFFFFF } else { TEXT_SECONDARY },
            is_cur,
        );
    }

    let mut left_x = ws_x0 + ws_group_w + 8;
    if minimized_count > 0 {
        let label = format!("Restore ({})", minimized_count);
        let bw = sc.measure_text(fonts, &label, 12.0) + 18;
        let bg = if hover == BarHit::Restore { PILL_HOVER } else { PILL_BG };
        sc.fill_rounded_rect(left_x, 5, bw, 24, 12, bg, 255);
        sc.stroke_rounded_rect(left_x, 5, bw, 24, 12, PILL_BORDER, 200);
        sc.draw_text(fonts, &label, left_x + 9, 21, 12.0, accent.soft_fg);
        left_x += bw + 8;
    }

    let cw = sc.measure_text_bold(fonts, clock_str, 13.0);
    let clock_pill_w = cw + 26;
    let clock_pill_x = (w - clock_pill_w) / 2;
    let clk_bg = if cal_open { accent.soft_bg } else if hover == BarHit::Clock { PILL_HOVER } else { th::BG_HEADER };
    sc.fill_rounded_rect(clock_pill_x, 5, clock_pill_w, 24, 12, clk_bg, 255);
    sc.stroke_rounded_rect(clock_pill_x, 5, clock_pill_w, 24, 12, if cal_open { accent.primary } else { TOP_BAR_BORDER }, 210);
    sc.draw_text_bold(fonts, clock_str, clock_pill_x + 13, 21, 13.0, TEXT_PRIMARY);

    if let Some(title) = active_title {
        let avail = clock_pill_x - left_x - 16;
        if avail > 72 {
            let disp = sc.truncate_text(fonts, title, 12.0, avail - 34);
            let tw = (sc.measure_text(fonts, &disp, 12.0) + 34).min(avail);
            sc.fill_rounded_rect(left_x, 5, tw, 24, 12, th::SURFACE, 255);
            sc.stroke_rounded_rect(left_x, 5, tw, 24, 12, TOP_BAR_BORDER, 190);
            let top_ico_px = scale_u32(15, scale);
            let ikey = active_icon.filter(|s| !s.is_empty()).unwrap_or("application-x-executable");
            if let Some(ico) = icons.get(ikey, top_ico_px) {
                sc.blit_rgba_scaled(left_x + 7, 9, ico.width, ico.height, &ico.data);
            } else {
                sc.fill_circle(left_x + 11, 17, 2.5, accent.primary, 255);
            }
            sc.draw_text(fonts, &disp, left_x + 26, 21, 12.0, TEXT_PRIMARY);
        }
    }

    // Power Icon Pill
    let mut rx = w - 8 - TOP_POW_W;
    let pow_bg = if power_open { accent.primary } else if hover == BarHit::Power { PILL_HOVER } else { PILL_BG };
    sc.fill_rounded_rect(rx, 5, TOP_POW_W, 24, 12, pow_bg, 255);
    sc.stroke_rounded_rect(rx, 5, TOP_POW_W, 24, 12, if power_open { accent.border } else { PILL_BORDER }, 200);
    let (pcx, pcy) = (rx + TOP_POW_W / 2, 17);
    let p_fg = if power_open { 0xFFFFFF } else { TEXT_PRIMARY };
    sc.fill_circle(pcx, pcy, 5.2, p_fg, 255);
    sc.fill_circle(pcx, pcy, 3.2, pow_bg, 255);
    sc.fill_rect(pcx - 2, pcy - 6, 4, 4, pow_bg, 255);
    sc.fill_rect(pcx - 1, pcy - 6, 2, 6, p_fg, 255);

    // App Launcher Grid Icon Pill (3x3 dots)
    rx -= 6 + TOP_APPS_W;
    let apps_bg = if launcher_open { accent.primary } else if hover == BarHit::Apps { PILL_HOVER } else { PILL_BG };
    sc.fill_rounded_rect(rx, 5, TOP_APPS_W, 24, 12, apps_bg, 255);
    sc.stroke_rounded_rect(rx, 5, TOP_APPS_W, 24, 12, if launcher_open { accent.border } else { PILL_BORDER }, 200);
    let a_fg = if launcher_open { 0xFFFFFF } else { TEXT_PRIMARY };
    let acx = rx + TOP_APPS_W / 2;
    for gy in -1i32..=1 {
        for gx in -1i32..=1 {
            sc.fill_circle(acx + gx * 4, 17 + gy * 4, 1.35, a_fg, 255);
        }
    }

    // Terminal Icon Pill (`>_` vector emblem)
    rx -= 6 + TOP_TERM_W;
    let term_bg = if hover == BarHit::Term { PILL_HOVER } else { PILL_BG };
    sc.fill_rounded_rect(rx, 5, TOP_TERM_W, 24, 12, term_bg, 255);
    sc.stroke_rounded_rect(rx, 5, TOP_TERM_W, 24, 12, if hover == BarHit::Term { th::BORDER_STRONG } else { PILL_BORDER }, 200);
    let tcx = rx + 11;
    for d in 0i32..=3 {
        sc.draw_stroke_dot(tcx + d, 14 + d, TEXT_PRIMARY, 255);
        sc.draw_stroke_dot(tcx + d, 20 - d, TEXT_PRIMARY, 255);
    }
    sc.fill_rect(tcx + 6, 19, 6, 2, accent.soft_fg, 255);

    // RAM Telemetry Pill
    if !ram_str.is_empty() {
        let rw = sc.measure_text(fonts, ram_str, 12.0) + 26;
        rx -= 8 + rw;
        sc.fill_rounded_rect(rx, 5, rw, 24, 12, th::SURFACE, 255);
        sc.stroke_rounded_rect(rx, 5, rw, 24, 12, TOP_BAR_BORDER, 190);
        sc.fill_circle(rx + 11, 17, 2.8, ACCENT_GREEN, 255);
        sc.draw_text(fonts, ram_str, rx + 19, 21, 12.0, TEXT_SECONDARY);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_dock(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    slots: &[DockSlot],
    layout: &DockLayout,
    scale: f32,
    hover_idx: Option<usize>,
    launcher_open: bool,
    accent: AccentPalette,
) {
    let w = canvas.width as i32;
    let h = canvas.height as i32;
    let border_h = scale_i32(1, scale).max(1);
    canvas.fill_rect(0, 0, w, border_h, TOP_BAR_BORDER, 255);
    canvas.fill_vgradient_rect(0, border_h, w, h - border_h, TOP_BAR_TOP, TOP_BAR_BOT, 255);
    canvas.fill_rect(0, border_h, w, border_h, 0xFFFFFF, 14);

    let ico_px = scale_u32(34, scale);
    let launch_ico_px = scale_u32(30, scale);
    let mut sc = ScaledCanvas::new(canvas, scale);

    for &div_x in &layout.dividers {
        sc.fill_rect(div_x, 14, 1, 28, PILL_BORDER, 210);
    }

    let tile = DOCK_TILE;
    let ty = 7i32;

    for (idx, slot) in slots.iter().enumerate() {
        let Some(x) = layout.item_xs.get(idx).copied().flatten() else {
            continue;
        };
        let is_hover = hover_idx == Some(idx);

        if slot.has_focused || (slot.kind == DockSlotKind::Launcher && launcher_open) {
            let (bg, border) = if is_hover {
                (th::SURFACE_ACTIVE, accent.border)
            } else {
                (accent.soft_bg, accent.primary)
            };
            sc.fill_rounded_rect(x - 4, ty - 2, tile + 8, tile + 4, 11, bg, 228);
            sc.stroke_rounded_rect(x - 4, ty - 2, tile + 8, tile + 4, 11, border, 175);
        } else if is_hover {
            sc.fill_rounded_rect(x - 4, ty - 2, tile + 8, tile + 4, 11, th::SURFACE_ACTIVE, 215);
            sc.stroke_rounded_rect(x - 4, ty - 2, tile + 8, tile + 4, 11, th::BORDER_STRONG, 180);
        } else if !slot.windows.is_empty() && !slot.all_minimized {
            sc.fill_rounded_rect(x - 4, ty - 2, tile + 8, tile + 4, 11, th::SURFACE, 150);
        }

        if slot.kind == DockSlotKind::Launcher {
            sc.fill_vgradient_rounded_rect(x, ty, tile, tile, 11, th::SURFACE_ELEVATED, th::BG_SIDEBAR, 255);
            sc.stroke_rounded_rect(x, ty, tile, tile, 11, th::BORDER_STRONG, 210);
            sc.draw_top_specular(x, ty + 1, tile, 11, 0xFFFFFF, 26);
            if let Some(ico) = icons.get("rustx-launcher", launch_ico_px) {
                sc.blit_rgba_scaled(x + 4, ty + 4, ico.width, ico.height, &ico.data);
            } else {
                for gy in 0..3 {
                    for gx in 0..3 {
                        sc.fill_circle(x + 11 + gx * 8, ty + 11 + gy * 8, 2.0, TEXT_PRIMARY, 255);
                    }
                }
            }
        } else if let Some(ico) = icons.get_first(&[&slot.icon_name, &slot.id, "application-x-executable"], ico_px) {
            sc.blit_rgba_scaled(x + 2, ty + 2, ico.width, ico.height, &ico.data);
        } else {
            sc.fill_vgradient_rounded_rect(x, ty, tile, tile, 11, slot.color, th::BG_HEADER, 255);
            sc.stroke_rounded_rect(x, ty, tile, tile, 11, th::BORDER_STRONG, 150);
            sc.draw_top_specular(x, ty + 1, tile, 11, 0xFFFFFF, 24);
            let gw = sc.measure_text_bold(fonts, &slot.glyph, 15.0);
            sc.draw_text_bold(fonts, &slot.glyph, x + (tile - gw) / 2, ty + 25, 15.0, TEXT_PRIMARY);
        }

        let iy = DOCK_H as i32 - 5;
        if !slot.windows.is_empty() {
            let cx = x + tile / 2;
            let count = slot.windows.len();
            if slot.has_focused {
                if count >= 2 {
                    sc.fill_rounded_rect(cx - 10, iy, 14, 3, 1, accent.primary, 255);
                    sc.fill_rounded_rect(cx + 7, iy, 4, 3, 1, accent.soft_fg, 255);
                } else {
                    sc.fill_rounded_rect(cx - 9, iy, 18, 3, 1, accent.primary, 255);
                }
            } else if !slot.all_minimized {
                if count >= 2 {
                    sc.fill_rounded_rect(cx - 6, iy, 5, 3, 1, 0xD1D5DB, 240);
                    sc.fill_rounded_rect(cx + 2, iy, 5, 3, 1, 0xD1D5DB, 240);
                } else {
                    sc.fill_rounded_rect(cx - 5, iy, 10, 3, 1, 0xD1D5DB, 235);
                }
            } else {
                sc.fill_rounded_rect(cx - 3, iy, 6, 3, 1, th::TEXT_MUTED, 220);
            }
        }
    }
}

pub fn draw_ctx_menu(canvas: &mut Canvas, fonts: &mut FontCache, state: &CtxMenuState, accent: AccentPalette) {
    let scale = state.scale;
    let phys_w = canvas.width as i32;
    let phys_h = canvas.height as i32;
    let b = scale_i32(1, scale).max(1);
    canvas.fill_vgradient_rect(0, 0, phys_w, phys_h, SURFACE_TOP, SURFACE_BOT, 255);
    canvas.fill_rect(0, 0, phys_w, b, SURFACE_BORDER, 255);
    canvas.fill_rect(0, phys_h - b, phys_w, b, SURFACE_BORDER, 255);
    canvas.fill_rect(0, 0, b, phys_h, SURFACE_BORDER, 255);
    canvas.fill_rect(phys_w - b, 0, b, phys_h, SURFACE_BORDER, 255);
    canvas.fill_rect(b, b, (phys_w - b * 2).max(0), 1, 0xFFFFFF, 22);

    let mut sc = ScaledCanvas::new(canvas, scale);
    let w = CTX_W;

    let title = sc.truncate_text_bold(fonts, &state.slot.name, 11.5, w - 28);
    sc.draw_text_bold(fonts, &title, 14, 21, 11.5, TEXT_SECONDARY);
    sc.fill_rect(10, CTX_HEADER_H - 1, w - 20, 1, th::BORDER_HAIRLINE, 255);

    for (idx, item) in state.items.iter().enumerate() {
        let ry = CTX_HEADER_H + 4 + (idx as i32) * CTX_ROW_H;
        let is_hover = state.hover == Some(idx);
        if is_hover {
            let (bg, border) = if item.danger {
                (DANGER_RED, th::DANGER_SOFT)
            } else {
                (th::SURFACE_ACTIVE, th::BORDER_STRONG)
            };
            sc.fill_rounded_rect(6, ry + 1, w - 12, 30, 8, bg, 232);
            sc.stroke_rounded_rect(6, ry + 1, w - 12, 30, 8, border, 175);
        }

        let icon_col = if item.danger {
            if is_hover { 0xFFFFFF } else { th::DANGER_SOFT }
        } else if is_hover {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        };
        let (icx, icy) = (20, ry + 16);

        match &item.action {
            CtxAction::TogglePin => {
                if state.slot.pinned {
                    sc.fill_circle(icx, icy, 4.0, accent.primary, 255);
                    sc.fill_circle(icx, icy, 2.0, accent.soft_fg, 255);
                } else {
                    sc.fill_circle(icx, icy, 4.0, icon_col, 255);
                    sc.fill_circle(icx, icy, 2.0, SURFACE_BOT, 255);
                }
            }
            CtxAction::Minimize(_) => sc.fill_rect(icx - 4, icy + 1, 9, 2, icon_col, 255),
            CtxAction::FocusOrRestore(_) => {
                sc.fill_rect(icx - 4, icy - 4, 8, 8, icon_col, 255);
                sc.fill_rect(icx - 2, icy - 2, 4, 4, if is_hover { th::SURFACE_ACTIVE } else { SURFACE_BOT }, 255);
            }
            CtxAction::NewWindow => {
                sc.fill_rect(icx - 4, icy - 1, 9, 2, icon_col, 255);
                sc.fill_rect(icx, icy - 5, 2, 9, icon_col, 255);
            }
            CtxAction::CloseAll => {
                for d in -3i32..=3 {
                    sc.draw_stroke_dot(icx + d, icy + d, icon_col, 255);
                    sc.draw_stroke_dot(icx + d, icy - d, icon_col, 255);
                }
            }
        }

        let label_col = if item.danger && !is_hover { th::DANGER_TEXT } else { TEXT_PRIMARY };
        sc.draw_text(fonts, &item.label, 34, ry + 20, 13.0, label_col);
    }
}
