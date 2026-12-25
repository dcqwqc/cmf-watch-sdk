//! Falling Block Stacker (Tetris-style) — 7-bag randomizer, wall-kick rotation, ghost piece,
//! clean 10x18 matrix, swipe-left/right/down + tap-to-rotate controls.

use crate::math::Rng;
use crate::raster::{Area, Surface};
use crate::skin::Skin;
use crate::{HapticCue, InputFrame, SaveState};

const COLS: i32 = 10;
const ROWS: i32 = 18;

// 7 tetrominoes (4 blocks each as (dx, dy) around pivot)
const PIECES: [[(i8, i8); 4]; 7] = [
    [(-1, 0), (0, 0), (1, 0), (2, 0)],   // I
    [(0, 0), (1, 0), (0, 1), (1, 1)],    // O
    [(-1, 0), (0, 0), (1, 0), (0, -1)],  // T
    [(0, 0), (1, 0), (-1, 1), (0, 1)],   // S
    [(-1, 0), (0, 0), (0, 1), (1, 1)],   // Z
    [(-1, -1), (-1, 0), (0, 0), (1, 0)], // J
    [(1, -1), (-1, 0), (0, 0), (1, 0)],  // L
];

pub struct Blocks {
    w: i32,
    h: i32,
    grid: [[u8; COLS as usize]; ROWS as usize],
    kind: usize,
    rot: u8,
    px: i32,
    py: i32,
    bag: [u8; 7],
    bag_pos: usize,
    accum_ms: u16,
    score: u32,
    best: u32,
    lines: u32,
    alive: bool,
    dirty: bool,
    down_at: (i16, i16),
    drag_ref_x: i16,
    did_gesture: bool,
    rng: Rng,
}

impl Blocks {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            grid: [[0; COLS as usize]; ROWS as usize],
            kind: 0,
            rot: 0,
            px: 4,
            py: 1,
            bag: [0, 1, 2, 3, 4, 5, 6],
            bag_pos: 7,
            accum_ms: 0,
            score: 0,
            best: 0,
            lines: 0,
            alive: true,
            dirty: true,
            down_at: (0, 0),
            drag_ref_x: 0,
            did_gesture: false,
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
        self.accum_ms = 0;
        self.alive = true;
        self.bag_pos = 7;
        self.spawn_piece();
        self.dirty = true;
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

    fn spawn_piece(&mut self) {
        if self.bag_pos >= 7 {
            self.bag = [0, 1, 2, 3, 4, 5, 6];
            for i in (1..7).rev() {
                let j = (self.rng.next_u32() as usize) % (i + 1);
                self.bag.swap(i, j);
            }
            self.bag_pos = 0;
        }
        self.kind = self.bag[self.bag_pos] as usize;
        self.bag_pos += 1;
        self.rot = 0;
        self.px = 4;
        self.py = 1;
        if !self.fits(self.kind, self.rot, self.px, self.py) {
            self.alive = false;
        }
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
            self.score += match cleared {
                1 => 100,
                2 => 300,
                3 => 500,
                _ => 800,
            };
            if self.score > self.best {
                self.best = self.score;
                save.best_blocks = self.best;
            }
        }
        self.spawn_piece();
        self.dirty = true;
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

        if input.touch_just_pressed {
            self.down_at = (input.touch_x, input.touch_y);
            self.drag_ref_x = input.touch_x;
            self.did_gesture = false;
        }

        if input.touch_down {
            let dx = input.touch_x as i32 - self.drag_ref_x as i32;
            if dx.abs() >= 28 {
                let step_x = if dx > 0 { 1 } else { -1 };
                if self.fits(self.kind, self.rot, self.px + step_x, self.py) {
                    self.px += step_x;
                    self.dirty = true;
                }
                self.drag_ref_x = input.touch_x;
                self.did_gesture = true;
            }
            let dy = input.touch_y as i32 - self.down_at.1 as i32;
            if dy >= 58 && !self.did_gesture {
                // Hard drop on crisp downward flick
                while self.fits(self.kind, self.rot, self.px, self.py + 1) {
                    self.py += 1;
                }
                self.did_gesture = true;
                return self.lock_piece(save);
            }
        }

        if input.touch_just_released && !self.did_gesture {
            // Simple tap rotates with 1-cell wall kick
            let nrot = (self.rot + 1) & 3;
            for kick in [0, -1, 1, -2, 2] {
                if self.fits(self.kind, nrot, self.px + kick, self.py) {
                    self.rot = nrot;
                    self.px += kick;
                    self.dirty = true;
                    return HapticCue::Tap;
                }
            }
        }

        self.accum_ms = self.accum_ms.saturating_add(input.dt_ms);
        let speed = (460u16).saturating_sub((self.lines.min(20) * 16) as u16).max(120);
        if self.accum_ms >= speed {
            self.accum_ms = 0;
            if self.fits(self.kind, self.rot, self.px, self.py + 1) {
                self.py += 1;
                self.dirty = true;
            } else {
                return self.lock_piece(save);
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

        // Minimal top score
        surf.number_centered(self.w / 2, 20, 2, skin.ink, self.score);
        surf.text(28, 22, 1, skin.muted, b"BEST");
        surf.number_centered(46, 36, 1, skin.muted, self.best);
        surf.text(self.w - 70, 22, 1, skin.muted, b"LINES");
        surf.number_centered(self.w - 48, 36, 1, skin.muted, self.lines);

        // 10x18 matrix: cell = 23 px -> 230x414 centered at x=90, y=64
        let cell = 23;
        let bx = (self.w - COLS * cell) / 2;
        let by = 64;
        let bw = COLS * cell;
        let bh = ROWS * cell;
        surf.card(Area::new(bx - 4, by - 4, bx + bw + 4, by + bh + 4), 10, skin.surface);
        surf.fill(Area::new(bx, by, bx + bw, by + bh), skin.bg);

        // Settled blocks
        for r in 0..ROWS as usize {
            for c in 0..COLS as usize {
                let v = self.grid[r][c];
                if v != 0 {
                    let x0 = bx + (c as i32) * cell + 2;
                    let y0 = by + (r as i32) * cell + 2;
                    let col = skin.ramp_bg[(v as usize + 2).min(10)];
                    surf.card(Area::new(x0, y0, x0 + cell - 4, y0 + cell - 4), 4, col);
                }
            }
        }

        // Ghost piece
        if self.alive {
            let mut gy = self.py;
            while self.fits(self.kind, self.rot, self.px, gy + 1) {
                gy += 1;
            }
            for (dx, dy) in Self::rotated(self.kind, self.rot) {
                let x = self.px + dx;
                let y = gy + dy;
                if y >= 0 && y < ROWS && x >= 0 && x < COLS {
                    let x0 = bx + x * cell + 4;
                    let y0 = by + y * cell + 4;
                    surf.card(Area::new(x0, y0, x0 + cell - 8, y0 + cell - 8), 3, skin.surface_alt);
                }
            }
            // Active piece
            for (dx, dy) in Self::rotated(self.kind, self.rot) {
                let x = self.px + dx;
                let y = self.py + dy;
                if y >= 0 && y < ROWS && x >= 0 && x < COLS {
                    let x0 = bx + x * cell + 2;
                    let y0 = by + y * cell + 2;
                    surf.card(Area::new(x0, y0, x0 + cell - 4, y0 + cell - 4), 4, skin.ink);
                }
            }
        } else {
            surf.card(Area::new(105, 220, 305, 300), 16, skin.surface);
            surf.text_centered(self.w / 2, 240, 3, skin.ink, b"OVER");
            surf.text_centered(self.w / 2, 274, 1, skin.muted, b"TAP TO RETRY");
        }

        surf.dirty.take(self.w, self.h)
    }
}
