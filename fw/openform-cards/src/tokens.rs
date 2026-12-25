pub const TYPE_PX: [i32; 4] = [32, 44, 64, 128];
pub const ICON_PX: [i32; 4] = [0, 64, 112, 0];

pub const DISPLAY_RADIUS: i32 = 100;
pub const SAFE_MARGIN: i32 = 12;
pub const SAFE_TOP: i32 = 56;
pub const SAFE_BOTTOM: i32 = 472;

pub const S: u8 = 0;
pub const M: u8 = 1;
pub const L: u8 = 2;
pub const XL: u8 = 3;

pub struct Skin {
    pub bg: u16,
    pub text: u16,
    pub muted: u16,
    pub accent: u16,
    pub on_accent: u16,
    pub surface: u16,
    pub warn: u16,
    pub on_warn: u16,
    pub dot: u16,
    pub control_radius: u8,
    pub panel_radius: u8,
    pub ring_width: u8,
    pub side: i32,
}

pub const fn rgb(v: u32) -> u16 {
    ((v >> 8 & 0xF800) | (v >> 5 & 0x07E0) | (v >> 3 & 0x001F)) as u16
}

pub const SKINS: [Skin; 2] = [
    Skin {
        bg: rgb(0x000000),
        text: rgb(0xFFFFFF),
        muted: rgb(0xB4B8BC),
        accent: rgb(0x6FE3BC),
        on_accent: rgb(0x00140C),
        surface: rgb(0x26292D),
        warn: rgb(0xFFC24B),
        on_warn: rgb(0x1A1000),
        dot: rgb(0x70757A),
        control_radius: 255,
        panel_radius: 32,
        ring_width: 12,
        side: 24,
    },
    Skin {
        bg: rgb(0xF4F1EA),
        text: rgb(0x14130F),
        muted: rgb(0x4E4B44),
        accent: rgb(0x1F4FBF),
        on_accent: rgb(0xFFFFFF),
        surface: rgb(0xDDD8CC),
        warn: rgb(0x8A3B00),
        on_warn: rgb(0xFFFFFF),
        dot: rgb(0x8C877C),
        control_radius: 20,
        panel_radius: 16,
        ring_width: 8,
        side: 24,
    },
];

pub const TEXT_OFFLINE: &str = "Offline";
pub const TEXT_EXPIRED: &str = "Expired";
pub const TEXT_NO_CONNECTION: &str = "No connection";
pub const TEXT_EMPTY: &str = "Nothing to show";
