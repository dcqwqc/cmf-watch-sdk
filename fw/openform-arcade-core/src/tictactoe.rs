//! Tic-Tac-Toe — anti-aliased geometric X/O marks, unbeatable Minimax AI + 2P pass-and-play.

use crate::raster::{Area, Surface};
use crate::safe::{draw_bottom_pills, hit_bottom_pills, EDGE_LEFT, EDGE_RIGHT};
use crate::skin::{Skin, SKIN_MONOCHROME};
use crate::{HapticCue, InputFrame, SaveState, SurfaceApp};

const LINES: [[usize; 3]; 8] = [
    [0, 1, 2], [3, 4, 5], [6, 7, 8],
    [0, 3, 6], [1, 4, 7], [2, 5, 8],
    [0, 4, 8], [2, 4, 6],
];

pub struct TicTacToe {
    w: i32,
    h: i32,
    cells: [u8; 9], // 0=empty, 1=X, 2=O
    turn: u8,
    vs_ai: bool,
    winner: u8,     // 0=playing, 1=X, 2=O, 3=draw
    win_line: Option<[usize; 3]>,
    score_x: u32,
    score_o: u32,
    dirty: bool,
}

impl TicTacToe {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            cells: [0; 9],
            turn: 1,
            vs_ai: true,
            winner: 0,
            win_line: None,
            score_x: 0,
            score_o: 0,
            dirty: true,
        }
    }

    pub fn init(&mut self, w: i32, h: i32) {
        self.w = w;
        self.h = h;
        self.reset();
    }

    pub fn reset(&mut self) {
        self.cells = [0; 9];
        self.turn = 1;
        self.winner = 0;
        self.win_line = None;
        self.dirty = true;
    }

    fn check_winner(cells: &[u8; 9]) -> (u8, Option<[usize; 3]>) {
        for l in LINES {
            let a = cells[l[0]];
            if a != 0 && a == cells[l[1]] && a == cells[l[2]] {
                return (a, Some(l));
            }
        }
        if cells.iter().all(|&c| c != 0) {
            return (3, None);
        }
        (0, None)
    }

    fn minimax(cells: &mut [u8; 9], is_o: bool, depth: i32) -> i32 {
        let (w, _) = Self::check_winner(cells);
        if w == 2 { return 10 - depth; }
        if w == 1 { return depth - 10; }
        if w == 3 { return 0; }
        let mut best = if is_o { -100 } else { 100 };
        for i in 0..9 {
            if cells[i] == 0 {
                cells[i] = if is_o { 2 } else { 1 };
                let s = Self::minimax(cells, !is_o, depth + 1);
                cells[i] = 0;
                best = if is_o { best.max(s) } else { best.min(s) };
            }
        }
        best
    }

    fn ai_move(&mut self) {
        let mut best_score = -100;
        let mut best_idx = 9usize;
        for i in 0..9 {
            if self.cells[i] == 0 {
                self.cells[i] = 2;
                let sc = Self::minimax(&mut self.cells, false, 0);
                self.cells[i] = 0;
                if sc > best_score {
                    best_score = sc;
                    best_idx = i;
                }
            }
        }
        if best_idx < 9 {
            self.cells[best_idx] = 2;
        }
    }

    pub fn step(&mut self, input: &InputFrame) -> HapticCue {
        if !input.touch_just_pressed {
            return HapticCue::None;
        }
        let tx = input.touch_x as i32;
        let ty = input.touch_y as i32;

        // Corner-safe bottom bar: AI/2P toggle | NEW
        if let Some(btn) = hit_bottom_pills(tx, ty) {
            if btn == 0 {
                self.vs_ai = !self.vs_ai;
                self.score_x = 0;
                self.score_o = 0;
            }
            self.reset();
            return HapticCue::Tap;
        }

        if self.winner != 0 {
            self.reset();
            return HapticCue::Tap;
        }

        // 3x3 board at x=46..364 (318 px), y=88..406 (318 px) -> 106 px cells (100% corner-safe)
        let bx = 46;
        let by = 88;
        let cell = 106;
        if tx >= bx && tx < bx + cell * 3 && ty >= by && ty < by + cell * 3 {
            let c = ((tx - bx) / cell) as usize;
            let r = ((ty - by) / cell) as usize;
            let idx = r * 3 + c;
            if self.cells[idx] != 0 {
                return HapticCue::None;
            }
            self.cells[idx] = self.turn;
            self.dirty = true;
            let (w, line) = Self::check_winner(&self.cells);
            if w != 0 {
                self.winner = w;
                self.win_line = line;
                if w == 1 { self.score_x += 1; } else if w == 2 { self.score_o += 1; }
                return if w == 1 { HapticCue::Score } else { HapticCue::Fail };
            }
            if self.vs_ai {
                self.ai_move();
                let (w2, line2) = Self::check_winner(&self.cells);
                if w2 != 0 {
                    self.winner = w2;
                    self.win_line = line2;
                    if w2 == 2 { self.score_o += 1; }
                    return HapticCue::Fail;
                }
            } else {
                self.turn = if self.turn == 1 { 2 } else { 1 };
            }
            return HapticCue::Tap;
        }

        HapticCue::None
    }

    pub fn render(&mut self, surf: &mut Surface, skin: &Skin) -> Option<Area> {
        if !self.dirty {
            return None;
        }
        self.dirty = false;
        surf.clear(skin.bg);

        // Corner-safe score strip (x=78..332)
        surf.text(EDGE_LEFT, 28, 2, skin.ink, b"X");
        surf.number_centered(EDGE_LEFT + 32, 28, 2, skin.muted, self.score_x);
        let status: &[u8] = match self.winner {
            1 => b"X WINS",
            2 => b"O WINS",
            3 => b"DRAW",
            _ if self.turn == 1 => b"X TURN",
            _ => b"O TURN",
        };
        surf.text_centered(self.w / 2, 28, 2, skin.ink, status);
        surf.text(EDGE_RIGHT - 48, 28, 2, skin.muted, b"O");
        surf.number_centered(EDGE_RIGHT - 16, 28, 2, skin.muted, self.score_o);

        // Hairline 3x3 grid (100% corner-safe)
        let bx = 46;
        let by = 88;
        let cell = 106;
        for i in 1..3 {
            let x = bx + i * cell;
            let y = by + i * cell;
            surf.fill(Area::new(x - 1, by + 6, x + 2, by + cell * 3 - 6), skin.line);
            surf.fill(Area::new(bx + 6, y - 1, bx + cell * 3 - 6, y + 2), skin.line);
        }

        // Draw crisp anti-aliased X and O
        for r in 0..3 {
            for c in 0..3 {
                let cx = bx + (c as i32) * cell + cell / 2;
                let cy = by + (r as i32) * cell + cell / 2;
                match self.cells[r * 3 + c] {
                    1 => {
                        let d = 27 * 4;
                        surf.line_q((cx * 4 - d, cy * 4 - d), (cx * 4 + d, cy * 4 + d), 14, skin.ink);
                        surf.line_q((cx * 4 + d, cy * 4 - d), (cx * 4 - d, cy * 4 + d), 14, skin.ink);
                    }
                    2 => {
                        surf.ring_aa((cx, cy), 29, 4, skin.muted);
                    }
                    _ => {}
                }
            }
        }

        // Win strikethrough line
        if let Some([a, _, b]) = self.win_line {
            let ax = bx + (a % 3) as i32 * cell + cell / 2;
            let ay = by + (a / 3) as i32 * cell + cell / 2;
            let bx2 = bx + (b % 3) as i32 * cell + cell / 2;
            let by2 = by + (b / 3) as i32 * cell + cell / 2;
            surf.line_q((ax * 4, ay * 4), (bx2 * 4, by2 * 4), 10, skin.accent);
        }

        draw_bottom_pills(
            surf,
            if self.vs_ai { b"VS AI" } else { b"2P" },
            false,
            b"NEW",
            false,
            skin,
        );

        surf.dirty.take(self.w, self.h)
    }
}

impl SurfaceApp for TicTacToe {
    fn init(&mut self, w: i32, h: i32, _save: &SaveState) {
        TicTacToe::init(self, w, h);
    }

    fn step(&mut self, input: &InputFrame, _save: &mut SaveState) -> HapticCue {
        TicTacToe::step(self, input)
    }

    fn render(&mut self, surf: &mut Surface) {
        let _ = TicTacToe::render(self, surf, &SKIN_MONOCHROME);
    }
}
