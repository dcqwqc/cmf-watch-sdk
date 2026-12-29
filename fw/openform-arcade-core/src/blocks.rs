//! Watch-First Monochrome Tetris (10x20 Guideline matrix) — BIG playfield, minimal metrics,
//! gesture-first controls + ergonomic right-thumb buttons.
//!
//! Layout on 410x502 rounded AMOLED:
//! - Huge 200x400 board (`20 px` crisp blocks) at `x=56..256, y=50..450` (100% corner-safe!).
//! - Clean 116 px right rail (`x=270..386`): NEXT, tappable HOLD, quiet score + `L1+` level skip,
//!   and ergonomic right-thumb `DOWN` (hold soft drop) & `DROP` (hard drop) pills.
//! - Gesture-first across the board: chained L/R drag, drag down = soft drop, fast down flick =
//!   hard drop, swipe up = Hold, tap = Rotate CW with full SRS wall + floor kicks & 450 ms lock delay.

use crate::input::{Dir, Gesture, SwipeTracker};
use crate::math::Rng;
use crate::raster::{Area, Surface};
use crate::safe::draw_overlay;
use crate::skin::{Skin, SKIN_MONOCHROME};
use crate::{HapticCue, InputFrame, SaveState, SurfaceApp};

const COLS: i32 = 10;
const ROWS: i32 = 20;
const CELL: i32 = 20; // 200x400 big crisp board!
const BX: i32 = 54;   // x=54..254 (clear of rounded corners at y=50..450)
const BY: i32 = 50;
const RAIL_X: i32 = 268; // x=268..380 (112 px clean right rail inside bezel curves)
const RAIL_W: i32 = 112;
const LOCK_DELAY_MS: u16 = 450;

// 7 Guideline Tetrominoes around pivot: I, O, T, S, Z, J, L
const PIECES: [[(i8, i8); 4]; 7] = [
    [(-1, 0), (0, 0), (1, 0), (2, 0)],   // I
    [(0, 0), (1, 0), (0, 1), (1, 1)],    // O
    [(-1, 0), (0, 0), (1, 0), (0, -1)],  // T
    [(0, 0), (1, 0), (-1, 1), (0, 1)],   // S
    [(-1, 0), (0, 0), (0, 1), (1, 1)],   // Z
    [(-1, -1), (-1, 0), (0, 0), (1, 0)], // J
    [(1, -1), (-1, 0), (0, 0), (1, 0)],  // L
];

// Fair asymptotic gravity (ms/row) for levels 1..=15: tough at L15, always playable with 450ms lock delay
const GRAVITY_MS: [u16; 15] = [
    720, 620, 520, 440, 360, 290, 235, 195, 165, 140, 122, 108, 96, 88, 80,
];

pub struct Tetris {
    w: i32,
    h: i32,
    grid: [[u8; COLS as usize]; ROWS as usize],
    kind: usize,
    next_kind: usize,
    hold_kind: Option<usize>,
    hold_used: bool,
    rot: u8,
    px: i32,
    py: i32,
    bag: [u8; 7],
    bag_pos: usize,
    accum_ms: u16,
    lock_ms: u16,
    lock_resets: u8,
    soft_drop: bool,
    down_steps_in_drag: u8,
    level: u8,
    score: u32,
    best: u32,
    lines: u32,
    alive: bool,
    full_dirty: bool,
    board_dirty: bool,
    rail_dirty: bool,
    swipe: SwipeTracker,
    rng: Rng,
}

pub type Blocks = Tetris;

impl Tetris {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            grid: [[0; COLS as usize]; ROWS as usize],
            kind: 0,
            next_kind: 1,
            hold_kind: None,
            hold_used: false,
            rot: 0,
            px: 4,
            py: 1,
            bag: [0, 1, 2, 3, 4, 5, 6],
            bag_pos: 7,
            accum_ms: 0,
            lock_ms: 0,
            lock_resets: 0,
            soft_drop: false,
            down_steps_in_drag: 0,
            level: 1,
            score: 0,
            best: 0,
            lines: 0,
            alive: true,
            full_dirty: true,
            board_dirty: true,
            rail_dirty: true,
            swipe: SwipeTracker::new(20, true),
            rng: Rng::new(0x7E72_1500),
        }
    }

    pub fn init(&mut self, w: i32, h: i32, save: &SaveState) {
        self.w = w;
        self.h = h;
        self.best = save.best_blocks;
        self.reset();
    }

    pub fn reset(&mut self) {
        self.grid = [[0; COLS as usize]; ROWS as usize];
        self.score = 0;
        self.lines = 0;
        self.level = 1;
        self.hold_kind = None;
        self.hold_used = false;
        self.accum_ms = 0;
        self.lock_ms = 0;
        self.lock_resets = 0;
        self.soft_drop = false;
        self.down_steps_in_drag = 0;
        self.alive = true;
        self.bag_pos = 7;
        self.swipe.reset();
        self.next_kind = self.pull_bag();
        self.spawn_piece();
        self.full_dirty = true;
        self.board_dirty = true;
        self.rail_dirty = true;
    }

    fn pull_bag(&mut self) -> usize {
        if self.bag_pos >= 7 {
            self.bag = [0, 1, 2, 3, 4, 5, 6];
            for i in (1..7).rev() {
                let j = (self.rng.next_u32() as usize) % (i + 1);
                self.bag.swap(i, j);
            }
            self.bag_pos = 0;
        }
        let k = self.bag[self.bag_pos] as usize;
        self.bag_pos += 1;
        k
    }

    fn rotated(kind: usize, rot: u8) -> [(i32, i32); 4] {
        let mut out = [(0, 0); 4];
        for i in 0..4 {
            let (mut x, mut y) = (PIECES[kind][i].0 as i32, PIECES[kind][i].1 as i32);
            if kind != 1 {
                for _ in 0..(rot & 3) {
                    let nx = -y;
                    let ny = x;
                    x = nx;
                    y = ny;
                }
            }
            out[i] = (x, y);
        }
        out
    }

    fn fits(&self, kind: usize, rot: u8, px: i32, py: i32) -> bool {
        for (dx, dy) in Self::rotated(kind, rot) {
            let x = px + dx;
            let y = py + dy;
            if x < 0 || x >= COLS || y >= ROWS {
                return false;
            }
            if y >= 0 && self.grid[y as usize][x as usize] != 0 {
                return false;
            }
        }
        true
    }

    fn spawn_kind(&mut self, k: usize) {
        self.kind = k;
        self.rot = 0;
        self.px = 4;
        self.py = 1;
        self.accum_ms = 0;
        self.lock_ms = 0;
        self.lock_resets = 0;
        if !self.fits(self.kind, self.rot, self.px, self.py) {
            self.alive = false;
            self.full_dirty = true;
        }
        self.board_dirty = true;
        self.rail_dirty = true;
    }

    fn spawn_piece(&mut self) {
        let cur = self.next_kind;
        self.next_kind = self.pull_bag();
        self.hold_used = false;
        self.spawn_kind(cur);
    }

    fn do_hold(&mut self) -> HapticCue {
        if self.hold_used || !self.alive {
            return HapticCue::None;
        }
        self.hold_used = true;
        let old = self.kind;
        if let Some(h) = self.hold_kind {
            self.hold_kind = Some(old);
            self.spawn_kind(h);
        } else {
            self.hold_kind = Some(old);
            let cur = self.next_kind;
            self.next_kind = self.pull_bag();
            self.spawn_kind(cur);
        }
        HapticCue::Tap
    }

    fn reset_lock_if_allowed(&mut self) {
        if self.lock_resets < 12 {
            self.lock_ms = 0;
            self.lock_resets += 1;
        }
    }

    fn try_rotate(&mut self) -> bool {
        let nrot = (self.rot + 1) & 3;
        for (kx, ky) in [(0, 0), (-1, 0), (1, 0), (-2, 0), (2, 0), (0, -1), (-1, -1), (1, -1)] {
            if self.fits(self.kind, nrot, self.px + kx, self.py + ky) {
                self.rot = nrot;
                self.px += kx;
                self.py += ky;
                self.reset_lock_if_allowed();
                self.board_dirty = true;
                return true;
            }
        }
        false
    }

    fn hard_drop(&mut self, save: &mut SaveState) -> HapticCue {
        let mut dropped = 0u32;
        while self.fits(self.kind, self.rot, self.px, self.py + 1) {
            self.py += 1;
            dropped += 1;
        }
        self.score += dropped * 2;
        if self.score > self.best {
            self.best = self.score;
            save.best_blocks = self.best;
        }
        self.lock_piece(save)
    }

    fn lock_piece(&mut self, save: &mut SaveState) -> HapticCue {
        for (dx, dy) in Self::rotated(self.kind, self.rot) {
            let x = self.px + dx;
            let y = self.py + dy;
            if y >= 0 && y < ROWS && x >= 0 && x < COLS {
                self.grid[y as usize][x as usize] = (self.kind as u8) + 1;
            }
        }
        let mut cleared = 0u32;
        let mut dst = ROWS - 1;
        for src in (0..ROWS).rev() {
            if self.grid[src as usize].iter().all(|&c| c != 0) {
                cleared += 1;
            } else {
                self.grid[dst as usize] = self.grid[src as usize];
                dst -= 1;
            }
        }
        while dst >= 0 {
            self.grid[dst as usize] = [0; COLS as usize];
            dst -= 1;
        }
        if cleared > 0 {
            self.lines += cleared;
            let base = match cleared {
                1 => 100,
                2 => 300,
                3 => 500,
                _ => 800,
            };
            self.score += base * (self.level as u32);
            let target_lvl = ((self.lines / 10) as u8 + 1).min(15);
            if target_lvl > self.level {
                self.level = target_lvl;
            }
            if self.score > self.best {
                self.best = self.score;
                save.best_blocks = self.best;
            }
        }
        self.spawn_piece();
        if !self.alive {
            HapticCue::Fail
        } else if cleared > 0 {
            HapticCue::Score
        } else {
            HapticCue::Tap
        }
    }

    pub fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue {
        if !self.alive {
            if input.touch_just_pressed {
                self.reset();
                return HapticCue::Tap;
            }
            return HapticCue::None;
        }

        let tx = input.touch_x as i32;
        let ty = input.touch_y as i32;
        let in_rail = tx >= RAIL_X - 8;

        // Right-rail SOFT button (hold anywhere in y=306..362 on right rail to speed down)
        let on_soft = input.touch_down && in_rail && ty >= 306 && ty <= 362;
        if on_soft != self.soft_drop {
            self.soft_drop = on_soft;
            self.rail_dirty = true;
        }

        if input.touch_just_pressed {
            self.down_steps_in_drag = 0;
            if in_rail {
                self.swipe.reset();
                if ty >= 134 && ty <= 200 {
                    return self.do_hold();
                } else if ty >= 252 && ty <= 298 {
                    self.level = if self.level >= 15 { 1 } else { self.level + 1 };
                    self.rail_dirty = true;
                    return HapticCue::Tap;
                } else if ty >= 368 && ty <= 434 {
                    return self.hard_drop(save);
                } else if on_soft {
                    return HapticCue::Tap;
                }
            }
        }

        // Gesture-first playfield controls (left 260 px)
        if !in_rail && !on_soft {
            match self.swipe.update(input) {
                Gesture::Swipe(Dir::Left) => {
                    self.down_steps_in_drag = 0;
                    if self.fits(self.kind, self.rot, self.px - 1, self.py) {
                        self.px -= 1;
                        self.reset_lock_if_allowed();
                        self.board_dirty = true;
                    }
                }
                Gesture::Swipe(Dir::Right) => {
                    self.down_steps_in_drag = 0;
                    if self.fits(self.kind, self.rot, self.px + 1, self.py) {
                        self.px += 1;
                        self.reset_lock_if_allowed();
                        self.board_dirty = true;
                    }
                }
                Gesture::Swipe(Dir::Down) => {
                    self.down_steps_in_drag = self.down_steps_in_drag.saturating_add(1);
                    // Crisp rapid flick down (>= 3 chained steps in < 180 ms) -> instant hard drop!
                    if self.down_steps_in_drag >= 3 && self.swipe.hold_ms() <= 180 {
                        self.swipe.reset();
                        self.down_steps_in_drag = 0;
                        return self.hard_drop(save);
                    }
                    // Otherwise smooth soft-drop step (+1 pt)
                    if self.fits(self.kind, self.rot, self.px, self.py + 1) {
                        self.py += 1;
                        self.score += 1;
                        if self.score > self.best {
                            self.best = self.score;
                            save.best_blocks = self.best;
                        }
                        self.accum_ms = 0;
                        self.board_dirty = true;
                        self.rail_dirty = true;
                    }
                }
                Gesture::Swipe(Dir::Up) => {
                    self.swipe.reset();
                    return self.do_hold();
                }
                Gesture::Tap(_, _) => {
                    if self.try_rotate() {
                        return HapticCue::Tap;
                    }
                }
                Gesture::None => {}
            }
        }

        // Gravity & Guideline Lock Delay
        let base_ms = GRAVITY_MS[(self.level.saturating_sub(1) as usize).min(14)];
        let step_ms = if self.soft_drop { 38 } else { base_ms };
        let on_ground = !self.fits(self.kind, self.rot, self.px, self.py + 1);

        if on_ground {
            self.lock_ms = self.lock_ms.saturating_add(input.dt_ms);
            if self.lock_ms >= LOCK_DELAY_MS || (self.soft_drop && self.lock_ms >= 90) {
                return self.lock_piece(save);
            }
        } else {
            self.lock_ms = 0;
            self.accum_ms = self.accum_ms.saturating_add(input.dt_ms);
            if self.accum_ms >= step_ms {
                self.accum_ms = 0;
                self.py += 1;
                if self.soft_drop {
                    self.score += 1;
                    if self.score > self.best {
                        self.best = self.score;
                        save.best_blocks = self.best;
                    }
                    self.rail_dirty = true;
                }
                self.board_dirty = true;
            }
        }

        HapticCue::None
    }

    fn draw_mini_piece(surf: &mut Surface, cx: i32, cy: i32, kind: usize, skin: &Skin) {
        let mc = 11;
        for (dx, dy) in PIECES[kind] {
            let x0 = cx + (dx as i32) * mc - mc / 2;
            let y0 = cy + (dy as i32) * mc - mc / 2;
            surf.card(Area::new(x0 + 1, y0 + 1, x0 + mc - 1, y0 + mc - 1), 2, skin.ink);
        }
    }

    fn draw_rail(&self, surf: &mut Surface, skin: &Skin) {
        let rx = RAIL_X;
        let rw = RAIL_W;
        let rcx = rx + rw / 2;
        surf.fill(Area::new(rx, 66, rx + rw, 434), skin.bg);

        // Compact NEXT preview (y=72..128)
        surf.card(Area::new(rx, 72, rx + rw, 128), 12, skin.surface);
        surf.text_centered(rcx, 78, 1, skin.muted, b"NEXT");
        Self::draw_mini_piece(surf, rcx - 4, 108, self.next_kind, skin);

        // Compact tappable HOLD preview (y=138..194)
        surf.card(Area::new(rx, 138, rx + rw, 194), 12, skin.surface);
        surf.text_centered(rcx, 144, 1, skin.muted, b"HOLD");
        if let Some(hk) = self.hold_kind {
            Self::draw_mini_piece(surf, rcx - 4, 174, hk, skin);
        }

        // Minimal quiet metrics: Score number + tappable `L1+` level skip pill
        surf.number_centered(rcx, 214, 2, skin.ink, self.score);
        let mut lvl_buf = [b'L', b'0', b'+', 0];
        let lvl_slice: &[u8] = if self.level >= 10 {
            lvl_buf[1] = b'0' + (self.level / 10);
            lvl_buf[2] = b'0' + (self.level % 10);
            lvl_buf[3] = b'+';
            &lvl_buf[..4]
        } else {
            lvl_buf[1] = b'0' + self.level;
            &lvl_buf[..3]
        };
        surf.card(Area::new(rx + 8, 256, rx + rw - 8, 294), 16, skin.surface);
        surf.text_centered(rcx, 268, 2, skin.ink, lvl_slice);

        // Ergonomic right-thumb buttons: DOWN (hold soft drop) & DROP (hard drop)
        let sbg = if self.soft_drop { skin.accent } else { skin.surface };
        let sfg = if self.soft_drop { skin.accent_ink } else { skin.ink };
        surf.card(Area::new(rx, 312, rx + rw, 358), 20, sbg);
        surf.text_centered(rcx, 328, 2, sfg, b"DOWN");

        surf.card(Area::new(rx, 370, rx + rw, 416), 20, skin.surface);
        surf.text_centered(rcx, 386, 2, skin.ink, b"DROP");
    }

    fn draw_board(&self, surf: &mut Surface, skin: &Skin) {
        let bw = COLS * CELL;
        let bh = ROWS * CELL;
        surf.fill(Area::new(BX, BY, BX + bw, BY + bh), skin.bg);

        for r in 0..ROWS as usize {
            for c in 0..COLS as usize {
                let v = self.grid[r][c];
                if v != 0 {
                    let x0 = BX + (c as i32) * CELL + 1;
                    let y0 = BY + (r as i32) * CELL + 1;
                    let col = skin.ramp_bg[(v as usize + 3).min(10)];
                    surf.card(Area::new(x0, y0, x0 + CELL - 2, y0 + CELL - 2), 3, col);
                }
            }
        }

        if self.alive {
            // Crisp hollow ghost piece
            let mut gy = self.py;
            while self.fits(self.kind, self.rot, self.px, gy + 1) {
                gy += 1;
            }
            for (dx, dy) in Self::rotated(self.kind, self.rot) {
                let x = self.px + dx;
                let y = gy + dy;
                if y >= 0 && y < ROWS && x >= 0 && x < COLS {
                    let x0 = BX + x * CELL + 2;
                    let y0 = BY + y * CELL + 2;
                    let s = CELL - 4;
                    surf.fill(Area::new(x0, y0, x0 + s, y0 + 2), skin.line);
                    surf.fill(Area::new(x0, y0 + s - 2, x0 + s, y0 + s), skin.line);
                    surf.fill(Area::new(x0, y0, x0 + 2, y0 + s), skin.line);
                    surf.fill(Area::new(x0 + s - 2, y0, x0 + s, y0 + s), skin.line);
                }
            }
            // Active piece
            for (dx, dy) in Self::rotated(self.kind, self.rot) {
                let x = self.px + dx;
                let y = self.py + dy;
                if y >= 0 && y < ROWS && x >= 0 && x < COLS {
                    let x0 = BX + x * CELL + 1;
                    let y0 = BY + y * CELL + 1;
                    surf.card(Area::new(x0, y0, x0 + CELL - 2, y0 + CELL - 2), 3, skin.ink);
                }
            }
        }
    }

    pub fn render(&mut self, surf: &mut Surface, skin: &Skin) -> Option<Area> {
        if self.full_dirty {
            self.full_dirty = false;
            self.board_dirty = false;
            self.rail_dirty = false;
            surf.clear(skin.bg);

            let bw = COLS * CELL;
            let bh = ROWS * CELL;
            surf.card(Area::new(BX - 3, BY - 3, BX + bw + 3, BY + bh + 3), 8, skin.line);

            self.draw_board(surf, skin);
            self.draw_rail(surf, skin);

            if !self.alive {
                draw_overlay(surf, b"OVER", b"TAP TO RETRY", skin);
            }
            return None;
        }

        if self.board_dirty {
            self.board_dirty = false;
            self.draw_board(surf, skin);
        }
        if self.rail_dirty {
            self.rail_dirty = false;
            self.draw_rail(surf, skin);
        }
        None
    }
}

impl SurfaceApp for Tetris {
    fn init(&mut self, w: i32, h: i32, save: &SaveState) {
        Tetris::init(self, w, h, save);
    }

    fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue {
        Tetris::step(self, input, save)
    }

    fn render(&mut self, surf: &mut Surface) {
        let _ = Tetris::render(self, surf, &SKIN_MONOCHROME);
    }
}
