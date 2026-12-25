//! Sudoku — 9x9 corner-safe board with bold 3x3 dividers, difficulty skip (EZ/MD/HD),
//! randomized valid puzzles, conflict highlighting, and corner-safe 1..9 keypad.

use crate::math::Rng;
use crate::raster::{Area, Surface};
use crate::safe::{EDGE_LEFT, EDGE_RIGHT};
use crate::skin::{Skin, SKIN_MONOCHROME};
use crate::{HapticCue, InputFrame, SaveState, SurfaceApp};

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

const HOLES_BY_DIFF: [usize; 3] = [34, 44, 54]; // EZ / MD / HD

pub struct Sudoku {
    w: i32,
    h: i32,
    solution: [u8; 81],
    board: [u8; 81],
    fixed: [bool; 81],
    diff: u8,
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
            diff: 0,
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
        let mut dmap = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
        for i in (1..9).rev() {
            let j = (self.rng.next_u32() as usize) % (i + 1);
            dmap.swap(i, j);
        }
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

        let target = HOLES_BY_DIFF[(self.diff as usize).min(2)];
        let mut cleared = 0;
        let mut guard = 0;
        while cleared < target && guard < 280 {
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

        // Corner-safe top strip: left = difficulty (EZ/MD/HD), right = NEW
        if ty < 60 {
            if tx < self.w / 2 {
                self.diff = (self.diff + 1) % 3;
            }
            self.new_puzzle();
            return HapticCue::Tap;
        }

        // 9x9 board: cell=34 -> 306x306 centered at (52, 66) (100% corner-safe)
        let cell = 34;
        let bx = (self.w - 9 * cell) / 2;
        let by = 66;
        if tx >= bx && tx < bx + 9 * cell && ty >= by && ty < by + 9 * cell {
            let c = ((tx - bx) / cell) as usize;
            let r = ((ty - by) / cell) as usize;
            self.selected = r * 9 + c;
            self.dirty = true;
            return HapticCue::Tap;
        }

        // Corner-safe 2-row keypad: Row 1 (y=382..420, x=46..364: 1..5), Row 2 (y=428..466, x=74..336: 6..9 + X)
        if ty >= 378 && ty <= 476 && !self.solved {
            let row = if ty < 424 { 0 } else { 1 };
            let (kw, gap, start_x) = if row == 0 {
                (58, 7, (self.w - (5 * 58 + 4 * 7)) / 2)
            } else {
                (48, 6, (self.w - (5 * 48 + 4 * 6)) / 2)
            };
            let col = ((tx - start_x) / (kw + gap)).clamp(0, 4) as u8;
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

        // Corner-safe top strip inside x=78..332
        let diff_lbl: &[u8] = match self.diff {
            0 => b"EZ",
            1 => b"MD",
            _ => b"HD",
        };
        surf.card(Area::new(EDGE_LEFT, 20, EDGE_LEFT + 64, 52), 16, skin.surface);
        surf.text_centered(EDGE_LEFT + 32, 29, 2, skin.ink, diff_lbl);
        surf.text_centered(self.w / 2, 28, 2, skin.ink, if self.solved { b"DONE" } else { b"SUDOKU" });
        surf.card(Area::new(EDGE_RIGHT - 64, 20, EDGE_RIGHT, 52), 16, skin.surface);
        surf.text_centered(EDGE_RIGHT - 32, 29, 2, skin.ink, b"NEW");

        let cell = 34;
        let bx = (self.w - 9 * cell) / 2;
        let by = 66;
        let bs = 9 * cell;
        surf.fill(Area::new(bx, by, bx + bs, by + bs), skin.bg);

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
                    surf.number_centered(x0 + cell / 2, y0 + 10, 2, col, v as u32);
                    if conflict {
                        surf.fill(Area::new(x0 + 8, y0 + cell - 5, x0 + cell - 8, y0 + cell - 3), skin.ink);
                    }
                }
            }
        }

        for i in 0..=9 {
            let bold = i % 3 == 0;
            let col = if bold { skin.ink } else { skin.line };
            let th = if bold { 2 } else { 1 };
            let x = bx + i * cell;
            let y = by + i * cell;
            surf.fill(Area::new(x, by, x + th, by + bs + 1), col);
            surf.fill(Area::new(bx, y, bx + bs + 1, y + th), col);
        }

        // Corner-safe 2x5 keypad (row 2 inset horizontally to clear bottom bezel curves!)
        let kh = 38;
        for row in 0..2 {
            let (kw, gap, y0) = if row == 0 { (58, 7, 382) } else { (48, 6, 428) };
            let start_x = (self.w - (5 * kw + 4 * gap)) / 2;
            for col in 0..5 {
                let x0 = start_x + col * (kw + gap);
                surf.card(Area::new(x0, y0, x0 + kw, y0 + kh), 12, skin.surface);
                if row == 0 {
                    surf.number_centered(x0 + kw / 2, y0 + 12, 2, skin.ink, (col + 1) as u32);
                } else if col < 4 {
                    surf.number_centered(x0 + kw / 2, y0 + 12, 2, skin.ink, (col + 6) as u32);
                } else {
                    surf.text_centered(x0 + kw / 2, y0 + 12, 2, skin.muted, b"X");
                }
            }
        }

        surf.dirty.take(self.w, self.h)
    }
}

impl SurfaceApp for Sudoku {
    fn init(&mut self, w: i32, h: i32, _save: &SaveState) {
        Sudoku::init(self, w, h);
    }

    fn step(&mut self, input: &InputFrame, _save: &mut SaveState) -> HapticCue {
        Sudoku::step(self, input)
    }

    fn render(&mut self, surf: &mut Surface) {
        let _ = Sudoku::render(self, surf, &SKIN_MONOCHROME);
    }
}
