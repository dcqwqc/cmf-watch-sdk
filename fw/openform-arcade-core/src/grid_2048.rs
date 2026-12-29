//! Authentic 2048 — incremental tile-diffing (zero full-screen clear during play),
//! reusable low-latency `SwipeTracker`, 1-step Undo, 100% rounded-corner safe layout.

use crate::input::{Dir, Gesture, SwipeTracker};
use crate::math::Rng;
use crate::raster::{Area, Surface};
use crate::safe::{draw_bottom_pills, draw_overlay, draw_top_bar, hit_bottom_pills};
use crate::skin::{Skin, SKIN_MONOCHROME};
use crate::{HapticCue, InputFrame, SaveState, SurfaceApp};

const BX: i32 = 35; // 340x340 board at x=35..375, y=78..418 (100% corner-safe!)
const BY: i32 = 78;
const BS: i32 = 340;
const PAD: i32 = 10;
const CELL: i32 = (BS - PAD * 5) / 4; // 72 px cells

pub struct Grid2048 {
    w: i32,
    h: i32,
    board: [u8; 16],
    drawn: [u8; 16],
    prev_board: [u8; 16],
    score: u32,
    prev_score: u32,
    best: u32,
    can_undo: bool,
    over: bool,
    full_dirty: bool,
    step_dirty: bool,
    swipe: SwipeTracker,
    rng: Rng,
}

impl Grid2048 {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            board: [0; 16],
            drawn: [255; 16],
            prev_board: [0; 16],
            score: 0,
            prev_score: 0,
            best: 0,
            can_undo: false,
            over: false,
            full_dirty: true,
            step_dirty: false,
            swipe: SwipeTracker::new(22, false),
            rng: Rng::new(0x2048_4096),
        }
    }

    pub fn init(&mut self, w: i32, h: i32, save: &SaveState) {
        self.w = w;
        self.h = h;
        self.best = save.best_2048;
        self.reset();
    }

    pub fn reset(&mut self) {
        self.board = [0; 16];
        self.drawn = [255; 16];
        self.prev_board = [0; 16];
        self.score = 0;
        self.prev_score = 0;
        self.can_undo = false;
        self.over = false;
        self.swipe.reset();
        self.spawn();
        self.spawn();
        self.full_dirty = true;
        self.step_dirty = false;
    }

    fn spawn(&mut self) {
        let mut empties = [0usize; 16];
        let mut n = 0usize;
        for i in 0..16 {
            if self.board[i] == 0 {
                empties[n] = i;
                n += 1;
            }
        }
        if n == 0 {
            return;
        }
        let pick = empties[(self.rng.next_u32() as usize) % n];
        self.board[pick] = if (self.rng.next_u32() % 10) == 0 { 2 } else { 1 };
    }

    fn slide_line(line: &mut [u8; 4]) -> (bool, u32) {
        let mut out = [0u8; 4];
        let mut p = 0usize;
        for &v in line.iter() {
            if v != 0 {
                out[p] = v;
                p += 1;
            }
        }
        let mut gain = 0u32;
        let mut merged = [0u8; 4];
        let mut mp = 0usize;
        let mut i = 0usize;
        while i < p {
            if i + 1 < p && out[i] == out[i + 1] && out[i] < 15 {
                let nv = out[i] + 1;
                merged[mp] = nv;
                mp += 1;
                gain += 1u32 << nv;
                i += 2;
            } else {
                merged[mp] = out[i];
                mp += 1;
                i += 1;
            }
        }
        let changed = *line != merged;
        *line = merged;
        (changed, gain)
    }

    fn apply_move(&mut self, dir: Dir, save: &mut SaveState) -> HapticCue {
        let backup = self.board;
        let backup_score = self.score;
        let mut moved = false;
        let mut gain = 0u32;

        for idx in 0..4 {
            let mut line = [0u8; 4];
            for k in 0..4 {
                let cell = match dir {
                    Dir::Left => idx * 4 + k,
                    Dir::Right => idx * 4 + (3 - k),
                    Dir::Up => k * 4 + idx,
                    Dir::Down => (3 - k) * 4 + idx,
                };
                line[k] = self.board[cell];
            }
            let (ch, g) = Self::slide_line(&mut line);
            moved |= ch;
            gain += g;
            for k in 0..4 {
                let cell = match dir {
                    Dir::Left => idx * 4 + k,
                    Dir::Right => idx * 4 + (3 - k),
                    Dir::Up => k * 4 + idx,
                    Dir::Down => (3 - k) * 4 + idx,
                };
                self.board[cell] = line[k];
            }
        }

        if !moved {
            return HapticCue::None;
        }
        self.prev_board = backup;
        self.prev_score = backup_score;
        self.can_undo = true;
        self.score += gain;
        if self.score > self.best {
            self.best = self.score;
            save.best_2048 = self.best;
        }
        self.spawn();
        self.over = !self.has_moves();
        if self.over {
            self.full_dirty = true;
            HapticCue::Fail
        } else {
            self.step_dirty = true;
            if gain > 0 { HapticCue::Score } else { HapticCue::Tap }
        }
    }

    fn has_moves(&self) -> bool {
        for r in 0..4 {
            for c in 0..4 {
                let v = self.board[r * 4 + c];
                if v == 0 {
                    return true;
                }
                if c < 3 && self.board[r * 4 + c + 1] == v {
                    return true;
                }
                if r < 3 && self.board[(r + 1) * 4 + c] == v {
                    return true;
                }
            }
        }
        false
    }

    pub fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue {
        if input.touch_just_pressed {
            if let Some(btn) = hit_bottom_pills(input.touch_x as i32, input.touch_y as i32) {
                self.swipe.reset();
                if btn == 0 {
                    if self.can_undo {
                        self.board = self.prev_board;
                        self.score = self.prev_score;
                        self.can_undo = false;
                        self.over = false;
                        self.full_dirty = true;
                        return HapticCue::Tap;
                    }
                    return HapticCue::None;
                } else {
                    self.reset();
                    return HapticCue::Tap;
                }
            }
        }

        if self.over {
            if input.touch_just_pressed {
                self.reset();
                return HapticCue::Tap;
            }
            return HapticCue::None;
        }

        if let Gesture::Swipe(dir) = self.swipe.update(input) {
            return self.apply_move(dir, save);
        }

        HapticCue::None
    }

    fn draw_tile(surf: &mut Surface, idx: usize, v: u8, skin: &Skin) {
        let r = (idx / 4) as i32;
        let c = (idx % 4) as i32;
        let x0 = BX + PAD + c * (CELL + PAD);
        let y0 = BY + PAD + r * (CELL + PAD);
        let tier = (v as usize).min(11);
        let bg = skin.ramp_bg[tier];
        let fg = skin.ramp_fg[tier];
        surf.card(Area::new(x0, y0, x0 + CELL, y0 + CELL), 10, bg);
        if v > 0 {
            let num = 1u32 << v;
            let scale = if num >= 1000 { 2 } else { 3 };
            let y_off = if scale == 3 { 26 } else { 29 };
            surf.number_centered(x0 + CELL / 2, y0 + y_off, scale, fg, num);
        }
    }

    fn draw_hud(&self, surf: &mut Surface, skin: &Skin) {
        draw_top_bar(surf, b"BEST", self.best, Some(self.score), b"", skin);
        draw_bottom_pills(surf, b"UNDO", self.can_undo, b"NEW", false, skin);
    }

    pub fn render(&mut self, surf: &mut Surface, skin: &Skin) -> Option<Area> {
        if self.full_dirty {
            self.full_dirty = false;
            self.step_dirty = false;
            surf.clear(skin.bg);
            self.draw_hud(surf, skin);
            surf.card(Area::new(BX, BY, BX + BS, BY + BS), 16, skin.surface);
            for i in 0..16 {
                Self::draw_tile(surf, i, self.board[i], skin);
                self.drawn[i] = self.board[i];
            }
            if self.over {
                draw_overlay(surf, b"OVER", b"TAP TO RETRY", skin);
            }
            return None;
        }

        if self.step_dirty {
            self.step_dirty = false;
            self.draw_hud(surf, skin);
            for i in 0..16 {
                if self.board[i] != self.drawn[i] {
                    Self::draw_tile(surf, i, self.board[i], skin);
                    self.drawn[i] = self.board[i];
                }
            }
        }
        None
    }
}

impl SurfaceApp for Grid2048 {
    fn init(&mut self, w: i32, h: i32, save: &SaveState) {
        Grid2048::init(self, w, h, save);
    }

    fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue {
        Grid2048::step(self, input, save)
    }

    fn render(&mut self, surf: &mut Surface) {
        let _ = Grid2048::render(self, surf, &SKIN_MONOCHROME);
    }
}
