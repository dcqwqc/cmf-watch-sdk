use crate::draw::{self, Align};
use crate::raster::{Area, Surface};
use crate::seal::{CODE, SALT, TAG};
use crate::{tokens, HEIGHT, WIDTH};

pub const SYMBOLS: &[u8; 16] = b"23456789ACEHKPTX";
pub const START: usize = 1 + SALT + TAG;
const LEFT: i32 = 37;
const TOP: i32 = 136;
const CELL: (i32, i32) = (84, 72);
const GAP: i32 = 4;
const DELETE: Area = Area { x0: 135, y0: 428, x1: 275, y1: 474 };
const GROUPS: usize = CODE / 4;

pub struct Pad {
    pub open: bool,
    pub code: [u8; CODE],
    pub count: usize,
    pub salt: [u8; SALT],
    pub proof: [u8; TAG],
}

impl Pad {
    pub const CLOSED: Pad =
        Pad { open: false, code: [0; CODE], count: 0, salt: [0; SALT], proof: [0; TAG] };

    pub fn start(message: &[u8]) -> Option<Pad> {
        let mut pad = Pad { open: true, ..Pad::CLOSED };
        if message.len() != START {
            return None;
        }
        pad.salt.copy_from_slice(&message[1..=SALT]);
        pad.proof.copy_from_slice(&message[1 + SALT..]);
        Some(pad)
    }

    pub fn press(&mut self, x: i32, y: i32) -> bool {
        if (DELETE.x0..DELETE.x1).contains(&x) && (DELETE.y0..DELETE.y1).contains(&y) {
            self.count = self.count.saturating_sub(1);
            self.code[self.count] = 0;
            return true;
        }
        let (column, row) = ((x - LEFT).div_euclid(CELL.0), (y - TOP).div_euclid(CELL.1));
        if !(0..4).contains(&column) || !(0..4).contains(&row) || self.count == CODE {
            return false;
        }
        self.code[self.count] = SYMBOLS[(row * 4 + column) as usize];
        self.count += 1;
        true
    }

    pub fn render(&self, s: &mut Surface) {
        s.fill(Area::new(0, 0, WIDTH, HEIGHT), tokens::CANVAS);
        let title = Area::new(100, 34, WIDTH - 100, 58);
        draw::text(s, title, tokens::MUTED, 1, Align::Center, "Code from Openform");
        let mut shown = [b' '; CODE + GROUPS - 1];
        for i in 0..CODE {
            shown[i + i / 4] = if i < self.count { self.code[i] } else { b'-' };
        }
        let text = core::str::from_utf8(&shown).unwrap_or("");
        draw::text(s, Area::new(16, 86, WIDTH - 16, 116), tokens::INK, 2, Align::Center, text);
        for (i, symbol) in SYMBOLS.iter().enumerate() {
            let (x, y) = (LEFT + i as i32 % 4 * CELL.0, TOP + i as i32 / 4 * CELL.1);
            let cell = Area::new(x + GAP, y + GAP, x + CELL.0 - GAP, y + CELL.1 - GAP);
            draw::rect(s, cell, tokens::PLATE, 16);
            let label = Area::new(cell.x0, y + 18, cell.x1, y + 54);
            draw::text(s, label, tokens::INK, 3, Align::Center, core::str::from_utf8(&[*symbol]).unwrap_or(""));
        }
        draw::rect(s, DELETE, tokens::PLATE, 23);
        let label = Area::new(DELETE.x0, DELETE.y0 + 11, DELETE.x1, DELETE.y0 + 35);
        draw::text(s, label, tokens::INK, 1, Align::Center, "Delete");
    }
}
