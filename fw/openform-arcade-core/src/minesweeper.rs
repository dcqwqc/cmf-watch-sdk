//! Minesweeper — clean 8x8 watch grid (44 px touch targets), guaranteed safe first tap,
//! flood-fill zero reveal, DIG/FLAG mode toggle, geometric flags & mines.

use crate::math::Rng;
use crate::raster::{Area, Surface};
use crate::skin::Skin;
use crate::{HapticCue, InputFrame};

const N: usize = 8;
const CELLS: usize = N * N;
const MINES: usize = 10;

pub struct Minesweeper {
    w: i32,
    h: i32,
    mine: [bool; CELLS],
    rev: [bool; CELLS],
    flag: [bool; CELLS],
    adj: [u8; CELLS],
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
        let mut placed = 0;
        while placed < MINES {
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

        // Bottom controls: DIG/FLAG | NEW
        if ty >= 442 {
            if tx < self.w / 2 {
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

        let cell = 44;
        let bx = (self.w - (N as i32) * cell) / 2; // 29
        let by = 74;
        if tx >= bx && tx < bx + (N as i32) * cell && ty >= by && ty < by + (N as i32) * cell {
            let c = ((tx - bx) / cell) as usize;
            let r = ((ty - by) / cell) as usize;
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
            if revealed == CELLS - MINES {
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
        let rem = (MINES as i32 - flags_used as i32).max(0) as u32;
        surf.text(29, 28, 2, skin.muted, b"MINES");
        surf.number_centered(116, 28, 2, skin.ink, rem);
        if self.state == 1 {
            surf.text(self.w - 110, 28, 2, skin.accent, b"CLEAR");
        } else if self.state == 2 {
            surf.text(self.w - 94, 28, 2, skin.ink, b"BOOM");
        }

        let cell = 44;
        let bx = (self.w - (N as i32) * cell) / 2;
        let by = 74;

        for r in 0..N {
            for c in 0..N {
                let idx = r * N + c;
                let x0 = bx + (c as i32) * cell + 2;
                let y0 = by + (r as i32) * cell + 2;
                let s = cell - 4;
                if self.rev[idx] {
                    surf.card(Area::new(x0, y0, x0 + s, y0 + s), 6, skin.bg);
                    surf.fill(Area::new(x0 + 1, y0 + s - 1, x0 + s - 1, y0 + s), skin.surface);
                    if self.mine[idx] {
                        surf.disc_aa((x0 + s / 2, y0 + s / 2), 9, skin.accent);
                    } else if self.adj[idx] > 0 {
                        let col = if self.adj[idx] >= 3 { skin.ink } else { skin.muted };
                        surf.number_centered(x0 + s / 2, y0 + 13, 2, col, self.adj[idx] as u32);
                    }
                } else {
                    surf.card(Area::new(x0, y0, x0 + s, y0 + s), 8, skin.surface);
                    if self.flag[idx] {
                        // Minimal geometric flag glyph
                        let fx = x0 + s / 2;
                        let fy = y0 + s / 2;
                        surf.fill(Area::new(fx - 1, fy - 9, fx + 1, fy + 9), skin.ink);
                        surf.fill(Area::new(fx + 1, fy - 9, fx + 9, fy - 1), skin.accent);
                    }
                }
            }
        }

        let act_y = 446;
        surf.card(
            Area::new(28, act_y, 198, act_y + 40),
            20,
            if self.flag_mode { skin.accent } else { skin.surface },
        );
        surf.text_centered(
            113,
            act_y + 13,
            2,
            if self.flag_mode { skin.accent_ink } else { skin.ink },
            if self.flag_mode { b"FLAG" } else { b"DIG" },
        );
        surf.card(Area::new(212, act_y, 382, act_y + 40), 20, skin.surface);
        surf.text_centered(297, act_y + 13, 2, skin.ink, b"NEW");

        surf.dirty.take(self.w, self.h)
    }
}
