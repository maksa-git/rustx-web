//! File-manager-specific tonal glyphs.
use crate::fsops::FileItem;
use rustx_common::gfx::ScaledCanvas;
use rustx_common::icons::{rasterize_svg, RgbaIcon};
use rustx_common::theme::AccentPalette;
use rustx_media::classify::FileKind;
use std::{cell::RefCell, collections::HashMap};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Control {
    Overflow,
    Details,
    Medium,
    Large,
    Home,
    Pin,
    Close,
    Down,
    Menu,
}

pub fn draw_control(sc: &mut ScaledCanvas, control: Control, cx: i32, cy: i32, color: u32) {
    thread_local! {
        static CONTROLS: RefCell<HashMap<(Control, u32), RgbaIcon>> = RefCell::default();
    }
    let shape = match control {
        Control::Overflow => {
            r#"<circle cx="12" cy="5" r="2"/><circle cx="12" cy="12" r="2"/><circle cx="12" cy="19" r="2"/>"#
        }
        Control::Details => {
            r#"<path d="M4 6h16M4 12h16M4 18h16" stroke="white" stroke-width="2" stroke-linecap="round"/>"#
        }
        Control::Medium => {
            r#"<path d="M4 4h2m5 0h2m5 0h2M4 12h2m5 0h2m5 0h2M4 20h2m5 0h2m5 0h2" stroke="white" stroke-width="4" stroke-linecap="round"/>"#
        }
        Control::Large => {
            r#"<rect x="3" y="3" width="8" height="8" rx="2"/><rect x="13" y="3" width="8" height="8" rx="2"/><rect x="3" y="13" width="8" height="8" rx="2"/><rect x="13" y="13" width="8" height="8" rx="2"/>"#
        }
        Control::Home => {
            r#"<path d="M3 11l9-8 9 8M6 9v11h4v-6h4v6h4V9" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Control::Pin => {
            r#"<path d="M12 2l3 6.4 7 .9-5.1 5 1.2 7-6.1-3.3-6.1 3.3 1.2-7L2 9.3l7-.9z"/>"#
        }
        Control::Close => {
            r#"<path d="m6 6 12 12M18 6 6 18" stroke="white" stroke-width="2" stroke-linecap="round"/>"#
        }
        Control::Down => {
            r#"<path d="M12 4v15m-5-5 5 5 5-5" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#
        }
        Control::Menu => {
            r#"<path d="M4 7h16M4 12h16M4 17h16" stroke="white" stroke-width="2" stroke-linecap="round"/>"#
        }
    };
    let size = sc.s(if control == Control::Close { 12 } else { 18 }).max(1) as u32;
    CONTROLS.with_borrow_mut(|cache| {
        let icon = cache.entry((control, size)).or_insert_with(|| {
            let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="white">{shape}</svg>"#);
            rasterize_svg(svg.as_bytes(), size).expect("valid Files control icon")
        });
        let (r, g, b) = rustx_common::gfx::unpack_rgb(color);
        let (x, y) = (sc.s(cx) - size as i32 / 2, sc.s(cy) - size as i32 / 2);
        for (i, pixel) in icon.data.chunks_exact(4).enumerate() {
            if pixel[3] != 0 {
                sc.inner.blend_pixel(x + (i as u32 % size) as i32, y + (i as u32 / size) as i32, r, g, b, pixel[3]);
            }
        }
    });
}

type IconKey = (usize, u32, u32, u32);
thread_local! {
    static CACHE: RefCell<HashMap<IconKey, RgbaIcon>> = RefCell::default();
}

const MARKS: [&str; 10] = [
    "M20 37h24 M20 44h15",
    "M17 46l10-12 8 8 5-5 7 9 M41 28h.1",
    "M27 28l14 9-14 9z",
    "M27 43V29l17-4v15 M27 43c0 5-10 6-10 1s10-6 10-1 M44 40c0 5-10 6-10 1s10-6 10-1",
    "M20 29h16 M20 37h24 M20 45h19",
    "M24 30l-7 7 7 7 M40 30l7 7-7 7 M35 28l-6 18",
    "M20 31h24v17H20z M17 25h30v6H17z M29 38h6",
    "M18 29h28v18H18z M24 34l4 4-4 4 M32 42h7",
    "M31 31l4-4a7 7 0 0 1 10 10l-5 5 M33 43l-4 4a7 7 0 0 1-10-10l5-5 M26 41l12-12",
    "M23 35h18 M23 43h12",
];

// Emblem stroke/fill paths for engraved GNOME 47/48 Nautilus blue folder icons (64x64 viewBox).
const FOLDER_EMBLEMS: [&str; 10] = [
    // 0: blank folder (matches "Games" in Ref 3)
    "",
    // 1: Home
    r#"<path d="M22 39l10-8 10 8M25 37.5V46h5v-5h4v5h5v-8.5" fill="none" stroke="EMB" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/>"#,
    // 2: Desktop
    r#"<rect x="22" y="31" width="20" height="14" rx="2.5" fill="none" stroke="EMB" stroke-width="2.5"/><path d="M22 35h20M26 39h6" stroke="EMB" stroke-width="2.2" stroke-linecap="round"/>"#,
    // 3: Documents
    r#"<path d="M26 29.5h8l5 5V46a2 2 0 0 1-2 2H26a2 2 0 0 1-2-2V31.5a2 2 0 0 1 2-2z" fill="none" stroke="EMB" stroke-width="2.5" stroke-linejoin="round"/><path d="M33.5 29.5V35H39" fill="none" stroke="EMB" stroke-width="2.2" stroke-linejoin="round"/>"#,
    // 4: Downloads
    r#"<path d="M32 29.5v13M26.5 37.5L32 43l5.5-5.5M24 46.5h16" fill="none" stroke="EMB" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/>"#,
    // 5: Music
    r#"<path d="M29 43V32l11-2.5v11" fill="none" stroke="EMB" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/><circle cx="26.5" cy="43.5" r="2.8" fill="none" stroke="EMB" stroke-width="2.4"/><circle cx="37.5" cy="41" r="2.8" fill="none" stroke="EMB" stroke-width="2.4"/>"#,
    // 6: Pictures
    r#"<rect x="22" y="30" width="20" height="16" rx="2.5" fill="none" stroke="EMB" stroke-width="2.5"/><path d="M24 43l5-5 4 4 3-3 4 4" fill="none" stroke="EMB" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/><circle cx="36.5" cy="35" r="1.6" fill="EMB"/>"#,
    // 7: Projects (code/ruler-pencil)
    r#"<path d="M26 33l-5 5.5 5 5.5M38 33l5 5.5-5 5.5M34 31l-4 15" fill="none" stroke="EMB" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    // 8: Public (share)
    r#"<circle cx="26" cy="38.5" r="2.4" fill="EMB"/><circle cx="37" cy="32.5" r="2.4" fill="EMB"/><circle cx="37" cy="44.5" r="2.4" fill="EMB"/><path d="M28.2 37.3l6.6-3.6M28.2 39.7l6.6 3.6" stroke="EMB" stroke-width="2.2" stroke-linecap="round"/>"#,
    // 9: Videos
    r#"<rect x="21.5" y="32" width="14.5" height="13" rx="2.5" fill="none" stroke="EMB" stroke-width="2.5"/><path d="M36 36.2l6.5-3.2v11L36 40.8" fill="none" stroke="EMB" stroke-width="2.4" stroke-linejoin="round"/>"#,
];

fn folder_emblem_idx(name: &str) -> usize {
    match name.to_ascii_lowercase().as_str() {
        "home" => 1,
        "desktop" => 2,
        "documents" => 3,
        "downloads" => 4,
        "music" => 5,
        "pictures" | "photos" => 6,
        "projects" | "dev" | "code" | "src" => 7,
        "public" | "shared" => 8,
        "videos" | "movies" => 9,
        _ => 0,
    }
}

pub fn draw_file_icon_sized(
    sc: &mut ScaledCanvas,
    item: &FileItem,
    x: i32,
    y: i32,
    size: i32,
    accent: AccentPalette,
) {
    let pixels = sc.s(size).max(1) as u32;
    if item.is_dir && !item.is_symlink {
        // Authentic GNOME 47/48 Nautilus blue folder: #3584e4 back tab, #99c1f1 sky-blue front flap.
        let back: u32 = 0x3584E4;
        let front: u32 = if accent.is_light() { 0x62A0EA } else { 0x99C1F1 };
        let emblem: u32 = if accent.is_light() { 0xFFFFFF } else { 0x2B72C7 };
        let emb_idx = folder_emblem_idx(&item.name);
        let key = (100 + emb_idx, pixels, back, front);
        CACHE.with_borrow_mut(|cache| {
            if cache.len() >= 256 && !cache.contains_key(&key) { cache.clear(); }
            let icon = cache.entry(key).or_insert_with(|| {
                let emb = FOLDER_EMBLEMS[emb_idx].replace("EMB", &format!("#{emblem:06x}"));
                let svg = format!(
                    r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">
                    <path d="M6 17a7 7 0 0 1 7-7h10.5c2.2 0 4.2 1 5.6 2.8l2 2.4c.8.9 1.9 1.5 3.1 1.5H51a7 7 0 0 1 7 7v24a7 7 0 0 1-7 7H13a7 7 0 0 1-7-7z" fill="#{back:06x}"/>
                    <rect x="6" y="21.5" width="52" height="32.5" rx="6.5" fill="#{front:06x}"/>
                    {emb}
                    </svg>"##
                );
                rasterize_svg(svg.as_bytes(), pixels).expect("valid embedded folder icon")
            });
            let (x, y) = (sc.s(x), sc.s(y));
            for (i, pixel) in icon.data.chunks_exact(4).enumerate() {
                if pixel[3] != 0 {
                    sc.inner.blend_pixel(
                        x + (i as u32 % pixels) as i32,
                        y + (i as u32 / pixels) as i32,
                        pixel[0],
                        pixel[1],
                        pixel[2],
                        pixel[3],
                    );
                }
            }
        });
        return;
    }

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
    let key = (category, pixels, bg, fg);
    CACHE.with_borrow_mut(|cache| {
        if cache.len() >= 256 && !cache.contains_key(&key) { cache.clear(); }
        let icon = cache.entry(key).or_insert_with(|| {
            let (body, layer) = (
                "M20 6h18q3 0 6 3l9 9q3 3 3 7v23q0 10-10 10H20Q10 58 10 48V16Q10 6 20 6z",
                "M38 6v11q0 7 7 7h11L42 7z",
            );
            let mark = MARKS[category];
            let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">
                <path d="{body}" fill="#{bg:06x}"/><path d="{layer}" fill="#{fg:06x}" opacity=".23"/>
                <path d="{mark}" stroke="#{fg:06x}" fill="none" stroke-width="3.2" stroke-linejoin="round" stroke-linecap="round"/>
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
