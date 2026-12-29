//! Ultra-optimized Pure Black & White Watch Bash (4-goal arena Pong) for WP1 & Openform.
//!
//! - Incremental partial dirty-rect rendering: zero full-screen clears during play!
//! - Repaints ONLY the moved paddle strips, the ball box, and the minimal top HUD on score change.
//! - Pure monochrome OLED: white player paddle, neutral grey AI paddles, sealed white walls on KO.

use crate::math::Rng;
use crate::raster::{Area, Surface, BLACK, DIM_LINE, GREY, SILVER, SLATE_MID, WHITE};
use crate::safe::{draw_top_bar, hit_top_right_pill};
use crate::skin::SKIN_MONOCHROME;
use crate::{HapticCue, InputFrame, SaveState, SurfaceApp};

const PAD_HALF: i32 = 38;
const BALL_R: i32 = 8;

pub struct WatchBash {
    w: i32,
    h: i32,
    box_x: i32,
    box_y: i32,
    box_s: i32,
    pos: [i32; 4],
    prev_pos: [i32; 4],
    lives: [u8; 4],
    bx: i32,
    by: i32,
    prev_ball: (i32, i32),
    vx: i32,
    vy: i32,
    wins: u32,
    level: u8,
    over: bool,
    won: bool,
    cooldown: u8,
    full_redraw: bool,
    hud_dirty: bool,
    rng: Rng,
}

impl WatchBash {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            box_x: 43,
            box_y: 88,
            box_s: 324,
            pos: [162; 4],
            prev_pos: [162; 4],
            lives: [3; 4],
            bx: 162 << 8,
            by: 162 << 8,
            prev_ball: (205, 250),
            vx: 760,
            vy: 640,
            wins: 0,
            level: 1,
            over: false,
            won: false,
            cooldown: 0,
            full_redraw: true,
            hud_dirty: false,
            rng: Rng::new(0xBA54_4444),
        }
    }

    fn reset_ball(&mut self) {
        let half = self.box_s / 2;
        self.bx = half << 8;
        self.by = half << 8;
        let sx = if self.rng.next_u32() & 1 == 0 { 1 } else { -1 };
        let sy = if self.rng.next_u32() & 1 == 0 { 1 } else { -1 };
        self.vx = sx * self.rng.range(640, 900);
        self.vy = sy * self.rng.range(640, 900);
    }

    fn reset_match(&mut self) {
        self.pos = [self.box_s / 2; 4];
        self.prev_pos = self.pos;
        self.lives = [3; 4];
        self.over = false;
        self.won = false;
        self.cooldown = 0;
        self.full_redraw = true;
        self.hud_dirty = false;
        self.reset_ball();
        self.prev_ball = (self.box_x + (self.bx >> 8), self.box_y + (self.by >> 8));
    }

    fn draw_walls(&self, surf: &mut Surface) {
        let (x0, y0, s) = (self.box_x, self.box_y, self.box_s);
        let col = |alive: bool| if alive { DIM_LINE } else { WHITE };
        let th = |alive: bool| if alive { 1 } else { 3 };
        surf.fill(Area::new(x0, y0 + s, x0 + s, y0 + s + th(self.lives[0] > 0)), col(self.lives[0] > 0));
        surf.fill(Area::new(x0, y0 - th(self.lives[1] > 0), x0 + s, y0), col(self.lives[1] > 0));
        surf.fill(Area::new(x0 - th(self.lives[2] > 0), y0, x0, y0 + s), col(self.lives[2] > 0));
        surf.fill(Area::new(x0 + s, y0, x0 + s + th(self.lives[3] > 0), y0 + s), col(self.lives[3] > 0));
    }

    fn draw_hud(&self, surf: &mut Surface) {
        let pill = [b'L', b'0' + self.level.min(9), b'+'];
        draw_top_bar(surf, b"HP", self.lives[0] as u32, Some(self.wins), &pill, &SKIN_MONOCHROME);
    }

    fn paddle_rect(&self, idx: usize, p: i32) -> Area {
        let (x0, y0, s) = (self.box_x, self.box_y, self.box_s);
        match idx {
            0 => Area::new(x0 + p - PAD_HALF, y0 + s - 12, x0 + p + PAD_HALF, y0 + s - 3),
            1 => Area::new(x0 + p - PAD_HALF, y0 + 3, x0 + p + PAD_HALF, y0 + 12),
            2 => Area::new(x0 + 3, y0 + p - PAD_HALF, x0 + 12, y0 + p + PAD_HALF),
            _ => Area::new(x0 + s - 12, y0 + p - PAD_HALF, x0 + s - 3, y0 + p + PAD_HALF),
        }
    }
}

impl SurfaceApp for WatchBash {
    fn init(&mut self, w: i32, h: i32, save: &SaveState) {
        self.w = w;
        self.h = h;
        // Bigger corner-safe arena (340x340 at x=35..375, y=74..414)
        self.box_s = (w - 70).min(h - 162).max(200);
        self.box_x = (w - self.box_s) / 2;
        self.box_y = 74;
        self.wins = save.wins_watch_bash;
        self.reset_match();
    }

    fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue {
        if input.touch_just_pressed && hit_top_right_pill(input.touch_x as i32, input.touch_y as i32) {
            self.level = if self.level >= 9 { 1 } else { self.level + 1 };
            self.hud_dirty = true;
            return HapticCue::Tap;
        }

        if self.over {
            if self.cooldown > 0 {
                self.cooldown -= 1;
            } else if input.touch_just_pressed {
                self.reset_match();
                return HapticCue::Tap;
            }
            return HapticCue::None;
        }

        self.prev_pos = self.pos;
        self.prev_ball = (self.box_x + (self.bx >> 8), self.box_y + (self.by >> 8));

        let dt = (input.dt_ms as i32).clamp(10, 40);
        let min_p = PAD_HALF + 8;
        let max_p = self.box_s - PAD_HALF - 8;

        // Crisp responsive slide across full width (zero lag, zero teleport)
        if input.touch_down && (input.touch_y as i32) > 64 {
            let tx = (input.touch_x as i32 - self.box_x).clamp(min_p, max_p);
            let step = (15 * dt) / 16;
            let diff = (tx - self.pos[0]).clamp(-step, step);
            self.pos[0] = (self.pos[0] + diff).clamp(min_p, max_p);
        }

        let bpx = self.bx >> 8;
        let bpy = self.by >> 8;
        // AI speed scales fairly across L1..L9 (always beatable with angled paddle returns!)
        let ai_step = ((3 + ((self.level as i32) / 3)) * dt) / 16;
        if self.lives[1] > 0 {
            self.pos[1] = (self.pos[1] + (bpx - self.pos[1]).clamp(-ai_step, ai_step)).clamp(min_p, max_p);
        }
        if self.lives[2] > 0 {
            self.pos[2] = (self.pos[2] + (bpy - self.pos[2]).clamp(-ai_step, ai_step)).clamp(min_p, max_p);
        }
        if self.lives[3] > 0 {
            self.pos[3] = (self.pos[3] + (bpy - self.pos[3]).clamp(-ai_step, ai_step)).clamp(min_p, max_p);
        }

        // Fair asymptotic ball speed cap (100% -> 148% max across L1..L9)
        let spd_mul = 100 + (self.level.saturating_sub(1) as i32) * 6;
        self.bx += ((self.vx * spd_mul) / 100 * dt) / 25;
        self.by += ((self.vy * spd_mul) / 100 * dt) / 25;
        let x = self.bx >> 8;
        let y = self.by >> 8;
        let margin = 14 + BALL_R;
        let mut cue = HapticCue::None;
        let vmax = 1320;

        if y >= self.box_s - margin && self.vy > 0 {
            if self.lives[0] == 0 || (x - self.pos[0]).abs() <= PAD_HALF + 8 {
                self.vy = -((self.vy * 102) / 100).min(vmax);
                self.vx = (self.vx + (x - self.pos[0]) * 7).clamp(-vmax, vmax);
                self.by = (self.box_s - margin - 1) << 8;
                cue = HapticCue::Bounce;
            } else {
                self.lives[0] = self.lives[0].saturating_sub(1);
                if self.lives[0] == 0 {
                    self.over = true;
                    self.won = false;
                    self.cooldown = 14;
                    self.full_redraw = true;
                } else {
                    self.reset_ball();
                    self.hud_dirty = true;
                }
                return HapticCue::Fail;
            }
        }

        if y <= margin && self.vy < 0 {
            if self.lives[1] == 0 || (x - self.pos[1]).abs() <= PAD_HALF + 7 {
                self.vy = -((self.vy * 102) / 100).max(-vmax);
                self.by = (margin + 1) << 8;
                cue = HapticCue::Bounce;
            } else {
                self.lives[1] = self.lives[1].saturating_sub(1);
                self.reset_ball();
                self.full_redraw = self.lives[1] == 0;
                cue = HapticCue::Score;
            }
        }

        if x <= margin && self.vx < 0 {
            if self.lives[2] == 0 || (y - self.pos[2]).abs() <= PAD_HALF + 7 {
                self.vx = -((self.vx * 102) / 100).max(-vmax);
                self.bx = (margin + 1) << 8;
                cue = HapticCue::Bounce;
            } else {
                self.lives[2] = self.lives[2].saturating_sub(1);
                self.reset_ball();
                self.full_redraw = self.lives[2] == 0;
                cue = HapticCue::Score;
            }
        }

        if x >= self.box_s - margin && self.vx > 0 {
            if self.lives[3] == 0 || (y - self.pos[3]).abs() <= PAD_HALF + 7 {
                self.vx = -((self.vx * 102) / 100).min(vmax);
                self.bx = (self.box_s - margin - 1) << 8;
                cue = HapticCue::Bounce;
            } else {
                self.lives[3] = self.lives[3].saturating_sub(1);
                self.reset_ball();
                self.full_redraw = self.lives[3] == 0;
                cue = HapticCue::Score;
            }
        }

        if self.lives[1] == 0 && self.lives[2] == 0 && self.lives[3] == 0 {
            self.over = true;
            self.won = true;
            self.cooldown = 14;
            self.wins += 1;
            save.wins_watch_bash = self.wins;
            self.full_redraw = true;
            return HapticCue::Score;
        }

        cue
    }

    fn render(&mut self, surf: &mut Surface) {
        let cur_ball = (self.box_x + (self.bx >> 8), self.box_y + (self.by >> 8));
        let pad_cols = [WHITE, SILVER, GREY, SLATE_MID];

        if self.full_redraw {
            self.full_redraw = false;
            self.hud_dirty = false;
            surf.clear(BLACK);
            self.draw_hud(surf);
            self.draw_walls(surf);
            for i in 0..4 {
                if self.lives[i] > 0 {
                    surf.card(self.paddle_rect(i, self.pos[i]), 4, pad_cols[i]);
                }
            }
            if !self.over {
                surf.disc_aa(cur_ball, BALL_R, WHITE);
            } else {
                let msg: &[u8] = if self.won { b"WIN" } else { b"OUT" };
                surf.text_centered(self.w / 2, self.box_y + self.box_s / 2 - 12, 3, WHITE, msg);
            }
            return;
        }

        if self.over {
            return;
        }

        if self.hud_dirty {
            self.hud_dirty = false;
            self.draw_hud(surf);
        }

        // Erase previous ball
        surf.fill(Area::at(self.prev_ball, BALL_R + 2), BLACK);

        // Incremental paddle updates: erase old & draw new ONLY for paddles that moved
        for i in 0..4 {
            if self.lives[i] > 0 && self.pos[i] != self.prev_pos[i] {
                let old_r = self.paddle_rect(i, self.prev_pos[i]);
                surf.fill(Area::new(old_r.x0 - 1, old_r.y0 - 1, old_r.x1 + 1, old_r.y1 + 1), BLACK);
                surf.card(self.paddle_rect(i, self.pos[i]), 4, pad_cols[i]);
            }
        }

        // Draw ball
        surf.disc_aa(cur_ball, BALL_R, WHITE);
    }
}
