//! Slither (Arena Worm) — incremental zero-clear rendering, smooth Q12 polar steering toward your finger,
//! food orbs, and 3 AI rival worms that burst into food when cut off.

use crate::math::{angle_diff, atan2_u16, cos_q12, sin_q12, Rng, Q12};
use crate::raster::{Area, Surface};
use crate::safe::{draw_overlay, draw_top_bar, hit_top_right_pill, BODY_BOTTOM, BODY_TOP};
use crate::skin::{Skin, SKIN_MONOCHROME};
use crate::{HapticCue, InputFrame, SaveState, SurfaceApp};

const MAX_SEG: usize = 36;
const FOOD_N: usize = 16;
const BOT_N: usize = 3;

#[derive(Copy, Clone)]
struct Worm {
    alive: bool,
    ang: u16,
    hx: i32, // Q8 px
    hy: i32,
    seg: [(i16, i16); MAX_SEG],
    len: usize,
    old_tail: (i16, i16),
}

impl Worm {
    const fn empty() -> Self {
        Self {
            alive: false,
            ang: 0,
            hx: 0,
            hy: 0,
            seg: [(0, 0); MAX_SEG],
            len: 0,
            old_tail: (0, 0),
        }
    }
}

pub struct Slither {
    w: i32,
    h: i32,
    player: Worm,
    bots: [Worm; BOT_N],
    food: [(i16, i16, bool); FOOD_N],
    score: u32,
    best: u32,
    level: u8,
    tick: u32,
    full_redraw: bool,
    hud_dirty: bool,
    rng: Rng,
}

impl Slither {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            player: Worm::empty(),
            bots: [Worm::empty(); BOT_N],
            food: [(0, 0, false); FOOD_N],
            score: 0,
            best: 0,
            level: 1,
            tick: 0,
            full_redraw: true,
            hud_dirty: false,
            rng: Rng::new(0x5117_4E20),
        }
    }

    pub fn init(&mut self, w: i32, h: i32, save: &SaveState) {
        self.w = w;
        self.h = h;
        self.best = save.best_slither;
        self.reset();
    }

    fn spawn_worm(&mut self, x: i32, y: i32, len: usize) -> Worm {
        let mut w = Worm::empty();
        w.alive = true;
        w.ang = (self.rng.next_u32() & 0xFFFF) as u16;
        w.hx = x << 8;
        w.hy = y << 8;
        w.len = len.min(MAX_SEG);
        for i in 0..w.len {
            w.seg[i] = (x as i16, y as i16);
        }
        w.old_tail = (x as i16, y as i16);
        w
    }

    fn spawn_food_at(&mut self, idx: usize, x: i16, y: i16) {
        self.food[idx] = (x, y, true);
    }

    fn random_food(&mut self, idx: usize) {
        let x = self.rng.range(42, self.w - 42) as i16;
        let y = self.rng.range(BODY_TOP + 16, BODY_BOTTOM - 16) as i16;
        self.spawn_food_at(idx, x, y);
    }

    pub fn reset(&mut self) {
        self.player = self.spawn_worm(self.w / 2, (BODY_TOP + BODY_BOTTOM) / 2, 10);
        for i in 0..BOT_N {
            let bx = self.rng.range(64, self.w - 64);
            let by = self.rng.range(BODY_TOP + 24, BODY_BOTTOM - 24);
            self.bots[i] = self.spawn_worm(bx, by, 8);
        }
        for i in 0..FOOD_N {
            self.random_food(i);
        }
        self.score = 10;
        self.tick = 0;
        self.full_redraw = true;
        self.hud_dirty = false;
    }

    fn advance_worm(w: &mut Worm, speed_q8: i32, min_x: i32, max_x: i32, min_y: i32, max_y: i32) {
        w.old_tail = w.seg[w.len.saturating_sub(1)];
        w.hx += (cos_q12(w.ang) * speed_q8) / Q12;
        w.hy += (sin_q12(w.ang) * speed_q8) / Q12;
        let mut x = w.hx >> 8;
        let mut y = w.hy >> 8;
        if x < min_x || x > max_x {
            x = x.clamp(min_x, max_x);
            w.hx = x << 8;
            w.ang = 32768u16.wrapping_sub(w.ang);
        }
        if y < min_y || y > max_y {
            y = y.clamp(min_y, max_y);
            w.hy = y << 8;
            w.ang = 0u16.wrapping_sub(w.ang);
        }
        for i in (1..w.len).rev() {
            w.seg[i] = w.seg[i - 1];
        }
        w.seg[0] = (x as i16, y as i16);
    }

    pub fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue {
        // Corner-safe top-right L1+ speed skip
        if input.touch_just_pressed && hit_top_right_pill(input.touch_x as i32, input.touch_y as i32) {
            self.level = if self.level >= 9 { 1 } else { self.level + 1 };
            self.hud_dirty = true;
            return HapticCue::Tap;
        }

        if !self.player.alive {
            if input.touch_just_pressed {
                self.reset();
                return HapticCue::Tap;
            }
            return HapticCue::None;
        }

        self.tick = self.tick.wrapping_add(1);
        let px = self.player.hx >> 8;
        let py = self.player.hy >> 8;

        if input.touch_down && (input.touch_y as i32) > 64 {
            let dx = input.touch_x as i32 - px;
            let dy = input.touch_y as i32 - py;
            if dx * dx + dy * dy > 16 * 16 {
                let target = atan2_u16(dy, dx);
                let diff = angle_diff(target, self.player.ang).clamp(-2600, 2600);
                self.player.ang = self.player.ang.wrapping_add(diff as u16);
            }
        }

        let (min_x, max_x, min_y, max_y) = (30, self.w - 30, BODY_TOP + 10, BODY_BOTTOM - 10);
        let spd_add = (self.level.saturating_sub(1) as i32) * 55;
        Self::advance_worm(&mut self.player, 740 + spd_add, min_x, max_x, min_y, max_y);

        for i in 0..BOT_N {
            if !self.bots[i].alive {
                if self.tick % 90 == (i as u32) * 30 {
                    let bx = self.rng.range(54, self.w - 54);
                    let by = self.rng.range(BODY_TOP + 22, BODY_BOTTOM - 22);
                    self.bots[i] = self.spawn_worm(bx, by, 8);
                }
                continue;
            }
            let bx = self.bots[i].hx >> 8;
            let by = self.bots[i].hy >> 8;
            let mut best_d = i32::MAX;
            let mut tgt = self.bots[i].ang;
            for &(fx, fy, active) in &self.food {
                if !active { continue; }
                let d = (fx as i32 - bx).abs() + (fy as i32 - by).abs();
                if d < best_d {
                    best_d = d;
                    tgt = atan2_u16(fy as i32 - by, fx as i32 - bx);
                }
            }
            let diff = angle_diff(tgt, self.bots[i].ang).clamp(-1800, 1800);
            self.bots[i].ang = self.bots[i].ang.wrapping_add(diff as u16);
            Self::advance_worm(&mut self.bots[i], 600 + spd_add, min_x, max_x, min_y, max_y);
        }

        let mut cue = HapticCue::None;
        let head = self.player.seg[0];

        for idx in 0..FOOD_N {
            let (fx, fy, active) = self.food[idx];
            if !active { continue; }
            let dx = head.0 as i32 - fx as i32;
            let dy = head.1 as i32 - fy as i32;
            if dx * dx + dy * dy <= 16 * 16 {
                self.random_food(idx);
                if self.player.len < MAX_SEG {
                    let tail = self.player.seg[self.player.len - 1];
                    self.player.seg[self.player.len] = tail;
                    self.player.len += 1;
                }
                self.score += 1;
                self.hud_dirty = true;
                if self.score > self.best {
                    self.best = self.score;
                    save.best_slither = self.best;
                }
                cue = HapticCue::Score;
            } else {
                for b in &mut self.bots {
                    if !b.alive { continue; }
                    let bdx = b.seg[0].0 as i32 - fx as i32;
                    let bdy = b.seg[0].1 as i32 - fy as i32;
                    if bdx * bdx + bdy * bdy <= 15 * 15 {
                        self.food[idx].2 = false;
                        if b.len < MAX_SEG {
                            let tail = b.seg[b.len - 1];
                            b.seg[b.len] = tail;
                            b.len += 1;
                        }
                        break;
                    }
                }
                if !self.food[idx].2 {
                    self.random_food(idx);
                }
            }
        }

        for bi in 0..BOT_N {
            if !self.bots[bi].alive { continue; }
            let bhead = self.bots[bi].seg[0];
            let mut bot_died = false;
            for &(sx, sy) in &self.player.seg[1..self.player.len] {
                let dx = bhead.0 as i32 - sx as i32;
                let dy = bhead.1 as i32 - sy as i32;
                if dx * dx + dy * dy <= 13 * 13 {
                    bot_died = true;
                    break;
                }
            }
            if bot_died {
                self.bots[bi].alive = false;
                for k in 0..4 {
                    let s = self.bots[bi].seg[(k * 2).min(self.bots[bi].len - 1)];
                    self.spawn_food_at((bi * 4 + k) % FOOD_N, s.0, s.1);
                }
                self.score += 5;
                self.full_redraw = true;
                if self.score > self.best {
                    self.best = self.score;
                    save.best_slither = self.best;
                }
                cue = HapticCue::Score;
                continue;
            }
            for &(sx, sy) in &self.bots[bi].seg[..self.bots[bi].len] {
                let dx = head.0 as i32 - sx as i32;
                let dy = head.1 as i32 - sy as i32;
                if dx * dx + dy * dy <= 12 * 12 {
                    self.player.alive = false;
                    self.full_redraw = true;
                    return HapticCue::Fail;
                }
            }
        }

        cue
    }

    fn draw_hud(&self, surf: &mut Surface, skin: &Skin) {
        let pill = [b'L', b'0' + self.level.min(9), b'+'];
        draw_top_bar(surf, b"BEST", self.best, Some(self.score), &pill, skin);
    }

    pub fn render(&mut self, surf: &mut Surface, skin: &Skin) -> Option<Area> {
        if self.full_redraw {
            self.full_redraw = false;
            self.hud_dirty = false;
            surf.clear(skin.bg);
            self.draw_hud(surf, skin);

            // Corner-safe arena border (x=20..390, y=BODY_TOP..BODY_BOTTOM)
            surf.fill(Area::new(20, BODY_TOP, self.w - 20, BODY_TOP + 2), skin.line);
            surf.fill(Area::new(20, BODY_BOTTOM, self.w - 20, BODY_BOTTOM + 2), skin.line);
            surf.fill(Area::new(20, BODY_TOP, 22, BODY_BOTTOM + 2), skin.line);
            surf.fill(Area::new(self.w - 22, BODY_TOP, self.w - 20, BODY_BOTTOM + 2), skin.line);

            for &(fx, fy, active) in &self.food {
                if active {
                    surf.disc_aa((fx as i32, fy as i32), 4, skin.muted);
                }
            }
            for b in &self.bots {
                if !b.alive { continue; }
                for i in (0..b.len).rev() {
                    let r = if i == 0 { 7 } else { 5 };
                    let col = if i == 0 { skin.line } else { skin.surface_alt };
                    surf.disc_aa((b.seg[i].0 as i32, b.seg[i].1 as i32), r, col);
                }
            }
            for i in (0..self.player.len).rev() {
                let r = if i == 0 { 8 } else { 6 };
                let col = if i == 0 { skin.ink } else { skin.muted };
                surf.disc_aa((self.player.seg[i].0 as i32, self.player.seg[i].1 as i32), r, col);
            }
            if !self.player.alive {
                draw_overlay(surf, b"OVER", b"TAP TO RETRY", skin);
            }
            return None;
        }

        if !self.player.alive {
            return None;
        }

        if self.hud_dirty {
            self.hud_dirty = false;
            self.draw_hud(surf, skin);
        }

        surf.fill(Area::at((self.player.old_tail.0 as i32, self.player.old_tail.1 as i32), 9), skin.bg);
        for b in &self.bots {
            if b.alive {
                surf.fill(Area::at((b.old_tail.0 as i32, b.old_tail.1 as i32), 8), skin.bg);
            }
        }

        for &(fx, fy, active) in &self.food {
            if active {
                surf.disc_aa((fx as i32, fy as i32), 4, skin.muted);
            }
        }

        for b in &self.bots {
            if !b.alive { continue; }
            if b.len > 1 {
                surf.disc_aa((b.seg[1].0 as i32, b.seg[1].1 as i32), 5, skin.surface_alt);
            }
            surf.disc_aa((b.seg[0].0 as i32, b.seg[0].1 as i32), 7, skin.line);
        }
        if self.player.len > 1 {
            surf.disc_aa((self.player.seg[1].0 as i32, self.player.seg[1].1 as i32), 6, skin.muted);
        }
        surf.disc_aa((self.player.seg[0].0 as i32, self.player.seg[0].1 as i32), 8, skin.ink);

        None
    }
}

impl SurfaceApp for Slither {
    fn init(&mut self, w: i32, h: i32, save: &SaveState) {
        Slither::init(self, w, h, save);
    }

    fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue {
        Slither::step(self, input, save)
    }

    fn render(&mut self, surf: &mut Surface) {
        let _ = Slither::render(self, surf, &SKIN_MONOCHROME);
    }
}
