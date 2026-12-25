//! Sudoku — 9x9 watch-optimized board with bold 3x3 dividers, guaranteed valid randomized
//! puzzles (band/stack/digit-permuted canonical grid), conflict highlighting, and 1..9 keypad.

use crate::math::Rng;
use crate::raster::{Area, Surface};
use crate::skin::Skin;
use crate::{HapticCue, InputFrame};

// Valid canonical solved 9x9 Sudoku seed; band/row/col/digit permutations produce millions of valid boards.
const BASE_SOLVED: [u8; 81] = [
    5,3,4,6,7,8,9,1,2,
    6,7,2,1,9,5,3,4,8,
    1,9,8,3,4,2,5,6,7,
    8,5,9,7,6,1,4,2,3,
    4,2,6,8,5,3,7,9,1,
    7,1,3,9,2,4,8,5,6,
    9,6,1,5,3,7,2,8,4,
    2,8,7,4,1,9,6,3,5,
    3,4,5,2,8,6,1,7,9,
];

pub struct Sudoku {
    w: i32,
    h: i32,
    solution: [u8; 81],
    board: [u8; 81],
    fixed: [bool; 81],
    selected: usize,
    solved: bool,
    dirty: bool,
    rng: Rng,
}

impl Sudoku {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            solution: BASE_SOLVED,
            board: [0; 81],
            fixed: [false; 81],
            selected: 0,
            solved: false,
            dirty: true,
            rng: Rng::new(0x50D0_4099),
        }
    }

    pub fn init(&mut self, w: i32, h: i32) {
        self.w = w;
        self.h = h;
        self.new_puzzle();
    }

    pub fn new_puzzle(&mut self) {
        // Random digit permutation 1..=9
        let mut dmap = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
        for i in (1..9).rev() {
            let j = (self.rng.next_u32() as usize) % (i + 1);
            dmap.swap(i, j);
        }
        // Row & col shuffles within each 3-wide band/stack
        let mut rmap = [0usize, 1, 2, 3, 4, 5, 6, 7, 8];
        let mut cmap = [0usize, 1, 2, 3, 4, 5, 6, 7, 8];
        for band in 0..3 {
            let b = band * 3;
            for i in (1..3).rev() {
                let j = (self.rng.next_u32() as usize) % (i + 1);
                rmap.swap(b + i, b + j);
                let k = (self.rng.next_u32() as usize) % (i + 1);
                cmap.swap(b + i, b + k);
            }
        }
        for r in 0..9 {
            for c in 0..9 {
                let v = BASE_SOLVED[rmap[r] * 9 + cmap[c]];
                self.solution[r * 9 + c] = dmap[(v - 1) as usize];
            }
        }
        self.board = self.solution;
        self.fixed = [true; 81];

        // Clear 42 symmetric cells for a clean medium puzzle
        let mut cleared = 0;
        let mut guard = 0;
        while cleared < 42 && guard < 200 {
            guard += 1;
            let idx = (self.rng.next_u32() as usize) % 81;
            if self.fixed[idx] {
                self.fixed[idx] = false;
                self.board[idx] = 0;
                cleared += 1;
            }
        }
        self.selected = self.fixed.iter().position(|&f| !f).unwrap_or(0);
        self.solved = false;
        self.dirty = true;
    }

    fn has_conflict(&self, idx: usize) -> bool {
        let v = self.board[idx];
        if v == 0 {
            return false;
        }
        let r = idx / 9;
        let c = idx % 9;
        for i in 0..9 {
            if i != c && self.board[r * 9 + i] == v { return true; }
            if i != r && self.board[i * 9 + c] == v { return true; }
        }
        let br = (r / 3) * 3;
        let bc = (c / 3) * 3;
        for dr in 0..3 {
            for dc in 0..3 {
                let k = (br + dr) * 9 + (bc + dc);
                if k != idx && self.board[k] == v { return true; }
            }
        }
        false
    }

    fn check_solved(&self) -> bool {
        for i in 0..81 {
            if self.board[i] == 0 || self.has_conflict(i) {
                return false;
            }
        }
        true
    }

    pub fn step(&mut self, input: &InputFrame) -> HapticCue {
        if !input.touch_just_pressed {
            return HapticCue::None;
        }
        let tx = input.touch_x as i32;
        let ty = input.touch_y as i32;

        // Top right NEW button
        if ty < 48 && tx >= self.w - 100 {
            self.new_puzzle();
            return HapticCue::Tap;
        }

        // 9x9 board: cell=38 -> 342x342 at (34, 50)
        let cell = 38;
        let bx = (self.w - 9 * cell) / 2;
        let by = 50;
        if tx >= bx && tx < bx + 9 * cell && ty >= by && ty < by + 9 * cell {
            let c = ((tx - bx) / cell) as usize;
            let r = ((ty - by) / cell) as usize;
            self.selected = r * 9 + c;
            self.dirty = true;
            return HapticCue::Tap;
        }

        // Bottom 2-row keypad (y = 404..494): Row 1: 1..5, Row 2: 6..9 + X(clear)
        if ty >= 402 && !self.solved {
            let kw = 72;
            let gap = 6;
            let start_x = (self.w - (5 * kw + 4 * gap)) / 2;
            let col = ((tx - start_x) / (kw + gap)).clamp(0, 4) as u8;
            let row = if ty < 448 { 0 } else { 1 };
            let val = if row == 0 {
                col + 1
            } else if col < 4 {
                col + 6
            } else {
                0
            };
            if !self.fixed[self.selected] {
                self.board[self.selected] = val;
                self.dirty = true;
                if self.check_solved() {
                    self.solved = true;
                    return HapticCue::Score;
                }
                return if self.has_conflict(self.selected) {
                    HapticCue::Fail
                } else {
                    HapticCue::Tap
                };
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

        // Top strip
        surf.text(34, 18, 2, skin.ink, if self.solved { b"SOLVED" } else { b"SUDOKU" });
        surf.card(Area::new(self.w - 96, 10, self.w - 34, 40), 14, skin.surface);
        surf.text_centered(self.w - 65, 18, 2, skin.ink, b"NEW");

        let cell = 38;
        let bx = (self.w - 9 * cell) / 2;
        let by = 50;
        let bs = 9 * cell;
        surf.fill(Area::new(bx, by, bx + bs, by + bs), skin.bg);

        // Highlight selected row/col/cell
        let sel_r = self.selected / 9;
        let sel_c = self.selected % 9;
        for r in 0..9 {
            for c in 0..9 {
                let idx = r * 9 + c;
                let x0 = bx + (c as i32) * cell;
                let y0 = by + (r as i32) * cell;
                if idx == self.selected {
                    surf.fill(Area::new(x0 + 1, y0 + 1, x0 + cell - 1, y0 + cell - 1), skin.surface_alt);
                } else if r == sel_r || c == sel_c {
                    surf.fill(Area::new(x0 + 1, y0 + 1, x0 + cell - 1, y0 + cell - 1), skin.surface);
                }
                let v = self.board[idx];
                if v != 0 {
                    let conflict = self.has_conflict(idx);
                    let col = if conflict {
                        skin.muted
                    } else if self.fixed[idx] {
                        skin.ink
                    } else {
                        skin.accent
                    };
                    surf.number_centered(x0 + cell / 2, y0 + 12, 2, col, v as u32);
                    if conflict {
                        surf.fill(Area::new(x0 + 10, y0 + cell - 5, x0 + cell - 10, y0 + cell - 3), skin.ink);
                    }
                }
            }
        }

        // Hairline + bold 3x3 grid lines
        for i in 0..=9 {
            let bold = i % 3 == 0;
            let col = if bold { skin.ink } else { skin.line };
            let th = if bold { 2 } else { 1 };
            let x = bx + i * cell;
            let y = by + i * cell;
            surf.fill(Area::new(x, by, x + th, by + bs + 1), col);
            surf.fill(Area::new(bx, y, bx + bs + 1, y + th), col);
        }

        // Bottom 2x5 keypad
        let kw = 72;
        let kh = 40;
        let gap = 6;
        let start_x = (self.w - (5 * kw + 4 * gap)) / 2;
        for row in 0..2 {
            let y0 = 404 + row * 46;
            for col in 0..5 {
                let x0 = start_x + col * (kw + gap);
                surf.card(Area::new(x0, y0, x0 + kw, y0 + kh), 12, skin.surface);
                if row == 0 {
                    surf.number_centered(x0 + kw / 2, y0 + 13, 2, skin.ink, (col + 1) as u32);
                } else if col < 4 {
                    surf.number_centered(x0 + kw / 2, y0 + 13, 2, skin.ink, (col + 6) as u32);
                } else {
                    surf.text_centered(x0 + kw / 2, y0 + 13, 2, skin.muted, b"CLR");
                }
            }
        }

        surf.dirty.take(self.w, self.h)
    }
}
