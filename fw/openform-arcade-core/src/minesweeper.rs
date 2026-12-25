//! Minesweeper — 8x8 corner-safe monochrome grid, guaranteed safe first tap, flood-fill reveal,
//! difficulty skip (EZ 8 / MD 12 / HD 16 mines), DIG/FLAG toggle, zero corner clipping.

use crate::math::Rng;
use crate::raster::{Area, Surface};
use crate::safe::{draw_bottom_pills, draw_top_bar, hit_bottom_pills, hit_top_right_pill};
use crate::skin::{Skin, SKIN_MONOCHROME};
use crate::{HapticCue, InputFrame, SaveState, SurfaceApp};

const N: usize = 8;
const CELLS: usize = N * N;
const CELL: i32 = 42; // 336x336 centered at x=37..373, y=78..414 (100% corner-safe)
const MINE_COUNTS: [usize; 3] = [8, 12, 16];

pub struct Minesweeper {
    w: i32,
    h: i32,
    mine: [bool; CELLS],
    rev: [bool; CELLS],
    flag: [bool; CELLS],
    adj: [u8; CELLS],
    diff: u8, // 0=EZ(8), 1=MD(12), 2=HD(16)
    seeded: bool,
    flag_mode: bool,
    state: u8, // 0=playing, 1=won, 2=lost
    dirty: bool,
    rng: Rng,
}

impl Minesweeper {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            mine: [false; CELLS],
            rev: [false; CELLS],
            flag: [false; CELLS],
            adj: [0; CELLS],
            diff: 0,
            seeded: false,
            flag_mode: false,
            state: 0,
            dirty: true,
            rng: Rng::new(0x419E_5009),
        }
    }

    pub fn init(&mut self, w: i32, h: i32) {
        self.w = w;
        self.h = h;
        self.reset();
    }

    fn mine_count(&self) -> usize {
        MINE_COUNTS[(self.diff as usize).min(2)]
    }

    pub fn reset(&mut self) {
        self.mine = [false; CELLS];
        self.rev = [false; CELLS];
        self.flag = [false; CELLS];
        self.adj = [0; CELLS];
        self.seeded = false;
        self.flag_mode = false;
        self.state = 0;
        self.dirty = true;
    }

    fn seed_board(&mut self, safe_idx: usize) {
        let sr = (safe_idx / N) as i32;
        let sc = (safe_idx % N) as i32;
        let target = self.mine_count();
        let mut placed = 0;
        while placed < target {
            let idx = (self.rng.next_u32() as usize) % CELLS;
            let r = (idx / N) as i32;
            let c = (idx % N) as i32;
            if self.mine[idx] || ((r - sr).abs() <= 1 && (c - sc).abs() <= 1) {
                continue;
            }
            self.mine[idx] = true;
            placed += 1;
        }
        for r in 0..N {
            for c in 0..N {
                let mut cnt = 0u8;
                for dr in -1i32..=1 {
                    for dc in -1i32..=1 {
                        if dr == 0 && dc == 0 { continue; }
                        let nr = r as i32 + dr;
                        let nc = c as i32 + dc;
                        if nr >= 0 && nc >= 0 && nr < N as i32 && nc < N as i32 {
                            if self.mine[nr as usize * N + nc as usize] {
                                cnt += 1;
                            }
                        }
                    }
                }
                self.adj[r * N + c] = cnt;
            }
        }
        self.seeded = true;
    }

    fn flood_reveal(&mut self, start: usize) {
        let mut stack = [0usize; CELLS];
        let mut sp = 0usize;
        stack[sp] = start;
        sp += 1;
        while sp > 0 {
            sp -= 1;
            let cur = stack[sp];
            if self.rev[cur] || self.flag[cur] {
                continue;
            }
            self.rev[cur] = true;
            if self.adj[cur] == 0 {
                let r = (cur / N) as i32;
                let c = (cur % N) as i32;
                for dr in -1i32..=1 {
                    for dc in -1i32..=1 {
                        let nr = r + dr;
                        let nc = c + dc;
                        if nr >= 0 && nc >= 0 && nr < N as i32 && nc < N as i32 {
                            let ni = nr as usize * N + nc as usize;
                            if !self.rev[ni] && !self.mine[ni] && sp < CELLS {
                                stack[sp] = ni;
                                sp += 1;
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn step(&mut self, input: &InputFrame) -> HapticCue {
        if !input.touch_just_pressed {
            return HapticCue::None;
        }
        let tx = input.touch_x as i32;
        let ty = input.touch_y as i32;

        // Top-right corner-safe difficulty skip (EZ / MD / HD)
        if hit_top_right_pill(tx, ty) {
            self.diff = (self.diff + 1) % 3;
            self.reset();
            return HapticCue::Tap;
        }

        // Corner-safe bottom controls: DIG/FLAG | NEW
        if let Some(btn) = hit_bottom_pills(tx, ty) {
            if btn == 0 {
                self.flag_mode = !self.flag_mode;
                self.dirty = true;
            } else {
                self.reset();
            }
            return HapticCue::Tap;
        }

        if self.state != 0 {
            self.reset();
            return HapticCue::Tap;
        }

        let bx = (self.w - (N as i32) * CELL) / 2;
        let by = 78;
        if tx >= bx && tx < bx + (N as i32) * CELL && ty >= by && ty < by + (N as i32) * CELL {
            let c = ((tx - bx) / CELL) as usize;
            let r = ((ty - by) / CELL) as usize;
            let idx = r * N + c;
            self.dirty = true;
            if self.flag_mode {
                if !self.rev[idx] {
                    self.flag[idx] = !self.flag[idx];
                    return HapticCue::Tap;
                }
                return HapticCue::None;
            }
            if self.flag[idx] || self.rev[idx] {
                return HapticCue::None;
            }
            if !self.seeded {
                self.seed_board(idx);
            }
            if self.mine[idx] {
                self.state = 2;
                for i in 0..CELLS {
                    if self.mine[i] { self.rev[i] = true; }
                }
                return HapticCue::Fail;
            }
            self.flood_reveal(idx);
            let revealed = self.rev.iter().filter(|&&b| b).count();
            if revealed == CELLS - self.mine_count() {
                self.state = 1;
                return HapticCue::Score;
            }
            return HapticCue::Tap;
        }

        HapticCue::None
    }

    pub fn render(&mut self, surf: &mut Surface, skin: &Skin) -> Option<Area> {
        if !self.dirty {
            return None;
        }
        self.dirty = false;
        surf.clear(skin.bg);

        let flags_used = self.flag.iter().filter(|&&b| b).count();
        let rem = (self.mine_count() as i32 - flags_used as i32).max(0) as u32;
        let diff_lbl: &[u8] = match self.diff {
            0 => b"EZ",
            1 => b"MD",
            _ => b"HD",
        };
        draw_top_bar(surf, b"MINES", rem, None, diff_lbl, skin);
        if self.state == 1 {
            surf.text_centered(self.w / 2, 28, 2, skin.ink, b"CLEAR");
        } else if self.state == 2 {
            surf.text_centered(self.w / 2, 28, 2, skin.ink, b"BOOM");
        }

        let bx = (self.w - (N as i32) * CELL) / 2;
        let by = 78;

        for r in 0..N {
            for c in 0..N {
                let idx = r * N + c;
                let x0 = bx + (c as i32) * CELL + 2;
                let y0 = by + (r as i32) * CELL + 2;
                let s = CELL - 4;
                if self.rev[idx] {
                    surf.card(Area::new(x0, y0, x0 + s, y0 + s), 6, skin.bg);
                    surf.fill(Area::new(x0 + 1, y0 + s - 1, x0 + s - 1, y0 + s), skin.surface);
                    if self.mine[idx] {
                        surf.disc_aa((x0 + s / 2, y0 + s / 2), 9, skin.accent);
                    } else if self.adj[idx] > 0 {
                        let col = if self.adj[idx] >= 3 { skin.ink } else { skin.muted };
                        surf.number_centered(x0 + s / 2, y0 + 12, 2, col, self.adj[idx] as u32);
                    }
                } else {
                    surf.card(Area::new(x0, y0, x0 + s, y0 + s), 8, skin.surface);
                    if self.flag[idx] {
                        let fx = x0 + s / 2;
                        let fy = y0 + s / 2;
                        surf.fill(Area::new(fx - 1, fy - 9, fx + 1, fy + 9), skin.ink);
                        surf.fill(Area::new(fx + 1, fy - 9, fx + 9, fy - 1), skin.accent);
                    }
                }
            }
        }

        draw_bottom_pills(
            surf,
            if self.flag_mode { b"FLAG" } else { b"DIG" },
            self.flag_mode,
            b"NEW",
            false,
            skin,
        );

        surf.dirty.take(self.w, self.h)
    }
}

impl SurfaceApp for Minesweeper {
    fn init(&mut self, w: i32, h: i32, _save: &SaveState) {
        Minesweeper::init(self, w, h);
    }

    fn step(&mut self, input: &InputFrame, _save: &mut SaveState) -> HapticCue {
        Minesweeper::step(self, input)
    }

    fn render(&mut self, surf: &mut Surface) {
        let _ = Minesweeper::render(self, surf, &SKIN_MONOCHROME);
    }
}
