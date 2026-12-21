//! Shared controls and layout for RustX native applications.

mod file_dialog;

pub use file_dialog::*;

use crate::gfx::{FontCache, ScaledCanvas};
use crate::theme::{self as th, AccentPalette};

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

pub fn draw_toolbar_background(sc: &mut ScaledCanvas, width: i32, height: i32, accent: AccentPalette) {
    sc.fill_rect(0, 0, width, height, accent.bg_header, 255);
    sc.fill_rect(0, height - 1, width, 1, accent.border_hairline, 255);
}

pub fn draw_modal_surface(
    sc: &mut ScaledCanvas,
    (view_width, view_height): (i32, i32),
    bounds: Rect,
    accent: AccentPalette,
) {
    let Rect { x, y, width, height } = bounds;
    sc.fill_rect(0, 0, view_width, view_height, accent.bg_deep, 175);
    sc.fill_rounded_rect(x, y, width, height, 22, accent.surface_elevated, 255);
    sc.stroke_rounded_rect(x, y, width, height, 22, accent.border_subtle, 235);
}

fn draw_button_label(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    bounds: Rect,
    label: &str,
    color: u32,
) {
    let Rect { x, y, width, height } = bounds;
    let text_width = sc.measure_text_bold(fonts, label, 11.5);
    sc.draw_text_bold(fonts, label, x + (width - text_width) / 2, y + (height + 9) / 2, 11.5, color);
}

fn tonal_colors(hovered: bool, selected: bool, accent: AccentPalette) -> (u32, u32) {
    let (fill, foreground) = if selected {
        (accent.primary, accent.on_primary)
    } else {
        (accent.secondary_bg, accent.secondary_fg)
    };
    let background = if hovered { th::state_layer(fill, foreground, 8) } else { fill };
    (background, foreground)
}

/// Paints a button in a segmented group and returns the color for its label or icon.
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
    let rad = if active {
        (h / 2).min(th::m3e::SHAPE_MEDIUM)
    } else {
        h / 2
    };
    let (bg, fg) = tonal_colors(hover, active, accent);
    sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    draw_button_label(sc, fonts, Rect::new(x, y, w, h), label, fg);
}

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
    let rad = h / 2;
    sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    draw_button_label(sc, fonts, Rect::new(x, y, w, h), label, accent.on_primary);
}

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
    let rad = h / 2;
    let bg = if hover { accent.surface_elevated } else { accent.bg_base };
    sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    sc.stroke_rounded_rect(x, y, w, h, rad, accent.border_strong, 225);
    draw_button_label(sc, fonts, Rect::new(x, y, w, h), label, accent.soft_fg);
}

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
    let bg = if hover { accent.tertiary_fg } else { accent.tertiary };
    let rad = (h / 2).min(14);
    sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    draw_button_label(sc, fonts, Rect::new(x, y, w, h), label, accent.on_tertiary);
}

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
        th::state_layer(th::DANGER_BG, th::DANGER_TEXT, 8)
    } else {
        th::DANGER_BG
    };
    let rad = h / 2;
    sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
    if !hover {
        sc.stroke_rounded_rect(x, y, w, h, rad, th::DANGER_BORDER, 190);
    }
    draw_button_label(sc, fonts, Rect::new(x, y, w, h), label, th::DANGER_TEXT);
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
            (accent.surface_active, accent.border_strong, accent.text_primary)
        } else {
            (accent.surface_elevated, accent.border_hairline, accent.text_secondary)
        };
        sc.fill_rounded_rect(x, y, w, h, rad, bg, 255);
        sc.stroke_rounded_rect(x, y, w, h, rad, brd, 160);
        let tw = sc.measure_text_w(fonts, label, 11.0, false);
        sc.draw_text_w(fonts, label, x + (w - tw) / 2, y + (h + 8) / 2, 11.0, fg, false);
    }
}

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
    let rad = h / 2;
    sc.fill_rounded_rect(x, y, w, h, rad, accent.input_bg, 255);
    sc.stroke_rounded_rect(
        x,
        y,
        w,
        h,
        rad,
        if focused { accent.primary } else { accent.border_subtle },
        255,
    );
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
    let track_h = 16;
    let ty = cy - track_h / 2;
    let outer_r = track_h / 2;
    let inner_r = 2;
    let gap = 8;
    let kx = x + ((w - 4) as f32 * frac).round() as i32 + 2;

    let left_w = kx - gap - x;
    if left_w > 2 {
        sc.fill_rounded_rect_corners(x, ty, left_w, track_h, outer_r, inner_r, inner_r, outer_r, accent.primary, 255);
    }
    let rx = kx + gap;
    let right_w = x + w - rx;
    if right_w > 2 {
        sc.fill_rounded_rect_corners(rx, ty, right_w, track_h, inner_r, outer_r, outer_r, inner_r, accent.secondary_bg, 255);
        if right_w >= 10 {
            sc.fill_circle(x + w - 6, cy, 2.0, accent.primary, 255);
        }
    }
    let handle_col = if hot { accent.hover } else { accent.primary };
    sc.fill_rounded_rect(kx - 2, cy - 22, 4, 44, 2, handle_col, 255);
}

pub fn draw_wavy_progress(
    sc: &mut ScaledCanvas,
    x: i32,
    y: i32,
    width: i32,
    fraction: f32,
    phase: f32,
    accent: AccentPalette,
) {
    let end = x + (width as f32 * fraction.clamp(0.0, 1.0)).round() as i32;
    if end > x {
        sc.draw_wavy_segment(x, end, y, 3.0, 28.0, phase, 2.0, accent.primary, 255);
    }
    let track = end + 4;
    if track < x + width {
        sc.fill_rounded_rect(track, y - 2, x + width - track, 4, 2, accent.secondary_bg, 255);
        sc.fill_circle(x + width - 2, y, 2.0, accent.primary, 255);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_wavy_slider(
    sc: &mut ScaledCanvas,
    x: i32,
    cy: i32,
    w: i32,
    frac: f32,
    hot: bool,
    phase: f32,
    accent: AccentPalette,
) {
    let frac = frac.clamp(0.0, 1.0);
    let gap = 5;
    let kx = x + ((w - 4) as f32 * frac).round() as i32 + 2;
    if kx - gap > x + 4 {
        sc.draw_wavy_segment(x, kx - gap, cy, 3.0, 22.0, phase, 3.0, accent.primary, 255);
    }
    let rx = kx + gap;
    let right_w = x + w - rx;
    if right_w > 2 {
        sc.fill_rounded_rect(rx, cy - 2, right_w, 4, 2, accent.surface_active, 255);
    }
    let handle_col = if hot { accent.hover } else { accent.primary };
    sc.fill_rounded_rect(kx - 2, cy - 9, 4, 18, 2, handle_col, 255);
}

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
    sc.fill_rounded_rect(x, y, 6, h, 3, accent.bg_sidebar, 190);
    let thumb_h = (((view_h as f32 / total_h as f32) * h as f32).round() as i32).clamp(h.min(24), h);
    let max_scroll = (total_h - view_h).max(1) as f32;
    let frac = (scroll_y as f32 / max_scroll).clamp(0.0, 1.0);
    let ty = y + ((h - thumb_h) as f32 * frac).round() as i32;
    sc.fill_rounded_rect(x + 1, ty, 4, thumb_h, 2, accent.primary, 225);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_toolbar_tooltip(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    x: i32,
    y: i32,
    window_w: i32,
    label: &str,
    accent: AccentPalette,
) {
    let w = sc.measure_text(fonts, label, 11.5) + 20;
    let x = x.clamp(4, (window_w - w - 4).max(4));
    sc.fill_rounded_rect(x, y, w, 24, 8, accent.input_bg, 255);
    sc.stroke_rounded_rect(x, y, w, 24, 8, accent.border_subtle, 200);
    sc.draw_text(fonts, label, x + 10, y + 16, 11.5, accent.text_primary);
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
    sc.fill_circle(14, y + h / 2, 3.2, accent.primary, 255);
    let rw = if right.is_empty() {
        0
    } else {
        sc.measure_text(fonts, right, 10.5) + 20
    };
    let max_lw = (win_w - 34 - rw).max(60);
    let ltxt = sc.truncate_text(fonts, left, 10.5, max_lw);
    sc.draw_text(fonts, &ltxt, 24, y + h / 2 + 4, 10.5, accent.text_secondary);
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
        let radius = th::m3e::SHAPE_LARGE;
        sc.fill_rounded_rect(self.x + 2, self.y + 4, self.w, self.h, radius, accent.input_bg, 130);
        sc.fill_rounded_rect(self.x, self.y, self.w, self.h, radius, accent.surface, 255);
        sc.stroke_rounded_rect(self.x, self.y, self.w, self.h, radius, accent.border_subtle, 220);
        for (i, (label, _, enabled)) in self.items.iter().enumerate() {
            let ry = self.y + self.pad + (i as i32) * self.row_h;
            let hov = self.hover == Some(i);
            if hov && *enabled {
                sc.fill_rounded_rect(
                    self.x + 6,
                    ry + 1,
                    self.w - 12,
                    self.row_h - 2,
                    (self.row_h - 2) / 2,
                    accent.soft_bg,
                    255,
                );
            }
            let fg = if !*enabled {
                accent.text_muted
            } else if hov {
                accent.soft_fg
            } else {
                accent.text_primary
            };
            sc.draw_text_w(fonts, label, self.x + 14, ry + 19, 11.5, fg, hov && *enabled);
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
