use super::{rasterize_svg, RgbaIcon};
use crate::gfx::{scale_u32, unpack_rgb, ScaledCanvas};
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Symbol {
    Search, Back, Forward, Up, Refresh, Eye, EyeOff, Sort, New, Folder, Save,
    Undo, Redo, Palette, Display, Keyboard, Info, Pan, Arrow, Line, Rect,
    RoundRect, FillBox, Ellipse, Pen, Highlight, Text, Number, Pixelate,
    Redact, Crop, Picker, Sparkle, Layers, Delete, NoCrop, Fit, ActualSize,
    Grid, Globe, Code, Play, Chat, Shield, Check, Camera, Calc, Bag, Photo, Music,
    Cursor, Timer, Copy,
}

impl Symbol {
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
        }
    }
}

thread_local! {
    static SYMBOLS: RefCell<HashMap<(Symbol, u32), RgbaIcon>> = RefCell::default();
}

pub fn draw_symbol(sc: &mut ScaledCanvas, symbol: Symbol, cx: i32, cy: i32, size: u32, color: u32) {
    let pixels = scale_u32(size, sc.scale);
    SYMBOLS.with_borrow_mut(|cache| {
        let icon = cache.entry((symbol, pixels)).or_insert_with(|| {
            let path = symbol.path();
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path d="{path}" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
            );
            rasterize_svg(svg.as_bytes(), pixels).expect("valid built-in symbol")
        });
        draw_tinted_icon(sc, icon, cx, cy, color);
    });
}

fn draw_tinted_icon(sc: &mut ScaledCanvas, icon: &RgbaIcon, cx: i32, cy: i32, color: u32) {
    let x = sc.s(cx) - icon.width as i32 / 2;
    let y = sc.s(cy) - icon.height as i32 / 2;
    let (r, g, b) = unpack_rgb(color);
    for (i, pixel) in icon.data.chunks_exact(4).enumerate() {
        if pixel[3] > 0 {
            let dx = i as u32 % icon.width;
            let dy = i as u32 / icon.width;
            sc.inner.blend_pixel(x + dx as i32, y + dy as i32, r, g, b, pixel[3]);
        }
    }
}
