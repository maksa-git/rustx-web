use rustx_common::{
    gfx::{scale_u32, unpack_rgb, FontCache, ScaledCanvas},
    icons::{draw_symbol, rasterize_svg, RgbaIcon, Symbol},
    theme::AccentPalette,
    ui::{draw_btn, Rect},
};
use std::{cell::RefCell, collections::HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    PanelOpen,
    PanelClose,
    Activity,
    Processes,
    Disk,
    System,
    Cpu,
    Memory,
    Network,
    Gpu,
    Pause,
    Flat,
    Tree,
    Stop,
    Kill,
    Alert,
    Up,
    Down,
    Right,
    Cog,
    Box,
}

impl Icon {
    fn paths(self) -> (&'static str, &'static str) {
        match self {
            Self::PanelOpen => (
                r#"<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M9 4v16 M13 9l3 3-3 3"/>"#,
                r#"<path d="M4 6a2 2 0 0 1 2-2h3v16H6a2 2 0 0 1-2-2z"/>"#,
            ),
            Self::PanelClose => (
                r#"<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M9 4v16 M16 9l-3 3 3 3"/>"#,
                r#"<path d="M4 6a2 2 0 0 1 2-2h3v16H6a2 2 0 0 1-2-2z"/>"#,
            ),
            Self::Activity => (
                r#"<rect x="3" y="4" width="18" height="16" rx="4"/><path d="M5 13h3l2-5 4 8 2-4h3"/>"#,
                r#"<rect x="3" y="4" width="18" height="16" rx="4"/>"#,
            ),
            Self::Processes => (
                r#"<rect x="4" y="4" width="16" height="16" rx="4"/><path d="M8 8h.1 M11 8h5 M8 12h.1 M11 12h5 M8 16h.1 M11 16h5"/>"#,
                r#"<rect x="4" y="4" width="16" height="16" rx="4"/>"#,
            ),
            Self::Disk => (
                r#"<rect x="3" y="5" width="18" height="14" rx="4"/><path d="M3 14h18 M16 16.5h1"/>"#,
                r#"<rect x="3" y="5" width="18" height="14" rx="4"/>"#,
            ),
            Self::System => (
                r#"<rect x="5" y="5" width="14" height="14" rx="4"/><path d="M9 2v3 M15 2v3 M9 19v3 M15 19v3 M2 9h3 M2 15h3 M19 9h3 M19 15h3 M12 10v5 M12 8h.01"/>"#,
                r#"<rect x="5" y="5" width="14" height="14" rx="4"/>"#,
            ),
            Self::Cpu => (
                r#"<rect x="5" y="5" width="14" height="14" rx="3"/><rect x="9" y="9" width="6" height="6" rx="1"/><path d="M9 2v3 M15 2v3 M9 19v3 M15 19v3 M2 9h3 M2 15h3 M19 9h3 M19 15h3"/>"#,
                r#"<rect x="5" y="5" width="14" height="14" rx="3"/>"#,
            ),
            Self::Memory => (
                r#"<rect x="2" y="7" width="20" height="10" rx="2"/><path d="M6 10v3 M10 10v3 M14 10v3 M18 10v3 M6 17v2 M10 17v2 M14 17v2 M18 17v2"/>"#,
                r#"<rect x="2" y="7" width="20" height="10" rx="2"/>"#,
            ),
            Self::Network => (
                r#"<path d="M4 8h14 M15 5l3 3-3 3 M20 16H6 M9 13l-3 3 3 3"/><circle cx="4" cy="8" r="1"/><circle cx="20" cy="16" r="1"/>"#,
                r#"<circle cx="4" cy="8" r="2"/><circle cx="20" cy="16" r="2"/>"#,
            ),
            Self::Gpu => (
                r#"<rect x="3" y="5" width="18" height="13" rx="3"/><circle cx="9" cy="11.5" r="3"/><circle cx="16" cy="11.5" r="3"/><path d="M7 18v2 M17 18v2"/>"#,
                r#"<rect x="3" y="5" width="18" height="13" rx="3"/>"#,
            ),
            Self::Pause => (
                r#"<rect x="6" y="4" width="4" height="16" rx="2"/><rect x="14" y="4" width="4" height="16" rx="2"/>"#,
                r#"<rect x="6" y="4" width="4" height="16" rx="2"/><rect x="14" y="4" width="4" height="16" rx="2"/>"#,
            ),
            Self::Flat => (
                r#"<path d="M4 6h2 M9 6h11 M4 12h2 M9 12h11 M4 18h2 M9 18h11"/>"#,
                r#"<rect x="2" y="3" width="20" height="18" rx="4"/>"#,
            ),
            Self::Tree => (
                r#"<path d="M5 4v13a2 2 0 0 0 2 2h3 M5 9h5"/><rect x="10" y="6" width="9" height="6" rx="2"/><rect x="10" y="16" width="9" height="6" rx="2"/>"#,
                r#"<rect x="10" y="6" width="9" height="6" rx="2"/><rect x="10" y="16" width="9" height="6" rx="2"/>"#,
            ),
            Self::Stop => (
                r#"<circle cx="12" cy="12" r="9"/><rect x="9" y="9" width="6" height="6" rx="1"/>"#,
                r#"<circle cx="12" cy="12" r="9"/>"#,
            ),
            Self::Kill => (
                r#"<path d="M9 3h6l6 6v6l-6 6H9l-6-6V9z M9 9l6 6 M15 9l-6 6"/>"#,
                r#"<path d="M9 3h6l6 6v6l-6 6H9l-6-6V9z"/>"#,
            ),
            Self::Alert => (
                r#"<path d="M10 4a2.3 2.3 0 0 1 4 0l7 12a2.3 2.3 0 0 1-2 3.5H5A2.3 2.3 0 0 1 3 16z M12 9v4 M12 16h.01"/>"#,
                r#"<path d="M10 4a2.3 2.3 0 0 1 4 0l7 12a2.3 2.3 0 0 1-2 3.5H5A2.3 2.3 0 0 1 3 16z"/>"#,
            ),
            Self::Up => (
                r#"<path d="m6 15 6-6 6 6"/>"#,
                r#"<path d="m6 15 6-6 6 6z"/>"#,
            ),
            Self::Down => (
                r#"<path d="m6 9 6 6 6-6"/>"#,
                r#"<path d="m6 9 6 6 6-6z"/>"#,
            ),
            Self::Right => (
                r#"<path d="m9 6 6 6-6 6"/>"#,
                r#"<path d="m9 6 6 6-6 6z"/>"#,
            ),
            Self::Cog => (
                r#"<circle cx="12" cy="12" r="7"/><circle cx="12" cy="12" r="2.5"/><path d="M12 2v3 M12 19v3 M2 12h3 M19 12h3 M5 5l2 2 M17 17l2 2 M19 5l-2 2 M7 17l-2 2"/>"#,
                r#"<circle cx="12" cy="12" r="7"/>"#,
            ),
            Self::Box => (
                r#"<path d="m3 7 9-4 9 4v10l-9 4-9-4z M3 7l9 4 9-4 M12 11v10"/>"#,
                r#"<path d="m3 7 9-4 9 4v10l-9 4-9-4z"/>"#,
            ),
        }
    }
}

fn svg(icon: Icon, active: bool) -> String {
    let (outline, fill) = icon.paths();
    let fill = if active {
        format!(r#"<g fill="white" fill-opacity=".22" stroke="none">{fill}</g>"#)
    } else {
        String::new()
    };
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24">{fill}<g fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{outline}</g></svg>"#
    )
}

thread_local! {
    static CACHE: RefCell<HashMap<(Icon, bool, u32), RgbaIcon>> = RefCell::default();
}

pub fn draw(
    sc: &mut ScaledCanvas,
    icon: Icon,
    active: bool,
    cx: i32,
    cy: i32,
    size: u32,
    color: u32,
) {
    let pixels = scale_u32(size, sc.scale).max(1);
    CACHE.with_borrow_mut(|cache| {
        let image = cache.entry((icon, active, pixels)).or_insert_with(|| {
            rasterize_svg(svg(icon, active).as_bytes(), pixels).expect("valid monitor icon")
        });
        let (r, g, b) = unpack_rgb(color);
        let x = sc.s(cx) - image.width as i32 / 2;
        let y = sc.s(cy) - image.height as i32 / 2;
        for (i, pixel) in image.data.as_chunks::<4>().0.iter().enumerate() {
            if pixel[3] != 0 {
                sc.inner.blend_pixel(
                    x + (i as u32 % pixels) as i32,
                    y + (i as u32 / pixels) as i32,
                    r,
                    g,
                    b,
                    pixel[3],
                );
            }
        }
    });
}

pub fn badge(
    sc: &mut ScaledCanvas,
    rect: Rect,
    icon: Icon,
    active: bool,
    bg: u32,
    color: u32,
    size: u32,
) {
    sc.fill_rounded_rect(
        rect.x,
        rect.y,
        rect.width,
        rect.height,
        (rect.height / 3).clamp(1, 12),
        bg,
        255,
    );
    draw(
        sc,
        icon,
        active,
        rect.x + rect.width / 2,
        rect.y + rect.height / 2,
        size,
        color,
    );
}

pub enum Glyph {
    Custom(Icon),
    Shared(Symbol),
}

pub fn glyph(
    sc: &mut ScaledCanvas,
    icon: Glyph,
    active: bool,
    cx: i32,
    cy: i32,
    size: u32,
    color: u32,
) {
    match icon {
        Glyph::Custom(icon) => draw(sc, icon, active, cx, cy, size, color),
        Glyph::Shared(symbol) => draw_symbol(sc, symbol, cx, cy, size, color),
    }
}

pub fn label(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    rect: Rect,
    text: &str,
    icon: Glyph,
    active: bool,
    color: u32,
) {
    let text = sc.truncate_text(fonts, text, 11., (rect.width - 28).max(0));
    let tw = sc.measure_text(fonts, &text, 11.);
    let start = rect.x + (rect.width - tw - 19) / 2;
    glyph(
        sc,
        icon,
        active,
        start + 7,
        rect.y + rect.height / 2,
        14,
        color,
    );
    sc.draw_text(
        fonts,
        &text,
        start + 19,
        rect.y + (rect.height + 8) / 2,
        11.,
        color,
    );
}

pub fn button(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    rect: Rect,
    text: &str,
    icon: Glyph,
    states: (bool, bool),
    a: AccentPalette,
) {
    draw_btn(
        sc,
        fonts,
        rect.x,
        rect.y,
        rect.width,
        rect.height,
        "",
        states.0,
        states.1,
        a,
    );
    let fg = if states.1 {
        a.on_primary
    } else {
        a.secondary_fg
    };
    label(sc, fonts, rect, text, icon, states.1, fg);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_variants_rasterize() {
        let icons = [
            Icon::PanelOpen,
            Icon::PanelClose,
            Icon::Activity,
            Icon::Processes,
            Icon::Disk,
            Icon::System,
            Icon::Cpu,
            Icon::Memory,
            Icon::Network,
            Icon::Gpu,
            Icon::Pause,
            Icon::Flat,
            Icon::Tree,
            Icon::Stop,
            Icon::Kill,
            Icon::Alert,
            Icon::Up,
            Icon::Down,
            Icon::Right,
            Icon::Cog,
            Icon::Box,
        ];
        for icon in icons {
            for active in [false, true] {
                let image = rasterize_svg(svg(icon, active).as_bytes(), 24).expect("valid SVG");
                assert!(
                    image.data.as_chunks::<4>().0.iter().any(|p| p[3] > 0),
                    "{icon:?} active={active}"
                );
            }
        }
    }
}
