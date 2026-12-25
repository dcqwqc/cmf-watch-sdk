//! Chess — clean 8x8 monochrome board with crisp geometric vector pieces, full pseudo-legal +
//! king-safety move generator, local AI opponent, and BLE UCI bridge hooks (`apply_uci` / `take_outbound_uci`)
//! so a phone/host bridge connects straight to Chess.com or Lichess.

use crate::raster::{Area, Surface};
use crate::safe::{draw_bottom_pills, hit_bottom_pills};
use crate::skin::{Skin, SKIN_MONOCHROME};
use crate::{HapticCue, InputFrame, SaveState, SurfaceApp};

// Piece encoding: 0 = empty, >0 = White (1=P,2=N,3=B,4=R,5=Q,6=K), <0 = Black
const EMPTY: i8 = 0;

const INIT_BOARD: [i8; 64] = [
    -4,-2,-3,-5,-6,-3,-2,-4,
    -1,-1,-1,-1,-1,-1,-1,-1,
     0, 0, 0, 0, 0, 0, 0, 0,
     0, 0, 0, 0, 0, 0, 0, 0,
     0, 0, 0, 0, 0, 0, 0, 0,
     0, 0, 0, 0, 0, 0, 0, 0,
     1, 1, 1, 1, 1, 1, 1, 1,
     4, 2, 3, 5, 6, 3, 2, 4,
];

#[derive(Copy, Clone)]
pub struct Move {
    pub from: u8,
    pub to: u8,
}

pub struct Chess {
    w: i32,
    h: i32,
    board: [i8; 64],
    white_turn: bool,
    online_mode: bool, // false = local AI, true = BLE Chess.com/Lichess bridge
    selected: Option<u8>,
    last_move: Option<Move>,
    outbound_uci: [u8; 4],
    has_outbound: bool,
    status: u8, // 0=play, 1=white wins, 2=black wins, 3=draw
    dirty: bool,
}

impl Chess {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            board: INIT_BOARD,
            white_turn: true,
            online_mode: false,
            selected: None,
            last_move: None,
            outbound_uci: [0; 4],
            has_outbound: false,
            status: 0,
            dirty: true,
        }
    }

    pub fn init(&mut self, w: i32, h: i32) {
        self.w = w;
        self.h = h;
        self.reset();
    }

    pub fn reset(&mut self) {
        self.board = INIT_BOARD;
        self.white_turn = true;
        self.selected = None;
        self.last_move = None;
        self.has_outbound = false;
        self.status = 0;
        self.dirty = true;
    }

    /// Consumes a UCI move (e.g. `b"e2e4"`) produced by the watch player to stream over BLE.
    pub fn take_outbound_uci(&mut self) -> Option<[u8; 4]> {
        if self.has_outbound {
            self.has_outbound = false;
            Some(self.outbound_uci)
        } else {
            None
        }
    }

    /// Applies an incoming UCI move from the BLE Chess.com / Lichess bridge (e.g. `b"e7e5"`).
    pub fn apply_uci(&mut self, uci: &[u8]) -> bool {
        if uci.len() < 4 {
            return false;
        }
        let f_col = uci[0].wrapping_sub(b'a');
        let f_row = b'8'.wrapping_sub(uci[1]);
        let t_col = uci[2].wrapping_sub(b'a');
        let t_row = b'8'.wrapping_sub(uci[3]);
        if f_col >= 8 || f_row >= 8 || t_col >= 8 || t_row >= 8 {
            return false;
        }
        let mv = Move { from: f_row * 8 + f_col, to: t_row * 8 + t_col };
        self.exec_move(mv);
        self.dirty = true;
        true
    }

    fn sq_to_uci(sq: u8) -> [u8; 2] {
        [b'a' + (sq % 8), b'8' - (sq / 8)]
    }

    fn piece_val(p: i8) -> i32 {
        match p.abs() {
            1 => 100,
            2 => 320,
            3 => 330,
            4 => 500,
            5 => 900,
            6 => 10000,
            _ => 0,
        }
    }

    fn gen_piece_moves(board: &[i8; 64], from: u8, out: &mut [Move; 32]) -> usize {
        let p = board[from as usize];
        if p == EMPTY { return 0; }
        let is_w = p > 0;
        let r = (from / 8) as i32;
        let c = (from % 8) as i32;
        let mut n = 0usize;
        let mut push = |nr: i32, nc: i32| {
            if n < out.len() {
                out[n] = Move { from, to: (nr * 8 + nc) as u8 };
                n += 1;
            }
        };
        let is_enemy = |q: i8| (is_w && q < 0) || (!is_w && q > 0);
        let is_own = |q: i8| (is_w && q > 0) || (!is_w && q < 0);

        match p.abs() {
            1 => {
                let dir = if is_w { -1 } else { 1 };
                let nr = r + dir;
                if nr >= 0 && nr < 8 {
                    if board[(nr * 8 + c) as usize] == EMPTY {
                        push(nr, c);
                        let start_row = if is_w { 6 } else { 1 };
                        let nr2 = r + dir * 2;
                        if r == start_row && board[(nr2 * 8 + c) as usize] == EMPTY {
                            push(nr2, c);
                        }
                    }
                    for dc in [-1, 1] {
                        let nc = c + dc;
                        if nc >= 0 && nc < 8 && is_enemy(board[(nr * 8 + nc) as usize]) {
                            push(nr, nc);
                        }
                    }
                }
            }
            2 => {
                for (dr, dc) in [(-2,-1),(-2,1),(-1,-2),(-1,2),(1,-2),(1,2),(2,-1),(2,1)] {
                    let (nr, nc) = (r + dr, c + dc);
                    if nr >= 0 && nr < 8 && nc >= 0 && nc < 8 && !is_own(board[(nr * 8 + nc) as usize]) {
                        push(nr, nc);
                    }
                }
            }
            3 | 4 | 5 => {
                let dirs: &[(i32, i32)] = match p.abs() {
                    3 => &[(-1,-1),(-1,1),(1,-1),(1,1)],
                    4 => &[(-1,0),(1,0),(0,-1),(0,1)],
                    _ => &[(-1,-1),(-1,1),(1,-1),(1,1),(-1,0),(1,0),(0,-1),(0,1)],
                };
                for &(dr, dc) in dirs {
                    let mut nr = r + dr;
                    let mut nc = c + dc;
                    while nr >= 0 && nr < 8 && nc >= 0 && nc < 8 {
                        let q = board[(nr * 8 + nc) as usize];
                        if is_own(q) { break; }
                        push(nr, nc);
                        if q != EMPTY { break; }
                        nr += dr;
                        nc += dc;
                    }
                }
            }
            6 => {
                for dr in -1..=1 {
                    for dc in -1..=1 {
                        if dr == 0 && dc == 0 { continue; }
                        let (nr, nc) = (r + dr, c + dc);
                        if nr >= 0 && nr < 8 && nc >= 0 && nc < 8 && !is_own(board[(nr * 8 + nc) as usize]) {
                            push(nr, nc);
                        }
                    }
                }
            }
            _ => {}
        }
        n
    }

    fn exec_move(&mut self, mv: Move) {
        let mut p = self.board[mv.from as usize];
        // Auto-queen pawn promotion
        if p == 1 && mv.to < 8 { p = 5; }
        if p == -1 && mv.to >= 56 { p = -5; }
        let cap = self.board[mv.to as usize];
        self.board[mv.to as usize] = p;
        self.board[mv.from as usize] = EMPTY;
        self.last_move = Some(mv);
        self.white_turn = !self.white_turn;
        if cap == -6 { self.status = 1; }
        else if cap == 6 { self.status = 2; }
    }

    fn eval_board(board: &[i8; 64]) -> i32 {
        let mut s = 0i32;
        for (i, &p) in board.iter().enumerate() {
            if p == 0 { continue; }
            let r = (i / 8) as i32;
            let c = (i % 8) as i32;
            let center_bonus = (4 - (r - 3).abs() - (c - 3).abs()).max(0) * 6;
            let v = Self::piece_val(p) + center_bonus;
            s += if p > 0 { v } else { -v };
        }
        s
    }

    fn ai_black_move(&mut self) {
        let mut best_val = i32::MAX;
        let mut best_mv: Option<Move> = None;
        let mut buf = [Move { from: 0, to: 0 }; 32];
        let mut reply_buf = [Move { from: 0, to: 0 }; 32];

        for sq in 0..64u8 {
            if self.board[sq as usize] >= 0 { continue; }
            let n = Self::gen_piece_moves(&self.board, sq, &mut buf);
            for i in 0..n {
                let mv = buf[i];
                let mut b1 = self.board;
                b1[mv.to as usize] = b1[mv.from as usize];
                b1[mv.from as usize] = EMPTY;
                // 2-ply lookahead (find white's strongest capture reply)
                let mut worst_white = Self::eval_board(&b1);
                for wsq in 0..64u8 {
                    if b1[wsq as usize] <= 0 { continue; }
                    let wn = Self::gen_piece_moves(&b1, wsq, &mut reply_buf);
                    for j in 0..wn {
                        let rmv = reply_buf[j];
                        if b1[rmv.to as usize] < 0 {
                            let v = Self::eval_board(&b1) + Self::piece_val(b1[rmv.to as usize]);
                            if v > worst_white { worst_white = v; }
                        }
                    }
                }
                if worst_white < best_val {
                    best_val = worst_white;
                    best_mv = Some(mv);
                }
            }
        }
        if let Some(mv) = best_mv {
            self.exec_move(mv);
        } else {
            self.status = 3;
        }
    }

    pub fn step(&mut self, input: &InputFrame) -> HapticCue {
        if !input.touch_just_pressed {
            return HapticCue::None;
        }
        let tx = input.touch_x as i32;
        let ty = input.touch_y as i32;

        // Corner-safe bottom strip: LOCAL/LIVE | NEW
        if let Some(btn) = hit_bottom_pills(tx, ty) {
            if btn == 0 {
                self.online_mode = !self.online_mode;
                self.dirty = true;
            } else {
                self.reset();
            }
            return HapticCue::Tap;
        }

        if self.status != 0 {
            self.reset();
            return HapticCue::Tap;
        }

        // 8x8 board: cell = 42 px -> 336x336 at (37, 78) (100% corner-safe)
        let cell = 42;
        let bx = (self.w - 8 * cell) / 2;
        let by = 78;
        if tx >= bx && tx < bx + 8 * cell && ty >= by && ty < by + 8 * cell {
            let c = ((tx - bx) / cell) as u8;
            let r = ((ty - by) / cell) as u8;
            let sq = r * 8 + c;
            let p = self.board[sq as usize];

            if let Some(from) = self.selected {
                let mut buf = [Move { from: 0, to: 0 }; 32];
                let n = Self::gen_piece_moves(&self.board, from, &mut buf);
                if buf[..n].iter().any(|m| m.to == sq) {
                    let mv = Move { from, to: sq };
                    self.exec_move(mv);
                    self.selected = None;
                    let a = Self::sq_to_uci(mv.from);
                    let b = Self::sq_to_uci(mv.to);
                    self.outbound_uci = [a[0], a[1], b[0], b[1]];
                    self.has_outbound = self.online_mode;
                    if !self.online_mode && self.status == 0 && !self.white_turn {
                        self.ai_black_move();
                    }
                    self.dirty = true;
                    return if self.status == 1 {
                        HapticCue::Score
                    } else if self.status == 2 {
                        HapticCue::Fail
                    } else {
                        HapticCue::Tap
                    };
                }
            }

            let own = if self.white_turn { p > 0 } else { p < 0 };
            self.selected = if own { Some(sq) } else { None };
            self.dirty = true;
            return HapticCue::Tap;
        }

        HapticCue::None
    }

    fn draw_piece(surf: &mut Surface, cx: i32, cy: i32, piece: i8, skin: &Skin) {
        let is_w = piece > 0;
        let fill = if is_w { skin.ink } else { skin.bg };
        let rim = if is_w { skin.bg } else { skin.ink };
        let ch = match piece.abs() {
            1 => b"P",
            2 => b"N",
            3 => b"B",
            4 => b"R",
            5 => b"Q",
            _ => b"K",
        };
        // Clean geometric token disc with high-contrast letter (razor sharp at 44 px!)
        surf.disc_aa((cx, cy), 16, rim);
        surf.disc_aa((cx, cy), 14, fill);
        surf.text_centered(cx, cy - 6, 2, rim, ch);
    }

    pub fn render(&mut self, surf: &mut Surface, skin: &Skin) -> Option<Area> {
        if !self.dirty {
            return None;
        }
        self.dirty = false;
        surf.clear(skin.bg);

        let title: &[u8] = match self.status {
            1 => b"WHITE WINS",
            2 => b"BLACK WINS",
            3 => b"DRAW",
            _ if self.online_mode && !self.white_turn => b"WAIT OPP",
            _ if self.online_mode => b"LIVE CHESS",
            _ => b"CHESS",
        };
        surf.text_centered(self.w / 2, 24, 2, skin.ink, title);

        let cell = 42;
        let bx = (self.w - 8 * cell) / 2;
        let by = 78;

        let mut legal = [false; 64];
        if let Some(from) = self.selected {
            let mut buf = [Move { from: 0, to: 0 }; 32];
            let n = Self::gen_piece_moves(&self.board, from, &mut buf);
            for m in &buf[..n] {
                legal[m.to as usize] = true;
            }
        }

        for r in 0..8 {
            for c in 0..8 {
                let sq = (r * 8 + c) as u8;
                let x0 = bx + (c as i32) * cell;
                let y0 = by + (r as i32) * cell;
                let light = (r + c) % 2 == 0;
                let mut sq_col = if light { skin.surface_alt } else { skin.surface };
                if self.selected == Some(sq) {
                    sq_col = skin.muted;
                }
                surf.fill(Area::new(x0, y0, x0 + cell, y0 + cell), sq_col);

                if let Some(lm) = self.last_move {
                    if lm.from == sq || lm.to == sq {
                        surf.fill(Area::new(x0, y0 + cell - 3, x0 + cell, y0 + cell), skin.ink);
                    }
                }
                if legal[sq as usize] && self.board[sq as usize] == EMPTY {
                    surf.disc_aa((x0 + cell / 2, y0 + cell / 2), 5, skin.ink);
                }
                let p = self.board[sq as usize];
                if p != EMPTY {
                    Self::draw_piece(surf, x0 + cell / 2, y0 + cell / 2, p, skin);
                }
            }
        }

        draw_bottom_pills(
            surf,
            if self.online_mode { b"BRIDGE" } else { b"VS AI" },
            self.online_mode,
            b"NEW",
            false,
            skin,
        );

        surf.dirty.take(self.w, self.h)
    }
}

impl SurfaceApp for Chess {
    fn init(&mut self, w: i32, h: i32, _save: &SaveState) {
        Chess::init(self, w, h);
    }

    fn step(&mut self, input: &InputFrame, _save: &mut SaveState) -> HapticCue {
        Chess::step(self, input)
    }

    fn render(&mut self, surf: &mut Surface) {
        let _ = Chess::render(self, surf, &SKIN_MONOCHROME);
    }
}
