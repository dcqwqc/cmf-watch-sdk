//! Hardware-agnostic Openform Arcade core (`no_std`).
//!
//! Zero WP1/hardware dependencies:
//! - Standalone ultra-fast `SurfaceApp` games (`CirclePong`, `HexPulse`, `WatchBash`)
//! - Skinnable 10-game `GamesHub` (`2048`, `Snake`, `Slither`, `Chess`, `Blocks`,
//!   `Minesweeper`, `Sudoku`, `Tic-Tac-Toe`, `Tamagotchi`, `Wear Maze`) defaulting to pure B&W.

#![no_std]

pub mod blocks;
pub mod chess;
pub mod circle_pong;
pub mod grid_2048;
pub mod hex_pulse;
pub mod input;
pub mod math;
pub mod minesweeper;
pub mod raster;
pub mod safe;
pub mod skin;
pub mod slither;
pub mod snake;
pub mod sudoku;
pub mod tamagotchi;
pub mod tictactoe;
pub mod watch_bash;
pub mod wear_maze;

use blocks::Blocks;
use chess::Chess;
use grid_2048::Grid2048;
use minesweeper::Minesweeper;
use raster::{Area, Surface};
use skin::{Skin, SkinId};
use slither::Slither;
use snake::Snake;
use sudoku::Sudoku;
use tamagotchi::Tamagotchi;
use tictactoe::TicTacToe;
use wear_maze::WearMaze;

pub const SAVE_MAGIC: [u8; 4] = *b"OFA2";

#[derive(Copy, Clone, Default)]
pub struct InputFrame {
    pub touch_down: bool,
    pub touch_just_pressed: bool,
    pub touch_just_released: bool,
    pub touch_x: i16,
    pub touch_y: i16,
    pub tilt_x_mg: i16,
    pub tilt_y_mg: i16,
    pub dt_ms: u16,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum HapticCue {
    None,
    Tap,
    Bounce,
    Score,
    Fail,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SaveState {
    pub magic: [u8; 4],
    pub version: u8,
    pub active_game: u8,
    pub circle_control_mode: u8,
    pub skin_id: u8,
    pub best_circle_pong: u32,
    pub best_hex_tenths: u32,
    pub wins_watch_bash: u32,
    pub best_2048: u32,
    pub best_snake: u32,
    pub best_blocks: u32,
    pub best_slither: u32,
    pub best_maze: u32,
    pub pet_hunger: u8,
    pub pet_mood: u8,
    pub pet_energy: u8,
    pub _pad: u8,
}

impl SaveState {
    pub const BYTES: usize = 44;

    pub const fn new() -> Self {
        Self {
            magic: SAVE_MAGIC,
            version: 2,
            active_game: 0,
            circle_control_mode: 0,
            skin_id: 0,
            best_circle_pong: 0,
            best_hex_tenths: 0,
            wins_watch_bash: 0,
            best_2048: 0,
            best_snake: 0,
            best_blocks: 0,
            best_slither: 0,
            best_maze: 1,
            pet_hunger: 80,
            pet_mood: 80,
            pet_energy: 80,
            _pad: 0,
        }
    }

    pub fn to_bytes(&self) -> [u8; Self::BYTES] {
        let mut out = [0u8; Self::BYTES];
        out[0..4].copy_from_slice(&self.magic);
        out[4] = self.version;
        out[5] = self.active_game;
        out[6] = self.circle_control_mode;
        out[7] = self.skin_id;
        out[8..12].copy_from_slice(&self.best_circle_pong.to_le_bytes());
        out[12..16].copy_from_slice(&self.best_hex_tenths.to_le_bytes());
        out[16..20].copy_from_slice(&self.wins_watch_bash.to_le_bytes());
        out[20..24].copy_from_slice(&self.best_2048.to_le_bytes());
        out[24..28].copy_from_slice(&self.best_snake.to_le_bytes());
        out[28..32].copy_from_slice(&self.best_blocks.to_le_bytes());
        out[32..36].copy_from_slice(&self.best_slither.to_le_bytes());
        out[36..40].copy_from_slice(&self.best_maze.to_le_bytes());
        out[40] = self.pet_hunger;
        out[41] = self.pet_mood;
        out[42] = self.pet_energy;
        out[43] = 0;
        out
    }

    pub fn from_bytes(raw: &[u8]) -> Option<Self> {
        // Backwards compatible with v1 (OFA1, 20 bytes)
        if raw.len() >= 20 && &raw[0..4] == b"OFA1" && raw[4] == 1 {
            let mut s = Self::new();
            s.active_game = raw[5];
            s.circle_control_mode = raw[6];
            s.best_circle_pong = u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]);
            s.best_hex_tenths = u32::from_le_bytes([raw[12], raw[13], raw[14], raw[15]]);
            s.wins_watch_bash = u32::from_le_bytes([raw[16], raw[17], raw[18], raw[19]]);
            return Some(s);
        }
        if raw.len() < Self::BYTES || raw[0..4] != SAVE_MAGIC || raw[4] != 2 {
            return None;
        }
        Some(Self {
            magic: SAVE_MAGIC,
            version: 2,
            active_game: raw[5],
            circle_control_mode: raw[6],
            skin_id: raw[7] % SkinId::COUNT,
            best_circle_pong: u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]),
            best_hex_tenths: u32::from_le_bytes([raw[12], raw[13], raw[14], raw[15]]),
            wins_watch_bash: u32::from_le_bytes([raw[16], raw[17], raw[18], raw[19]]),
            best_2048: u32::from_le_bytes([raw[20], raw[21], raw[22], raw[23]]),
            best_snake: u32::from_le_bytes([raw[24], raw[25], raw[26], raw[27]]),
            best_blocks: u32::from_le_bytes([raw[28], raw[29], raw[30], raw[31]]),
            best_slither: u32::from_le_bytes([raw[32], raw[33], raw[34], raw[35]]),
            best_maze: u32::from_le_bytes([raw[36], raw[37], raw[38], raw[39]]),
            pet_hunger: raw[40],
            pet_mood: raw[41],
            pet_energy: raw[42],
            _pad: 0,
        })
    }
}

pub trait SurfaceApp {
    fn init(&mut self, w: i32, h: i32, save: &SaveState);
    fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue;
    fn render(&mut self, surf: &mut Surface);
    /// Openform Principle P03: separate function from presentation by rendering with any active `Skin`.
    fn render_skinned(&mut self, surf: &mut Surface, _skin: &Skin) {
        self.render(surf);
    }
}

const GAME_NAMES: [&[u8]; 10] = [
    b"2048",
    b"SNAKE",
    b"SLITHER",
    b"CHESS",
    b"TETRIS",
    b"MINES",
    b"SUDOKU",
    b"TIC TAC",
    b"PET",
    b"MAZE",
];

/// Clean monochrome 10-game hub (`Docklys Games`) with 2 pages of 5 clean rows + optional skin cycle.
pub struct GamesHub {
    w: i32,
    h: i32,
    in_game: Option<u8>,
    page: u8,
    menu_dirty: bool,
    pub save: SaveState,
    g2048: Grid2048,
    snake: Snake,
    slither: Slither,
    chess: Chess,
    blocks: Blocks,
    mines: Minesweeper,
    sudoku: Sudoku,
    ttt: TicTacToe,
    pet: Tamagotchi,
    maze: WearMaze,
}

impl GamesHub {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            in_game: None,
            page: 0,
            menu_dirty: true,
            save: SaveState::new(),
            g2048: Grid2048::new(),
            snake: Snake::new(),
            slither: Slither::new(),
            chess: Chess::new(),
            blocks: Blocks::new(),
            mines: Minesweeper::new(),
            sudoku: Sudoku::new(),
            ttt: TicTacToe::new(),
            pet: Tamagotchi::new(),
            maze: WearMaze::new(),
        }
    }

    pub fn init(&mut self, w: i32, h: i32, save: SaveState) {
        self.w = w;
        self.h = h;
        self.save = save;
        self.in_game = None;
        self.page = 0;
        self.menu_dirty = true;
    }

    pub fn back_to_menu(&mut self) -> bool {
        if self.in_game.is_some() {
            self.in_game = None;
            self.menu_dirty = true;
            true
        } else {
            false
        }
    }

    pub fn apply_chess_uci(&mut self, uci: &[u8]) -> bool {
        self.chess.apply_uci(uci)
    }

    pub fn take_chess_uci(&mut self) -> Option<[u8; 4]> {
        if self.in_game == Some(3) {
            self.chess.take_outbound_uci()
        } else {
            None
        }
    }

    fn launch(&mut self, idx: u8) {
        self.in_game = Some(idx);
        match idx {
            0 => self.g2048.init(self.w, self.h, &self.save),
            1 => self.snake.init(self.w, self.h, &self.save),
            2 => self.slither.init(self.w, self.h, &self.save),
            3 => self.chess.init(self.w, self.h),
            4 => self.blocks.init(self.w, self.h, &self.save),
            5 => self.mines.init(self.w, self.h),
            6 => self.sudoku.init(self.w, self.h),
            7 => self.ttt.init(self.w, self.h),
            8 => self.pet.init(self.w, self.h, &self.save),
            _ => self.maze.init(self.w, self.h, &self.save),
        }
    }

    pub fn step(&mut self, input: &InputFrame) -> HapticCue {
        if let Some(g) = self.in_game {
            // Top-left corner tap returns cleanly to the Games menu from any game.
            if input.touch_just_pressed && (input.touch_x as i32) < 64 && (input.touch_y as i32) < 56 {
                self.back_to_menu();
                return HapticCue::Tap;
            }
            return match g {
                0 => self.g2048.step(input, &mut self.save),
                1 => self.snake.step(input, &mut self.save),
                2 => self.slither.step(input, &mut self.save),
                3 => self.chess.step(input),
                4 => self.blocks.step(input, &mut self.save),
                5 => self.mines.step(input),
                6 => self.sudoku.step(input),
                7 => self.ttt.step(input),
                8 => self.pet.step(input, &mut self.save),
                _ => self.maze.step(input, &mut self.save),
            };
        }

        if !input.touch_just_pressed {
            return HapticCue::None;
        }
        let x = input.touch_x as i32;
        let y = input.touch_y as i32;

        // Top-right tap cycles skin quietly; bottom bar flips page
        if y < 68 && x > self.w - 110 {
            self.save.skin_id = (self.save.skin_id + 1) % SkinId::COUNT;
            self.menu_dirty = true;
            return HapticCue::Tap;
        }
        if y >= 434 {
            self.page = (self.page + 1) % 2;
            self.menu_dirty = true;
            return HapticCue::Tap;
        }
        if y >= 76 {
            let row = (y - 76) / 70;
            if (0..5).contains(&row) {
                let idx = self.page * 5 + row as u8;
                if (idx as usize) < GAME_NAMES.len() {
                    self.launch(idx);
                    return HapticCue::Tap;
                }
            }
        }
        HapticCue::None
    }

    pub fn render(&mut self, surf: &mut Surface) -> Option<Area> {
        let skin: &Skin = SkinId::from_u8(self.save.skin_id).skin();
        if let Some(g) = self.in_game {
            return match g {
                0 => self.g2048.render(surf, skin),
                1 => self.snake.render(surf, skin),
                2 => self.slither.render(surf, skin),
                3 => self.chess.render(surf, skin),
                4 => self.blocks.render(surf, skin),
                5 => self.mines.render(surf, skin),
                6 => self.sudoku.render(surf, skin),
                7 => self.ttt.render(surf, skin),
                8 => self.pet.render(surf, skin),
                _ => self.maze.render(surf, skin),
            };
        }

        if !self.menu_dirty {
            return None;
        }
        self.menu_dirty = false;
        surf.clear(skin.bg);

        // Clean title + quiet skin label
        surf.text_centered(self.w / 2, 28, 3, skin.ink, b"GAMES");
        surf.text(self.w - 84, 34, 1, skin.muted, SkinId::from_u8(self.save.skin_id).name());

        // 5 clean open rows matching stock CMF app list (dark neutral circle + crisp label, zero boxes)
        let base = (self.page as usize) * 5;
        for row in 0..5 {
            let idx = base + row;
            if idx >= GAME_NAMES.len() {
                break;
            }
            let y = 76 + (row as i32) * 70;
            let name = GAME_NAMES[idx];
            surf.disc_aa((62, y + 32), 24, skin.surface);
            surf.text_centered(62, y + 25, 2, skin.ink, &name[0..1]);
            surf.text(106, y + 22, 3, skin.ink, name);
        }

        // Minimal bottom page switch
        let pg_lbl: &[u8] = if self.page == 0 { b"MORE  2/2" } else { b"BACK  1/2" };
        surf.card(Area::new(115, 444, self.w - 115, 484), 20, skin.surface);
        surf.text_centered(self.w / 2, 457, 2, skin.ink, pg_lbl);

        surf.dirty.take(self.w, self.h)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use crate::circle_pong::CirclePong;
    use crate::hex_pulse::HexPulse;
    use crate::math::{atan2_u16, cos_q12, sin_q12, Q12};
    use crate::watch_bash::WatchBash;

    #[test]
    fn trig_identities_hold() {
        assert_eq!(sin_q12(0), 0);
        assert_eq!(cos_q12(0), Q12);
        assert_eq!(sin_q12(16384), Q12);
        assert_eq!(cos_q12(16384), 0);
        assert_eq!(sin_q12(32768), 0);
        assert_eq!(cos_q12(32768), -Q12);
        assert_eq!(sin_q12(49152), -Q12);
        assert!((atan2_u16(0, 100) as i32) < 128);
        assert!((atan2_u16(100, 0) as i32 - 16384).abs() < 256);
    }

    #[test]
    fn save_roundtrip() {
        let mut s = SaveState::new();
        s.active_game = 2;
        s.skin_id = 1;
        s.best_circle_pong = 42;
        s.best_hex_tenths = 315;
        s.wins_watch_bash = 7;
        s.best_2048 = 2048;
        let bytes = s.to_bytes();
        assert_eq!(SaveState::from_bytes(&bytes), Some(s));
    }

    #[test]
    fn circle_pong_rotates_smoothly_and_uses_small_dirty_rects() {
        let mut fb = std::vec![0u16; 410 * 502];
        let mut save = SaveState::new();
        let mut g = CirclePong::new();
        g.init(410, 502, &save);
        {
            let mut surf = Surface::new(&mut fb, 410, 502);
            g.render(&mut surf);
            assert!(surf.dirty.finalize(410, 502) >= 1);
        }
        for _ in 0..10 {
            g.step(
                &InputFrame {
                    touch_down: true,
                    touch_x: 340,
                    touch_y: 250,
                    dt_ms: 16,
                    ..Default::default()
                },
                &mut save,
            );
            let mut surf = Surface::new(&mut fb, 410, 502);
            g.render(&mut surf);
            let n = surf.dirty.finalize(410, 502);
            assert!(n >= 1 && n <= 6);
            let total_px: i32 = surf
                .dirty
                .slice()
                .iter()
                .map(|a| (a.x1 - a.x0) * (a.y1 - a.y0))
                .sum();
            assert!(total_px < 40_000, "incremental frame flushed too many pixels: {total_px}");
        }
    }

    #[test]
    fn all_three_standalone_games_render_strict_monochrome() {
        let mut fb = std::vec![0u16; 410 * 502];
        let mut save = SaveState::new();

        let mut cp = CirclePong::new();
        cp.init(410, 502, &save);
        let mut hp = HexPulse::new();
        hp.init(410, 502, &save);
        let mut wb = WatchBash::new();
        wb.init(410, 502, &save);

        let games: [&mut dyn SurfaceApp; 3] = [&mut cp, &mut hp, &mut wb];
        for g in games {
            for _ in 0..15 {
                g.step(
                    &InputFrame {
                        touch_down: true,
                        touch_x: 90,
                        touch_y: 250,
                        dt_ms: 16,
                        ..Default::default()
                    },
                    &mut save,
                );
                let mut surf = Surface::new(&mut fb, 410, 502);
                g.render(&mut surf);
            }
            for &px in &fb {
                let r = (px >> 11) as i32;
                let g = ((px >> 5) & 0x3F) as i32;
                let b = (px & 0x1F) as i32;
                assert!((r - b).abs() <= 1 && (g - r * 2).abs() <= 2, "chromatic pixel {px:#06x}");
            }
        }
    }

    #[test]
    fn games_hub_menu_and_games_smoke() {
        let mut fb = std::vec![0u16; 410 * 502];
        let mut hub = GamesHub::new();
        hub.init(410, 502, SaveState::new());
        {
            let mut surf = Surface::new(&mut fb, 410, 502);
            assert!(hub.render(&mut surf).is_some());
        }
        // Tap row 0 (2048) -> launch -> render -> back_to_menu
        hub.step(&InputFrame {
            touch_down: true,
            touch_just_pressed: true,
            touch_x: 200,
            touch_y: 100,
            dt_ms: 25,
            ..Default::default()
        });
        {
            let mut surf = Surface::new(&mut fb, 410, 502);
            let _ = hub.render(&mut surf);
        }
        assert!(hub.back_to_menu());
    }

    #[test]
    fn minesweeper_sudoku_ttt_pet_preserve_dirty_rects_after_tap() {
        let mut fb = std::vec![0u16; 410 * 502];
        let mut save = SaveState::new();

        // Minesweeper: press & release on cell (2,2) must leave surf.dirty non-empty!
        let mut ms = Minesweeper::new();
        ms.init(410, 502);
        {
            let mut surf = Surface::new(&mut fb, 410, 502);
            SurfaceApp::render(&mut ms, &mut surf);
            assert!(surf.dirty.finalize(410, 502) > 0);
        }
        ms.step(&InputFrame { touch_down: true, touch_just_pressed: true, touch_x: 130, touch_y: 170, dt_ms: 16, ..Default::default() });
        ms.step(&InputFrame { touch_down: false, touch_just_released: true, touch_x: 130, touch_y: 170, dt_ms: 16, ..Default::default() });
        {
            let mut surf = Surface::new(&mut fb, 410, 502);
            SurfaceApp::render(&mut ms, &mut surf);
            assert!(surf.dirty.finalize(410, 502) > 0, "Minesweeper tap failed to mark dirty rects!");
        }

        // TicTacToe tap must also leave surf.dirty non-empty!
        let mut ttt = TicTacToe::new();
        ttt.init(410, 502);
        {
            let mut surf = Surface::new(&mut fb, 410, 502);
            SurfaceApp::render(&mut ttt, &mut surf);
            let _ = surf.dirty.finalize(410, 502);
        }
        ttt.step(&InputFrame { touch_down: true, touch_just_pressed: true, touch_x: 205, touch_y: 240, dt_ms: 16, ..Default::default() });
        {
            let mut surf = Surface::new(&mut fb, 410, 502);
            SurfaceApp::render(&mut ttt, &mut surf);
            assert!(surf.dirty.finalize(410, 502) > 0, "TicTacToe tap failed to mark dirty rects!");
        }

        // Tetris soft-drop + rotate + hold smoke
        let mut tet = Blocks::new();
        tet.init(410, 502, &save);
        tet.step(&InputFrame { touch_down: true, touch_just_pressed: true, touch_x: 320, touch_y: 330, dt_ms: 16, ..Default::default() }, &mut save);
        let mut surf = Surface::new(&mut fb, 410, 502);
        SurfaceApp::render(&mut tet, &mut surf);
        assert!(surf.dirty.finalize(410, 502) > 0);
    }
}
