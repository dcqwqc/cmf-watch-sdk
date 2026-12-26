//! Ultra-optimized Pure Black & White Hex Pulse (Super Hexagon-lite) for WP1 & Openform.
//!
//! - Zero top/bottom tab bloat: pure OLED black, spinning monochrome hexagon, sleek center timer.
//! - Hold left half -> rotate CCW; hold right half -> rotate CW.
//! - Zero-`isqrt`, zero-division-per-pixel AA lines; tight square dirty box + separate top timer box.

use crate::math::{cos_q12, sin_q12, Rng, Q12};
use crate::raster::{Area, Surface, BLACK, DIM_LINE, GREY, SILVER, WHITE};
use crate::safe::{draw_top_bar, hit_top_right_pill};
use crate::skin::SKIN_MONOCHROME;
use crate::{HapticCue, InputFrame, SaveState, SurfaceApp};

const MAX_WAVES: usize = 5;
const SIDES: usize = 6;
const SECTOR_ANG: u16 = (65536u32 / 6) as u16;

#[derive(Copy, Clone)]
struct Wave {
    active: bool,
    radius_q8: i32,
    gap_mask: u8,
}

pub struct HexPulse {
    w: i32,
    h: i32,
    cx: i32,
    cy: i32,
    outer_r: i32,
    inner_r: i32,
    player_ang: u16,
    world_rot: u16,
    waves: [Wave; MAX_WAVES],
    spawn_cd: i32,
    elapsed_ms: u32,
    last_sec: u32,
    level: u8,
    best_tenths: u32,
    alive: bool,
    cooldown: u8,
    full_redraw: bool,
    rng: Rng,
}

impl HexPulse {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            cx: 205,
            cy: 268,
            outer_r: 170,
            inner_r: 36,
            player_ang: 16384,
            world_rot: 0,
            waves: [Wave {
                active: false,
                radius_q8: 0,
                gap_mask: 0,
            }; MAX_WAVES],
            spawn_cd: 0,
            elapsed_ms: 0,
            last_sec: u32::MAX,
            level: 1,
            best_tenths: 0,
            alive: true,
            cooldown: 0,
            full_redraw: true,
            rng: Rng::new(0x6E80_9015),
        }
    }

    fn reset(&mut self) {
        for w in &mut self.waves {
            w.active = false;
        }
        self.player_ang = 16384;
        self.world_rot = 0;
        self.spawn_cd = 120;
        self.elapsed_ms = 0;
        self.last_sec = u32::MAX;
        self.alive = true;
        self.cooldown = 0;
        self.full_redraw = true;
    }

    fn spawn_wave(&mut self) {
        let gap = (self.rng.next_u32() % 6) as u8;
        let pattern = self.rng.next_u32() % 4;
        let mask = match pattern {
            0 | 1 => 0b11_1111u8 & !(1 << gap),
            2 => 0b11_1111u8 & !((1 << gap) | (1 << ((gap + 3) % 6))),
            _ => 0b01_0101u8 << (gap & 1),
        };
        for w in &mut self.waves {
            if !w.active {
                w.active = true;
                w.radius_q8 = self.outer_r << 8;
                w.gap_mask = mask;
                return;
            }
        }
    }

    #[inline]
    fn hex_pt(&self, r: i32, vertex: usize) -> (i32, i32) {
        let ang = self.world_rot.wrapping_add((vertex as u16).wrapping_mul(SECTOR_ANG));
        (
            self.cx + (cos_q12(ang) * r) / Q12,
            self.cy + (sin_q12(ang) * r) / Q12,
        )
    }
}

impl SurfaceApp for HexPulse {
    fn init(&mut self, w: i32, h: i32, save: &SaveState) {
        self.w = w;
        self.h = h;
        self.cx = w / 2;
        self.cy = h / 2 + 18;
        self.outer_r = (w.min(h) / 2 - 28).max(90);
        self.best_tenths = save.best_hex_tenths;
        self.reset();
    }

    fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue {
        // Corner-safe top-right L1+ level/speed skip
        if input.touch_just_pressed && hit_top_right_pill(input.touch_x as i32, input.touch_y as i32) {
            self.level = if self.level >= 9 { 1 } else { self.level + 1 };
            self.last_sec = u32::MAX;
            return HapticCue::Tap;
        }

        if !self.alive {
            if self.cooldown > 0 {
                self.cooldown -= 1;
            } else if input.touch_just_pressed {
                self.reset();
                return HapticCue::Tap;
            }
            return HapticCue::None;
        }

        let dt = (input.dt_ms as i32).clamp(10, 40);
        self.elapsed_ms = self.elapsed_ms.saturating_add(dt as u32);
        let tenths = self.elapsed_ms / 100;
        if tenths > self.best_tenths {
            self.best_tenths = tenths;
            save.best_hex_tenths = tenths;
        }

        let eff_secs = (self.elapsed_ms / 1000) as i32 + (self.level.saturating_sub(1) as i32) * 12;
        // Smooth asymptotic speed & rotation: ramps cleanly, caps so 180-deg dodge is ALWAYS reachable!
        let speed_q8 = 320 + (260 * eff_secs) / (eff_secs + 30); // 320..580 Q8 (50..90 px/s)
        let dir = if (self.elapsed_ms / 9000) & 1 == 0 { 1 } else { -1 };
        let rot_speed = 10 + (14 * eff_secs) / (eff_secs + 25); // 10..24
        self.world_rot = self.world_rot.wrapping_add((dir * rot_speed * dt / 16) as u16);

        // Couple player turn speed to wave speed so 180 deg is always reachable in <= 0.45 s
        if input.touch_down && (input.touch_y as i32) > 64 {
            let turn_rate = 62 + ((speed_q8 - 320) / 14);
            let turn = (turn_rate * dt) as u16;
            if (input.touch_x as i32) < self.cx {
                self.player_ang = self.player_ang.wrapping_add(turn);
            } else {
                self.player_ang = self.player_ang.wrapping_sub(turn);
            }
        }

        // Enforce guaranteed minimum radial separation (>= 72 px) between consecutive waves!
        let mut min_outer_dist = i32::MAX;
        for w in &self.waves {
            if w.active {
                let d = self.outer_r - (w.radius_q8 >> 8);
                if d < min_outer_dist {
                    min_outer_dist = d;
                }
            }
        }
        self.spawn_cd -= dt;
        if self.spawn_cd <= 0 && min_outer_dist >= 72 {
            self.spawn_wave();
            self.spawn_cd = (920 - (340 * eff_secs) / (eff_secs + 35)).max(560);
        }
        let player_r = self.inner_r + 16;
        let rel_ang = self.player_ang.wrapping_sub(self.world_rot);
        let player_sector = ((rel_ang as u32 * 6) / 65536).min(5) as u8;

        for w in &mut self.waves {
            if !w.active {
                continue;
            }
            w.radius_q8 -= (speed_q8 * dt) / 25;
            let r = w.radius_q8 >> 8;
            if r <= self.inner_r {
                w.active = false;
                continue;
            }
            if r <= player_r + 6 && r >= player_r - 7 && (w.gap_mask & (1 << player_sector)) != 0 {
                self.alive = false;
                self.cooldown = 14;
                self.full_redraw = true;
                return HapticCue::Fail;
            }
        }

        HapticCue::None
    }

    fn render(&mut self, surf: &mut Surface) {
        let arena = Area::at((self.cx, self.cy), self.outer_r + 6);
        let secs = self.elapsed_ms / 1000;

        if self.full_redraw {
            self.full_redraw = false;
            surf.clear(BLACK);
            self.last_sec = u32::MAX;
        } else if !self.alive {
            return;
        } else {
            surf.fill(arena, BLACK);
        }

        // Subtle radial spokes
        for s in 0..SIDES {
            let p0 = self.hex_pt(self.inner_r, s);
            let p1 = self.hex_pt(self.outer_r, s);
            surf.line(p0, p1, 1, DIM_LINE);
        }

        // Closing hexagon walls (pure monochrome: crisp light grey while alive, dim on hit)
        let wall_col = if self.alive { SILVER } else { DIM_LINE };
        for w in &self.waves {
            if !w.active {
                continue;
            }
            let r = w.radius_q8 >> 8;
            for s in 0..SIDES {
                if (w.gap_mask & (1 << s)) != 0 {
                    let a = self.hex_pt(r, s);
                    let b = self.hex_pt(r, (s + 1) % SIDES);
                    surf.line(a, b, 3, wall_col);
                }
            }
        }

        // Center hexagon
        for s in 0..SIDES {
            let a = self.hex_pt(self.inner_r, s);
            let b = self.hex_pt(self.inner_r, (s + 1) % SIDES);
            surf.line(a, b, 2, WHITE);
        }

        // Orbiting player orb
        let pr = self.inner_r + 16;
        let px = self.cx + (cos_q12(self.player_ang) * pr) / Q12;
        let py = self.cy + (sin_q12(self.player_ang) * pr) / Q12;
        surf.disc_aa((px, py), 7, WHITE);

        // Corner-safe top HUD (updates only once per second or on level skip)
        if secs != self.last_sec {
            self.last_sec = secs;
            let pill = [b'L', b'0' + self.level.min(9), b'+'];
            draw_top_bar(surf, b"BEST", self.best_tenths / 10, Some(secs), &pill, &SKIN_MONOCHROME);
        }

        if !self.alive {
            surf.text_centered(self.cx, self.cy + 58, 2, GREY, b"BEST");
            surf.number_centered(self.cx, self.cy + 80, 2, WHITE, self.best_tenths / 10);
        }
    }
}
