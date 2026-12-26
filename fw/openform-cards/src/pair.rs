use crate::draw::{self, Align};
use crate::random::{Pool, MEASURED, MEASURED_SAMPLES, NEEDED};
use crate::raster::{Area, Surface};
use crate::{tokens, HEIGHT, WIDTH};
use qrcodegen_no_heap::{QrCode, QrCodeEcc, Version};

pub const SECRET: usize = 16;
pub const TEXT: usize = PREFIX.len() + 2 * SECRET;
const PREFIX: &[u8; 5] = b"OFW1:";
const CODE_MS: u32 = 120_000;
const IDLE_MS: u32 = 180_000;
const CODES: u8 = 5;
const MODULE: i32 = 12;
const LARGEST: Version = Version::new(2);
const BAR: Area = Area { x0: 45, y0: 300, x1: 365, y1: 316 };

#[derive(Copy, Clone, PartialEq)]
pub enum Stage {
    Closed,
    Collect,
    Code,
    Measure,
}

pub struct Pairing {
    pub stage: Stage,
    pub pool: Pool,
    secret: [u8; SECRET],
    pub left_ms: u32,
    codes: u8,
    pub tries: u8,
}

impl Pairing {
    pub const CLOSED: Pairing =
        Pairing { stage: Stage::Closed, pool: Pool::EMPTY, secret: [0; SECRET], left_ms: 0, codes: 0, tries: 0 };

    pub fn open(stage: Stage) -> Pairing {
        Pairing { stage, left_ms: IDLE_MS, ..Pairing::CLOSED }
    }

    pub fn secret(&self) -> Option<&[u8; SECRET]> {
        (self.stage == Stage::Code).then_some(&self.secret)
    }

    pub fn text(&self) -> Option<[u8; TEXT]> {
        let secret = self.secret()?;
        let mut out = [0; TEXT];
        out[..PREFIX.len()].copy_from_slice(PREFIX);
        for (i, byte) in secret.iter().enumerate() {
            let at = PREFIX.len() + 2 * i;
            out[at] = b"0123456789ABCDEF"[(byte >> 4) as usize];
            out[at + 1] = b"0123456789ABCDEF"[(byte & 15) as usize];
        }
        Some(out)
    }

    fn new_code(&mut self) {
        let drawn = self.pool.take(b"openform pool code");
        self.secret.copy_from_slice(&drawn[..SECRET]);
        (self.stage, self.left_ms) = (Stage::Code, CODE_MS);
        self.codes += 1;
    }

    pub fn touch(&mut self, pressed: bool, began: bool, x: i32, y: i32, clock: u32) -> bool {
        let before = self.pool.bits;
        self.pool.sample(pressed, began, x, y, clock);
        match self.stage {
            Stage::Collect => {
                self.left_ms = IDLE_MS;
                if self.pool.bits >= NEEDED {
                    self.new_code();
                    return true;
                }
                self.pool.bits / 4 != before / 4
            }
            Stage::Measure => self.pool.bits / 16 != before / 16,
            _ => false,
        }
    }

    pub fn measured(&self) -> bool {
        self.stage == Stage::Measure
            && (self.pool.bits >= MEASURED || self.pool.samples >= MEASURED_SAMPLES || self.left_ms == 0)
    }

    pub fn tick(&mut self, ms: u32) -> bool {
        self.pool.tick(ms);
        self.left_ms = self.left_ms.saturating_sub(ms);
        if self.left_ms > 0 || self.stage == Stage::Measure {
            return false;
        }
        if self.stage == Stage::Code && self.codes < CODES {
            self.new_code();
        } else {
            *self = Pairing::CLOSED;
        }
        true
    }

    pub fn render(&self, s: &mut Surface) {
        let screen = Area::new(0, 0, WIDTH, HEIGHT);
        if let Some(text) = self.text() {
            s.fill(screen, tokens::INK);
            code(s, core::str::from_utf8(&text).unwrap_or(""));
            return;
        }
        let (title, needed) = match self.stage {
            Stage::Measure => ("Keep moving to measure", MEASURED),
            _ => ("Move your finger", NEEDED),
        };
        s.fill(screen, tokens::CANVAS);
        draw::text(s, Area::new(24, 236, WIDTH - 24, 266), tokens::INK, 1, Align::Center, title);
        draw::rect(s, BAR, tokens::PLATE, 8);
        let done = (BAR.x1 - BAR.x0) * self.pool.bits.min(needed) as i32 / needed as i32;
        if done > 0 {
            draw::rect(s, Area::new(BAR.x0, BAR.y0, BAR.x0 + done, BAR.y1), tokens::INK, 8);
        }
    }
}

fn code(s: &mut Surface, text: &str) {
    let mut scratch = [0; LARGEST.buffer_len()];
    let mut out = [0; LARGEST.buffer_len()];
    let Ok(qr) = QrCode::encode_text(text, &mut scratch, &mut out, QrCodeEcc::Medium, Version::MIN, LARGEST, None, true)
    else {
        return;
    };
    let side = qr.size() * MODULE;
    let (left, top) = ((WIDTH - side) / 2, (HEIGHT - side) / 2);
    for y in 0..qr.size() {
        for x in 0..qr.size() {
            if qr.get_module(x, y) {
                let (x0, y0) = (left + x * MODULE, top + y * MODULE);
                s.fill(Area::new(x0, y0, x0 + MODULE, y0 + MODULE), tokens::ON_MARK);
            }
        }
    }
}
