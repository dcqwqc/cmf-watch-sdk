//! 2048 (Grid-Merging Number Puzzle) — clean 4x4 rounded grid, swipe controls, 1-step undo,
//! persistent best score, fully skinnable via `&Skin`.

use crate::math::Rng;
use crate::raster::{Area, Surface};
use crate::skin::Skin;
use crate::{HapticCue, InputFrame, SaveState};

pub struct Grid2048 {
    w: i32,
    h: i32,
    board: [u8; 16],      // 0 = empty, k = 2^k (1->2, 2->4, ..., 11->2048, 12->4096)
    prev_board: [u8; 16],
    score: u32,
    prev_score: u32,
    best: u32,
    can_undo: bool,
    over: bool,
    dirty: bool,
    down_at: (i16, i16),
    swiped: bool,
    rng: Rng,
}

impl Grid2048 {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            board: [0; 16],
            prev_board: [0; 16],
            score: 0,
            prev_score: 0,
            best: 0,
            can_undo: false,
            over: false,
            dirty: true,
            down_at: (0, 0),
            swiped: false,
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
        self.prev_board = [0; 16];
        self.score = 0;
        self.prev_score = 0;
        self.can_undo = false;
        self.over = false;
        self.spawn();
        self.spawn();
        self.dirty = true;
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

    /// dir: 0=left, 1=right, 2=up, 3=down
    fn apply_move(&mut self, dir: u8, save: &mut SaveState) -> HapticCue {
        let backup = self.board;
        let backup_score = self.score;
        let mut moved = false;
        let mut gain = 0u32;

        for idx in 0..4 {
            let mut line = [0u8; 4];
            for k in 0..4 {
                let cell = match dir {
                    0 => idx * 4 + k,
                    1 => idx * 4 + (3 - k),
                    2 => k * 4 + idx,
                    _ => (3 - k) * 4 + idx,
                };
                line[k] = self.board[cell];
            }
            let (ch, g) = Self::slide_line(&mut line);
            moved |= ch;
            gain += g;
            for k in 0..4 {
                let cell = match dir {
                    0 => idx * 4 + k,
                    1 => idx * 4 + (3 - k),
                    2 => k * 4 + idx,
                    _ => (3 - k) * 4 + idx,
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
        self.dirty = true;
        if self.over {
            HapticCue::Fail
        } else if gain > 0 {
            HapticCue::Score
        } else {
            HapticCue::Tap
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
            self.down_at = (input.touch_x, input.touch_y);
            self.swiped = false;
            // Bottom action bar (y >= 442): left = Undo, right = Reset
            if input.touch_y as i32 >= 442 {
                if (input.touch_x as i32) < self.w / 2 {
                    if self.can_undo {
                        self.board = self.prev_board;
                        self.score = self.prev_score;
                        self.can_undo = false;
                        self.over = false;
                        self.dirty = true;
                        self.swiped = true;
                        return HapticCue::Tap;
                    }
                } else {
                    self.reset();
                    self.swiped = true;
                    return HapticCue::Tap;
                }
            }
        }

        if input.touch_down && !self.swiped && !self.over {
            let dx = input.touch_x as i32 - self.down_at.0 as i32;
            let dy = input.touch_y as i32 - self.down_at.1 as i32;
            if dx.abs().max(dy.abs()) >= 34 {
                self.swiped = true;
                let dir = if dx.abs() > dy.abs() {
                    if dx < 0 { 0 } else { 1 }
                } else if dy < 0 {
                    2
                } else {
                    3
                };
                return self.apply_move(dir, save);
            }
        }

        HapticCue::None
    }

    pub fn render(&mut self, surf: &mut Surface, skin: &Skin) -> Option<Area> {
        if !self.dirty {
            return None;
        }
        self.dirty = false;
        surf.clear(skin.bg);

        // Minimal top score strip (y = 22..72)
        surf.text(28, 22, 1, skin.muted, b"SCORE");
        surf.number_centered(58, 36, 2, skin.ink, self.score);
        surf.text(self.w - 78, 22, 1, skin.muted, b"BEST");
        surf.number_centered(self.w - 58, 36, 2, skin.ink, self.best);

        // Centered 4x4 board container (356x356 at x=27, y=74)
        let bx = 27;
        let by = 74;
        let bs = 356;
        let pad = 10;
        let cell = (bs - pad * 5) / 4; // 76 px cells
        surf.card(Area::new(bx, by, bx + bs, by + bs), 16, skin.surface);

        for r in 0..4 {
            for c in 0..4 {
                let v = self.board[r * 4 + c] as usize;
                let x0 = bx + pad + (c as i32) * (cell + pad);
                let y0 = by + pad + (r as i32) * (cell + pad);
                let tier = v.min(11);
                let bg = skin.ramp_bg[tier];
                let fg = skin.ramp_fg[tier];
                surf.card(Area::new(x0, y0, x0 + cell, y0 + cell), 10, bg);
                if v > 0 {
                    let num = 1u32 << v;
                    let scale = if num >= 1000 { 2 } else { 3 };
                    let y_off = if scale == 3 { 28 } else { 31 };
                    surf.number_centered(x0 + cell / 2, y0 + y_off, scale, fg, num);
                }
            }
        }

        if self.over {
            surf.card(Area::new(95, 214, 315, 286), 16, skin.bg);
            surf.text_centered(self.w / 2, 240, 3, skin.ink, b"OVER");
        }

        // Clean bottom bar: UNDO | NEW
        let act_y = 446;
        surf.card(Area::new(28, act_y, 198, act_y + 40), 20, skin.surface);
        surf.text_centered(
            113,
            act_y + 13,
            2,
            if self.can_undo { skin.ink } else { skin.muted },
            b"UNDO",
        );
        surf.card(Area::new(212, act_y, 382, act_y + 40), 20, skin.surface);
        surf.text_centered(297, act_y + 13, 2, skin.ink, b"NEW");

        surf.dirty.take(self.w, self.h)
    }
}
