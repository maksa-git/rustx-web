use crate::apps::{
    color_for_name, command_exists, exec_binary_name, glyph_for_name, ids_match, AppEntry,
    IconCache, PinnedApp,
};
use crate::glass::BackdropBlur;
use crate::wm::WindowManager;
use rustx_common::gfx::{scale_i32, scale_u32, Canvas, FontCache, ScaledCanvas};
use rustx_common::icons::{draw_symbol, draw_symbol_state, Symbol};
use rustx_common::motion::SpringPool;
use rustx_common::theme::{self as th, adwaita, AccentPalette};
use x11rb::protocol::xproto::Window;

/// Spring key namespace `0x01__` reserved for Panel/Dock.
#[inline]
pub const fn dock_hover_key(slot_idx: usize) -> u64 {
    0x0101_0000_0000_0000 | slot_idx as u64
}

#[inline]
pub const fn dock_press_key(slot_idx: usize) -> u64 {
    0x0102_0000_0000_0000 | slot_idx as u64
}

#[inline]
pub const fn dock_dot_key(slot_idx: usize) -> u64 {
    0x0103_0000_0000_0000 | slot_idx as u64
}

#[inline]
pub const fn ws_pill_key(ws: u8) -> u64 {
    0x0104_0000_0000_0000 | ws as u64
}

#[allow(dead_code)]
pub const TOP_BAR_BOT: u32 = th::BG_DEEP;
#[allow(dead_code)]
pub const SURFACE_BOT: u32 = th::BG_SIDEBAR;

pub const TOP_BAR_H: u32 = 32;

/// Keep workspaces, restore, clock and the right-hand controls separately clickable.
pub fn bar_scale(width: u32, requested: f32) -> f32 {
    requested.min(width as f32 / 840.0).max(0.25)
}

pub const TOP_POW_W: i32 = 28;
pub const TOP_APPS_W: i32 = 28;
pub const TOP_KBD_W: i32 = 42;
pub const TOP_TERM_W: i32 = 28;
pub const TOP_CAPTURE_W: i32 = 28;

const QS_GAP: i32 = 2;
const QS_RIGHT_MARGIN: i32 = 6;
const QS_PAD_X: i32 = 4;

const ACT_PILL_X: i32 = 6;
const ACT_WS_X0: i32 = ACT_PILL_X + 26;
const ACT_WS_SLOT_W: i32 = 20;
const ACT_PILL_W: i32 = (ACT_WS_X0 - ACT_PILL_X) + ACT_WS_SLOT_W * 4 + 6;

pub const DOCK_H: u32 = 60;
pub const DOCK_MARGIN_B: i32 = 12;
pub const DOCK_RADIUS: i32 = adwaita::RADIUS_DOCK;
pub const DOCK_TILE: i32 = 42;
pub const DOCK_PAD_X: i32 = 12;
pub const DOCK_GAP: i32 = 6;
pub const DOCK_DIV_GAP: i32 = 13;

pub const TOOLTIP_H: i32 = 28;
pub const TOOLTIP_RADIUS: i32 = adwaita::RADIUS_SM;

pub const CTX_W: i32 = 212;
pub const CTX_HEADER_H: i32 = 32;
pub const CTX_ROW_H: i32 = 32;
pub const CTX_RADIUS: i32 = adwaita::RADIUS_MD;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BarHit {
    Screenshot,
    Clipboard,
    None,
    Activities,
    Workspace(u8),
    Restore,
    Clock,
    Term,
    Keyboard,
    Apps,
    Power,
}

#[derive(Clone, PartialEq, Eq)]
pub enum DockSlotKind {
    App,
    Trash,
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
    pub pill_w: i32,
}

#[derive(Clone)]
pub enum CtxAction {
    FocusOrRestore(Window),
    Minimize(Window),
    NewWindow,
    TogglePin,
    CloseAll,
    OpenTrash,
    EmptyTrash,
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

pub fn build_dock_slots(
    pinned: &[PinnedApp],
    all_apps: &[AppEntry],
    wm: &WindowManager,
    trash_count: usize,
) -> Vec<DockSlot> {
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
                    color: th::ACCENT_PRESETS[9].1,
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

    let trash_name = match trash_count {
        0 => "Trash (Empty)".to_string(),
        1 => "Trash (1 item)".to_string(),
        n => format!("Trash ({} items)", n),
    };
    slots.push(DockSlot {
        id: "__rustx_trash__".to_string(),
        name: trash_name,
        glyph: "TR".to_string(),
        icon_name: if trash_count > 0 {
            "__rustx_trash_full__".to_string()
        } else {
            "__rustx_trash__".to_string()
        },
        color: if trash_count > 0 { th::ACCENT_PRESETS[1].1 } else { th::ACCENT_PRESETS[9].1 },
        exec: None,
        terminal: false,
        pinned: false,
        kind: DockSlotKind::Trash,
        windows: Vec::new(),
        has_focused: false,
        all_minimized: false,
    });

    slots.push(DockSlot {
        id: "__rustx_launcher__".to_string(),
        name: "Applications".to_string(),
        glyph: ":::".to_string(),
        icon_name: String::new(),
        color: th::ACCENT_PRESETS[1].1,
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

/// Computes dock-local logical tile X offsets and the total floating pill width.
pub fn compute_dock_layout(slots: &[DockSlot], sw: u32, scale: f32) -> DockLayout {
    let mut item_xs = vec![None; slots.len()];
    let mut dividers = Vec::new();
    let utility_count = slots
        .iter()
        .rev()
        .take_while(|s| s.kind != DockSlotKind::App)
        .count();
    let app_count = slots.len().saturating_sub(utility_count);
    let log_sw = ((sw as f32) / scale).floor() as i32;
    let max_pill_w = (log_sw - 24).max(DOCK_TILE + DOCK_PAD_X * 2);
    let max_content_w = (max_pill_w - DOCK_PAD_X * 2).max(DOCK_TILE);
    let util_tiles_w = if utility_count > 0 {
        (utility_count as i32) * DOCK_TILE + ((utility_count as i32 - 1) * DOCK_GAP)
    } else {
        0
    };
    let right_reserve = if utility_count > 0 && app_count > 0 {
        DOCK_DIV_GAP + util_tiles_w
    } else {
        util_tiles_w
    };

    let mut cx = 0i32;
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
        if cx + adv + DOCK_TILE + right_reserve > max_content_w {
            break;
        }
        if needs_pin_div {
            dividers.push(DOCK_PAD_X + cx + DOCK_DIV_GAP / 2);
        }
        cx += adv;
        item_xs[idx] = Some(DOCK_PAD_X + cx);
        cx += DOCK_TILE;
        last_was_app = true;
        last_pinned = slots[idx].pinned;
    }

    if utility_count > 0 {
        if last_was_app {
            dividers.push(DOCK_PAD_X + cx + DOCK_DIV_GAP / 2);
            cx += DOCK_DIV_GAP;
        }
        for u in 0..utility_count {
            let idx = app_count + u;
            item_xs[idx] = Some(DOCK_PAD_X + cx);
            cx += DOCK_TILE + if u + 1 < utility_count { DOCK_GAP } else { 0 };
        }
    }

    let pill_w = (DOCK_PAD_X * 2 + cx).clamp(DOCK_TILE + DOCK_PAD_X * 2, max_pill_w);
    DockLayout {
        item_xs,
        dividers,
        pill_w,
    }
}

/// Hit-tests dock-local logical X against dock tiles without gaps or overlaps.
pub fn hit_dock_slot(layout: &DockLayout, mx: i32) -> Option<usize> {
    layout
        .item_xs
        .iter()
        .enumerate()
        .find_map(|(idx, ox)| ox.filter(|&x| (x - 4..x + DOCK_TILE + 4).contains(&mx)).map(|_| idx))
}

pub fn kbd_button_x(width: i32) -> i32 {
    let pow_x = width - QS_RIGHT_MARGIN - QS_PAD_X - TOP_POW_W;
    let apps_x = pow_x - QS_GAP - TOP_APPS_W;
    apps_x - QS_GAP - TOP_KBD_W
}

pub fn capture_buttons_x(width: i32) -> (i32, i32) {
    let kbd_x = kbd_button_x(width);
    let term_x = kbd_x - QS_GAP - TOP_TERM_W;
    let clipboard_x = term_x - QS_GAP - TOP_CAPTURE_W;
    let screenshot_x = clipboard_x - QS_GAP - TOP_CAPTURE_W;
    (screenshot_x, clipboard_x)
}

pub fn capture_button_hit(width: i32, x: i32) -> Option<BarHit> {
    let (screenshot, clipboard) = capture_buttons_x(width);
    if (screenshot..screenshot + TOP_CAPTURE_W).contains(&x) {
        Some(BarHit::Screenshot)
    } else if (clipboard..clipboard + TOP_CAPTURE_W).contains(&x) {
        Some(BarHit::Clipboard)
    } else {
        None
    }
}

pub fn top_bar_hit(
    fonts: &mut FontCache,
    scale: f32,
    log_sw: i32,
    clock_str: &str,
    min_count: usize,
    lx: i32,
) -> BarHit {
    if let Some(hit) = capture_button_hit(log_sw, lx) {
        return hit;
    }
    if (ACT_PILL_X..ACT_PILL_X + ACT_PILL_W).contains(&lx) {
        for ws in 0..4u8 {
            let wx = ACT_WS_X0 + (ws as i32) * ACT_WS_SLOT_W;
            if (wx..wx + ACT_WS_SLOT_W).contains(&lx) {
                return BarHit::Workspace(ws);
            }
        }
        return BarHit::Activities;
    }
    let left_after_act = ACT_PILL_X + ACT_PILL_W;
    if min_count > 0 {
        let lbl = format!("Restore ({})", min_count);
        let rw = ((fonts.measure_text_bold(&lbl, 11.5 * scale) as f32) / scale).ceil() as i32 + 18;
        if (left_after_act + 6..left_after_act + 6 + rw).contains(&lx) {
            return BarHit::Restore;
        }
    }

    let cw = ((fonts.measure_text_bold(clock_str, 12.5 * scale) as f32) / scale).ceil() as i32;
    let clock_pill_w = cw + 24;
    let clock_pill_x = (log_sw - clock_pill_w) / 2;
    if (clock_pill_x..clock_pill_x + clock_pill_w).contains(&lx) {
        return BarHit::Clock;
    }

    let pow_x = log_sw - QS_RIGHT_MARGIN - QS_PAD_X - TOP_POW_W;
    if (pow_x..pow_x + TOP_POW_W).contains(&lx) {
        return BarHit::Power;
    }
    let apps_x = pow_x - QS_GAP - TOP_APPS_W;
    if (apps_x..apps_x + TOP_APPS_W).contains(&lx) {
        return BarHit::Apps;
    }
    let kbd_x = apps_x - QS_GAP - TOP_KBD_W;
    if (kbd_x..kbd_x + TOP_KBD_W).contains(&lx) {
        return BarHit::Keyboard;
    }
    let term_x = kbd_x - QS_GAP - TOP_TERM_W;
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
    backdrop: &BackdropBlur,
    transparency: bool,
    scale: f32,
    hover: BarHit,
    launcher_open: bool,
    switcher_open: bool,
    cal_open: bool,
    kbd_open: bool,
    power_open: bool,
    clipboard_open: bool,
    screenshot_running: bool,
    cur_ws: u8,
    ws_occ: [bool; 4],
    clock_str: &str,
    ram_str: &str,
    kbd_code: &str,
    active_title: Option<&str>,
    active_icon: Option<&str>,
    minimized_count: usize,
    accent: AccentPalette,
    springs: &SpringPool,
) {
    let phys_w = canvas.width as i32;
    let phys_h = canvas.height as i32;
    let border_h = scale_i32(1, scale).max(1);
    let is_light = accent.is_light();

    backdrop.fill_frosted_bar(
        canvas,
        0,
        0,
        accent.bg_deep,
        accent.bg_deep,
        crate::glass::desktop_tint_alpha_for(transparency, is_light),
    );
    canvas.fill_rect(
        0,
        phys_h - border_h,
        phys_w,
        border_h,
        accent.border_hairline,
        if is_light { 120 } else { 90 },
    );

    let w = ((canvas.width as f32) / scale).round() as i32;
    let mut sc = ScaledCanvas::new(canvas, scale);

    let py = 4;
    let ph = 24;
    let prad = 12;
    let cy = 16;
    let by = 20;

    // GNOME Shell Activities pill with animated workspace dot/dash indicators
    let act_hovered = matches!(hover, BarHit::Activities | BarHit::Workspace(_));
    if switcher_open {
        sc.fill_rounded_rect(ACT_PILL_X, py, ACT_PILL_W, ph, prad, accent.surface_active, 240);
        sc.stroke_rounded_rect(ACT_PILL_X, py, ACT_PILL_W, ph, prad, accent.border_hairline, 160);
    } else if act_hovered {
        sc.fill_rounded_rect(ACT_PILL_X, py, ACT_PILL_W, ph, prad, accent.surface_active, 190);
    } else {
        sc.fill_rounded_rect(ACT_PILL_X, py, ACT_PILL_W, ph, prad, accent.surface_elevated, 120);
    }
    let act_ico_px = scale_u32(14, scale);
    if let Some(ico) = icons.get("rustx-logo", act_ico_px) {
        sc.blit_rgba_scaled_fit(ACT_PILL_X + 8, py + 5, 14, 14, ico.width, ico.height, &ico.data, false);
    } else {
        sc.fill_circle(ACT_PILL_X + 15, cy, 3.4, if switcher_open { accent.primary } else { accent.text_primary }, 240);
    }

    for ws in 0..4u8 {
        let is_cur = ws == cur_ws;
        let is_occ = ws_occ[ws as usize];
        let is_ws_hov = hover == BarHit::Workspace(ws);
        let default_t = if is_cur { 1.0 } else { 0.0 };
        let t = springs.get_or(ws_pill_key(ws), default_t).clamp(0.0, 1.0);
        let base_w = if is_occ { 8.0 } else { 6.0 };
        let ind_w = (base_w + (18.0 - base_w) * t).round() as i32;
        let ind_h = 6;
        let slot_cx = ACT_WS_X0 + (ws as i32) * ACT_WS_SLOT_W + ACT_WS_SLOT_W / 2;
        let ind_x = slot_cx - ind_w / 2;
        let ind_y = cy - ind_h / 2;
        if is_ws_hov && !is_cur {
            sc.fill_rounded_rect(slot_cx - 9, py + 3, 18, ph - 6, 9, accent.surface_elevated, 200);
        }
        let (dot_col, dot_alpha) = if t > 0.35 || is_cur {
            (accent.primary, (170.0 + 85.0 * t.max(if is_cur { 1.0 } else { 0.0 })) as u8)
        } else if is_occ {
            (accent.text_secondary, 200)
        } else {
            (accent.text_muted, 150)
        };
        sc.fill_rounded_rect(ind_x, ind_y, ind_w, ind_h, 3, dot_col, dot_alpha);
    }

    let mut left_x = ACT_PILL_X + ACT_PILL_W + 6;
    if minimized_count > 0 {
        let label = format!("Restore ({})", minimized_count);
        let bw = sc.measure_text_bold(fonts, &label, 11.5) + 18;
        let bg = if hover == BarHit::Restore { accent.hover } else { accent.soft_bg };
        let fg = if hover == BarHit::Restore { accent.on_primary } else { accent.soft_fg };
        sc.fill_rounded_rect(left_x, py, bw, ph, prad, bg, 240);
        sc.draw_text_bold(fonts, &label, left_x + 9, by, 11.5, fg);
        left_x += bw + 6;
    }

    // Center Date/Clock Pill (transparent at rest per GNOME Shell)
    let cw = sc.measure_text_bold(fonts, clock_str, 12.5);
    let clock_pill_w = cw + 24;
    let clock_pill_x = (w - clock_pill_w) / 2;
    let clock_fg = if cal_open {
        sc.fill_rounded_rect(clock_pill_x, py, clock_pill_w, ph, prad, accent.surface_active, 245);
        sc.stroke_rounded_rect(clock_pill_x, py, clock_pill_w, ph, prad, accent.border_hairline, 165);
        accent.text_primary
    } else if hover == BarHit::Clock {
        sc.fill_rounded_rect(clock_pill_x, py, clock_pill_w, ph, prad, accent.surface_active, 200);
        accent.text_primary
    } else {
        accent.text_primary
    };
    sc.draw_text_bold(fonts, clock_str, clock_pill_x + 12, by, 12.5, clock_fg);

    // Active Application Breadcrumb
    if let Some(title) = active_title {
        let avail = clock_pill_x - left_x - 12;
        if avail > 72 {
            let disp = sc.truncate_text(fonts, title, 11.5, avail - 30);
            let tw = (sc.measure_text(fonts, &disp, 11.5) + 30).min(avail);
            if tw > 40 {
                let top_ico_px = scale_u32(14, scale);
                let ikey = active_icon.filter(|s| !s.is_empty()).unwrap_or("application-x-executable");
                if let Some(ico) = icons.get(ikey, top_ico_px) {
                    sc.blit_rgba_scaled_fit(left_x + 6, py + 5, 14, 14, ico.width, ico.height, &ico.data, false);
                } else {
                    sc.fill_circle(left_x + 12, cy, 2.5, accent.primary, 255);
                }
                sc.draw_text(fonts, &disp, left_x + 25, by, 11.5, accent.text_secondary);
            }
        }
    }

    // Right — Unified Quick Settings Pill
    let pow_x = w - QS_RIGHT_MARGIN - QS_PAD_X - TOP_POW_W;
    let apps_x = pow_x - QS_GAP - TOP_APPS_W;
    let kbd_x = apps_x - QS_GAP - TOP_KBD_W;
    let term_x = kbd_x - QS_GAP - TOP_TERM_W;
    let (screenshot_x, clipboard_x) = capture_buttons_x(w);

    let mut qs_left = screenshot_x - QS_PAD_X;
    let ram_slot = if !ram_str.is_empty() {
        let rw = sc.measure_text(fonts, ram_str, 11.5) + 22;
        let cand_left = screenshot_x - 9 - rw - QS_PAD_X;
        if cand_left >= clock_pill_x + clock_pill_w + 8 {
            qs_left = cand_left;
            Some((cand_left + QS_PAD_X, rw))
        } else {
            None
        }
    } else {
        None
    };

    let qs_w = (w - QS_RIGHT_MARGIN) - qs_left;
    sc.fill_rounded_rect(qs_left, py, qs_w, ph, prad, accent.surface_elevated, 140);
    sc.stroke_rounded_rect(qs_left, py, qs_w, ph, prad, accent.border_hairline, 110);

    if let Some((rx, _rw)) = ram_slot {
        sc.fill_circle(rx + 8, cy, 2.6, accent.success, 255);
        sc.draw_text(fonts, ram_str, rx + 15, by, 11.5, accent.text_secondary);
        sc.fill_rect(screenshot_x - 5, py + 6, 1, ph - 12, accent.border_hairline, 140);
    }

    // Helper closure for compact icon buttons inside the Quick Settings pill
    let item_py = py + 2;
    let item_ph = ph - 4;
    let item_rad = 10;

    for (x, hit, active, sym) in [
        (screenshot_x, BarHit::Screenshot, screenshot_running, Symbol::Camera),
        (clipboard_x, BarHit::Clipboard, clipboard_open, Symbol::Copy),
        (term_x, BarHit::Term, false, Symbol::Terminal),
        (apps_x, BarHit::Apps, launcher_open, Symbol::Grid),
        (pow_x, BarHit::Power, power_open, Symbol::Power),
    ] {
        let btn_w = match hit {
            BarHit::Screenshot | BarHit::Clipboard => TOP_CAPTURE_W,
            BarHit::Term => TOP_TERM_W,
            BarHit::Apps => TOP_APPS_W,
            _ => TOP_POW_W,
        };
        let fg = if active {
            sc.fill_rounded_rect(x, item_py, btn_w, item_ph, item_rad, accent.primary, 255);
            accent.on_primary
        } else if hover == hit {
            sc.fill_rounded_rect(x, item_py, btn_w, item_ph, item_rad, accent.surface_active, 235);
            accent.text_primary
        } else {
            accent.text_primary
        };
        draw_symbol_state(&mut sc, sym, active, x + btn_w / 2, cy, 14, fg);
    }

    // Keyboard Layout Segment (`[US ▾]`)
    let k_fg = if kbd_open {
        sc.fill_rounded_rect(kbd_x, item_py, TOP_KBD_W, item_ph, item_rad, accent.primary, 255);
        accent.on_primary
    } else if hover == BarHit::Keyboard {
        sc.fill_rounded_rect(kbd_x, item_py, TOP_KBD_W, item_ph, item_rad, accent.surface_active, 235);
        accent.text_primary
    } else {
        accent.text_primary
    };
    let short_kbd = crate::settings::keyboard_short_code(kbd_code);
    let kw = sc.measure_text_bold(fonts, &short_kbd, 11.0);
    let tx_k = kbd_x + ((TOP_KBD_W - 10) - kw) / 2 + 1;
    sc.draw_text_bold(fonts, &short_kbd, tx_k, by, 11.0, k_fg);
    let cx_k = kbd_x + TOP_KBD_W - 9;
    draw_symbol_state(&mut sc, Symbol::ChevronDown, kbd_open, cx_k, cy, 9, k_fg);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_dock(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    backdrop: &BackdropBlur,
    transparency: bool,
    win_x: i32,
    win_y: i32,
    slots: &[DockSlot],
    layout: &DockLayout,
    scale: f32,
    hover_idx: Option<usize>,
    launcher_open: bool,
    trash_count: usize,
    accent: AccentPalette,
    springs: &SpringPool,
) {
    let is_light = accent.is_light();
    backdrop.fill_frosted_panel(
        canvas,
        win_x,
        win_y,
        scale_i32(DOCK_RADIUS, scale),
        accent.bg_header,
        accent.surface,
        crate::glass::desktop_tint_alpha_for(transparency, is_light),
        accent.border_hairline,
        if is_light { 130 } else { 110 },
        0,
    );

    let ico_px = scale_u32(42, scale);
    let launch_ico_px = scale_u32(42, scale);
    let mut sc = ScaledCanvas::new(canvas, scale);

    for &div_x in &layout.dividers {
        sc.fill_rect(div_x, 14, 1, 32, accent.border_hairline, 170);
    }

    let tile = DOCK_TILE;
    let ty = 6i32;

    for (idx, slot) in slots.iter().enumerate() {
        let Some(x) = layout.item_xs.get(idx).copied().flatten() else {
            continue;
        };
        let is_hover = hover_idx == Some(idx);
        let h_default = if is_hover { 1.0 } else { 0.0 };
        let h = springs.get_or(dock_hover_key(idx), h_default);
        let p = springs.get_or(dock_press_key(idx), 0.0);
        let icon_scale = (1.0 + 0.06 * h).clamp(0.94, 1.10) * (1.0 - 0.06 * p.clamp(-0.5, 1.5));
        let lift_y = (-2.0 * h).round() as i32;

        if slot.has_focused || (slot.kind == DockSlotKind::Launcher && launcher_open) {
            sc.fill_rounded_rect(x - 3, ty - 2, tile + 6, tile + 4, adwaita::RADIUS_MD, accent.soft_bg, 220);
            sc.stroke_rounded_rect(x - 3, ty - 2, tile + 6, tile + 4, adwaita::RADIUS_MD, accent.primary, if is_hover { 180 } else { 130 });
        } else if h > 0.02 {
            let ha = (190.0 * h.clamp(0.0, 1.0)) as u8;
            sc.fill_rounded_rect(x - 3, ty - 2, tile + 6, tile + 4, adwaita::RADIUS_MD, accent.surface_active, ha);
        } else if !slot.windows.is_empty() && !slot.all_minimized {
            sc.fill_rounded_rect(x - 3, ty - 2, tile + 6, tile + 4, adwaita::RADIUS_MD, accent.surface_elevated, 110);
        }

        if slot.kind == DockSlotKind::Launcher {
            let bg_sz = (tile as f32 * (1.0 + 0.04 * h).clamp(0.96, 1.08) * (1.0 - 0.06 * p.clamp(-0.5, 1.5))).round().clamp(30.0, 44.0) as i32;
            let bx = x + (tile - bg_sz) / 2;
            let by_tile = (ty + (tile - bg_sz) / 2 + lift_y).clamp(1, DOCK_H as i32 - 9 - bg_sz);
            sc.fill_rounded_rect(bx, by_tile, bg_sz, bg_sz, adwaita::RADIUS_MD, accent.surface_elevated, 255);
            sc.stroke_rounded_rect(bx, by_tile, bg_sz, bg_sz, adwaita::RADIUS_MD, accent.border_hairline, 140);
            if let Some(ico) = icons.get("rustx-launcher", launch_ico_px) {
                let draw_sz = (32.0 * icon_scale).round().clamp(24.0, 40.0) as i32;
                let dx = x + (tile - draw_sz) / 2;
                let dy = (ty + (tile - draw_sz) / 2 + lift_y).clamp(2, DOCK_H as i32 - 10 - draw_sz);
                sc.blit_rgba_scaled_fit(dx, dy, draw_sz, draw_sz, ico.width, ico.height, &ico.data, false);
            } else {
                let step = (8.0 * icon_scale).round() as i32;
                let cx = x + tile / 2;
                let cy_grid = ty + tile / 2 + lift_y;
                for gy in -1..=1 {
                    for gx in -1..=1 {
                        sc.fill_circle(cx + gx * step, cy_grid + gy * step, 2.1, accent.text_primary, 240);
                    }
                }
            }
        } else if let Some(ico) = icons.get_first(&[&slot.icon_name, &slot.id, "application-x-executable"], ico_px) {
            let draw_sz = (36.0 * icon_scale).round().clamp(24.0, 44.0) as i32;
            let dx = x + (tile - draw_sz) / 2;
            let dy = (ty + (tile - draw_sz) / 2 + lift_y).clamp(1, DOCK_H as i32 - 9 - draw_sz);
            sc.blit_rgba_scaled_fit(dx, dy, draw_sz, draw_sz, ico.width, ico.height, &ico.data, false);
        } else {
            let bg_sz = (tile as f32 * (1.0 + 0.04 * h).clamp(0.96, 1.08) * (1.0 - 0.06 * p.clamp(-0.5, 1.5))).round().clamp(30.0, 44.0) as i32;
            let bx = x + (tile - bg_sz) / 2;
            let by_tile = (ty + (tile - bg_sz) / 2 + lift_y).clamp(1, DOCK_H as i32 - 9 - bg_sz);
            sc.fill_rounded_rect(bx, by_tile, bg_sz, bg_sz, adwaita::RADIUS_MD, accent.surface_elevated, 255);
            sc.stroke_rounded_rect(bx, by_tile, bg_sz, bg_sz, adwaita::RADIUS_MD, accent.border_hairline, 120);
            let gw = sc.measure_text_bold(fonts, &slot.glyph, 15.0);
            sc.draw_text_bold(fonts, &slot.glyph, x + (tile - gw) / 2, ty + 26 + lift_y, 15.0, accent.soft_fg);
        }

        if slot.kind == DockSlotKind::Trash && trash_count > 0 {
            sc.fill_circle(x + tile - 8, ty + tile - 8 + lift_y, 5.2, accent.bg_deep, 235);
            sc.fill_circle(x + tile - 8, ty + tile - 8 + lift_y, 3.8, accent.tertiary_fg, 255);
        }

        let iy = DOCK_H as i32 - 7;
        if !slot.windows.is_empty() {
            let cx = x + tile / 2;
            let count = slot.windows.len();
            let d_target = if slot.has_focused {
                1.0
            } else if !slot.all_minimized {
                0.6
            } else {
                0.3
            };
            let d = springs.get_or(dock_dot_key(idx), d_target).clamp(0.0, 1.25);
            if slot.has_focused {
                let dot_w = (4.0 + 10.0 * d).round().clamp(4.0, 18.0) as i32;
                if count >= 2 {
                    sc.fill_rounded_rect(cx - dot_w / 2 - 3, iy, dot_w, 3, 2, accent.primary, 255);
                    sc.fill_rounded_rect(cx + dot_w / 2, iy, 3, 3, 2, accent.text_secondary, 220);
                } else {
                    sc.fill_rounded_rect(cx - dot_w / 2, iy, dot_w, 3, 2, accent.primary, 255);
                }
            } else if !slot.all_minimized {
                let dots = count.min(3) as i32;
                let total_w = dots * 4 + (dots - 1) * 3;
                let start_x = cx - total_w / 2;
                for i in 0..dots {
                    sc.fill_rounded_rect(start_x + i * 7, iy, 4, 3, 2, accent.text_secondary, 230);
                }
            } else {
                sc.fill_rounded_rect(cx - 2, iy, 4, 3, 2, accent.text_muted, 210);
            }
        }
    }
}

pub fn dock_tooltip_width(fonts: &mut FontCache, label: &str, scale: f32) -> i32 {
    let tw = ((fonts.measure_text_bold(label, 12.0 * scale) as f32) / scale).round() as i32;
    (tw + 26).clamp(68, 244)
}

pub fn draw_dock_tooltip(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    backdrop: &BackdropBlur,
    win_x: i32,
    win_y: i32,
    label: &str,
    scale: f32,
    accent: AccentPalette,
) {
    backdrop.fill_frosted_panel(
        canvas,
        win_x,
        win_y,
        scale_i32(TOOLTIP_RADIUS, scale),
        accent.surface_elevated,
        accent.surface_elevated,
        245,
        accent.border_hairline,
        175,
        0,
    );
    let log_w = ((canvas.width as f32) / scale).round() as i32;
    let mut sc = ScaledCanvas::new(canvas, scale);
    let disp = sc.truncate_text_bold(fonts, label, 11.5, log_w - 16);
    let tw = sc.measure_text_bold(fonts, &disp, 11.5);
    sc.draw_text_bold(fonts, &disp, (log_w - tw) / 2, 18, 11.5, accent.text_primary);
}

pub fn draw_ctx_menu(
    canvas: &mut Canvas,
    fonts: &mut FontCache,
    backdrop: &BackdropBlur,
    win_x: i32,
    win_y: i32,
    state: &CtxMenuState,
    accent: AccentPalette,
) {
    let scale = state.scale;
    backdrop.fill_frosted_panel(
        canvas,
        win_x,
        win_y,
        scale_i32(CTX_RADIUS, scale),
        accent.bg_header,
        accent.bg_header,
        248,
        accent.border_hairline,
        180,
        0,
    );

    let mut sc = ScaledCanvas::new(canvas, scale);
    let w = CTX_W;

    let title = sc.truncate_text_bold(fonts, &state.slot.name, 11.5, w - 28);
    sc.draw_text_bold(fonts, &title, 14, 21, 11.5, accent.text_secondary);
    sc.fill_rect(12, CTX_HEADER_H - 1, w - 24, 1, accent.border_hairline, 180);

    for (idx, item) in state.items.iter().enumerate() {
        let ry = CTX_HEADER_H + 4 + (idx as i32) * CTX_ROW_H;
        let is_hover = state.hover == Some(idx);
        if is_hover {
            if item.danger {
                sc.fill_rounded_rect(7, ry + 2, w - 14, 28, adwaita::RADIUS_SM, accent.danger_solid, 240);
            } else {
                sc.fill_rounded_rect(7, ry + 2, w - 14, 28, adwaita::RADIUS_SM, accent.soft_bg, 255);
            }
        }

        let icon_col = if item.danger {
            if is_hover { th::DANGER_TEXT } else { accent.danger }
        } else if is_hover {
            accent.soft_fg
        } else {
            accent.text_secondary
        };
        let (icx, icy) = (21, ry + 16);

        match &item.action {
            CtxAction::TogglePin => {
                if state.slot.pinned {
                    sc.fill_circle(icx, icy, 4.0, accent.primary, 255);
                    sc.fill_circle(icx, icy, 2.0, accent.on_primary, 255);
                } else {
                    sc.stroke_ring_arc(icx, icy, 2.2, 4.2, false, false, icon_col, 240);
                }
            }
            CtxAction::Minimize(_) => sc.fill_rect(icx - 4, icy + 1, 9, 2, icon_col, 255),
            CtxAction::FocusOrRestore(_) => {
                sc.stroke_rounded_rect(icx - 4, icy - 4, 8, 8, 2, icon_col, 240);
            }
            CtxAction::NewWindow => {
                sc.fill_rect(icx - 4, icy - 1, 9, 2, icon_col, 255);
                sc.fill_rect(icx, icy - 5, 2, 9, icon_col, 255);
            }
            CtxAction::OpenTrash => {
                sc.stroke_rounded_rect(icx - 4, icy - 4, 8, 9, 2, icon_col, 240);
                sc.fill_rect(icx - 5, icy - 5, 10, 2, icon_col, 240);
            }
            CtxAction::EmptyTrash | CtxAction::CloseAll => {
                draw_symbol(&mut sc, Symbol::Close, icx, icy, 11, icon_col);
            }
        }

        let label_col = if item.danger {
            if is_hover { th::DANGER_TEXT } else { accent.danger_fg }
        } else if is_hover {
            accent.soft_fg
        } else {
            accent.text_primary
        };
        sc.draw_text_w(fonts, &item.label, 35, ry + 20, 12.0, label_col, is_hover);
    }
}
