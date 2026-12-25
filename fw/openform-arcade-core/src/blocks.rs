//! Authentic Tetris (10x20 Guideline matrix) — 7-bag randomizer, SRS wall kicks, lock delay,
//! ghost piece, Hold box, Next preview, Soft Drop (speed down), Hard Drop, Level Skip (L1..L15),
//! incremental dirty-rect rendering, and 100% rounded-corner safe layout.

use crate::input::{Dir, Gesture, SwipeTracker};
use crate::math::Rng;
use crate::raster::{Area, Surface};
use crate::safe::{draw_bottom_pills, draw_overlay, hit_bottom_pills, BOT_Y0};
use crate::skin::{Skin, SKIN_MONOCHROME};
use crate::{HapticCue, InputFrame, SaveState, SurfaceApp};

const COLS: i32 = 10;
const ROWS: i32 = 20;
const CELL: i32 = 17; // 170x340 board at (46, 76) -> x=46..216, y=76..416 (100% corner-safe)
const BX: i32 = 46;
const BY: i32 = 76;
const SIDE_X: i32 = 232; // x=232..370 sidebar (138 px wide, y=76..416)
const SIDE_W: i32 = 138;
const LOCK_DELAY_MS: u16 = 400;

// 7 standard Tetrominoes around pivot: I, O, T, S, Z, J, L
const PIECES: [[(i8, i8); 4]; 7] = [
    [(-1, 0), (0, 0), (1, 0), (2, 0)],   // I
    [(0, 0), (1, 0), (0, 1), (1, 1)],    // O
    [(-1, 0), (0, 0), (1, 0), (0, -1)],  // T
    [(0, 0), (1, 0), (-1, 1), (0, 1)],   // S
    [(-1, 0), (0, 0), (0, 1), (1, 1)],   // Z
    [(-1, -1), (-1, 0), (0, 0), (1, 0)], // J
    [(1, -1), (-1, 0), (0, 0), (1, 0)],  // L
];

// Gravity interval (ms per row) for levels 1..=15
const GRAVITY_MS: [u16; 15] = [
    720, 620, 520, 440, 360, 290, 230, 185, 150, 120, 98, 82, 70, 60, 52,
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
    soft_drop: bool,
    level: u8,
    score: u32,
    best: u32,
    lines: u32,
    alive: bool,
    full_dirty: bool,
    board_dirty: bool,
    side_dirty: bool,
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
            soft_drop: false,
            level: 1,
            score: 0,
            best: 0,
            lines: 0,
            alive: true,
            full_dirty: true,
            board_dirty: true,
            side_dirty: true,
            swipe: SwipeTracker::new(22, true),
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
        self.soft_drop = false;
        self.alive = true;
        self.bag_pos = 7;
        self.swipe.reset();
        self.next_kind = self.pull_bag();
        self.spawn_piece();
        self.full_dirty = true;
        self.board_dirty = true;
        self.side_dirty = true;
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
        if !self.fits(self.kind, self.rot, self.px, self.py) {
            self.alive = false;
            self.full_dirty = true;
        }
        self.board_dirty = true;
        self.side_dirty = true;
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

    fn try_rotate(&mut self) -> bool {
        let nrot = (self.rot + 1) & 3;
        // Standard SRS-like kicks including upward floor kick
        for (kx, ky) in [(0, 0), (-1, 0), (1, 0), (-2, 0), (2, 0), (0, -1), (-1, -1), (1, -1)] {
            if self.fits(self.kind, nrot, self.px + kx, self.py + ky) {
                self.rot = nrot;
                self.px += kx;
                self.py += ky;
                self.lock_ms = 0;
                self.board_dirty = true;
                return true;
            }
        }
        false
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

        // Bottom corner-safe pills: SOFT (hold to speed down!) | DROP (hard drop)
        let on_soft_pill = input.touch_down && hit_bottom_pills(tx, ty) == Some(0);
        if on_soft_pill != self.soft_drop {
            self.soft_drop = on_soft_pill;
            self.side_dirty = true;
        }

        if input.touch_just_pressed {
            if let Some(btn) = hit_bottom_pills(tx, ty) {
                self.swipe.reset();
                if btn == 1 {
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
                    return self.lock_piece(save);
                }
                return HapticCue::Tap;
            }
            // Sidebar taps: HOLD box (y 76..146) or LVL+ skip button (y 360..420)
            if tx >= SIDE_X - 6 && tx <= SIDE_X + SIDE_W + 10 {
                if ty >= 72 && ty <= 148 {
                    self.swipe.reset();
                    return self.do_hold();
                }
                if ty >= 358 && ty <= 424 {
                    self.swipe.reset();
                    self.level = if self.level >= 15 { 1 } else { self.level + 1 };
                    self.side_dirty = true;
                    return HapticCue::Tap;
                }
            }
        }

        // Playfield gestures (chained low-latency swipes + tap to rotate)
        if !on_soft_pill && ty < BOT_Y0 - 6 {
            match self.swipe.update(input) {
                Gesture::Swipe(Dir::Left) => {
                    if self.fits(self.kind, self.rot, self.px - 1, self.py) {
                        self.px -= 1;
                        self.lock_ms = 0;
                        self.board_dirty = true;
                    }
                }
                Gesture::Swipe(Dir::Right) => {
                    if self.fits(self.kind, self.rot, self.px + 1, self.py) {
                        self.px += 1;
                        self.lock_ms = 0;
                        self.board_dirty = true;
                    }
                }
                Gesture::Swipe(Dir::Down) => {
                    // Rapid soft-drop step on downward drag/swipe (+1 pt per step)
                    if self.fits(self.kind, self.rot, self.px, self.py + 1) {
                        self.py += 1;
                        self.score += 1;
                        if self.score > self.best {
                            self.best = self.score;
                            save.best_blocks = self.best;
                        }
                        self.accum_ms = 0;
                        self.board_dirty = true;
                        self.side_dirty = true;
                    }
                }
                Gesture::Swipe(Dir::Up) => {
                    return self.do_hold();
                }
                Gesture::Tap(tap_x, tap_y) => {
                    if tap_x < SIDE_X - 6 && tap_y >= BY - 16 && tap_y < BOT_Y0 - 6 {
                        if self.try_rotate() {
                            return HapticCue::Tap;
                        }
                    }
                }
                Gesture::None => {}
            }
        }

        // Gravity & Lock Delay
        let base_ms = GRAVITY_MS[(self.level.saturating_sub(1) as usize).min(14)];
        let step_ms = if self.soft_drop { 42 } else { base_ms };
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
                    self.side_dirty = true;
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

    fn draw_sidebar(&self, surf: &mut Surface, skin: &Skin) {
        let sx = SIDE_X;
        let sw = SIDE_W;
        surf.fill(Area::new(sx, BY, sx + sw, BY + ROWS * CELL), skin.bg);

        // HOLD box
        surf.card(Area::new(sx, BY, sx + sw, BY + 64), 12, skin.surface);
        surf.text_centered(sx + sw / 2, BY + 8, 1, skin.muted, b"HOLD");
        if let Some(hk) = self.hold_kind {
            Self::draw_mini_piece(surf, sx + sw / 2 - 4, BY + 40, hk, skin);
        }

        // NEXT box
        let ny = BY + 74;
        surf.card(Area::new(sx, ny, sx + sw, ny + 64), 12, skin.surface);
        surf.text_centered(sx + sw / 2, ny + 8, 1, skin.muted, b"NEXT");
        Self::draw_mini_piece(surf, sx + sw / 2 - 4, ny + 40, self.next_kind, skin);

        // SCORE / LINES / LVL
        let sy = BY + 152;
        surf.text_centered(sx + sw / 2, sy, 1, skin.muted, b"SCORE");
        surf.number_centered(sx + sw / 2, sy + 14, 2, skin.ink, self.score);

        surf.text_centered(sx + sw / 2, sy + 44, 1, skin.muted, b"LINES");
        surf.number_centered(sx + sw / 2, sy + 58, 2, skin.ink, self.lines);

        surf.text_centered(sx + sw / 2, sy + 88, 1, skin.muted, b"LEVEL");
        surf.number_centered(sx + sw / 2, sy + 102, 2, skin.ink, self.level as u32);

        // LVL+ skip pill (100% inside safe vertical band y=368..410)
        let ly = BY + 292;
        surf.card(Area::new(sx + 8, ly, sx + sw - 8, ly + 42), 18, skin.surface);
        surf.text_centered(sx + sw / 2, ly + 14, 2, skin.ink, b"LVL +");

        // Bottom pills (re-paint soft-drop active state cleanly)
        draw_bottom_pills(surf, b"DOWN", self.soft_drop, b"DROP", false, skin);
    }

    fn draw_board(&self, surf: &mut Surface, skin: &Skin) {
        let bw = COLS * CELL;
        let bh = ROWS * CELL;
        surf.fill(Area::new(BX, BY, BX + bw, BY + bh), skin.bg);

        // Subtle grid dots / frame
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
            // Ghost piece (crisp hollow outline)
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
            self.side_dirty = false;
            surf.clear(skin.bg);

            // Corner-safe title
            surf.text_centered(self.w / 2, 28, 2, skin.ink, b"TETRIS");

            // Matrix border
            let bw = COLS * CELL;
            let bh = ROWS * CELL;
            surf.card(Area::new(BX - 3, BY - 3, BX + bw + 3, BY + bh + 3), 8, skin.line);

            self.draw_board(surf, skin);
            self.draw_sidebar(surf, skin);

            if !self.alive {
                draw_overlay(surf, b"OVER", b"TAP TO RETRY", skin);
            }
            return None;
        }

        if self.board_dirty {
            self.board_dirty = false;
            self.draw_board(surf, skin);
        }
        if self.side_dirty {
            self.side_dirty = false;
            self.draw_sidebar(surf, skin);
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
