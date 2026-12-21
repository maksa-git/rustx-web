use super::{rasterize_svg, RgbaIcon};
use crate::gfx::{scale_u32, unpack_rgb, FontCache, ScaledCanvas};
use crate::theme::AccentPalette;
use crate::ui::{draw_btn, Rect};
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Symbol {
    Search, Back, Forward, Up, Refresh, Eye, EyeOff, Sort, New, Folder, Save,
    Undo, Redo, Palette, Display, Keyboard, Info, Pan, Arrow, Line, Rect,
    RoundRect, FillBox, Ellipse, Pen, Highlight, Text, Number, Pixelate,
    Redact, Crop, Picker, Sparkle, Layers, Delete, NoCrop, Fit, ActualSize,
    Grid, Globe, Code, Play, Chat, Shield, Check, Camera, Calc, Bag, Photo, Music,
    Cursor, Timer, Copy,
    PanelOpen, PanelClose, Activity, Processes, Disk, System, Cpu, Memory, Network, Gpu,
    Pause, Flat, Tree, Stop, Kill, Alert, ChevronUp, ChevronDown, ChevronRight, ChevronLeft,
    Cog, Box, PrevTrack, NextTrack, Volume, VolumeMute, Repeat, Shuffle, Fullscreen,
    ExitFullscreen, ZoomIn, ZoomOut, RotateLeft, RotateRight, File, FileText, Archive,
    Extract, Plus, Minus, Close, Home, Trash, Download, Upload, Terminal, Bookmark, Power,
    Wifi, Menu,
}

impl Symbol {
    fn expressive(self) -> Option<(&'static str, &'static str)> {
        Some(match self {
            Self::PanelOpen => (r#"<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M9 4v16 M13 9l3 3-3 3"/>"#, r#"<path d="M4 6a2 2 0 0 1 2-2h3v16H6a2 2 0 0 1-2-2z"/>"#),
            Self::PanelClose => (r#"<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M9 4v16 M16 9l-3 3 3 3"/>"#, r#"<path d="M4 6a2 2 0 0 1 2-2h3v16H6a2 2 0 0 1-2-2z"/>"#),
            Self::Activity => (r#"<rect x="3" y="4" width="18" height="16" rx="4"/><path d="M5 13h3l2-5 4 8 2-4h3"/>"#, r#"<rect x="3" y="4" width="18" height="16" rx="4"/>"#),
            Self::Processes => (r#"<rect x="4" y="4" width="16" height="16" rx="4"/><path d="M8 8h.1 M11 8h5 M8 12h.1 M11 12h5 M8 16h.1 M11 16h5"/>"#, r#"<rect x="4" y="4" width="16" height="16" rx="4"/>"#),
            Self::Disk => (r#"<rect x="3" y="5" width="18" height="14" rx="4"/><path d="M3 14h18 M16 16.5h1"/>"#, r#"<rect x="3" y="5" width="18" height="14" rx="4"/>"#),
            Self::System => (r#"<rect x="5" y="5" width="14" height="14" rx="4"/><path d="M9 2v3 M15 2v3 M9 19v3 M15 19v3 M2 9h3 M2 15h3 M19 9h3 M19 15h3 M12 10v5 M12 8h.01"/>"#, r#"<rect x="5" y="5" width="14" height="14" rx="4"/>"#),
            Self::Cpu => (r#"<rect x="5" y="5" width="14" height="14" rx="3"/><rect x="9" y="9" width="6" height="6" rx="1"/><path d="M9 2v3 M15 2v3 M9 19v3 M15 19v3 M2 9h3 M2 15h3 M19 9h3 M19 15h3"/>"#, r#"<rect x="5" y="5" width="14" height="14" rx="3"/>"#),
            Self::Memory => (r#"<rect x="2" y="7" width="20" height="10" rx="2"/><path d="M6 10v3 M10 10v3 M14 10v3 M18 10v3 M6 17v2 M10 17v2 M14 17v2 M18 17v2"/>"#, r#"<rect x="2" y="7" width="20" height="10" rx="2"/>"#),
            Self::Network => (r#"<path d="M4 8h14 M15 5l3 3-3 3 M20 16H6 M9 13l-3 3 3 3"/><circle cx="4" cy="8" r="1"/><circle cx="20" cy="16" r="1"/>"#, r#"<circle cx="4" cy="8" r="2"/><circle cx="20" cy="16" r="2"/>"#),
            Self::Gpu => (r#"<rect x="3" y="5" width="18" height="13" rx="3"/><circle cx="9" cy="11.5" r="3"/><circle cx="16" cy="11.5" r="3"/><path d="M7 18v2 M17 18v2"/>"#, r#"<rect x="3" y="5" width="18" height="13" rx="3"/>"#),
            Self::Pause => (r#"<rect x="6" y="4" width="4" height="16" rx="2"/><rect x="14" y="4" width="4" height="16" rx="2"/>"#, r#"<rect x="6" y="4" width="4" height="16" rx="2"/><rect x="14" y="4" width="4" height="16" rx="2"/>"#),
            Self::Flat => (r#"<path d="M4 6h2 M9 6h11 M4 12h2 M9 12h11 M4 18h2 M9 18h11"/>"#, r#"<rect x="2" y="3" width="20" height="18" rx="4"/>"#),
            Self::Tree => (r#"<path d="M5 4v13a2 2 0 0 0 2 2h3 M5 9h5"/><rect x="10" y="6" width="9" height="6" rx="2"/><rect x="10" y="16" width="9" height="6" rx="2"/>"#, r#"<rect x="10" y="6" width="9" height="6" rx="2"/><rect x="10" y="16" width="9" height="6" rx="2"/>"#),
            Self::Stop => (r#"<circle cx="12" cy="12" r="9"/><rect x="9" y="9" width="6" height="6" rx="1"/>"#, r#"<circle cx="12" cy="12" r="9"/>"#),
            Self::Kill => (r#"<path d="M9 3h6l6 6v6l-6 6H9l-6-6V9z M9 9l6 6 M15 9l-6 6"/>"#, r#"<path d="M9 3h6l6 6v6l-6 6H9l-6-6V9z"/>"#),
            Self::Alert => (r#"<path d="M10 4a2.3 2.3 0 0 1 4 0l7 12a2.3 2.3 0 0 1-2 3.5H5A2.3 2.3 0 0 1 3 16z M12 9v4 M12 16h.01"/>"#, r#"<path d="M10 4a2.3 2.3 0 0 1 4 0l7 12a2.3 2.3 0 0 1-2 3.5H5A2.3 2.3 0 0 1 3 16z"/>"#),
            Self::ChevronUp => (r#"<path d="m6 15 6-6 6 6"/>"#, r#"<path d="m6 15 6-6 6 6z"/>"#),
            Self::ChevronDown => (r#"<path d="m6 9 6 6 6-6"/>"#, r#"<path d="m6 9 6 6 6-6z"/>"#),
            Self::ChevronRight => (r#"<path d="m9 6 6 6-6 6"/>"#, r#"<path d="m9 6 6 6-6 6z"/>"#),
            Self::Cog => (r#"<circle cx="12" cy="12" r="7"/><circle cx="12" cy="12" r="2.5"/><path d="M12 2v3 M12 19v3 M2 12h3 M19 12h3 M5 5l2 2 M17 17l2 2 M19 5l-2 2 M7 17l-2 2"/>"#, r#"<circle cx="12" cy="12" r="7"/>"#),
            Self::Box => (r#"<path d="m3 7 9-4 9 4v10l-9 4-9-4z M3 7l9 4 9-4 M12 11v10"/>"#, r#"<path d="m3 7 9-4 9 4v10l-9 4-9-4z"/>"#),
            _ => return None,
        })
    }
    fn path(self) -> &'static str {
        match self {
            Self::Search => "M15 15l5 5 M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0z",
            Self::Back => "M20 12H4l6-6 M4 12l6 6",
            Self::Forward => "M4 12h16l-6-6 M20 12l-6 6",
            Self::Up => "M12 20V4l-6 6 M12 4l6 6",
            Self::Refresh => "M20 10a8 8 0 1 0-1 7 M20 4v6h-6",
            Self::Eye => "M2 12s4-6 10-6 10 6 10 6-4 6-10 6S2 12 2 12z M14 12a2 2 0 1 1-4 0 2 2 0 0 1 4 0z",
            Self::EyeOff => "M2 12s4-6 10-6 10 6 10 6-4 6-10 6S2 12 2 12z M4 3l16 18",
            Self::Sort => "M4 6h10 M4 12h8 M4 18h5 M17 5v14l-3-3 M17 19l3-3",
            Self::New => "M9 3H5v18h14V8l-5-5H9 M14 3v5h5 M12 11v7 M8.5 14.5h7",
            Self::Folder => "M3 8V5h7l3 3h8v11H3z",
            Self::Save => "M4 3h13l3 3v15H4z M8 3v6h8V3 M8 21v-7h8v7",
            Self::Undo => "M9 4l-5 5 5 5 M4 9h10a5 5 0 0 1 0 10h-3",
            Self::Redo => "M15 4l5 5-5 5 M20 9H10a5 5 0 0 0 0 10h3",
            Self::Palette => "M12 3a9 9 0 1 0 0 18h1a2 2 0 0 0 1-4 2 2 0 0 1 1-4h3a3 3 0 0 0 3-3c0-4-4-7-9-7z M7 9h.1 M12 7h.1 M17 9h.1 M6 14h.1",
            Self::Display => "M3 4h18v13H3z M12 17v3 M8 20h8",
            Self::Keyboard => "M2 6h20v12H2z M5 10h.1 M9 10h.1 M13 10h.1 M17 10h.1 M5 14h.1 M9 14h6 M19 14h.1",
            Self::Info => "M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0z M12 11v6 M12 7h.1",
            Self::Pan => "M12 3v18 M3 12h18 M9 6l3-3 3 3 M9 18l3 3 3-3 M6 9l-3 3 3 3 M18 9l3 3-3 3",
            Self::Arrow => "M4 20L20 4 M11 4h9v9",
            Self::Line => "M4 19L20 5",
            Self::Rect => "M3 5h18v14H3z",
            Self::RoundRect => "M7 5h10a4 4 0 0 1 4 4v6a4 4 0 0 1-4 4H7a4 4 0 0 1-4-4V9a4 4 0 0 1 4-4z",
            Self::FillBox => "M3 5h18v14H3z M7 5v14 M12 5v14 M17 5v14",
            Self::Ellipse => "M21 12a9 7 0 1 1-18 0 9 7 0 0 1 18 0z",
            Self::Pen => "M4 20l1-5L16 4l4 4L9 19z M14 6l4 4",
            Self::Highlight => "M7 14 17 4l4 4-10 10z M8 16l-3 4H3 M4 21h9",
            Self::Text => "M4 6h16 M12 6v13 M9 19h6",
            Self::Number => "M9 4 6 20 M17 4l-3 16 M4 9h16 M3 15h16",
            Self::Pixelate => "M3 3h4v4H3z M10 3h4v4h-4z M17 3h4v4h-4z M3 10h4v4H3z M10 10h4v4h-4z M3 17h4v4H3z",
            Self::Redact => "M3 7h18v10H3z M4 10h16 M4 14h16",
            Self::Crop => "M6 3v15h15 M3 6h15v15",
            Self::Picker => "M13 7l4-4 4 4-4 4 M11 5l8 8 M13 8l-8 8-2 5 5-2 8-8",
            Self::Sparkle => "M12 2c0 6 4 10 10 10-6 0-10 4-10 10 0-6-4-10-10-10 6 0 10-4 10-10z",
            Self::Layers => "M2 8l10-5 10 5-10 5z M2 12l10 5 10-5 M2 16l10 5 10-5",
            Self::Delete => "M4 6h16 M9 6V3h6v3 M6 6l1 15h10l1-15 M10 10v7 M14 10v7",
            Self::NoCrop => "M6 3v15h15 M3 6h15v15 M3 3l18 18",
            Self::Fit => "M9 3H3v6 M15 3h6v6 M3 15v6h6 M21 15v6h-6 M8 8h8v8H8z",
            Self::ActualSize => "M3 5h18v14H3z M10 10l2-2v8 M10 16h4",
            Self::Grid => "M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h7v7h-7z",
            Self::Globe => "M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0z M3 12h18 M16 12a4 9 0 1 1-8 0 4 9 0 1 1 8 0z",
            Self::Code => "M8 7l-5 5 5 5 M16 7l5 5-5 5 M14 4l-4 16",
            Self::Play => "M7 4l13 8-13 8z",
            Self::Chat => "M3 4h18v12H9l-6 4z M7 8h10 M7 12h7",
            Self::Shield => "M12 2l8 4v6c0 4-3 7-8 10-5-3-8-6-8-10V6z M8 12l3 3 5-6",
            Self::Check => "M4 12l5 5L20 6",
            Self::Camera => "M3 7h4l2-3h6l2 3h4v13H3z M15 13a3 3 0 1 1-6 0 3 3 0 0 1 6 0z",
            Self::Calc => "M5 2h14v20H5z M8 6h8 M8 11h.1 M16 11h.1 M8 15h.1 M16 15h.1 M8 19h.1 M16 19h.1",
            Self::Bag => "M4 7h16l1 14H3z M9 9V5a3 3 0 0 1 6 0v4",
            Self::Photo => "M3 4h18v16H3z M3 17l6-6 4 4 3-3 5 5 M16 8h.1",
            Self::Music => "M9 18V5l11-2v12 M9 18a3 2 0 1 1-6 0 3 2 0 1 1 6 0 M20 15a3 2 0 1 1-6 0 3 2 0 1 1 6 0",
            Self::Cursor => "M5 3l14 11-7 1-4 6z",
            Self::Timer => "M20 13a8 8 0 1 1-16 0 8 8 0 1 1 16 0z M9 2h6 M12 9v4l3 2 M18 7l2-2",
            Self::Copy => "M8 8h12v13H8z M16 4H4v13",
            // These symbols use the multi-element fragments in `expressive`.
            Self::PanelOpen | Self::PanelClose | Self::Activity | Self::Processes |
            Self::Disk | Self::System | Self::Cpu | Self::Memory | Self::Network |
            Self::Gpu | Self::Pause | Self::Flat | Self::Tree | Self::Stop |
            Self::Kill | Self::Alert | Self::ChevronUp | Self::ChevronDown |
            Self::ChevronRight | Self::Cog | Self::Box => "",
            Self::ChevronLeft => "M15 6l-6 6 6 6",
            Self::PrevTrack => "M5 4v16 M20 4 7 12l13 8z",
            Self::NextTrack => "M19 4v16 M4 4l13 8-13 8z",
            Self::Volume => "M3 9h4l5-4v14l-5-4H3z M16 9a5 5 0 0 1 0 6 M19 6a9 9 0 0 1 0 12",
            Self::VolumeMute => "M3 9h4l5-4v14l-5-4H3z M16 9l5 6 M21 9l-5 6",
            Self::Repeat => "M17 2l4 4-4 4 M21 6H7a4 4 0 0 0-4 4 M7 22l-4-4 4-4 M3 18h14a4 4 0 0 0 4-4",
            Self::Shuffle => "M3 6h3c5 0 7 12 12 12h3 M18 15l3 3-3 3 M3 18h3c2 0 3-2 4-4 M14 8c1-1 2-2 4-2h3 M18 3l3 3-3 3",
            Self::Fullscreen => "M9 3H3v6 M15 3h6v6 M3 15v6h6 M21 15v6h-6",
            Self::ExitFullscreen => "M3 9h6V3 M21 9h-6V3 M3 15h6v6 M21 15h-6v6",
            Self::ZoomIn => "M15 15l5 5 M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0z M7 10h6 M10 7v6",
            Self::ZoomOut => "M15 15l5 5 M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0z M7 10h6",
            Self::RotateLeft => "M4 9a8 8 0 1 1 1 9 M4 4v5h5",
            Self::RotateRight => "M20 9a8 8 0 1 0-1 9 M20 4v5h-5",
            Self::File => "M5 3h9l5 5v13H5z M14 3v5h5",
            Self::FileText => "M5 3h9l5 5v13H5z M14 3v5h5 M8 13h8 M8 17h8",
            Self::Archive => "M3 4h18v4H3z M5 8v12h14V8 M9 12h6",
            Self::Extract => "M3 14v6h18v-6 M12 3v13 M7 8l5-5 5 5",
            Self::Plus => "M12 4v16 M4 12h16",
            Self::Minus => "M4 12h16",
            Self::Close => "M5 5l14 14 M19 5 5 19",
            Self::Home => "M3 11l9-8 9 8 M5 10v10h14V10 M9 20v-6h6v6",
            Self::Trash => "M4 6h16 M9 6V3h6v3 M6 6l1 15h10l1-15 M10 10v7 M14 10v7",
            Self::Download => "M12 3v12 M7 10l5 5 5-5 M3 17v4h18v-4",
            Self::Upload => "M12 16V4 M7 9l5-5 5 5 M3 17v4h18v-4",
            Self::Terminal => "M3 4h18v16H3z M7 8l4 4-4 4 M13 16h4",
            Self::Bookmark => "M6 3h12v18l-6-4-6 4z",
            Self::Power => "M12 2v10 M6 5a9 9 0 1 0 12 0",
            Self::Wifi => "M2 8a15 15 0 0 1 20 0 M5 12a10 10 0 0 1 14 0 M8 16a6 6 0 0 1 8 0 M12 20h.01",
            Self::Menu => "M4 6h16 M4 12h16 M4 18h16",
        }
    }
}

thread_local! {
    static SYMBOLS: RefCell<HashMap<(Symbol, bool, u32), RgbaIcon>> = RefCell::default();
}

fn svg(symbol: Symbol, active: bool) -> String {
    let path = symbol.path();
    let default_outline = format!(r#"<path d="{path}"/>"#);
    let fallback_fill = match symbol {
        Symbol::Folder => r#"<path d="M3 8V5h7l3 3h8v11H3z"/>"#,
        Symbol::Play => r#"<path d="M7 4l13 8-13 8z"/>"#,
        Symbol::Rect | Symbol::FillBox | Symbol::Redact => r#"<rect x="3" y="5" width="18" height="14" rx="1"/>"#,
        Symbol::RoundRect => r#"<rect x="3" y="5" width="18" height="14" rx="4"/>"#,
        Symbol::Ellipse => r#"<ellipse cx="12" cy="12" rx="9" ry="7"/>"#,
        Symbol::File | Symbol::FileText | Symbol::New => r#"<path d="M5 3h9l5 5v13H5z"/>"#,
        Symbol::Photo => r#"<rect x="3" y="4" width="18" height="16" rx="2"/>"#,
        Symbol::Calc => r#"<rect x="5" y="2" width="14" height="20" rx="2"/>"#,
        Symbol::Info | Symbol::Timer => r#"<circle cx="12" cy="12" r="9"/>"#,
        Symbol::Grid => r#"<path d="M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h7v7h-7z"/>"#,
        _ => r#"<rect x="3" y="3" width="18" height="18" rx="5"/>"#,
    };
    let (outline, fill_path) = symbol.expressive().unwrap_or((&default_outline, fallback_fill));
    let fill = if active {
        format!(r#"<g fill="white" fill-opacity=".22" stroke="none">{fill_path}</g>"#)
    } else {
        String::new()
    };
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24">{fill}<g fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{outline}</g></svg>"#
    )
}

pub fn draw_symbol(sc: &mut ScaledCanvas, symbol: Symbol, cx: i32, cy: i32, size: u32, color: u32) {
    draw_symbol_state(sc, symbol, false, cx, cy, size, color);
}

pub fn draw_symbol_state(sc: &mut ScaledCanvas, symbol: Symbol, active: bool, cx: i32, cy: i32, size: u32, color: u32) {
    let pixels = scale_u32(size, sc.scale).max(1);
    if pixels > 512 {
        return;
    }
    SYMBOLS.with_borrow_mut(|cache| {
        if cache.len() >= 512 && !cache.contains_key(&(symbol, active, pixels)) {
            cache.clear();
        }
        let icon = cache.entry((symbol, active, pixels)).or_insert_with(|| {
            rasterize_svg(svg(symbol, active).as_bytes(), pixels).expect("valid built-in symbol")
        });
        draw_tinted_icon(sc, icon, cx, cy, color);
    });
}

fn draw_tinted_icon(sc: &mut ScaledCanvas, icon: &RgbaIcon, cx: i32, cy: i32, color: u32) {
    let x = sc.s(cx) - icon.width as i32 / 2;
    let y = sc.s(cy) - icon.height as i32 / 2;
    let (r, g, b) = unpack_rgb(color);
    for (i, pixel) in icon.data.as_chunks::<4>().0.iter().enumerate() {
        if pixel[3] > 0 {
            let dx = i as u32 % icon.width;
            let dy = i as u32 / icon.width;
            sc.inner.blend_pixel(x + dx as i32, y + dy as i32, r, g, b, pixel[3]);
        }
    }
}

pub fn draw_icon_badge(sc: &mut ScaledCanvas, rect: Rect, symbol: Symbol, active: bool, bg: u32, color: u32, size: u32) {
    sc.fill_rounded_rect(rect.x, rect.y, rect.width, rect.height, (rect.height / 3).clamp(1, 12), bg, 255);
    draw_symbol_state(sc, symbol, active, rect.x + rect.width / 2, rect.y + rect.height / 2, size, color);
}

pub fn draw_icon_label(sc: &mut ScaledCanvas, fonts: &mut FontCache, rect: Rect, text: &str, symbol: Symbol, active: bool, color: u32) {
    if text.is_empty() {
        draw_symbol_state(sc, symbol, active, rect.x + rect.width / 2, rect.y + rect.height / 2, 14, color);
        return;
    }
    let text = sc.truncate_text(fonts, text, 11., (rect.width - 28).max(0));
    let tw = sc.measure_text(fonts, &text, 11.);
    let start = rect.x + (rect.width - tw - 19) / 2;
    draw_symbol_state(sc, symbol, active, start + 7, rect.y + rect.height / 2, 14, color);
    sc.draw_text(fonts, &text, start + 19, rect.y + (rect.height + 8) / 2, 11., color);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_icon_btn(sc: &mut ScaledCanvas, fonts: &mut FontCache, rect: Rect, text: &str, symbol: Symbol, hovered: bool, active: bool, accent: AccentPalette) {
    draw_btn(sc, fonts, rect.x, rect.y, rect.width, rect.height, "", hovered, active, accent);
    let color = if active { accent.on_primary } else { accent.secondary_fg };
    draw_icon_label(sc, fonts, rect, text, symbol, active, color);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_icon_input(sc: &mut ScaledCanvas, fonts: &mut FontCache, rect: Rect, value: &str, placeholder: &str, symbol: Symbol, focused: bool, accent: AccentPalette) {
    let Rect { x, y, width, height } = rect;
    sc.fill_rounded_rect(x, y, width, height, height / 2, accent.input_bg, 255);
    sc.stroke_rounded_rect(x, y, width, height, height / 2, if focused { accent.primary } else { accent.border_subtle }, 255);
    if width < 32 {
        return;
    }
    draw_symbol_state(sc, symbol, focused, x + 16, y + height / 2, 14, accent.text_muted);
    if width <= 44 {
        return;
    }
    let text = if value.is_empty() { placeholder } else { value };
    let mut shown = sc.truncate_text(fonts, text, 11.5, (width - 44).max(0));
    if focused && !value.is_empty() && value.chars().count() < 120 {
        shown.push('|');
    }
    let color = if value.is_empty() { accent.text_muted } else { accent.text_primary };
    sc.draw_text(fonts, &shown, x + 32, y + (height + 9) / 2, 11.5, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_variants_rasterize() {
        use Symbol::*;
        let symbols = [
            Search, Back, Forward, Up, Refresh, Eye, EyeOff, Sort, New, Folder, Save,
            Undo, Redo, Palette, Display, Keyboard, Info, Pan, Arrow, Line, Rect,
            RoundRect, FillBox, Ellipse, Pen, Highlight, Text, Number, Pixelate,
            Redact, Crop, Picker, Sparkle, Layers, Delete, NoCrop, Fit, ActualSize,
            Grid, Globe, Code, Play, Chat, Shield, Check, Camera, Calc, Bag, Photo, Music,
            Cursor, Timer, Copy, PanelOpen, PanelClose, Activity, Processes, Disk, System,
            Cpu, Memory, Network, Gpu, Pause, Flat, Tree, Stop, Kill, Alert, ChevronUp,
            ChevronDown, ChevronRight, ChevronLeft, Cog, Box, PrevTrack, NextTrack, Volume,
            VolumeMute, Repeat, Shuffle, Fullscreen, ExitFullscreen, ZoomIn, ZoomOut,
            RotateLeft, RotateRight, File, FileText, Archive, Extract, Plus, Minus, Close,
            Home, Trash, Download, Upload, Terminal, Bookmark, Power, Wifi, Menu,
        ];
        for symbol in symbols {
            for active in [false, true] {
                let image = rasterize_svg(svg(symbol, active).as_bytes(), 24).expect("valid SVG");
                assert!(image.data.as_chunks::<4>().0.iter().any(|p| p[3] != 0), "{symbol:?} active={active}");
            }
        }
    }
}
