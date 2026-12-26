//! 4-State Stealth Desk Mode State Machine + WP1 Rounded-Bezel Safe Geometry.
//!
//! Geometry matches `openform_arcade_core::safe::DisplayCaps::WP1` (`410x502`, `corner_radius = 88`):
//! - `EDGE_LEFT = 78`, `EDGE_RIGHT = 332` (`EDGE_W = 254`)
//! - `BODY_TOP = 74`, `BODY_BOTTOM = 428` (`BODY_H = 354`)
//! - `BOT_Y0 = 436`, `BOT_Y1 = 474` (`BOT_LEFT = 78..198`, `BOT_RIGHT = 212..332`)
//!
//! States:
//! 1. `HardLock`    — Proctor-proof dim clock. ALL IMU gestures disabled. Side button exits to launcher.
//!                    Hidden unlock:
//!                      - Hold bottom-right >= 650 ms, swipe up -> `Reading` (calibrates 0 deg wrist angle)
//!                      - Hold bottom-left  >= 650 ms, swipe up -> `GalleryLive` (3x3 phone gallery)
//!                    Quick tap top-center (`x = 120..290, y < 90`) cycles dim preset (#38 / #50 / #78).
//! 2. `Reading`     — Active offline flashcard / formula strip. Touch locked out (sleeve-proof).
//!                    SingleTap = next card (or pause/resume autoscroll), DoubleTap = prev card,
//!                    OutwardRoll = next deck, PostureDropped = passive snap to `ArmedClock`.
//!                    Side button = instant `HardLock` (consumed so watch stays on clock face).
//! 3. `ArmedClock`  — Passive auto-hidden dim clock. Touch locked out.
//!                    1-hand re-entry: reading cone + `DoubleTap`. Escalates to `HardLock` after 12 s flat.
//! 4. `GalleryLive` — Corner-safe 3x3 phone gallery + full view + 2x/4x crop zoom + Pin-to-Vault.
//!                    Side button = instant `HardLock`.

use crate::dsp::GestureEvent;

pub const SCREEN_W: i32 = 410;
pub const SCREEN_H: i32 = 502;
pub const CORNER_R: i32 = 88;

/// Exact `DisplayCaps::WP1.safe_area()` constants from `openform-arcade-core/src/safe.rs`.
pub const EDGE_LEFT: i32 = 78;
pub const EDGE_RIGHT: i32 = 332;
pub const EDGE_W: i32 = EDGE_RIGHT - EDGE_LEFT; // 254 px
pub const BODY_TOP: i32 = 74;
pub const BODY_BOTTOM: i32 = 428;
pub const BOT_Y0: i32 = 436;
pub const BOT_Y1: i32 = 474;
pub const BOT_LEFT_X0: i32 = 78;
pub const BOT_LEFT_X1: i32 = 198;
pub const BOT_RIGHT_X0: i32 = 212;
pub const BOT_RIGHT_X1: i32 = 332;

/// Corner-safe 3x3 thumbnail grid strictly inside `BODY_TOP..BODY_BOTTOM`:
/// 3 cells of `108x108` + two `8 px` gaps = `340x340`, centered at `(35, 81)..(375, 421)`.
pub const GRID_CELL: i32 = 108;
pub const GRID_GAP: i32 = 8;
pub const GRID_STRIDE: i32 = GRID_CELL + GRID_GAP; // 116
pub const GRID_X0: i32 = (SCREEN_W - (3 * GRID_CELL + 2 * GRID_GAP)) / 2; // 35
pub const GRID_Y0: i32 = (SCREEN_H - (3 * GRID_CELL + 2 * GRID_GAP)) / 2; // 81

pub const HARD_LOCK_FLAT_TIMEOUT_MS: u32 = 12_000;
pub const UNLOCK_HOLD_MS: u32 = 650;

/// Returns true iff pixel `(x, y)` lies strictly inside the physical rounded-rectangle bezel (`r = 88`).
#[inline]
pub const fn is_visible_on_wp1(x: i32, y: i32) -> bool {
    if x < 0 || x >= SCREEN_W || y < 0 || y >= SCREEN_H {
        return false;
    }
    let dx = if x < CORNER_R {
        CORNER_R - x
    } else if x >= SCREEN_W - CORNER_R {
        x - (SCREEN_W - 1 - CORNER_R)
    } else {
        0
    };
    let dy = if y < CORNER_R {
        CORNER_R - y
    } else if y >= SCREEN_H - CORNER_R {
        y - (SCREEN_H - 1 - CORNER_R)
    } else {
        0
    };
    dx * dx + dy * dy <= CORNER_R * CORNER_R
}

/// Returns true iff every corner of rectangle `[x0, x1) x [y0, y1)` is visible inside the WP1 bezel.
pub const fn rect_visible_on_wp1(x0: i32, y0: i32, x1: i32, y1: i32) -> bool {
    x0 < x1
        && y0 < y1
        && is_visible_on_wp1(x0, y0)
        && is_visible_on_wp1(x1 - 1, y0)
        && is_visible_on_wp1(x0, y1 - 1)
        && is_visible_on_wp1(x1 - 1, y1 - 1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StealthState {
    HardLock,
    Reading,
    ArmedClock,
    GalleryLive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchEventKind {
    Down,
    Move,
    Up,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsmAction {
    None,
    DrawClock,
    DrawCard,
    NextCardOrTogglePause,
    PrevCard,
    NextDeck,
    CycleDimPreset,
    CalibrateAndOpenReading,
    OpenGallery,
    AllowExitToLauncher,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HoldZone {
    None,
    BottomRightReading,
    BottomLeftGallery,
}

pub struct StealthFsm {
    pub state: StealthState,
    flat_ms: u32,
    now_ms: u32,
    unlock_down_ms: Option<u32>,
    unlock_armed: bool,
    unlock_zone: HoldZone,
    unlock_start_y: i16,
}

impl StealthFsm {
    pub const fn new() -> Self {
        Self {
            state: StealthState::HardLock,
            flat_ms: 0,
            now_ms: 0,
            unlock_down_ms: None,
            unlock_armed: false,
            unlock_zone: HoldZone::None,
            unlock_start_y: 0,
        }
    }

    pub fn tick_ms(&mut self, dt_ms: u32, in_cone: bool) -> FsmAction {
        self.now_ms = self.now_ms.wrapping_add(dt_ms);
        if self.state == StealthState::ArmedClock {
            if !in_cone {
                self.flat_ms = self.flat_ms.saturating_add(dt_ms);
                if self.flat_ms >= HARD_LOCK_FLAT_TIMEOUT_MS {
                    self.state = StealthState::HardLock;
                    self.flat_ms = 0;
                    return FsmAction::DrawClock;
                }
            } else {
                self.flat_ms = 0;
            }
        }
        FsmAction::None
    }

    pub fn on_side_button(&mut self) -> FsmAction {
        if self.state == StealthState::HardLock {
            return FsmAction::AllowExitToLauncher;
        }
        self.state = StealthState::HardLock;
        self.flat_ms = 0;
        self.unlock_down_ms = None;
        self.unlock_armed = false;
        self.unlock_zone = HoldZone::None;
        FsmAction::DrawClock
    }

    pub fn on_gesture(&mut self, ev: GestureEvent) -> FsmAction {
        match self.state {
            StealthState::HardLock | StealthState::GalleryLive => FsmAction::None,
            StealthState::Reading => match ev {
                GestureEvent::SingleTap => FsmAction::NextCardOrTogglePause,
                GestureEvent::DoubleTap => FsmAction::PrevCard,
                GestureEvent::OutwardRoll => FsmAction::NextDeck,
                GestureEvent::PostureDropped => {
                    self.state = StealthState::ArmedClock;
                    self.flat_ms = 0;
                    FsmAction::DrawClock
                }
                GestureEvent::PostureEntered => FsmAction::None,
            },
            StealthState::ArmedClock => match ev {
                GestureEvent::DoubleTap => {
                    self.state = StealthState::Reading;
                    self.flat_ms = 0;
                    FsmAction::DrawCard
                }
                _ => FsmAction::None,
            },
        }
    }

    /// Touch lockout in `Reading` and `ArmedClock` prevents sleeve/cuff false swipes.
    /// In `HardLock`:
    /// - Hold bottom-right (`x >= 205, y >= 330`) >= 650 ms, swipe up -> `Reading`
    /// - Hold bottom-left  (`x < 205, y >= 330`)  >= 650 ms, swipe up -> `GalleryLive`
    /// - Quick tap top-center (`x = 100..310, y <= 110`) -> cycle dim preset
    pub fn on_touch(&mut self, kind: TouchEventKind, x: i16, y: i16) -> FsmAction {
        if self.state != StealthState::HardLock {
            return FsmAction::None;
        }
        match kind {
            TouchEventKind::Down => {
                if y >= 330 {
                    self.unlock_down_ms = Some(self.now_ms);
                    self.unlock_armed = false;
                    self.unlock_start_y = y;
                    self.unlock_zone = if x < 205 {
                        HoldZone::BottomLeftGallery
                    } else {
                        HoldZone::BottomRightReading
                    };
                } else {
                    self.unlock_down_ms = None;
                    self.unlock_armed = false;
                    self.unlock_zone = HoldZone::None;
                }
                FsmAction::None
            }
            TouchEventKind::Move => {
                if let Some(t0) = self.unlock_down_ms {
                    if !self.unlock_armed && self.now_ms.wrapping_sub(t0) >= UNLOCK_HOLD_MS {
                        self.unlock_armed = true;
                    }
                    if self.unlock_armed && (y as i32 + 100) <= self.unlock_start_y as i32 {
                        let zone = self.unlock_zone;
                        self.unlock_down_ms = None;
                        self.unlock_armed = false;
                        self.unlock_zone = HoldZone::None;
                        if zone == HoldZone::BottomLeftGallery || x < 150 {
                            self.state = StealthState::GalleryLive;
                            return FsmAction::OpenGallery;
                        }
                        self.state = StealthState::Reading;
                        return FsmAction::CalibrateAndOpenReading;
                    }
                }
                FsmAction::None
            }
            TouchEventKind::Up => {
                let was_armed = self.unlock_armed;
                self.unlock_down_ms = None;
                self.unlock_armed = false;
                self.unlock_zone = HoldZone::None;
                if !was_armed && x >= 100 && x <= 310 && y <= 110 {
                    return FsmAction::CycleDimPreset;
                }
                FsmAction::None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_ui_regions_clear_wp1_rounded_bezel_corners() {
        // Top HUD bar (GALLERY, BACK, PIN, camo clock)
        assert!(rect_visible_on_wp1(EDGE_LEFT, 20, EDGE_RIGHT, 58));
        // 3x3 gallery thumbnail grid (35..375, 81..421)
        assert!(rect_visible_on_wp1(
            GRID_X0,
            GRID_Y0,
            GRID_X0 + 3 * GRID_CELL + 2 * GRID_GAP,
            GRID_Y0 + 3 * GRID_CELL + 2 * GRID_GAP,
        ));
        // Bottom 2-pill bar (PREV / NEXT)
        assert!(rect_visible_on_wp1(BOT_LEFT_X0, BOT_Y0, BOT_LEFT_X1, BOT_Y1));
        assert!(rect_visible_on_wp1(BOT_RIGHT_X0, BOT_Y0, BOT_RIGHT_X1, BOT_Y1));
        // Silent 1px progress bar
        assert!(rect_visible_on_wp1(EDGE_LEFT, 484, EDGE_RIGHT, 486));
        // Verify clipped corner (10, 10) is indeed rejected
        assert!(!is_visible_on_wp1(10, 10));
        assert!(!is_visible_on_wp1(395, 15));
    }

    #[test]
    fn hardlock_blocks_imu_and_requires_hidden_hold_swipe() {
        let mut fsm = StealthFsm::new();
        assert_eq!(fsm.state, StealthState::HardLock);
        assert_eq!(fsm.on_gesture(GestureEvent::DoubleTap), FsmAction::None);

        // Quick tap top-center cycles brightness preset
        fsm.on_touch(TouchEventKind::Down, 205, 45);
        assert_eq!(fsm.on_touch(TouchEventKind::Up, 205, 45), FsmAction::CycleDimPreset);

        // Hold bottom-right 700ms then swipe up -> Reading
        fsm.on_touch(TouchEventKind::Down, 300, 420);
        fsm.tick_ms(700, true);
        assert_eq!(fsm.on_touch(TouchEventKind::Move, 290, 300), FsmAction::CalibrateAndOpenReading);
        assert_eq!(fsm.state, StealthState::Reading);

        // Sleeve touch in Reading must be ignored
        assert_eq!(fsm.on_touch(TouchEventKind::Down, 200, 200), FsmAction::None);

        // Passive wrist drop -> ArmedClock, then DoubleTap -> Reading
        assert_eq!(fsm.on_gesture(GestureEvent::PostureDropped), FsmAction::DrawClock);
        assert_eq!(fsm.state, StealthState::ArmedClock);
        assert_eq!(fsm.on_gesture(GestureEvent::DoubleTap), FsmAction::DrawCard);
        assert_eq!(fsm.state, StealthState::Reading);

        // Side button -> instant HardLock (consumed), second press -> AllowExitToLauncher
        assert_eq!(fsm.on_side_button(), FsmAction::DrawClock);
        assert_eq!(fsm.state, StealthState::HardLock);
        assert_eq!(fsm.on_side_button(), FsmAction::AllowExitToLauncher);
    }

    #[test]
    fn armed_clock_escalates_to_hardlock_after_12s_flat() {
        let mut fsm = StealthFsm::new();
        fsm.on_touch(TouchEventKind::Down, 300, 420);
        fsm.tick_ms(700, true);
        fsm.on_touch(TouchEventKind::Move, 290, 290);
        fsm.on_gesture(GestureEvent::PostureDropped);
        assert_eq!(fsm.state, StealthState::ArmedClock);
        assert_eq!(fsm.tick_ms(11_990, false), FsmAction::None);
        assert_eq!(fsm.tick_ms(20, false), FsmAction::DrawClock);
        assert_eq!(fsm.state, StealthState::HardLock);
    }

    #[test]
    fn hold_bottom_left_swipe_up_opens_gallery() {
        let mut fsm = StealthFsm::new();
        fsm.on_touch(TouchEventKind::Down, 120, 420);
        fsm.tick_ms(700, true);
        assert_eq!(fsm.on_touch(TouchEventKind::Move, 125, 290), FsmAction::OpenGallery);
        assert_eq!(fsm.state, StealthState::GalleryLive);
        assert_eq!(fsm.on_side_button(), FsmAction::DrawClock);
        assert_eq!(fsm.state, StealthState::HardLock);
    }
}
