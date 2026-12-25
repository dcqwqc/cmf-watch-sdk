//! Wear Maze — procedural DFS labyrinth driven by STK8321 wrist tilt (with touch-steer fallback),
//! smooth anti-aliased steel marble, wall-bump haptics, and endless level progression.

use crate::math::Rng;
use crate::raster::{Area, Surface};
use crate::safe::{draw_top_bar, hit_top_right_pill};
use crate::skin::{Skin, SKIN_MONOCHROME};
use crate::{HapticCue, InputFrame, SaveState, SurfaceApp};

const MW: usize = 9;
const MH: usize = 11;
const MCELLS: usize = MW * MH;

// Wall bitmask per cell: 1=N, 2=E, 4=S, 8=W
pub struct WearMaze {
    w: i32,
    h: i32,
    walls: [u8; MCELLS],
    // Marble in Q8 pixels relative to maze top-left
    bx: i32,
    by: i32,
    prev_pos: (i32, i32),
    vx: i32,
    vy: i32,
    level: u32,
    best_level: u32,
    cell_px: i32,
    ox: i32,
    oy: i32,
    dirty_full: bool,
    rng: Rng,
}

impl WearMaze {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            walls: [0x0F; MCELLS],
            bx: 0,
            by: 0,
            prev_pos: (0, 0),
            vx: 0,
            vy: 0,
            level: 1,
            best_level: 1,
            cell_px: 38,
            ox: 34,
            oy: 64,
            dirty_full: true,
            rng: Rng::new(0x4A2E_7117),
        }
    }

    pub fn init(&mut self, w: i32, h: i32, save: &SaveState) {
        self.w = w;
        self.h = h;
        // Keep full 9x11 maze inside corner-safe vertical band (y=74..426 -> 352 px)
        self.cell_px = ((w - 64) / MW as i32).min((h - 150) / MH as i32);
        self.ox = (w - self.cell_px * MW as i32) / 2;
        self.oy = 76;
        self.level = 1;
        self.best_level = save.best_maze.max(1);
        self.generate_maze();
    }

    fn generate_maze(&mut self) {
        self.walls = [0x0F; MCELLS];
        let mut vis = [false; MCELLS];
        let mut stack = [0usize; MCELLS];
        let mut sp = 0usize;
        vis[0] = true;
        stack[sp] = 0;
        sp += 1;

        while sp > 0 {
            let cur = stack[sp - 1];
            let r = cur / MW;
            let c = cur % MW;
            let mut dirs = [0u8; 4];
            let mut dn = 0usize;
            if r > 0 && !vis[(r - 1) * MW + c] { dirs[dn] = 0; dn += 1; }
            if c + 1 < MW && !vis[r * MW + c + 1] { dirs[dn] = 1; dn += 1; }
            if r + 1 < MH && !vis[(r + 1) * MW + c] { dirs[dn] = 2; dn += 1; }
            if c > 0 && !vis[r * MW + c - 1] { dirs[dn] = 3; dn += 1; }

            if dn == 0 {
                sp -= 1;
            } else {
                let d = dirs[(self.rng.next_u32() as usize) % dn];
                let next = match d {
                    0 => { self.walls[cur] &= !1; self.walls[(r - 1) * MW + c] &= !4; (r - 1) * MW + c }
                    1 => { self.walls[cur] &= !2; self.walls[r * MW + c + 1] &= !8; r * MW + c + 1 }
                    2 => { self.walls[cur] &= !4; self.walls[(r + 1) * MW + c] &= !1; (r + 1) * MW + c }
                    _ => { self.walls[cur] &= !8; self.walls[r * MW + c - 1] &= !2; r * MW + c - 1 }
                };
                vis[next] = true;
                stack[sp] = next;
                sp += 1;
            }
        }

        let half = self.cell_px / 2;
        self.bx = half << 8;
        self.by = half << 8;
        self.vx = 0;
        self.vy = 0;
        self.dirty_full = true;
    }

    pub fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue {
        // Corner-safe top-right SKIP button to jump to next level
        if input.touch_just_pressed && hit_top_right_pill(input.touch_x as i32, input.touch_y as i32) {
            self.level += 1;
            if self.level > self.best_level {
                self.best_level = self.level;
                save.best_maze = self.best_level;
            }
            self.generate_maze();
            return HapticCue::Tap;
        }

        // Combine STK8321 wrist tilt + direct touch-pull fallback
        let mut ax = (input.tilt_x_mg as i32) / 3;
        let mut ay = (input.tilt_y_mg as i32) / 3;
        if input.touch_down && (input.touch_y as i32) > 64 {
            let mx = self.ox + (self.bx >> 8);
            let my = self.oy + (self.by >> 8);
            ax += (input.touch_x as i32 - mx).clamp(-140, 140) * 2;
            ay += (input.touch_y as i32 - my).clamp(-140, 140) * 2;
        }

        self.vx = ((self.vx * 86) / 100 + ax).clamp(-900, 900);
        self.vy = ((self.vy * 86) / 100 + ay).clamp(-900, 900);

        let cp = self.cell_px;
        let rad = 9;
        let cur_x = self.bx >> 8;
        let cur_y = self.by >> 8;
        let c = (cur_x / cp).clamp(0, MW as i32 - 1) as usize;
        let r = (cur_y / cp).clamp(0, MH as i32 - 1) as usize;
        let wmask = self.walls[r * MW + c];

        let mut bumped = false;
        let mut nx = self.bx + (self.vx / 2);
        let mut ny = self.by + (self.vy / 2);

        let left_lim = c as i32 * cp + rad + 2;
        let right_lim = (c as i32 + 1) * cp - rad - 2;
        let top_lim = r as i32 * cp + rad + 2;
        let bot_lim = (r as i32 + 1) * cp - rad - 2;

        if (wmask & 8) != 0 && (nx >> 8) < left_lim {
            nx = left_lim << 8;
            if self.vx < -220 { bumped = true; }
            self.vx = 0;
        }
        if (wmask & 2) != 0 && (nx >> 8) > right_lim {
            nx = right_lim << 8;
            if self.vx > 220 { bumped = true; }
            self.vx = 0;
        }
        if (wmask & 1) != 0 && (ny >> 8) < top_lim {
            ny = top_lim << 8;
            if self.vy < -220 { bumped = true; }
            self.vy = 0;
        }
        if (wmask & 4) != 0 && (ny >> 8) > bot_lim {
            ny = bot_lim << 8;
            if self.vy > 220 { bumped = true; }
            self.vy = 0;
        }

        self.bx = nx.clamp((rad + 2) << 8, (MW as i32 * cp - rad - 2) << 8);
        self.by = ny.clamp((rad + 2) << 8, (MH as i32 * cp - rad - 2) << 8);

        // Goal check: bottom-right cell
        let gx = (MW as i32 - 1) * cp + cp / 2;
        let gy = (MH as i32 - 1) * cp + cp / 2;
        let dx = (self.bx >> 8) - gx;
        let dy = (self.by >> 8) - gy;
        if dx * dx + dy * dy <= 13 * 13 {
            self.level += 1;
            if self.level > self.best_level {
                self.best_level = self.level;
                save.best_maze = self.best_level;
            }
            self.generate_maze();
            return HapticCue::Score;
        }

        if bumped { HapticCue::Bounce } else { HapticCue::None }
    }

    fn draw_cell_walls(&self, surf: &mut Surface, skin: &Skin, r: usize, c: usize) {
        let cp = self.cell_px;
        let m = self.walls[r * MW + c];
        let x0 = self.ox + (c as i32) * cp;
        let y0 = self.oy + (r as i32) * cp;
        if (m & 1) != 0 { surf.fill(Area::new(x0, y0, x0 + cp + 2, y0 + 2), skin.line); }
        if (m & 8) != 0 { surf.fill(Area::new(x0, y0, x0 + 2, y0 + cp + 2), skin.line); }
        if r + 1 == MH && (m & 4) != 0 {
            surf.fill(Area::new(x0, y0 + cp, x0 + cp + 2, y0 + cp + 2), skin.line);
        }
        if c + 1 == MW && (m & 2) != 0 {
            surf.fill(Area::new(x0 + cp, y0, x0 + cp + 2, y0 + cp + 2), skin.line);
        }
    }

    pub fn render(&mut self, surf: &mut Surface, skin: &Skin) -> Option<Area> {
        let cp = self.cell_px;
        let gx = self.ox + (MW as i32 - 1) * cp + cp / 2;
        let gy = self.oy + (MH as i32 - 1) * cp + cp / 2;
        let mx = self.ox + (self.bx >> 8);
        let my = self.oy + (self.by >> 8);

        if self.dirty_full {
            self.dirty_full = false;
            surf.clear(skin.bg);

            // Corner-safe top strip with SKIP button
            draw_top_bar(surf, b"BEST", self.best_level, Some(self.level), b"SKIP", skin);

            for r in 0..MH {
                for c in 0..MW {
                    self.draw_cell_walls(surf, skin, r, c);
                }
            }
            surf.ring_aa((gx, gy), 10, 2, skin.ink);
            surf.disc_aa((mx, my), 9, skin.accent);
            self.prev_pos = (mx, my);
            return None;
        }

        // Skip flush completely when marble hasn't moved a pixel
        if (mx, my) == self.prev_pos {
            return None;
        }

        // Incremental marble update: erase only previous marble box + restore local walls
        let old = self.prev_pos;
        surf.fill(Area::at(old, 11), skin.bg);

        let oc = ((old.0 - self.ox) / cp).clamp(0, MW as i32 - 1);
        let or = ((old.1 - self.oy) / cp).clamp(0, MH as i32 - 1);
        let r0 = (or - 1).max(0) as usize;
        let r1 = (or + 1).min(MH as i32 - 1) as usize;
        let c0 = (oc - 1).max(0) as usize;
        let c1 = (oc + 1).min(MW as i32 - 1) as usize;
        for r in r0..=r1 {
            for c in c0..=c1 {
                self.draw_cell_walls(surf, skin, r, c);
            }
        }
        if (old.0 - gx).abs() <= 24 && (old.1 - gy).abs() <= 24 {
            surf.ring_aa((gx, gy), 10, 2, skin.ink);
        }

        surf.disc_aa((mx, my), 9, skin.accent);
        self.prev_pos = (mx, my);
        None
    }
}

impl SurfaceApp for WearMaze {
    fn init(&mut self, w: i32, h: i32, save: &SaveState) {
        WearMaze::init(self, w, h, save);
    }

    fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue {
        WearMaze::step(self, input, save)
    }

    fn render(&mut self, surf: &mut Surface) {
        let _ = WearMaze::render(self, surf, &SKIN_MONOCHROME);
    }
}
