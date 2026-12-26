//! Hyper-fast Incremental Monochrome Snake — zero full-screen clears, 2-deep turn queue,
//! chained low-latency swiping (no finger lift needed), corner-safe layout, and Level Skip (L1..L9).

use crate::input::{Dir, Gesture, SwipeTracker};
use crate::math::Rng;
use crate::raster::{Area, Surface};
use crate::safe::{draw_overlay, draw_top_bar, hit_top_right_pill};
use crate::skin::{Skin, SKIN_MONOCHROME};
use crate::{HapticCue, InputFrame, SaveState, SurfaceApp};

const COLS: i32 = 16;
const ROWS: i32 = 18;
const CELL: i32 = 22; // 352x396 BIG playfield at x=29..381, y=62..458 (100% corner-safe!)
const MAX_LEN: usize = (COLS * ROWS) as usize;

// Fair asymptotic step interval (ms) per level 1..=9: brisk at L9, always reactable on touch!
const SPEED_MS: [u16; 9] = [175, 155, 138, 122, 108, 96, 88, 80, 74];

pub struct Snake {
    w: i32,
    h: i32,
    bx: i32,
    by: i32,
    body: [(i8, i8); MAX_LEN],
    len: usize,
    dir: (i8, i8),
    queue: [(i8, i8); 2],
    qlen: usize,
    food: (i8, i8),
    old_tail: Option<(i8, i8)>,
    old_head: (i8, i8),
    accum_ms: u16,
    level: u8,
    score: u32,
    best: u32,
    alive: bool,
    full_dirty: bool,
    step_dirty: bool,
    hud_dirty: bool,
    swipe: SwipeTracker,
    rng: Rng,
}

impl Snake {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            bx: 29,
            by: 62,
            body: [(0, 0); MAX_LEN],
            len: 4,
            dir: (1, 0),
            queue: [(0, 0); 2],
            qlen: 0,
            food: (11, 9),
            old_tail: None,
            old_head: (8, 9),
            accum_ms: 0,
            level: 1,
            score: 0,
            best: 0,
            alive: true,
            full_dirty: true,
            step_dirty: false,
            hud_dirty: false,
            swipe: SwipeTracker::new(16, true),
            rng: Rng::new(0x5A4E_1234),
        }
    }

    pub fn init(&mut self, w: i32, h: i32, save: &SaveState) {
        self.w = w;
        self.h = h;
        self.bx = (w - COLS * CELL) / 2;
        self.by = 62;
        self.best = save.best_snake;
        self.reset();
    }

    pub fn reset(&mut self) {
        self.len = 4;
        for i in 0..4 {
            self.body[i] = (8 - i as i8, 8);
        }
        self.dir = (1, 0);
        self.qlen = 0;
        self.old_tail = None;
        self.old_head = self.body[0];
        self.score = 0;
        self.accum_ms = 0;
        self.alive = true;
        self.swipe.reset();
        self.spawn_food();
        self.full_dirty = true;
        self.step_dirty = false;
        self.hud_dirty = false;
    }

    fn spawn_food(&mut self) {
        for _ in 0..96 {
            let fx = self.rng.range(0, COLS) as i8;
            let fy = self.rng.range(0, ROWS) as i8;
            if !self.body[..self.len].contains(&(fx, fy)) {
                self.food = (fx, fy);
                return;
            }
        }
        for r in 0..ROWS as i8 {
            for c in 0..COLS as i8 {
                if !self.body[..self.len].contains(&(c, r)) {
                    self.food = (c, r);
                    return;
                }
            }
        }
    }

    fn push_dir(&mut self, cand: (i8, i8)) {
        let last = if self.qlen > 0 { self.queue[self.qlen - 1] } else { self.dir };
        if cand == last || (cand.0 == -last.0 && cand.1 == -last.1) {
            return;
        }
        if self.qlen < 2 {
            self.queue[self.qlen] = cand;
            self.qlen += 1;
        } else {
            self.queue[1] = cand;
        }
    }

    pub fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue {
        // Corner-safe top-right LVL+ pill works anytime (even while playing!)
        if input.touch_just_pressed && hit_top_right_pill(input.touch_x as i32, input.touch_y as i32) {
            self.level = if self.level >= 9 { 1 } else { self.level + 1 };
            self.hud_dirty = true;
            self.swipe.reset();
            return HapticCue::Tap;
        }

        if !self.alive {
            if input.touch_just_pressed {
                self.reset();
                return HapticCue::Tap;
            }
            return HapticCue::None;
        }

        match self.swipe.update(input) {
            Gesture::Swipe(d) => {
                let cand = match d {
                    Dir::Left => (-1, 0),
                    Dir::Right => (1, 0),
                    Dir::Up => (0, -1),
                    Dir::Down => (0, 1),
                };
                self.push_dir(cand);
            }
            Gesture::Tap(tx, ty) if ty >= 62 => {
                // Tap-quadrant fallback relative to center (great for quick 1-thumb turns)
                let dx = tx - self.w / 2;
                let dy = ty - (self.by + (ROWS * CELL) / 2);
                let cand = if dx.abs() >= dy.abs() {
                    if dx < 0 { (-1, 0) } else { (1, 0) }
                } else if dy < 0 {
                    (0, -1)
                } else {
                    (0, 1)
                };
                self.push_dir(cand);
            }
            _ => {}
        }

        self.accum_ms = self.accum_ms.saturating_add(input.dt_ms);
        let lvl_idx = (self.level.saturating_sub(1) as usize).min(8);
        let auto_boost = (self.score.min(16) * 2) as u16;
        let interval = SPEED_MS[lvl_idx].saturating_sub(auto_boost).max(74);
        if self.accum_ms < interval {
            return HapticCue::None;
        }
        self.accum_ms -= interval;

        if self.qlen > 0 {
            self.dir = self.queue[0];
            self.queue[0] = self.queue[1];
            self.qlen -= 1;
        }

        let head = self.body[0];
        self.old_head = head;
        let nx = head.0 + self.dir.0;
        let ny = head.1 + self.dir.1;
        if nx < 0 || ny < 0 || nx >= COLS as i8 || ny >= ROWS as i8 {
            self.alive = false;
            self.full_dirty = true;
            return HapticCue::Fail;
        }
        let ate = (nx, ny) == self.food;
        let check_len = if ate { self.len } else { self.len.saturating_sub(1) };
        if self.body[..check_len].contains(&(nx, ny)) {
            self.alive = false;
            self.full_dirty = true;
            return HapticCue::Fail;
        }

        self.old_tail = if ate {
            None
        } else {
            Some(self.body[self.len - 1])
        };

        if ate && self.len < MAX_LEN {
            self.len += 1;
        }
        for i in (1..self.len).rev() {
            self.body[i] = self.body[i - 1];
        }
        self.body[0] = (nx, ny);
        self.step_dirty = true;

        if ate {
            self.score += 1;
            self.hud_dirty = true;
            if self.score > self.best {
                self.best = self.score;
                save.best_snake = self.best;
            }
            self.spawn_food();
            return HapticCue::Score;
        }
        HapticCue::None
    }

    #[inline]
    fn cell_rect(&self, g: (i8, i8)) -> Area {
        let x0 = self.bx + g.0 as i32 * CELL;
        let y0 = self.by + g.1 as i32 * CELL;
        Area::new(x0, y0, x0 + CELL, y0 + CELL)
    }

    fn draw_segment(&self, surf: &mut Surface, g: (i8, i8), col: u16) {
        let x0 = self.bx + g.0 as i32 * CELL + 2;
        let y0 = self.by + g.1 as i32 * CELL + 2;
        surf.card(Area::new(x0, y0, x0 + CELL - 4, y0 + CELL - 4), 4, col);
    }

    fn draw_food(&self, surf: &mut Surface, skin: &Skin) {
        let fx = self.bx + self.food.0 as i32 * CELL + CELL / 2;
        let fy = self.by + self.food.1 as i32 * CELL + CELL / 2;
        surf.disc_aa((fx, fy), 6, skin.accent);
    }

    fn draw_hud(&self, surf: &mut Surface, skin: &Skin) {
        let pill = [b'L', b'0' + self.level.min(9), b'+'];
        draw_top_bar(surf, b"BEST", self.best, Some(self.score), &pill, skin);
    }

    pub fn render(&mut self, surf: &mut Surface, skin: &Skin) -> Option<Area> {
        if self.full_dirty {
            self.full_dirty = false;
            self.step_dirty = false;
            self.hud_dirty = false;
            surf.clear(skin.bg);
            self.draw_hud(surf, skin);

            let bw = COLS * CELL;
            let bh = ROWS * CELL;
            surf.card(Area::new(self.bx - 3, self.by - 3, self.bx + bw + 3, self.by + bh + 3), 10, skin.line);
            surf.fill(Area::new(self.bx, self.by, self.bx + bw, self.by + bh), skin.bg);

            self.draw_food(surf, skin);
            for i in 0..self.len {
                let col = if i == 0 { skin.ink } else { skin.muted };
                self.draw_segment(surf, self.body[i], col);
            }
            if !self.alive {
                draw_overlay(surf, b"OVER", b"TAP TO RETRY", skin);
            }
            return None;
        }

        if self.hud_dirty {
            self.hud_dirty = false;
            self.draw_hud(surf, skin);
        }

        if self.step_dirty {
            self.step_dirty = false;
            // Erase ONLY old tail cell (21x21 = 441 px!)
            if let Some(tail) = self.old_tail.take() {
                surf.fill(self.cell_rect(tail), skin.bg);
            }
            // Recolor old head -> body colour, paint new head & food
            self.draw_segment(surf, self.old_head, skin.muted);
            self.draw_segment(surf, self.body[0], skin.ink);
            self.draw_food(surf, skin);
        }

        None
    }
}

impl SurfaceApp for Snake {
    fn init(&mut self, w: i32, h: i32, save: &SaveState) {
        Snake::init(self, w, h, save);
    }

    fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue {
        Snake::step(self, input, save)
    }

    fn render(&mut self, surf: &mut Surface) {
        let _ = Snake::render(self, surf, &SKIN_MONOCHROME);
    }
}
