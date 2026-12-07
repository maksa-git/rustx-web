use std::fs;
use std::path::PathBuf;

pub const BG_DEEP: u32 = 0x0A0C0F;
pub const BG_BASE: u32 = 0x0E1014;
pub const BG_SIDEBAR: u32 = 0x111419;
pub const BG_HEADER: u32 = 0x14171E;
pub const SURFACE: u32 = 0x171B22;
pub const SURFACE_ELEVATED: u32 = 0x1C2029;
pub const SURFACE_ACTIVE: u32 = 0x222733;
pub const INPUT_BG: u32 = 0x0B0D11;
pub const BORDER_HAIRLINE: u32 = 0x222630;
pub const BORDER_SUBTLE: u32 = 0x2A303D;
pub const BORDER_STRONG: u32 = 0x3A4252;
pub const TEXT_PRIMARY: u32 = 0xF3F4F6;
pub const TEXT_SECONDARY: u32 = 0x9CA3AF;
pub const TEXT_MUTED: u32 = 0x6B7280;
pub const SUCCESS: u32 = 0x10B981;
pub const SUCCESS_SOFT: u32 = 0x34D399;
pub const SUCCESS_BG: u32 = 0x102820;
pub const DANGER: u32 = 0xE11D48;
pub const DANGER_SOFT: u32 = 0xFB7185;
pub const DANGER_TEXT: u32 = 0xFDA4AF;
pub const DANGER_BG: u32 = 0x2B141C;
pub const DANGER_BORDER: u32 = 0x5E2133;
pub const UPSTREAM_FG: u32 = 0xC4B5FD;
pub const UPSTREAM_BG: u32 = 0x211B33;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccentPalette {
    pub name: &'static str,
    pub primary: u32,
    pub hover: u32,
    pub dark: u32,
    pub border: u32,
    pub soft_bg: u32,
    pub soft_fg: u32,
}

pub const ACCENTS: [AccentPalette; 5] = [
    AccentPalette {
        name: "Cobalt",
        primary: 0x3B82F6,
        hover: 0x4F90FA,
        dark: 0x2563EB,
        border: 0x60A5FA,
        soft_bg: 0x16243D,
        soft_fg: 0x93C5FD,
    },
    AccentPalette {
        name: "Emerald",
        primary: 0x10B981,
        hover: 0x22C58E,
        dark: 0x059669,
        border: 0x34D399,
        soft_bg: 0x102922,
        soft_fg: 0x6EE7B7,
    },
    AccentPalette {
        name: "Indigo",
        primary: 0x6366F1,
        hover: 0x7679F5,
        dark: 0x4F46E5,
        border: 0x818CF8,
        soft_bg: 0x1D1E3A,
        soft_fg: 0xA5B4FC,
    },
    AccentPalette {
        name: "Amber",
        primary: 0xF59E0B,
        hover: 0xFBBF24,
        dark: 0xD97706,
        border: 0xFCD34D,
        soft_bg: 0x2C2111,
        soft_fg: 0xFDE68A,
    },
    AccentPalette {
        name: "Graphite",
        primary: 0x525B6C,
        hover: 0x647085,
        dark: 0x3F4756,
        border: 0x9CA3AF,
        soft_bg: 0x1E222B,
        soft_fg: 0xE5E7EB,
    },
];

#[inline]
pub fn accent_by_idx(idx: usize) -> AccentPalette {
    ACCENTS.get(idx).copied().unwrap_or(ACCENTS[0])
}

/// Reads the user's saved `ACCENT=<n>` preset index from `~/.config/rustx-shell/settings.conf`.
pub fn load_saved_accent() -> usize {
    let Ok(home) = std::env::var("HOME") else {
        return 0;
    };
    let path = PathBuf::from(home).join(".config/rustx-shell/settings.conf");
    let Ok(content) = fs::read_to_string(path) else {
        return 0;
    };
    for line in content.lines() {
        if let Some(v) = line.trim().strip_prefix("ACCENT=") {
            if let Ok(idx) = v.trim().parse::<usize>() {
                if idx < ACCENTS.len() {
                    return idx;
                }
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accent_palette_bounds() {
        assert_eq!(ACCENTS.len(), 5);
        assert_eq!(accent_by_idx(0).name, "Cobalt");
        assert_eq!(accent_by_idx(4).name, "Graphite");
        assert_eq!(accent_by_idx(99).name, ACCENTS[0].name);
    }
}
