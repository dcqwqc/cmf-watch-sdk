//! Snake — clean rounded grid, swipe or tap-quadrant steering, persistent best score.

use crate::math::Rng;
use crate::raster::{Area, Surface};
use crate::skin::Skin;
use crate::{HapticCue, InputFrame, SaveState};

const COLS: i32 = 16;
const ROWS: i32 = 18;
const MAX_LEN: usize = (COLS * ROWS) as usize;

pub struct Snake {
    w: i32,
    h: i32,
    body: [(i8, i8); MAX_LEN],
    len: usize,
    dir: (i8, i8),
    next_dir: (i8, i8),
    food: (i8, i8),
    accum_ms: u16,
    score: u32,
    best: u32,
    alive: bool,
    dirty: bool,
    down_at: (i16, i16),
    swiped: bool,
    rng: Rng,
}

impl Snake {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            body: [(0, 0); MAX_LEN],
            len: 4,
            dir: (1, 0),
            next_dir: (1, 0),
            food: (10, 9),
            accum_ms: 0,
            score: 0,
            best: 0,
            alive: true,
            dirty: true,
            down_at: (0, 0),
            swiped: false,
            rng: Rng::new(0x5A4E_1234),
        }
    }

    pub fn init(&mut self, w: i32, h: i32, save: &SaveState) {
        self.w = w;
        self.h = h;
        self.best = save.best_snake;
        self.reset();
    }

    pub fn reset(&mut self) {
        self.len = 4;
        for i in 0..4 {
            self.body[i] = (8 - i as i8, 9);
        }
        self.dir = (1, 0);
        self.next_dir = (1, 0);
        self.score = 0;
        self.accum_ms = 0;
        self.alive = true;
        self.spawn_food();
        self.dirty = true;
    }

    fn spawn_food(&mut self) {
        for _ in 0..64 {
            let fx = self.rng.range(0, COLS) as i8;
            let fy = self.rng.range(0, ROWS) as i8;
            if !self.body[..self.len].contains(&(fx, fy)) {
                self.food = (fx, fy);
                return;
            }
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
            self.swiped = false;
        }
        if input.touch_down && !self.swiped {
            let dx = input.touch_x as i32 - self.down_at.0 as i32;
            let dy = input.touch_y as i32 - self.down_at.1 as i32;
            if dx.abs().max(dy.abs()) >= 26 {
                self.swiped = true;
                let cand = if dx.abs() > dy.abs() {
                    if dx < 0 { (-1, 0) } else { (1, 0) }
                } else if dy < 0 {
                    (0, -1)
                } else {
                    (0, 1)
                };
                if cand.0 != -self.dir.0 || cand.1 != -self.dir.1 {
                    self.next_dir = cand;
                }
            }
        }

        self.accum_ms = self.accum_ms.saturating_add(input.dt_ms);
        let interval = (155u16).saturating_sub((self.score.min(25) * 3) as u16).max(80);
        if self.accum_ms < interval {
            return HapticCue::None;
        }
        self.accum_ms = 0;
        self.dir = self.next_dir;

        let head = self.body[0];
        let nx = head.0 + self.dir.0;
        let ny = head.1 + self.dir.1;
        if nx < 0 || ny < 0 || nx >= COLS as i8 || ny >= ROWS as i8 {
            self.alive = false;
            self.dirty = true;
            return HapticCue::Fail;
        }
        let ate = (nx, ny) == self.food;
        let check_len = if ate { self.len } else { self.len.saturating_sub(1) };
        if self.body[..check_len].contains(&(nx, ny)) {
            self.alive = false;
            self.dirty = true;
            return HapticCue::Fail;
        }

        if ate && self.len < MAX_LEN {
            self.len += 1;
        }
        for i in (1..self.len).rev() {
            self.body[i] = self.body[i - 1];
        }
        self.body[0] = (nx, ny);
        self.dirty = true;

        if ate {
            self.score += 1;
            if self.score > self.best {
                self.best = self.score;
                save.best_snake = self.best;
            }
            self.spawn_food();
            return HapticCue::Score;
        }
        HapticCue::None
    }

    pub fn render(&mut self, surf: &mut Surface, skin: &Skin) -> Option<Area> {
        if !self.dirty {
            return None;
        }
        self.dirty = false;
        surf.clear(skin.bg);

        // Clean top score
        surf.number_centered(self.w / 2, 22, 3, skin.ink, self.score);
        surf.text(28, 22, 1, skin.muted, b"BEST");
        surf.number_centered(46, 36, 2, skin.muted, self.best);

        // 16x18 board: cell = 22 px -> 352x396 centered at (29, 72)
        let cell = 22;
        let bx = (self.w - COLS * cell) / 2;
        let by = 72;
        let bw = COLS * cell;
        let bh = ROWS * cell;
        surf.card(Area::new(bx - 4, by - 4, bx + bw + 4, by + bh + 4), 12, skin.surface);
        surf.fill(Area::new(bx, by, bx + bw, by + bh), skin.bg);

        // Food dot (anti-aliased disc)
        let fx = bx + self.food.0 as i32 * cell + cell / 2;
        let fy = by + self.food.1 as i32 * cell + cell / 2;
        surf.disc_aa((fx, fy), 7, skin.accent);

        // Snake body
        for i in 0..self.len {
            let (gx, gy) = self.body[i];
            let x0 = bx + gx as i32 * cell + 2;
            let y0 = by + gy as i32 * cell + 2;
            let col = if i == 0 { skin.ink } else { skin.muted };
            surf.card(Area::new(x0, y0, x0 + cell - 4, y0 + cell - 4), 5, col);
        }

        if !self.alive {
            surf.card(Area::new(105, 220, 305, 300), 16, skin.surface);
            surf.text_centered(self.w / 2, 240, 3, skin.ink, b"OVER");
            surf.text_centered(self.w / 2, 274, 1, skin.muted, b"TAP TO RETRY");
        }

        surf.dirty.take(self.w, self.h)
    }
}
