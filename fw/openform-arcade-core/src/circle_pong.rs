//! Hyper-optimized Monochrome Circle Pong for CMF Watch Pro 1 & Openform surfaces.
//!
//! Performance engineering:
//! - Smooth left/right half-screen rotation (no teleporting): hold left to rotate left, right to rotate right.
//! - Zero-`isqrt`, zero-`atan2` per-pixel rendering via 2D half-planes & precomputed `inv_2r` AA bands.
//! - Incremental cap-only paddle redraws: each frame repaints ONLY the two ~28x28 tip boxes that changed.
//! - Zero full-screen redraw on score impact: updates ONLY the centered score box (~130x90 px).
//! - Emits 2–4 tiny disjoint rects to `DirtyList` (~4–6 KB QSPI/DCache traffic per frame vs 411 KB full screen).

use crate::math::{angle_diff, atan2_u16, cos_q12, isqrt, sin_q12, Rng, Q12};
use crate::raster::{Area, Surface, BLACK, GREY, RING_DIM, RING_GREY, SCORE_GREY, WHITE};
use crate::{HapticCue, InputFrame, SaveState, SurfaceApp};

const RING_HALF_W: i32 = 8;    // 16 px thick ring & paddle
const BALL_R: i32 = 13;        // 26 px diameter crisp white ball
const DIGIT_H: i32 = 78;
const DIGIT_STROKE_Q: i32 = 10;
const ROT_SPEED_PER_MS: i32 = 42; // ~230 deg/sec smooth rotation

pub struct CirclePong {
    w: i32,
    h: i32,
    cx: i32,
    cy: i32,
    ring_r: i32,
    // Ball in Q8 pixels relative to center (1 px = 256)
    bx: i32,
    by: i32,
    vx: i32,
    vy: i32,
    prev_ball: (i32, i32),
    // Paddle arc riding directly on the ring
    paddle_ang: u16,
    prev_paddle_ang: u16,
    paddle_half_span: u16,
    prev_paddle_span: u16,
    // Score & lifecycle
    score: u32,
    best: u32,
    alive: bool,
    cooldown: u8,
    full_redraw: bool,
    score_dirty: bool,
    rng: Rng,
}

impl CirclePong {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            cx: 205,
            cy: 251,
            ring_r: 172,
            bx: 0,
            by: 0,
            vx: 0,
            vy: 0,
            prev_ball: (205, 251),
            paddle_ang: 16384, // 6 o'clock (bottom)
            prev_paddle_ang: 16384,
            paddle_half_span: 4800,
            prev_paddle_span: 4800,
            score: 0,
            best: 0,
            alive: true,
            cooldown: 0,
            full_redraw: true,
            score_dirty: false,
            rng: Rng::new(0xC12C_1E90),
        }
    }

    fn reset_round(&mut self) {
        self.bx = 0;
        self.by = 0;
        let spread = self.rng.range(-8500, 8500);
        let ang = 16384i32.wrapping_add(spread) as u16;
        let speed_q8 = 4 * 256 + 64;
        self.vx = (cos_q12(ang) * speed_q8) / Q12;
        self.vy = (sin_q12(ang) * speed_q8) / Q12;
        self.score = 0;
        self.paddle_ang = 16384;
        self.prev_paddle_ang = 16384;
        self.paddle_half_span = 4800;
        self.prev_paddle_span = 4800;
        self.prev_ball = (self.cx, self.cy);
        self.alive = true;
        self.cooldown = 0;
        self.full_redraw = true;
        self.score_dirty = false;
    }

    #[inline]
    fn score_box(&self) -> Area {
        Area::new(self.cx - 86, self.cy - 48, self.cx + 86, self.cy + 48)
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
        self.cy = h / 2;
        self.ring_r = (w.min(h) / 2 - 33).max(90);
        self.best = save.best_circle_pong;
        self.reset_round();
    }

    fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue {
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

        // Classic Circle Pong controls: hold left half -> rotate left (CW), right half -> rotate right (CCW).
        // Zero teleporting!
        if input.touch_down {
            let delta = (ROT_SPEED_PER_MS * dt) as u16;
            if (input.touch_x as i32) < self.cx {
                self.paddle_ang = self.paddle_ang.wrapping_add(delta);
            } else {
                self.paddle_ang = self.paddle_ang.wrapping_sub(delta);
            }
        }

        // Advance ball
        self.bx += (self.vx * dt) / 25;
        self.by += (self.vy * dt) / 25;

        let px = self.bx >> 8;
        let py = self.by >> 8;
        let dist2 = (px * px + py * py) as u32;
        let bounce_r = (self.ring_r - RING_HALF_W - BALL_R) as u32;

        if dist2 >= bounce_r * bounce_r {
            let ball_ang = atan2_u16(self.by, self.bx);
            let angular_tol = self.paddle_half_span as i32 + 1450;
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

                let tx = -ny;
                let ty = nx;
                let spin = offset / 28;
                self.vx = ((self.vx * 1025) / 1000 + (tx * spin) / Q12).clamp(-2200, 2200);
                self.vy = ((self.vy * 1025) / 1000 + (ty * spin) / Q12).clamp(-2200, 2200);

                let cur_spd = isqrt((self.vx * self.vx + self.vy * self.vy) as u32) as i32;
                if cur_spd < 1050 {
                    self.vx = (self.vx * 1150) / cur_spd.max(1);
                    self.vy = (self.vy * 1150) / cur_spd.max(1);
                }

                self.score += 1;
                if self.score > self.best {
                    self.best = self.score;
                    save.best_circle_pong = self.best;
                }
                let shrink = (self.score.min(20) * 60) as u16;
                self.paddle_half_span = 4800u16.saturating_sub(shrink).max(3600);
                // ONLY mark the tiny center score box dirty — NEVER trigger full_redraw on impact!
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
            surf.clear(BLACK);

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

        if !self.alive {
            return;
        }

        // 1. Erase previous ball cleanly
        let old_ball_box = Area::at(self.prev_ball, BALL_R + 2);
        surf.fill(old_ball_box, BLACK);

        // If ball grazed near the ring, restore just that small ring patch
        let odx = self.prev_ball.0 - self.cx;
        let ody = self.prev_ball.1 - self.cy;
        let safe_inner = r - RING_HALF_W - BALL_R - 4;
        if odx * odx + ody * ody >= safe_inner * safe_inner {
            surf.paint_ring_region(old_ball_box, c, r, RING_HALF_W, ring_col, pad);
        }

        // 2. Redraw center score ONLY if score incremented or old ball overlapped the digits
        let sbox = self.score_box();
        if self.score_dirty || old_ball_box.meets(sbox) {
            self.score_dirty = false;
            surf.fill(sbox, BLACK);
            surf.big_number_centered(self.cx, self.cy, DIGIT_H, DIGIT_STROKE_Q, SCORE_GREY, self.score);
        }

        // 3. Incremental cap-only paddle update: repaint ONLY the two tiny ~28x28 end-cap regions!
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

        // 4. Draw crisp anti-aliased white ball
        surf.disc_aa(cur_ball, BALL_R, WHITE);
    }
}
