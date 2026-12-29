//! Authentic Monochrome Minesweeper — big 8x8 corner-safe board (`44 px` touch targets),
//! guaranteed safe first tap, flood-fill zero reveal, long-press (`>= 300 ms`) to flag,
//! chord-reveal on satisfied numbers, `DIG/FLAG` fallback toggle, and `EZ / MD / HD` difficulty skip.

use crate::math::Rng;
use crate::raster::{Area, Surface};
use crate::safe::{draw_bottom_pills, draw_top_bar, hit_bottom_pills, hit_top_right_pill};
use crate::skin::{Skin, SKIN_MONOCHROME};
use crate::{HapticCue, InputFrame, SaveState, SurfaceApp};

const N: usize = 8;
const CELLS: usize = N * N;
const CELL: i32 = 44; // 352x352 big crisp board at x=29..381, y=66..418 (100% corner-safe!)
const BX: i32 = 29;
const BY: i32 = 66;
const MINE_COUNTS: [usize; 3] = [8, 12, 16];
const LONG_PRESS_MS: u16 = 300;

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
    hold_cell: Option<usize>,
    hold_ms: u16,
    hold_fired: bool,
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
            hold_cell: None,
            hold_ms: 0,
            hold_fired: false,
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
        self.hold_cell = None;
        self.hold_ms = 0;
        self.hold_fired = false;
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
                        if dr == 0 && dc == 0 {
                            continue;
                        }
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

    fn cell_at(tx: i32, ty: i32) -> Option<usize> {
        if tx >= BX && tx < BX + (N as i32) * CELL && ty >= BY && ty < BY + (N as i32) * CELL {
            let c = ((tx - BX) / CELL) as usize;
            let r = ((ty - BY) / CELL) as usize;
            Some(r * N + c)
        } else {
            None
        }
    }

    fn check_win(&mut self) -> bool {
        let revealed = self.rev.iter().filter(|&&b| b).count();
        if revealed == CELLS - self.mine_count() {
            self.state = 1;
            true
        } else {
            false
        }
    }

    fn dig_cell(&mut self, idx: usize) -> HapticCue {
        if self.flag[idx] {
            return HapticCue::None;
        }
        self.dirty = true;

        // Pro Minesweeper chord-reveal: tapping a revealed number whose adjacent flags match reveals neighbors
        if self.rev[idx] {
            let need = self.adj[idx];
            if need == 0 {
                return HapticCue::None;
            }
            let r = (idx / N) as i32;
            let c = (idx % N) as i32;
            let mut flags = 0u8;
            for dr in -1i32..=1 {
                for dc in -1i32..=1 {
                    let nr = r + dr;
                    let nc = c + dc;
                    if nr >= 0 && nc >= 0 && nr < N as i32 && nc < N as i32 {
                        if self.flag[nr as usize * N + nc as usize] {
                            flags += 1;
                        }
                    }
                }
            }
            if flags != need {
                return HapticCue::None;
            }
            for dr in -1i32..=1 {
                for dc in -1i32..=1 {
                    let nr = r + dr;
                    let nc = c + dc;
                    if nr >= 0 && nc >= 0 && nr < N as i32 && nc < N as i32 {
                        let ni = nr as usize * N + nc as usize;
                        if !self.rev[ni] && !self.flag[ni] {
                            if self.mine[ni] {
                                self.state = 2;
                                for i in 0..CELLS {
                                    if self.mine[i] {
                                        self.rev[i] = true;
                                    }
                                }
                                return HapticCue::Fail;
                            }
                            self.flood_reveal(ni);
                        }
                    }
                }
            }
            return if self.check_win() { HapticCue::Score } else { HapticCue::Tap };
        }

        if !self.seeded {
            self.seed_board(idx);
        }
        if self.mine[idx] {
            self.state = 2;
            for i in 0..CELLS {
                if self.mine[i] {
                    self.rev[i] = true;
                }
            }
            return HapticCue::Fail;
        }
        self.flood_reveal(idx);
        if self.check_win() {
            HapticCue::Score
        } else {
            HapticCue::Tap
        }
    }

    pub fn step(&mut self, input: &InputFrame) -> HapticCue {
        let tx = input.touch_x as i32;
        let ty = input.touch_y as i32;

        if input.touch_just_pressed {
            self.hold_cell = None;
            self.hold_ms = 0;
            self.hold_fired = false;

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

            if let Some(idx) = Self::cell_at(tx, ty) {
                self.hold_cell = Some(idx);
            }
        }

        // Gesture-first long-press to flag/unflag a covered cell (zero mode switch required!)
        if input.touch_down && self.state == 0 && !self.hold_fired {
            if let Some(idx) = self.hold_cell {
                if Self::cell_at(tx, ty) == Some(idx) && !self.rev[idx] {
                    self.hold_ms = self.hold_ms.saturating_add(input.dt_ms);
                    if self.hold_ms >= LONG_PRESS_MS {
                        self.hold_fired = true;
                        self.flag[idx] = !self.flag[idx];
                        self.dirty = true;
                        return HapticCue::Bounce;
                    }
                } else {
                    self.hold_cell = None;
                }
            }
        }

        // Short tap release executes dig (or flag in FLAG mode)
        if input.touch_just_released && self.state == 0 {
            let cell = self.hold_cell.take();
            let fired = self.hold_fired;
            self.hold_ms = 0;
            self.hold_fired = false;
            if !fired {
                if let Some(idx) = cell {
                    if self.flag_mode && !self.rev[idx] {
                        self.flag[idx] = !self.flag[idx];
                        self.dirty = true;
                        return HapticCue::Tap;
                    }
                    return self.dig_cell(idx);
                }
            }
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

        for r in 0..N {
            for c in 0..N {
                let idx = r * N + c;
                let x0 = BX + (c as i32) * CELL + 2;
                let y0 = BY + (r as i32) * CELL + 2;
                let s = CELL - 4;
                if self.rev[idx] {
                    surf.card(Area::new(x0, y0, x0 + s, y0 + s), 6, skin.bg);
                    surf.fill(Area::new(x0 + 2, y0 + s - 1, x0 + s - 2, y0 + s), skin.surface);
                    if self.mine[idx] {
                        surf.disc_aa((x0 + s / 2, y0 + s / 2), 10, skin.accent);
                    } else if self.adj[idx] > 0 {
                        let col = if self.adj[idx] >= 3 { skin.ink } else { skin.muted };
                        surf.number_centered(x0 + s / 2, y0 + 13, 2, col, self.adj[idx] as u32);
                    }
                } else {
                    surf.card(Area::new(x0, y0, x0 + s, y0 + s), 8, skin.surface);
                    if self.flag[idx] {
                        let fx = x0 + s / 2;
                        let fy = y0 + s / 2;
                        surf.fill(Area::new(fx - 1, fy - 10, fx + 1, fy + 10), skin.ink);
                        surf.fill(Area::new(fx + 1, fy - 10, fx + 10, fy - 1), skin.accent);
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

        // Return None so `surf.dirty` is preserved intact for `shell.rs` to flush!
        None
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
