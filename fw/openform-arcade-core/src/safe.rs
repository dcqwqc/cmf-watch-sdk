//! Capability-driven rounded-corner safe geometry & reusable monochrome HUD primitives.
//!
//! Aligns with Openform Principles P02/P03/P05/P10: adapts mathematically to any surface's
//! `(width, height, corner_radius)` capabilities rather than hardcoding device names.

use crate::raster::{Area, Surface};
use crate::skin::Skin;

/// Capability descriptor for any Openform display surface (desktop window, phone, square/round watch).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct DisplayCaps {
    pub width: i32,
    pub height: i32,
    pub corner_radius: i32,
    pub has_accel: bool,
    pub has_haptics: bool,
    pub has_ble_bridge: bool,
}

impl DisplayCaps {
    /// CMF Watch Pro 1 (`410x502`, ~88 px rounded bezel corners, STK8321 accel, PWM motor, BLE).
    pub const WP1: Self = Self {
        width: 410,
        height: 502,
        corner_radius: 88,
        has_accel: true,
        has_haptics: true,
        has_ble_bridge: true,
    };

    /// Computes horizontal & vertical safe bands that clear the display's rounded bezel corners.
    pub const fn safe_area(&self) -> SafeArea {
        let edge_inset = (self.corner_radius * 88) / 100;
        let body_inset = (self.corner_radius * 84) / 100;
        SafeArea {
            edge_left: edge_inset,
            edge_right: self.width - edge_inset,
            body_top: body_inset,
            body_bottom: self.height - body_inset,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SafeArea {
    pub edge_left: i32,
    pub edge_right: i32,
    pub body_top: i32,
    pub body_bottom: i32,
}

/// Default WP1 safe band constants (derived from `DisplayCaps::WP1.safe_area()`).
pub const EDGE_LEFT: i32 = 78;
pub const EDGE_RIGHT: i32 = 332;
pub const EDGE_W: i32 = EDGE_RIGHT - EDGE_LEFT; // 254 px
pub const BODY_TOP: i32 = 74;
pub const BODY_BOTTOM: i32 = 428;

/// Standard corner-safe bottom 2-pill action bar (`x = 78..198` and `212..332`, `y = 436..474`).
pub const BOT_Y0: i32 = 436;
pub const BOT_Y1: i32 = 474;
pub const BOT_LEFT_X0: i32 = 78;
pub const BOT_LEFT_X1: i32 = 198;
pub const BOT_RIGHT_X0: i32 = 212;
pub const BOT_RIGHT_X1: i32 = 332;

/// Hit-tests the corner-safe bottom 2-pill bar (`Some(0)` = left, `Some(1)` = right).
#[inline]
pub fn hit_bottom_pills(tx: i32, ty: i32) -> Option<u8> {
    if ty < BOT_Y0 - 8 || ty > BOT_Y1 + 14 {
        return None;
    }
    if tx >= BOT_LEFT_X0 - 12 && tx <= BOT_LEFT_X1 + 6 {
        Some(0)
    } else if tx >= BOT_RIGHT_X0 - 6 && tx <= BOT_RIGHT_X1 + 12 {
        Some(1)
    } else {
        None
    }
}

/// Draws the standard corner-safe monochrome bottom 2-pill bar.
pub fn draw_bottom_pills(
    surf: &mut Surface,
    left_txt: &[u8],
    left_active: bool,
    right_txt: &[u8],
    right_active: bool,
    skin: &Skin,
) {
    let lbg = if left_active { skin.accent } else { skin.surface };
    let lfg = if left_active { skin.accent_ink } else { skin.ink };
    let rbg = if right_active { skin.accent } else { skin.surface };
    let rfg = if right_active { skin.accent_ink } else { skin.ink };
    surf.card(Area::new(BOT_LEFT_X0, BOT_Y0, BOT_LEFT_X1, BOT_Y1), 19, lbg);
    surf.text_centered((BOT_LEFT_X0 + BOT_LEFT_X1) / 2, BOT_Y0 + 12, 2, lfg, left_txt);
    surf.card(Area::new(BOT_RIGHT_X0, BOT_Y0, BOT_RIGHT_X1, BOT_Y1), 19, rbg);
    surf.text_centered((BOT_RIGHT_X0 + BOT_RIGHT_X1) / 2, BOT_Y0 + 12, 2, rfg, right_txt);
}

/// Corner-safe top HUD strip (`x = 78..332`, `y = 18..60`) with optional tappable right pill
/// (e.g. `L1+` level skip / `NEW`).
pub fn draw_top_bar(
    surf: &mut Surface,
    left_lbl: &[u8],
    left_val: u32,
    mid_val: Option<u32>,
    right_pill: &[u8],
    skin: &Skin,
) {
    surf.fill(Area::new(EDGE_LEFT - 4, 14, EDGE_RIGHT + 4, 62), skin.bg);
    surf.text(EDGE_LEFT, 22, 1, skin.muted, left_lbl);
    surf.number_centered(EDGE_LEFT + 22, 36, 2, skin.ink, left_val);
    if let Some(mv) = mid_val {
        surf.number_centered(surf.w / 2, 28, 3, skin.ink, mv);
    }
    if !right_pill.is_empty() {
        let px0 = EDGE_RIGHT - 74;
        surf.card(Area::new(px0, 22, EDGE_RIGHT, 52), 15, skin.surface);
        surf.text_centered((px0 + EDGE_RIGHT) / 2, 30, 2, skin.ink, right_pill);
    }
}

/// Hit-tests the corner-safe top-right pill (`x = 250..340, y = 12..62`).
#[inline]
pub fn hit_top_right_pill(tx: i32, ty: i32) -> bool {
    ty <= 64 && tx >= EDGE_RIGHT - 82 && tx <= EDGE_RIGHT + 14
}

/// Clean centered overlay card for Game Over / Win states.
pub fn draw_overlay(surf: &mut Surface, title: &[u8], sub: &[u8], skin: &Skin) {
    let cx = surf.w / 2;
    let cy = surf.h / 2;
    surf.card(Area::new(cx - 104, cy - 44, cx + 104, cy + 44), 20, skin.surface);
    surf.text_centered(cx, cy - 24, 3, skin.ink, title);
    surf.text_centered(cx, cy + 12, 1, skin.muted, sub);
}
