//! Skinnable Docklys / Openform colour token system (`Skin`).
//! Defaults to strict OLED Monochrome (pure black, true neutral greys, pure white).
//! Any game consumes only `&Skin` tokens so user/OS skins apply cleanly across every module.

use crate::raster::grey565;

pub const fn rgb565(r: u8, g: u8, b: u8) -> u16 {
    (((r as u16) & 0xF8) << 8) | (((g as u16) & 0xFC) << 3) | ((b as u16) >> 3)
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum SkinId {
    Monochrome = 0,
    Paper = 1,
    Pastel = 2,
    Warm2048 = 3,
}

impl SkinId {
    pub const COUNT: u8 = 4;

    pub const fn from_u8(v: u8) -> Self {
        match v % Self::COUNT {
            0 => Self::Monochrome,
            1 => Self::Paper,
            2 => Self::Pastel,
            _ => Self::Warm2048,
        }
    }

    pub const fn name(self) -> &'static [u8] {
        match self {
            Self::Monochrome => b"MONO",
            Self::Paper => b"PAPER",
            Self::Pastel => b"PASTEL",
            Self::Warm2048 => b"WARM",
        }
    }

    pub const fn skin(self) -> &'static Skin {
        match self {
            Self::Monochrome => &SKIN_MONOCHROME,
            Self::Paper => &SKIN_PAPER,
            Self::Pastel => &SKIN_PASTEL,
            Self::Warm2048 => &SKIN_WARM_2048,
        }
    }
}

#[derive(Copy, Clone)]
pub struct Skin {
    pub bg: u16,
    pub surface: u16,
    pub surface_alt: u16,
    pub line: u16,
    pub ink: u16,
    pub muted: u16,
    pub accent: u16,
    pub accent_ink: u16,
    pub subtle_num: u16,
    /// Progressive ramp for 2048 / grid / Minesweeper / Blocks (index 0 = empty, 1..11 = tiers).
    pub ramp_bg: [u16; 12],
    pub ramp_fg: [u16; 12],
}

/// Default: strict OLED Black & White (zero colour cast: R == B, G == 2*R).
pub const SKIN_MONOCHROME: Skin = Skin {
    bg: 0x0000,
    surface: grey565(28),
    surface_alt: grey565(46),
    line: grey565(62),
    ink: 0xFFFF,
    muted: grey565(120),
    accent: 0xFFFF,
    accent_ink: 0x0000,
    subtle_num: grey565(82),
    ramp_bg: [
        grey565(22),
        grey565(40),
        grey565(60),
        grey565(84),
        grey565(112),
        grey565(142),
        grey565(172),
        grey565(200),
        grey565(224),
        grey565(240),
        0xFFFF,
        0xFFFF,
    ],
    ramp_fg: [
        grey565(90),
        0xFFFF,
        0xFFFF,
        0xFFFF,
        0xFFFF,
        0x0000,
        0x0000,
        0x0000,
        0x0000,
        0x0000,
        0x0000,
        0x0000,
    ],
};

/// Pure white Openform Paper skin.
pub const SKIN_PAPER: Skin = Skin {
    bg: 0xFFFF,
    surface: grey565(238),
    surface_alt: grey565(216),
    line: grey565(192),
    ink: grey565(18),
    muted: grey565(122),
    accent: grey565(18),
    accent_ink: 0xFFFF,
    subtle_num: grey565(196),
    ramp_bg: [
        grey565(236),
        grey565(220),
        grey565(200),
        grey565(176),
        grey565(148),
        grey565(118),
        grey565(92),
        grey565(68),
        grey565(48),
        grey565(32),
        grey565(16),
        0x0000,
    ],
    ramp_fg: [
        grey565(160),
        grey565(24),
        grey565(24),
        grey565(24),
        0xFFFF,
        0xFFFF,
        0xFFFF,
        0xFFFF,
        0xFFFF,
        0xFFFF,
        0xFFFF,
        0xFFFF,
    ],
};

/// Low-saturation pastel accents on pure OLED black (20-38% HSL).
pub const SKIN_PASTEL: Skin = Skin {
    bg: 0x0000,
    surface: rgb565(26, 28, 32),
    surface_alt: rgb565(44, 48, 56),
    line: rgb565(64, 70, 80),
    ink: rgb565(242, 244, 248),
    muted: rgb565(132, 138, 148),
    accent: rgb565(154, 208, 188), // soft sage mint
    accent_ink: 0x0000,
    subtle_num: rgb565(82, 88, 98),
    ramp_bg: [
        rgb565(24, 26, 30),
        rgb565(48, 54, 62),
        rgb565(68, 86, 98),
        rgb565(86, 122, 114),
        rgb565(118, 154, 140),
        rgb565(144, 168, 198),
        rgb565(168, 152, 198),
        rgb565(204, 156, 152),
        rgb565(214, 184, 136),
        rgb565(198, 212, 162),
        rgb565(228, 224, 216),
        0xFFFF,
    ],
    ramp_fg: [
        rgb565(90, 94, 102),
        0xFFFF,
        0xFFFF,
        0xFFFF,
        0x0000,
        0x0000,
        0x0000,
        0x0000,
        0x0000,
        0x0000,
        0x0000,
        0x0000,
    ],
};

/// Warm classic 2048-inspired tactile skin.
pub const SKIN_WARM_2048: Skin = Skin {
    bg: rgb565(248, 246, 240),
    surface: rgb565(188, 174, 160),
    surface_alt: rgb565(206, 194, 180),
    line: rgb565(166, 152, 138),
    ink: rgb565(114, 106, 98),
    muted: rgb565(146, 136, 126),
    accent: rgb565(234, 124, 88),
    accent_ink: 0xFFFF,
    subtle_num: rgb565(194, 182, 170),
    ramp_bg: [
        rgb565(206, 194, 180),
        rgb565(238, 228, 218),
        rgb565(236, 224, 200),
        rgb565(242, 178, 120),
        rgb565(244, 148, 98),
        rgb565(244, 124, 94),
        rgb565(242, 94, 60),
        rgb565(236, 206, 114),
        rgb565(236, 200, 98),
        rgb565(236, 194, 80),
        rgb565(236, 190, 64),
        rgb565(60, 56, 52),
    ],
    ramp_fg: [
        rgb565(176, 164, 152),
        rgb565(116, 108, 100),
        rgb565(116, 108, 100),
        0xFFFF,
        0xFFFF,
        0xFFFF,
        0xFFFF,
        0xFFFF,
        0xFFFF,
        0xFFFF,
        0xFFFF,
        0xFFFF,
    ],
};
