//! Reusable low-latency touch gesture & swipe primitive for wearables and Openform surfaces.
//!
//! - Fires directional swipes immediately while the finger is still moving (zero wait for lift).
//! - Supports continuous chained swipes (`chain = true`) so you can steer Snake or slide Tetris
//!   multiple cells in a single fluid drag without lifting your thumb.
//! - Cleanly separates taps (released before moving past threshold) from swipes and holds.

use crate::InputFrame;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Gesture {
    None,
    Swipe(Dir),
    Tap(i32, i32),
}

#[derive(Copy, Clone)]
pub struct SwipeTracker {
    anchor_x: i16,
    anchor_y: i16,
    down_x: i16,
    down_y: i16,
    active: bool,
    did_swipe: bool,
    hold_ms: u16,
    threshold: i32,
    chain: bool,
}

impl SwipeTracker {
    /// Creates a tracker with pixel `threshold` (18-28 px recommended on 410x502 AMOLED).
    /// When `chain` is `true`, each swipe resets the anchor so continuous drags emit chained steps.
    pub const fn new(threshold: i32, chain: bool) -> Self {
        Self {
            anchor_x: 0,
            anchor_y: 0,
            down_x: 0,
            down_y: 0,
            active: false,
            did_swipe: false,
            hold_ms: 0,
            threshold,
            chain,
        }
    }

    pub fn reset(&mut self) {
        self.active = false;
        self.did_swipe = false;
        self.hold_ms = 0;
    }

    #[inline]
    pub fn hold_ms(&self) -> u16 {
        self.hold_ms
    }

    #[inline]
    pub fn down_pos(&self) -> (i32, i32) {
        (self.down_x as i32, self.down_y as i32)
    }

    pub fn update(&mut self, input: &InputFrame) -> Gesture {
        if input.touch_just_pressed {
            self.anchor_x = input.touch_x;
            self.anchor_y = input.touch_y;
            self.down_x = input.touch_x;
            self.down_y = input.touch_y;
            self.active = true;
            self.did_swipe = false;
            self.hold_ms = 0;
        }

        if self.active && input.touch_down {
            self.hold_ms = self.hold_ms.saturating_add(input.dt_ms);
            if self.chain || !self.did_swipe {
                let dx = input.touch_x as i32 - self.anchor_x as i32;
                let dy = input.touch_y as i32 - self.anchor_y as i32;
                if dx.abs().max(dy.abs()) >= self.threshold {
                    self.did_swipe = true;
                    let dir = if dx.abs() >= dy.abs() {
                        if dx < 0 { Dir::Left } else { Dir::Right }
                    } else if dy < 0 {
                        Dir::Up
                    } else {
                        Dir::Down
                    };
                    if self.chain {
                        self.anchor_x = input.touch_x;
                        self.anchor_y = input.touch_y;
                    }
                    return Gesture::Swipe(dir);
                }
            }
        }

        if input.touch_just_released && self.active {
            let was_tap = !self.did_swipe;
            let (tx, ty) = (self.down_x as i32, self.down_y as i32);
            self.active = false;
            self.hold_ms = 0;
            if was_tap {
                return Gesture::Tap(tx, ty);
            }
        }

        Gesture::None
    }
}
