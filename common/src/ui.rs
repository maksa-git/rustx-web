//! Shared GTK4 / Libadwaita controls and layout for RustX native applications.

mod file_dialog;

pub use file_dialog::*;

use crate::gfx::{FontCache, ScaledCanvas};
use crate::theme::{self as th, AccentPalette};

const BTN_RADIUS: i32 = th::adwaita::RADIUS_SM; // 9px
const INPUT_RADIUS: i32 = th::adwaita::RADIUS_SM; // 9px
const CARD_RADIUS: i32 = th::adwaita::RADIUS_MD; // 12px
const POPOVER_RADIUS: i32 = th::adwaita::RADIUS_MD; // 12px
const DIALOG_RADIUS: i32 = th::adwaita::RADIUS_LG; // 15px
const TOOLTIP_RADIUS: i32 = th::adwaita::RADIUS_XS; // 6px

/// Exact `GtkSwitch` logical dimensions.
pub const SWITCH_W: i32 = 46;
pub const SWITCH_H: i32 = 26;

/// A rectangle in logical (unscaled) app coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }

    pub fn contains(self, x: i32, y: i32) -> bool {
        (self.x..self.x.saturating_add(self.width)).contains(&x)
            && (self.y..self.y.saturating_add(self.height)).contains(&y)
    }

    pub fn centered((view_width, view_height): (i32, i32), (width, height): (i32, i32)) -> Self {
        Self::new((view_width - width) / 2, (view_height - height) / 2, width, height)
    }
}

/// Places controls from left to right without painting or hitting clipped buttons.
pub struct ToolbarLayout {
    next_x: i32,
    right: i32,
    y: i32,
    height: i32,
    gap: i32,
}

impl ToolbarLayout {
    pub fn new(bounds: Rect, gap: i32) -> Self {
        Self {
            next_x: bounds.x,
            right: bounds.x.saturating_add(bounds.width),
            y: bounds.y,
            height: bounds.height,
            gap,
        }
    }

    pub fn advance(&mut self, space: i32) {
        self.next_x = self.next_x.saturating_add(space);
    }

    pub fn place(&mut self, width: i32) -> Option<Rect> {
        if width <= 0 || self.height <= 0 || self.next_x.checked_add(width)? > self.right {
            return None;
        }
        let bounds = Rect::new(self.next_x, self.y, width, self.height);
        self.next_x = self.next_x.saturating_add(width).saturating_add(self.gap);
        Some(bounds)
    }
}

pub enum ButtonStyle {
    Tonal { selected: bool },
    Primary,
    Danger,
}

pub struct ToolbarButton<Action, Label> {
    pub action: Action,
    pub bounds: Rect,
    pub label: Label,
}

impl<Action, Label> ToolbarButton<Action, Label> {
    pub const fn new(action: Action, bounds: Rect, label: Label) -> Self {
        Self { action, bounds, label }
    }
}

impl<Action, Label: AsRef<str>> ToolbarButton<Action, Label> {
    pub fn draw(
        &self,
        sc: &mut ScaledCanvas,
        fonts: &mut FontCache,
        hovered: bool,
        style: ButtonStyle,
        accent: AccentPalette,
    ) {
        let Rect { x, y, width, height } = self.bounds;
        let label = self.label.as_ref();
        match style {
            ButtonStyle::Tonal { selected } => {
                draw_btn(sc, fonts, x, y, width, height, label, hovered, selected, accent);
            }
            ButtonStyle::Primary => {
                draw_primary_btn(sc, fonts, x, y, width, height, label, hovered, accent);
            }
            ButtonStyle::Danger => draw_danger_btn(sc, fonts, x, y, width, height, label, hovered),
        }
    }
}

pub fn toolbar_hit<Action: Copy, Label>(
    buttons: &[ToolbarButton<Action, Label>],
    x: i32,
    y: i32,
) -> Option<Action> {
    buttons.iter().find(|button| button.bounds.contains(x, y)).map(|button| button.action)
}

#[inline]
fn dialog_bg(accent: AccentPalette) -> u32 {
    if accent.is_light() {
        accent.bg_base
    } else {
        accent.surface
    }
}

/// Draws a seamless flat headerbar background (no bottom border or gradient when unscrolled).
pub fn draw_toolbar_background(sc: &mut ScaledCanvas, width: i32, height: i32, accent: AccentPalette) {
    let bg = if accent.is_light() { accent.bg_header } else { accent.bg_base };
    sc.fill_rect(0, 0, width, height, bg, 255);
}

pub fn draw_modal_surface(
    sc: &mut ScaledCanvas,
    (view_width, view_height): (i32, i32),
    bounds: Rect,
    accent: AccentPalette,
) {
    let Rect { x, y, width, height } = bounds;
    let scrim_alpha = if accent.is_light() { 82 } else { 115 };
    sc.fill_rect(0, 0, view_width, view_height, 0x000006, scrim_alpha);
    sc.fill_rounded_rect(x, y + 4, width, height, DIALOG_RADIUS, 0x000000, 72);
    sc.fill_rounded_rect(x, y, width, height, DIALOG_RADIUS, dialog_bg(accent), 255);
    if accent.is_light() {
        sc.stroke_rounded_rect(x, y, width, height, DIALOG_RADIUS, accent.border_subtle, 140);
    } else {
        sc.stroke_rounded_rect(x, y, width, height, DIALOG_RADIUS, 0xFFFFFF, 22);
    }
}

fn draw_button_label(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    bounds: Rect,
    label: &str,
    color: u32,
) {
    if label.is_empty() {
        return;
    }
    let Rect { x, y, width, height } = bounds;
    let text_width = sc.measure_text_bold(fonts, label, 11.5);
    sc.draw_text_bold(fonts, label, x + (width - text_width) / 2, y + (height + 9) / 2, 11.5, color);
}

fn tonal_colors(hovered: bool, selected: bool, accent: AccentPalette) -> (u32, u32) {
    if accent.is_light() {
        let fill = if selected {
            th::state_layer(accent.bg_base, 0x000000, 14)
        } else if hovered {
            th::state_layer(accent.bg_base, 0x000000, 8)
        } else {
            th::state_layer(accent.bg_base, 0x000000, 5)
        };
        (fill, accent.text_primary)
    } else {
        // GNOME 47/48 neutral tonal segment: #3a3a3e track/inactive, #555559 active (no blue fill).
        let fill = if selected {
            if hovered {
                th::state_layer(th::SEG_ACTIVE_DARK, 0xFFFFFF, 8)
            } else {
                th::SEG_ACTIVE_DARK
            }
        } else if hovered {
            th::state_layer(th::SEG_TRACK_DARK, 0xFFFFFF, 8)
        } else {
            th::SEG_TRACK_DARK
        };
        (fill, if selected { 0xFFFFFF } else { accent.text_primary })
    }
}

/// Paints a button in a segmented/linked group and returns the color for its label or icon.
pub fn draw_tonal_segment(
    sc: &mut ScaledCanvas,
    bounds: Rect,
    (left_radius, right_radius): (i32, i32),
    hovered: bool,
    selected: bool,
    accent: AccentPalette,
) -> u32 {
    let Rect { x, y, width, height } = bounds;
    let (background, foreground) = tonal_colors(hovered, selected, accent);
    sc.fill_rounded_rect_corners(
        x, y, width, height, left_radius, right_radius, right_radius, left_radius, background, 255,
    );
    foreground
}

#[allow(clippy::too_many_arguments)]
pub fn draw_btn(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    label: &str,
    hover: bool,
    active: bool,
    accent: AccentPalette,
) {
    let rad = (h / 2).min(BTN_RADIUS);
    let (bg, fg) = tonal_colors(hover, active, accent);
    sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    if accent.is_light() && !active {
        sc.stroke_rounded_rect(x, y, w, h, rad, accent.border_subtle, 120);
    }
    draw_button_label(sc, fonts, Rect::new(x, y, w, h), label, fg);
}

/// Adwaita `.suggested-action` button (9px radius, Accent Blue by default).
#[allow(clippy::too_many_arguments)]
pub fn draw_primary_btn(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    label: &str,
    hover: bool,
    accent: AccentPalette,
) {
    let bg = if hover { accent.hover } else { accent.primary };
    let rad = (h / 2).min(BTN_RADIUS);
    sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    sc.draw_top_specular(x, y, w, rad, 0xFFFFFF, 28);
    draw_button_label(sc, fonts, Rect::new(x, y, w, h), label, accent.on_primary);
}

/// Adwaita secondary/outlined button (9px radius).
#[allow(clippy::too_many_arguments)]
pub fn draw_outlined_btn(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    label: &str,
    hover: bool,
    accent: AccentPalette,
) {
    let rad = (h / 2).min(BTN_RADIUS);
    let bg = if hover { accent.surface_active } else { accent.bg_base };
    sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    sc.stroke_rounded_rect(x, y, w, h, rad, accent.border_subtle, 210);
    draw_button_label(sc, fonts, Rect::new(x, y, w, h), label, accent.text_primary);
}

/// Adwaita tertiary/accent-tinted button (9px radius).
#[allow(clippy::too_many_arguments)]
pub fn draw_tertiary_btn(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    label: &str,
    hover: bool,
    accent: AccentPalette,
) {
    let bg = if hover {
        th::state_layer(accent.tertiary, accent.on_tertiary, 10)
    } else {
        accent.tertiary
    };
    let rad = (h / 2).min(BTN_RADIUS);
    sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    draw_button_label(sc, fonts, Rect::new(x, y, w, h), label, accent.on_tertiary);
}

/// Adwaita `.destructive-action` button (9px radius, solid `#c01c28` fill).
#[allow(clippy::too_many_arguments)]
pub fn draw_danger_btn(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    label: &str,
    hover: bool,
) {
    let bg = if hover {
        th::state_layer(th::DANGER_BG, th::DANGER_TEXT, 10)
    } else {
        th::DANGER_BG
    };
    let rad = (h / 2).min(BTN_RADIUS);
    sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    sc.draw_top_specular(x, y, w, rad, 0xFFFFFF, 22);
    draw_button_label(sc, fonts, Rect::new(x, y, w, h), label, th::DANGER_TEXT);
}

/// Adwaita `.flat` button (transparent at rest, subtle hover fill, 9px radius).
#[allow(clippy::too_many_arguments)]
pub fn draw_flat_btn(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    label: &str,
    hover: bool,
    active: bool,
    accent: AccentPalette,
) {
    let rad = (h / 2).min(BTN_RADIUS);
    if active {
        let bg = if hover {
            th::state_layer(accent.surface_active, accent.text_primary, 8)
        } else {
            accent.surface_active
        };
        sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    } else if hover {
        sc.fill_rounded_rect(x, y, w, h, rad, accent.surface_active, 210);
    }
    draw_button_label(sc, fonts, Rect::new(x, y, w, h), label, accent.text_primary);
}

/// Adwaita `.linked` button group segment (`(left_r, right_r)` = `(9,0)`, `(0,0)`, `(0,9)`).
#[allow(clippy::too_many_arguments)]
pub fn draw_linked_btn(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    bounds: Rect,
    (left_r, right_r): (i32, i32),
    label: &str,
    hover: bool,
    active: bool,
    accent: AccentPalette,
) {
    let fg = draw_tonal_segment(sc, bounds, (left_r, right_r), hover, active, accent);
    if right_r == 0 && !active {
        let div_col = if accent.is_light() { 0x000006 } else { 0xFFFFFF };
        sc.fill_rect(
            bounds.x + bounds.width - 1,
            bounds.y + 6,
            1,
            (bounds.height - 12).max(1),
            div_col,
            20,
        );
    }
    draw_button_label(sc, fonts, bounds, label, fg);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_pill(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    label: &str,
    active: bool,
    hover: bool,
    accent: AccentPalette,
) {
    let rad = h / 2;
    if active {
        let bg = if hover { accent.hover } else { accent.primary };
        sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
        let tw = sc.measure_text_bold(fonts, label, 11.0);
        sc.draw_text_bold(fonts, label, x + (w - tw) / 2, y + (h + 8) / 2, 11.0, accent.on_primary);
    } else {
        let (bg, brd, fg) = if hover {
            (accent.surface_active, accent.border_subtle, accent.text_primary)
        } else {
            (accent.surface_elevated, accent.border_hairline, accent.text_secondary)
        };
        sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
        sc.stroke_rounded_rect(x, y, w, h, rad, brd, 170);
        let tw = sc.measure_text_w(fonts, label, 11.0, false);
        sc.draw_text_w(fonts, label, x + (w - tw) / 2, y + (h + 8) / 2, 11.0, fg, false);
    }
}

/// Adwaita `GtkEntry` text input (9px radius; clean tonal `#36363a` pill at rest, crisp focus ring).
#[allow(clippy::too_many_arguments)]
pub fn draw_input(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    text: &str,
    placeholder: &str,
    focused: bool,
    accent: AccentPalette,
) {
    let rad = (h / 2).min(INPUT_RADIUS);
    let bg = if accent.is_light() {
        accent.input_bg
    } else {
        th::PATHBAR_DARK
    };
    sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    if focused {
        sc.stroke_rounded_rect(x - 1, y - 1, w + 2, h + 2, rad + 1, accent.primary, 85);
        sc.stroke_rounded_rect(x, y, w, h, rad, accent.primary, 235);
    } else if accent.is_light() {
        sc.stroke_rounded_rect(x, y, w, h, rad, accent.border_subtle, 180);
    }
    let max_tw = (w - 26).max(20);
    let shown = if text.is_empty() {
        sc.truncate_text(fonts, placeholder, 11.5, max_tw)
    } else {
        let mut s = sc.truncate_text(fonts, text, 11.5, max_tw);
        if focused && text.chars().count() < 120 {
            s.push('|');
        }
        s
    };
    let fg = if text.is_empty() { accent.text_muted } else { accent.text_primary };
    sc.draw_text(fonts, &shown, x + 13, y + (h + 9) / 2, 11.5, fg);
}

/// Adwaita `GtkScale` slider: thin 4px capsule track and crisp circular thumb.
pub fn draw_slider(
    sc: &mut ScaledCanvas,
    x: i32,
    cy: i32,
    w: i32,
    frac: f32,
    hot: bool,
    accent: AccentPalette,
) {
    let frac = frac.clamp(0.0, 1.0);
    let track_h = 4;
    let ty = cy - track_h / 2;
    let r = if hot { 8.5 } else { 7.5 };
    let pad = 8;
    let usable = (w - pad * 2).max(0);
    let kx = x + pad + (usable as f32 * frac).round() as i32;
    let trough = if accent.is_light() {
        accent.surface_active
    } else {
        th::SWITCH_OFF_DARK
    };

    if w > 0 {
        sc.fill_rounded_rect(x, ty, w, track_h, 2, trough, 255);
    }
    let fill_w = (kx - x).clamp(0, w);
    if fill_w > 2 {
        sc.fill_rounded_rect(x, ty, fill_w, track_h, 2, accent.primary, 255);
    }
    sc.fill_circle(kx, cy + 1, r + 0.5, 0x000000, 48);
    sc.fill_circle(kx, cy, r, if accent.is_light() { 0xFFFFFF } else { 0xEBEBEF }, 255);
}

/// Adwaita `GtkProgressBar`: crisp 5px pill track and accent fill.
pub fn draw_progress_bar(
    sc: &mut ScaledCanvas,
    x: i32,
    cy: i32,
    width: i32,
    fraction: f32,
    accent: AccentPalette,
) {
    if width <= 0 {
        return;
    }
    let h = 5;
    let y = cy - h / 2;
    let trough = if accent.is_light() {
        accent.surface_active
    } else {
        th::SWITCH_OFF_DARK
    };
    sc.fill_rounded_rect(x, y, width, h, 2, trough, 255);
    let fill_w = (width as f32 * fraction.clamp(0.0, 1.0)).round() as i32;
    if fill_w > 0 {
        sc.fill_rounded_rect(x, y, fill_w.min(width), h, 2, accent.primary, 255);
    }
}

/// Compatibility shim delegating to crisp Adwaita `draw_progress_bar` (zero waves/end-dot).
pub fn draw_wavy_progress(
    sc: &mut ScaledCanvas,
    x: i32,
    y: i32,
    width: i32,
    fraction: f32,
    _phase: f32,
    accent: AccentPalette,
) {
    draw_progress_bar(sc, x, y, width, fraction, accent);
}

/// Compatibility shim delegating to crisp Adwaita `draw_slider` (zero waves).
#[allow(clippy::too_many_arguments)]
pub fn draw_wavy_slider(
    sc: &mut ScaledCanvas,
    x: i32,
    cy: i32,
    w: i32,
    frac: f32,
    hot: bool,
    _phase: f32,
    accent: AccentPalette,
) {
    draw_slider(sc, x, cy, w, frac, hot, accent);
}

/// Adwaita `AdwSpinner`: faint thin track ring with a rotating rounded arc segment.
pub fn draw_spinner(
    sc: &mut ScaledCanvas,
    cx: i32,
    cy: i32,
    radius: f32,
    phase: f32,
    accent: AccentPalette,
) {
    if !radius.is_finite() || !phase.is_finite() || radius <= 0.0 {
        return;
    }
    let r_out = radius.clamp(3.0, 2048.0);
    let thickness = (r_out * 0.22).clamp(1.6, 2.8);
    let r_in = (r_out - thickness).max(0.5);
    sc.stroke_ring_arc(cx, cy, r_in, r_out, false, false, accent.text_primary, 40);
    sc.stroke_arc_segment(cx, cy, r_in, r_out, phase, 2.2, accent.primary, 255);
}

/// Adwaita `GtkSwitch` (46×26 capsule). OFF `#525256`, ON accent `#3584e4`, crisp white knob.
#[allow(clippy::too_many_arguments)]
pub fn draw_switch(
    sc: &mut ScaledCanvas,
    x: i32,
    y: i32,
    t: f32,
    hot: bool,
    accent: AccentPalette,
) {
    let t = t.clamp(0.0, 1.0);
    let pct = (t * 100.0).round() as u32;
    let off_track = if accent.is_light() {
        accent.surface_active
    } else {
        th::SWITCH_OFF_DARK
    };
    let base_track = th::state_layer(off_track, accent.primary, pct);
    let track = if hot {
        let overlay = if accent.is_light() && t < 0.5 {
            0x000000
        } else if t >= 0.5 {
            0x000000
        } else {
            0xFFFFFF
        };
        th::state_layer(base_track, overlay, 8)
    } else {
        base_track
    };
    sc.fill_rounded_rect(x, y, SWITCH_W, SWITCH_H, SWITCH_H / 2, track, 255);
    let cx = x + 13 + (t * 20.0).round() as i32;
    let cy = y + SWITCH_H / 2;
    sc.fill_circle(cx, cy + 1, 10.2, 0x000000, 40);
    sc.fill_circle(cx, cy, 10.0, 0xFFFFFF, 255);
}

/// Adwaita borderless tonal card surface (`#303034` on dark, 12px radius, zero heavy outer border).
pub fn draw_card(sc: &mut ScaledCanvas, bounds: Rect, accent: AccentPalette) {
    let Rect { x, y, width, height } = bounds;
    let fill = if accent.is_light() {
        accent.surface_elevated
    } else {
        th::CARD_DARK
    };
    sc.fill_rounded_rect(x, y, width, height, CARD_RADIUS, fill, 255);
    if accent.is_light() {
        sc.stroke_rounded_rect(x, y, width, height, CARD_RADIUS, accent.border_hairline, 110);
    }
}

/// Adwaita `AdwPreferencesGroup` / `boxed-list` row: borderless tonal fill (`#303034`), 12px outer
/// top/bottom radii, and subtle `rgba(255,255,255,0.08)` internal divider.
pub fn draw_boxed_row(
    sc: &mut ScaledCanvas,
    bounds: Rect,
    is_first: bool,
    is_last: bool,
    hover: bool,
    accent: AccentPalette,
) {
    let Rect { x, y, width, height } = bounds;
    let top_r = if is_first { CARD_RADIUS } else { 0 };
    let bot_r = if is_last { CARD_RADIUS } else { 0 };
    let base = if accent.is_light() {
        accent.surface_elevated
    } else {
        th::CARD_DARK
    };
    let bg = if hover {
        th::state_layer(base, accent.text_primary, 5)
    } else {
        base
    };
    sc.fill_rounded_rect_corners(x, y, width, height, top_r, top_r, bot_r, bot_r, bg, 255);
    if !is_last {
        let div_col = if accent.is_light() { 0x000006 } else { 0xFFFFFF };
        sc.fill_rect(x, y + height - 1, width, 1, div_col, 20);
    }
}

/// Adwaita sidebar navigation row pill: soft neutral translucent grey (`rgba(255,255,255,0.11)`).
pub fn draw_sidebar_row(
    sc: &mut ScaledCanvas,
    bounds: Rect,
    selected: bool,
    hover: bool,
    accent: AccentPalette,
) {
    let Rect { x, y, width, height } = bounds;
    let tint = if accent.is_light() { 0x000000 } else { 0xFFFFFF };
    let alpha = if selected {
        if accent.is_light() { 23 } else { 28 }
    } else if hover {
        if accent.is_light() { 13 } else { 15 }
    } else {
        return;
    };
    sc.fill_rounded_rect(x, y, width, height, BTN_RADIUS, tint, alpha);
}

/// Adwaita segmented control track container (`#3a3a3e` dark neutral track).
pub fn draw_segmented_track(sc: &mut ScaledCanvas, bounds: Rect, accent: AccentPalette) {
    let Rect { x, y, width, height } = bounds;
    let fill = if accent.is_light() {
        th::state_layer(accent.bg_base, 0x000000, 7)
    } else {
        th::SEG_TRACK_DARK
    };
    sc.fill_rounded_rect(x, y, width, height, (height / 2).min(BTN_RADIUS), fill, 255);
}

/// Adwaita radio button indicator: solid `#3584e4` circle + white dot when selected.
pub fn draw_radio_dot(
    sc: &mut ScaledCanvas,
    cx: i32,
    cy: i32,
    selected: bool,
    accent: AccentPalette,
) {
    let r = 9.0;
    if selected {
        sc.fill_circle(cx, cy, r, accent.primary, 255);
        sc.fill_circle(cx, cy, 3.6, 0xFFFFFF, 255);
    } else {
        let col = if accent.is_light() { 0x000000 } else { 0xFFFFFF };
        sc.stroke_ring_arc(cx, cy, r - 1.3, r, false, false, col, 72);
    }
}

/// Adwaita monochrome circular window control button (`24px`, `#343438` fill, no colored close).
pub fn draw_window_btn(
    sc: &mut ScaledCanvas,
    cx: i32,
    cy: i32,
    hover: bool,
    pressed: bool,
    accent: AccentPalette,
) {
    let bg = if accent.is_light() {
        if pressed {
            th::state_layer(accent.bg_base, 0x000000, 18)
        } else if hover {
            th::state_layer(accent.bg_base, 0x000000, 13)
        } else {
            th::state_layer(accent.bg_base, 0x000000, 8)
        }
    } else if pressed {
        th::state_layer(th::WIN_BTN_DARK, 0x000000, 22)
    } else if hover {
        th::state_layer(th::WIN_BTN_DARK, 0xFFFFFF, 10)
    } else {
        th::WIN_BTN_DARK
    };
    sc.fill_circle(cx, cy, 12.0, bg, 255);
}

/// Adwaita borderless info banner card (`#303034`, `12px` radius, white circled `i` icon left).
pub fn draw_info_banner(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    bounds: Rect,
    text: &str,
    accent: AccentPalette,
) {
    draw_card(sc, bounds, accent);
    let Rect { x, y, width, height } = bounds;
    let cy = y + height / 2;
    #[cfg(feature = "icons")]
    {
        crate::icons::draw_symbol(sc, crate::icons::Symbol::Info, x + 24, cy, 18, accent.text_primary);
    }
    #[cfg(not(feature = "icons"))]
    {
        sc.stroke_ring_arc(x + 24, cy, 7.0, 8.6, false, false, accent.text_primary, 235);
    }
    let shown = sc.truncate_text(fonts, text, 11.5, (width - 58).max(40));
    sc.draw_text(fonts, &shown, x + 44, cy + 4, 11.5, accent.text_primary);
}

/// Adwaita `AdwComboRow` trailing value label + tiny chevron (no boxy button wrapper).
pub fn draw_combo_value(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    right_x: i32,
    cy: i32,
    value: &str,
    accent: AccentPalette,
) {
    #[cfg(feature = "icons")]
    {
        crate::icons::draw_symbol(
            sc,
            crate::icons::Symbol::ChevronDown,
            right_x - 7,
            cy,
            12,
            accent.text_secondary,
        );
    }
    let vw = sc.measure_text(fonts, value, 11.5);
    sc.draw_text(fonts, value, right_x - 20 - vw, cy + 4, 11.5, accent.text_primary);
}

/// Sleek neutral Adwaita overlay scrollbar (6px pill thumb).
pub fn draw_vscrollbar(
    sc: &mut ScaledCanvas,
    x: i32,
    y: i32,
    h: i32,
    total_h: i32,
    view_h: i32,
    scroll_y: i32,
    accent: AccentPalette,
) {
    if total_h <= view_h || h <= 16 {
        return;
    }
    let thumb_h = (((view_h as f32 / total_h as f32) * h as f32).round() as i32).clamp(h.min(24), h);
    let max_scroll = (total_h - view_h).max(1) as f32;
    let frac = (scroll_y as f32 / max_scroll).clamp(0.0, 1.0);
    let ty = y + ((h - thumb_h) as f32 * frac).round() as i32;
    sc.fill_rounded_rect(x, ty, 6, thumb_h, 3, accent.text_muted, 155);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_toolbar_tooltip(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    window_w: i32,
    label: &str,
    _accent: AccentPalette,
) {
    let w = sc.measure_text(fonts, label, 11.0) + 18;
    let x = x.clamp(4, (window_w - w - 4).max(4));
    sc.fill_rounded_rect(x, y, w, 24, TOOLTIP_RADIUS, th::adwaita::dark::VIEW_BG_COLOR, 235);
    sc.stroke_rounded_rect(x, y, w, 24, TOOLTIP_RADIUS, 0xFFFFFF, 30);
    sc.draw_text(fonts, label, x + 9, y + 16, 11.0, 0xFFFFFF);
}

pub fn draw_status_bar(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    win_w: i32,
    win_h: i32,
    h: i32,
    left: &str,
    right: &str,
    accent: AccentPalette,
) {
    let y = win_h - h;
    sc.fill_rect(0, y, win_w, h, accent.bg_sidebar, 255);
    sc.fill_rect(0, y, win_w, 1, accent.border_hairline, 255);
    sc.fill_circle(13, y + h / 2, 2.6, accent.primary, 255);
    let rw = if right.is_empty() {
        0
    } else {
        sc.measure_text(fonts, right, 10.5) + 20
    };
    let max_lw = (win_w - 34 - rw).max(60);
    let ltxt = sc.truncate_text(fonts, left, 10.5, max_lw);
    sc.draw_text(fonts, &ltxt, 22, y + h / 2 + 4, 10.5, accent.text_secondary);
    if !right.is_empty() {
        let rt_w = sc.measure_text(fonts, right, 10.5);
        sc.draw_text(fonts, right, win_w - rt_w - 14, y + h / 2 + 4, 10.5, accent.text_muted);
    }
}

pub struct ContextMenu {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub row_h: i32,
    pub pad: i32,
    pub items: Vec<(String, usize, bool)>,
    pub hover: Option<usize>,
}

impl ContextMenu {
    pub fn open(
        items: Vec<(String, usize, bool)>,
        rx: i32,
        ry: i32,
        win_w: i32,
        win_h: i32,
    ) -> Self {
        let row_h = 28;
        let pad = 6;
        let max_len = items.iter().map(|(l, _, _)| l.len()).max().unwrap_or(10) as i32;
        let w = (max_len * 7 + 36).clamp(160, 260);
        let h = (items.len() as i32) * row_h + pad * 2;
        let x = rx.min((win_w - w - 8).max(4)).max(4);
        let y = ry.min((win_h - h - 8).max(4)).max(4);
        Self {
            x,
            y,
            w,
            h,
            row_h,
            pad,
            items,
            hover: None,
        }
    }

    pub fn contains(&self, lx: i32, ly: i32) -> bool {
        lx >= self.x && lx < self.x + self.w && ly >= self.y && ly < self.y + self.h
    }

    pub fn hit(&self, lx: i32, ly: i32) -> Option<usize> {
        if lx < self.x || lx >= self.x + self.w || ly < self.y + self.pad || ly >= self.y + self.h - self.pad {
            return None;
        }
        let idx = ((ly - (self.y + self.pad)) / self.row_h) as usize;
        self.items.get(idx).and_then(|(_, act, en)| if *en { Some(*act) } else { None })
    }

    pub fn set_hover(&mut self, lx: i32, ly: i32) -> bool {
        let next = if lx >= self.x && lx < self.x + self.w && ly >= self.y + self.pad && ly < self.y + self.h - self.pad {
            let idx = ((ly - (self.y + self.pad)) / self.row_h) as usize;
            if idx < self.items.len() && self.items[idx].2 {
                Some(idx)
            } else {
                None
            }
        } else {
            None
        };
        if next != self.hover {
            self.hover = next;
            true
        } else {
            false
        }
    }

    pub fn draw(&self, sc: &mut ScaledCanvas, fonts: &mut FontCache, accent: AccentPalette) {
        let bg = if accent.is_light() { accent.surface } else { th::POPOVER_DARK };
        sc.fill_rounded_rect(self.x, self.y + 3, self.w, self.h, POPOVER_RADIUS, 0x000000, 90);
        sc.fill_rounded_rect(self.x, self.y, self.w, self.h, POPOVER_RADIUS, bg, 255);
        if accent.is_light() {
            sc.stroke_rounded_rect(self.x, self.y, self.w, self.h, POPOVER_RADIUS, accent.border_subtle, 140);
        } else {
            sc.stroke_rounded_rect(self.x, self.y, self.w, self.h, POPOVER_RADIUS, 0xFFFFFF, 22);
        }
        for (i, (label, _, enabled)) in self.items.iter().enumerate() {
            let ry = self.y + self.pad + (i as i32) * self.row_h;
            let hov = self.hover == Some(i);
            if hov && *enabled {
                let hcol = if accent.is_light() { 0x000000 } else { 0xFFFFFF };
                sc.fill_rounded_rect(
                    self.x + 6,
                    ry + 1,
                    self.w - 12,
                    self.row_h - 2,
                    BTN_RADIUS,
                    hcol,
                    24,
                );
            }
            let fg = if !*enabled {
                accent.text_muted
            } else {
                accent.text_primary
            };
            sc.draw_text(fonts, label, self.x + 14, ry + 19, 11.5, fg);
        }
    }
}

#[cfg(test)]
mod toolbar_tests {
    use super::*;

    #[test]
    fn toolbar_hit_uses_the_same_bounds_as_layout() {
        let mut layout = ToolbarLayout::new(Rect::new(10, 8, 63, 26), 5);
        let first = ToolbarButton::new(0, layout.place(30).unwrap(), "Open");
        layout.advance(4);
        let second = ToolbarButton::new(1, layout.place(24).unwrap(), "Save");
        assert_eq!(second.bounds.x + second.bounds.width, 73);
        assert!(layout.place(1).is_none());

        let buttons = [first, second];
        assert_eq!(toolbar_hit(&buttons, 39, 33), Some(0));
        assert_eq!(toolbar_hit(&buttons, 40, 33), None);
        assert_eq!(toolbar_hit(&buttons, 49, 8), Some(1));
        assert_eq!(toolbar_hit(&buttons, 73, 8), None);
        assert_eq!(toolbar_hit(&buttons, 49, 34), None);
    }
}
