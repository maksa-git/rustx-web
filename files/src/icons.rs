//! File-manager-specific tonal glyphs.
use crate::fsops::FileItem;
use rustx_common::gfx::ScaledCanvas;
use rustx_common::icons::{rasterize_svg, RgbaIcon};
use rustx_common::theme::AccentPalette;
use rustx_media::classify::FileKind;
use std::{cell::RefCell, collections::HashMap};

type IconKey = (usize, u32, u32, u32, u32);
thread_local! {
    static CACHE: RefCell<HashMap<IconKey, RgbaIcon>> = RefCell::default();
}

const MARKS: [&str; 10] = [
    "M19 36h26 M19 43h16",
    "M15 45l12-13 8 8 5-5 9 10 M41 27h.1",
    "M27 28l14 9-14 9z",
    "M27 43V29l17-4v15 M27 43c0 5-10 6-10 1s10-6 10-1 M44 40c0 5-10 6-10 1s10-6 10-1",
    "M20 29h16 M20 37h24 M20 45h19",
    "M24 30l-7 7 7 7 M40 30l7 7-7 7 M35 28l-6 18",
    "M19 30h26v17H19z M17 29l3-6h24l3 6 M28 37h8",
    "M18 29h28v18H18z M24 34l4 4-4 4 M32 42h7",
    "M31 31l4-4a7 7 0 0 1 10 10l-5 5 M33 43l-4 4a7 7 0 0 1-10-10l5-5 M26 41l12-12",
    "M23 35h18 M23 43h12",
];

pub fn draw_file_icon(
    sc: &mut ScaledCanvas,
    item: &FileItem,
    x: i32,
    y: i32,
    accent: AccentPalette,
) {
    draw_file_icon_sized(sc, item, x, y, 22, accent);
}

pub fn draw_file_icon_sized(
    sc: &mut ScaledCanvas,
    item: &FileItem,
    x: i32,
    y: i32,
    size: i32,
    accent: AccentPalette,
) {
    let (category, bg, fg) = if item.is_symlink {
        (8, accent.secondary_bg, accent.secondary_fg)
    } else {
        match item.kind {
            FileKind::Directory => (0, accent.soft_bg, accent.soft_fg),
            FileKind::Image => (1, accent.tertiary_bg, accent.tertiary_fg),
            FileKind::Video => (2, accent.tertiary_bg, accent.tertiary_fg),
            FileKind::Audio => (3, accent.tertiary_bg, accent.tertiary_fg),
            FileKind::Document => (4, accent.secondary_bg, accent.secondary_fg),
            FileKind::Text => (5, accent.secondary_bg, accent.secondary_fg),
            FileKind::Archive => (6, accent.secondary_bg, accent.secondary_fg),
            FileKind::Executable => (7, accent.danger_bg, accent.danger_fg),
            FileKind::Other => (9, accent.surface_active, accent.text_secondary),
        }
    };
    let pixels = sc.s(size).max(1) as u32;
    let key = (category, pixels, bg, fg, accent.primary);
    CACHE.with_borrow_mut(|cache| {
        if cache.len() >= 256 && !cache.contains_key(&key) { cache.clear(); }
        let icon = cache.entry(key).or_insert_with(|| {
            let (body, layer) = if category == 0 {
                ("M4 24v-6q0-7 7-7h12q4 0 7 5l2 3h20q8 0 8 8v21q0 8-8 8H12q-8 0-8-8z",
                 "M4 31q0-7 8-7h40q8 0 8 7v17q0 8-8 8H12q-8 0-8-8z")
            } else {
                ("M21 5h17q4 0 7 3l10 10q3 3 3 8v23q0 10-10 10H20q-12 0-12-12V18Q8 5 21 5z",
                 "M38 5v11q0 8 8 8h12L42 7z")
            };
            let accent_color = accent.primary;
            let mark = MARKS[category];
            let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">
                <path d="{body}" fill="#{bg:06x}"/><path d="{layer}" fill="#{accent_color:06x}" opacity=".26"/>
                <path d="{mark}" stroke="#{fg:06x}" fill="none" stroke-width="3.8" stroke-linejoin="round" stroke-linecap="round"/>
                </svg>"##);
            rasterize_svg(svg.as_bytes(), pixels).expect("valid embedded file icon")
        });
        let (x, y) = (sc.s(x), sc.s(y));
        for (i, pixel) in icon.data.chunks_exact(4).enumerate() {
            if pixel[3] != 0 {
                sc.inner.blend_pixel(x + (i as u32 % pixels) as i32, y + (i as u32 / pixels) as i32,
                    pixel[0], pixel[1], pixel[2], pixel[3]);
            }
        }
    });
}
