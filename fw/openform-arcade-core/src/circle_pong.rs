//! Hyper-optimized Monochrome Circle Pong — exact minimalist ring + rounded-cap paddle + thin
//! geometric center score.
//!
//! Difficulty & fairness guarantees (always gets harder, NEVER mathematically impossible):
//! - Asymptotic ball speed curve (168 -> 310 px/s max, normalized on every bounce — zero runaway spikes).
//! - Paddle angular velocity scales proportionally with ball speed so a 180-deg cross is ALWAYS reachable
//!   with >= 280 ms human reaction margin, even at L9 / score 100.
//! - Minimum radial bounce angle clamp (<= 40 deg from inward normal) eliminates impossible rim-skimming chords.
//! - Smooth left/right half-screen rotation (zero teleporting), quiet top-center `L1..L9` speed skip.
//! - Zero-`isqrt` AA rasterizer, incremental cap-only paddle updates, score-box-only impact updates.

use crate::math::{angle_diff, atan2_u16, cos_q12, isqrt, sin_q12, Rng, Q12};
use crate::raster::{Area, Surface, BLACK, GREY, RING_DIM, RING_GREY, SCORE_GREY, WHITE};
use crate::{HapticCue, InputFrame, SaveState, SurfaceApp};

const RING_HALF_W: i32 = 8; // 16 px thick ring & paddle
const BALL_R: i32 = 13;     // 26 px diameter crisp white ball
const DIGIT_H: i32 = 78;
const DIGIT_STROKE_Q: i32 = 10;

pub struct CirclePong {
    w: i32,
    h: i32,
    cx: i32,
    cy: i32,
    ring_r: i32,
    bx: i32,
    by: i32,
    vx: i32,
    vy: i32,
    prev_ball: (i32, i32),
    paddle_ang: u16,
    prev_paddle_ang: u16,
    paddle_half_span: u16,
    prev_paddle_span: u16,
    level: u8,
    score: u32,
    best: u32,
    alive: bool,
    cooldown: u8,
    full_redraw: bool,
    score_dirty: bool,
    lvl_dirty: bool,
    rng: Rng,
}

impl CirclePong {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            cx: 205,
            cy: 254,
            ring_r: 170,
            bx: 0,
            by: 0,
            vx: 0,
            vy: 0,
            prev_ball: (205, 254),
            paddle_ang: 16384,
            prev_paddle_ang: 16384,
            paddle_half_span: 5000,
            prev_paddle_span: 5000,
            level: 1,
            score: 0,
            best: 0,
            alive: true,
            cooldown: 0,
            full_redraw: true,
            score_dirty: false,
            lvl_dirty: false,
            rng: Rng::new(0xC12C_1E90),
        }
    }

    /// Asymptotic ball speed in Q8 px per 25ms tick:
    /// Starts at 1060 (~166 px/s) and smoothly approaches 1960 (~306 px/s) — tense, never impossible.
    fn target_speed_q8(&self) -> i32 {
        let eff = self.score as i32 + (self.level.saturating_sub(1) as i32) * 8;
        // Hyperbolic curve: 1060 + 900 * eff / (eff + 22) -> 1060 at 0, 1465 at 18, 1700 at 50, cap < 1960
        1060 + (900 * eff) / (eff + 22)
    }

    /// Paddle half-span in u16 angle units: starts ~27.5 deg, asymptotically floors at ~19.5 deg.
    fn target_span(&self) -> u16 {
        let eff = self.score as i32 + (self.level.saturating_sub(1) as i32) * 8;
        let shrink = (1450 * eff) / (eff + 24);
        (5000 - shrink).max(3550) as u16
    }

    /// Paddle angular speed (u16 units/ms) coupled to ball speed so a full 180-deg cross is
    /// ALWAYS humanly reachable with >= 280 ms reaction time at every score/level.
    fn rot_speed_per_ms(&self) -> i32 {
        let spd = self.target_speed_q8();
        // 50 units/ms (~275 deg/s) at start -> up to 74 units/ms (~406 deg/s) at max speed
        50 + ((spd - 1060).max(0) * 24) / 900
    }

    fn normalize_velocity(&mut self, target_spd: i32) {
        let cur = isqrt((self.vx * self.vx + self.vy * self.vy) as u32).max(1) as i32;
        self.vx = (self.vx * target_spd) / cur;
        self.vy = (self.vy * target_spd) / cur;
    }

    fn reset_round(&mut self) {
        self.bx = 0;
        self.by = 0;
        let spread = self.rng.range(-7500, 7500);
        let ang = 16384i32.wrapping_add(spread) as u16;
        self.score = 0;
        let spd = self.target_speed_q8();
        self.vx = (cos_q12(ang) * spd) / Q12;
        self.vy = (sin_q12(ang) * spd) / Q12;
        self.paddle_ang = 16384;
        self.prev_paddle_ang = 16384;
        self.paddle_half_span = self.target_span();
        self.prev_paddle_span = self.paddle_half_span;
        self.prev_ball = (self.cx, self.cy);
        self.alive = true;
        self.cooldown = 0;
        self.full_redraw = true;
        self.score_dirty = false;
        self.lvl_dirty = false;
    }

    #[inline]
    fn score_box(&self) -> Area {
        Area::new(self.cx - 86, self.cy - 48, self.cx + 86, self.cy + 48)
    }

    #[inline]
    fn lvl_box(&self) -> Area {
        Area::new(self.cx - 34, 22, self.cx + 34, 48)
    }

    fn draw_lvl(&self, surf: &mut Surface) {
        surf.fill(self.lvl_box(), BLACK);
        let txt = [b'L', b'0' + self.level.min(9)];
        surf.text_centered(self.cx, 28, 2, SCORE_GREY, &txt);
    }

    pub fn score(&self) -> u32 {
        self.score
    }
}

impl SurfaceApp for CirclePong {
    fn init(&mut self, w: i32, h: i32, save: &SaveState) {
        self.w = w;
        self.h = h;
        self.cx = w / 2;
        self.cy = h / 2 + 4;
        self.ring_r = (w.min(h) / 2 - 35).max(90);
        self.best = save.best_circle_pong;
        self.level = 1;
        self.reset_round();
    }

    fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue {
        // Quiet corner-safe top-center level/speed skip (`L1..L9`)
        if input.touch_just_pressed
            && (input.touch_y as i32) < 58
            && ((input.touch_x as i32) - self.cx).abs() <= 52
        {
            self.level = if self.level >= 9 { 1 } else { self.level + 1 };
            let spd = self.target_speed_q8();
            self.normalize_velocity(spd);
            self.paddle_half_span = self.target_span();
            self.lvl_dirty = true;
            return HapticCue::Tap;
        }

        if !self.alive {
            if self.cooldown > 0 {
                self.cooldown -= 1;
            } else if input.touch_just_pressed {
                self.reset_round();
                return HapticCue::Tap;
            }
            return HapticCue::None;
        }

        self.prev_ball = (self.cx + (self.bx >> 8), self.cy + (self.by >> 8));
        self.prev_paddle_ang = self.paddle_ang;
        self.prev_paddle_span = self.paddle_half_span;

        let dt = (input.dt_ms as i32).clamp(10, 40);

        // Smooth left/right half-screen rotation (zero teleporting)
        if input.touch_down && (input.touch_y as i32) >= 58 {
            let delta = (self.rot_speed_per_ms() * dt) as u16;
            if (input.touch_x as i32) < self.cx {
                self.paddle_ang = self.paddle_ang.wrapping_add(delta);
            } else {
                self.paddle_ang = self.paddle_ang.wrapping_sub(delta);
            }
        }

        self.bx += (self.vx * dt) / 25;
        self.by += (self.vy * dt) / 25;

        let px = self.bx >> 8;
        let py = self.by >> 8;
        let dist2 = (px * px + py * py) as u32;
        let bounce_r = (self.ring_r - RING_HALF_W - BALL_R) as u32;

        if dist2 >= bounce_r * bounce_r {
            let ball_ang = atan2_u16(self.by, self.bx);
            let angular_tol = self.paddle_half_span as i32 + 1550;
            let offset = angle_diff(ball_ang, self.paddle_ang);

            if offset.abs() <= angular_tol {
                let dist = isqrt(dist2).max(1) as i32;
                let nx = -(px * Q12) / dist;
                let ny = -(py * Q12) / dist;
                let dot = (self.vx * nx + self.vy * ny) / Q12;
                if dot < 0 {
                    self.vx -= (2 * dot * nx) / Q12;
                    self.vy -= (2 * dot * ny) / Q12;
                }
                self.bx = (px * (bounce_r as i32 - 2) * 256) / dist;
                self.by = (py * (bounce_r as i32 - 2) * 256) / dist;

                // Apply controlled paddle-offset spin, then clamp outgoing angle to <= ~38 deg from
                // inward normal so the ball NEVER skims the rim on an unreactable short chord.
                let tx = -ny;
                let ty = nx;
                let spin = offset / 26;
                self.vx += (tx * spin) / Q12;
                self.vy += (ty * spin) / Q12;

                let mut v_rad = (self.vx * nx + self.vy * ny) / Q12;
                let mut v_tan = (self.vx * tx + self.vy * ty) / Q12;
                if v_rad < 200 {
                    v_rad = 200;
                }
                let max_tan = (v_rad * 78) / 100; // tan(38 deg) ~= 0.78 -> chord >= 234 px always!
                v_tan = v_tan.clamp(-max_tan, max_tan);
                self.vx = (nx * v_rad + tx * v_tan) / Q12;
                self.vy = (ny * v_rad + ty * v_tan) / Q12;

                self.score += 1;
                if self.score > self.best {
                    self.best = self.score;
                    save.best_circle_pong = self.best;
                }

                // Exact deterministic asymptotic speed + paddle width
                let spd = self.target_speed_q8();
                self.normalize_velocity(spd);
                self.paddle_half_span = self.target_span();
                self.score_dirty = true;
                return HapticCue::Score;
            } else {
                self.alive = false;
                self.cooldown = 14;
                self.full_redraw = true;
                return HapticCue::Fail;
            }
        }

        HapticCue::None
    }

    fn render(&mut self, surf: &mut Surface) {
        let c = (self.cx, self.cy);
        let r = self.ring_r;
        let ring_col = if self.alive { RING_GREY } else { RING_DIM };
        let cur_ball = (self.cx + (self.bx >> 8), self.cy + (self.by >> 8));
        let pad = Some((self.paddle_ang, self.paddle_half_span, WHITE));

        if self.full_redraw {
            self.full_redraw = false;
            self.score_dirty = false;
            self.lvl_dirty = false;
            surf.clear(BLACK);

            self.draw_lvl(surf);
            let full_ring_box = Area::at(c, r + RING_HALF_W + 2);
            surf.paint_ring_region(full_ring_box, c, r, RING_HALF_W, ring_col, pad);

            let score_col = if self.alive { SCORE_GREY } else { WHITE };
            surf.big_number_centered(self.cx, self.cy, DIGIT_H, DIGIT_STROKE_Q, score_col, self.score);

            if self.alive {
                surf.disc_aa(cur_ball, BALL_R, WHITE);
            } else {
                surf.text_centered(self.cx, self.cy + 62, 2, GREY, b"BEST");
                surf.number_centered(self.cx, self.cy + 84, 2, GREY, self.best);
            }
            return;
        }

        if self.lvl_dirty {
            self.lvl_dirty = false;
            self.draw_lvl(surf);
        }

        if !self.alive {
            return;
        }

        let old_ball_box = Area::at(self.prev_ball, BALL_R + 2);
        surf.fill(old_ball_box, BLACK);

        let odx = self.prev_ball.0 - self.cx;
        let ody = self.prev_ball.1 - self.cy;
        let safe_inner = r - RING_HALF_W - BALL_R - 4;
        if odx * odx + ody * ody >= safe_inner * safe_inner {
            surf.paint_ring_region(old_ball_box, c, r, RING_HALF_W, ring_col, pad);
        }

        let sbox = self.score_box();
        if self.score_dirty || old_ball_box.meets(sbox) {
            self.score_dirty = false;
            surf.fill(sbox, BLACK);
            surf.big_number_centered(self.cx, self.cy, DIGIT_H, DIGIT_STROKE_Q, SCORE_GREY, self.score);
        }

        if self.paddle_ang != self.prev_paddle_ang || self.paddle_half_span != self.prev_paddle_span {
            let old_a0 = self.prev_paddle_ang.wrapping_sub(self.prev_paddle_span);
            let old_a1 = self.prev_paddle_ang.wrapping_add(self.prev_paddle_span);
            let new_a0 = self.paddle_ang.wrapping_sub(self.paddle_half_span);
            let new_a1 = self.paddle_ang.wrapping_add(self.paddle_half_span);

            let tip0 = Surface::ring_tip_box(c, r, RING_HALF_W, old_a0, 4)
                .union(Surface::ring_tip_box(c, r, RING_HALF_W, new_a0, 4));
            let tip1 = Surface::ring_tip_box(c, r, RING_HALF_W, old_a1, 4)
                .union(Surface::ring_tip_box(c, r, RING_HALF_W, new_a1, 4));

            surf.paint_ring_region(tip0, c, r, RING_HALF_W, ring_col, pad);
            surf.paint_ring_region(tip1, c, r, RING_HALF_W, ring_col, pad);
        }

        surf.disc_aa(cur_ball, BALL_R, WHITE);
    }
}
