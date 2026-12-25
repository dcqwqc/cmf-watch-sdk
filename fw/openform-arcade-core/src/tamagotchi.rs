//! Docklys Pet (Tamagotchi) — minimalist monochrome geometric companion with animated breathing,
//! blinking, hopping, Hunger/Mood/Energy bars, Feed/Play/Sleep actions, and persistent `SaveState`.

use crate::raster::{Area, Surface};
use crate::safe::EDGE_LEFT;
use crate::skin::{Skin, SKIN_MONOCHROME};
use crate::{HapticCue, InputFrame, SaveState, SurfaceApp};

pub struct Tamagotchi {
    w: i32,
    h: i32,
    hunger: u8, // 0..=100 (100 = full)
    mood: u8,   // 0..=100
    energy: u8, // 0..=100
    sleeping: bool,
    hop_ticks: u8,
    frame: u32,
    decay_ms: u32,
    dirty: bool,
}

impl Tamagotchi {
    pub const fn new() -> Self {
        Self {
            w: 410,
            h: 502,
            hunger: 80,
            mood: 80,
            energy: 85,
            sleeping: false,
            hop_ticks: 0,
            frame: 0,
            decay_ms: 0,
            dirty: true,
        }
    }

    pub fn init(&mut self, w: i32, h: i32, save: &SaveState) {
        self.w = w;
        self.h = h;
        self.hunger = save.pet_hunger.clamp(5, 100);
        self.mood = save.pet_mood.clamp(5, 100);
        self.energy = save.pet_energy.clamp(5, 100);
        self.sleeping = false;
        self.dirty = true;
    }

    fn sync_save(&self, save: &mut SaveState) {
        save.pet_hunger = self.hunger;
        save.pet_mood = self.mood;
        save.pet_energy = self.energy;
    }

    pub fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue {
        self.frame = self.frame.wrapping_add(1);
        if self.hop_ticks > 0 {
            self.hop_ticks -= 1;
            self.dirty = true;
        } else if self.frame % 14 == 0 {
            self.dirty = true;
        }

        // Gentle life tick every 6 seconds while open
        self.decay_ms = self.decay_ms.saturating_add(input.dt_ms as u32);
        if self.decay_ms >= 6000 {
            self.decay_ms = 0;
            if self.sleeping {
                self.energy = (self.energy + 6).min(100);
                self.hunger = self.hunger.saturating_sub(1);
            } else {
                self.hunger = self.hunger.saturating_sub(2);
                self.mood = self.mood.saturating_sub(1);
                self.energy = self.energy.saturating_sub(1);
            }
            self.sync_save(save);
            self.dirty = true;
        }

        if !input.touch_just_pressed {
            return HapticCue::None;
        }
        let tx = input.touch_x as i32;
        let ty = input.touch_y as i32;

        // Tapping the pet itself pets it (+mood)
        if ty >= 130 && ty <= 350 {
            self.sleeping = false;
            self.mood = (self.mood + 8).min(100);
            self.hop_ticks = 12;
            self.sync_save(save);
            self.dirty = true;
            return HapticCue::Tap;
        }

        // Bottom 3 actions: FEED | PLAY | SLEEP
        if ty >= 420 {
            let third = self.w / 3;
            if tx < third {
                self.sleeping = false;
                self.hunger = (self.hunger + 22).min(100);
                self.hop_ticks = 10;
                self.sync_save(save);
                self.dirty = true;
                return HapticCue::Score;
            } else if tx < third * 2 {
                self.sleeping = false;
                if self.energy >= 12 {
                    self.mood = (self.mood + 24).min(100);
                    self.energy = self.energy.saturating_sub(10);
                    self.hunger = self.hunger.saturating_sub(6);
                    self.hop_ticks = 16;
                    self.sync_save(save);
                    self.dirty = true;
                    return HapticCue::Score;
                }
                return HapticCue::Fail;
            } else {
                self.sleeping = !self.sleeping;
                self.sync_save(save);
                self.dirty = true;
                return HapticCue::Tap;
            }
        }

        HapticCue::None
    }

    fn draw_bar(surf: &mut Surface, x: i32, y: i32, w: i32, label: &[u8], val: u8, skin: &Skin) {
        surf.text(x, y, 1, skin.muted, label);
        surf.card(Area::new(x, y + 12, x + w, y + 20), 4, skin.surface);
        let fill_w = ((w * val as i32) / 100).max(6);
        surf.card(Area::new(x, y + 12, x + fill_w, y + 20), 4, skin.ink);
    }

    pub fn render(&mut self, surf: &mut Surface, skin: &Skin) -> Option<Area> {
        if !self.dirty {
            return None;
        }
        self.dirty = false;
        surf.clear(skin.bg);

        // Minimal 3-stat strip inside rounded top safe bounds (x=76..334, y=24)
        Self::draw_bar(surf, EDGE_LEFT, 24, 78, b"FOOD", self.hunger, skin);
        Self::draw_bar(surf, EDGE_LEFT + 88, 24, 78, b"MOOD", self.mood, skin);
        Self::draw_bar(surf, EDGE_LEFT + 176, 24, 78, b"NRG", self.energy, skin);

        // Clean breathing/hopping geometric companion in center
        let cx = self.w / 2;
        let breath = if (self.frame / 18) & 1 == 0 { 0 } else { 3 };
        let hop = if self.hop_ticks > 0 {
            let t = self.hop_ticks as i32;
            -((t * (16 - t)) / 3).max(0)
        } else {
            0
        };
        let cy = 244 + breath + hop;

        // Ground shadow hairline
        surf.card(Area::new(cx - 54, 338, cx + 54, 344), 3, skin.surface);

        // Cute minimalist capsule body + ears
        surf.disc_aa((cx - 42, cy - 68), 18, skin.ink);
        surf.disc_aa((cx + 42, cy - 68), 18, skin.ink);
        surf.disc_aa((cx - 42, cy - 68), 10, skin.surface);
        surf.disc_aa((cx + 42, cy - 68), 10, skin.surface);
        surf.card(Area::new(cx - 68, cy - 62, cx + 68, cy + 72), 54, skin.ink);

        // Face inside capsule
        let blink = (self.frame % 90) < 4;
        if self.sleeping || blink {
            surf.fill(Area::new(cx - 34, cy - 10, cx - 14, cy - 6), skin.bg);
            surf.fill(Area::new(cx + 14, cy - 10, cx + 34, cy - 6), skin.bg);
            if self.sleeping {
                surf.text(cx + 76, cy - 76, 2, skin.muted, b"Z");
                surf.text(cx + 92, cy - 96, 1, skin.muted, b"Z");
            }
        } else {
            surf.disc_aa((cx - 24, cy - 10), 8, skin.bg);
            surf.disc_aa((cx + 24, cy - 10), 8, skin.bg);
            surf.disc_aa((cx - 21, cy - 13), 2, skin.ink);
            surf.disc_aa((cx + 27, cy - 13), 2, skin.ink);
        }

        // Mouth reflects mood
        if self.mood >= 50 && !self.sleeping {
            surf.curve_q(
                ((cx - 14) * 4, (cy + 14) * 4),
                (cx * 4, (cy + 28) * 4),
                ((cx + 14) * 4, (cy + 14) * 4),
                7,
                skin.bg,
            );
        } else {
            surf.fill(Area::new(cx - 10, cy + 18, cx + 10, cy + 22), skin.bg);
        }

        // Corner-safe bottom 3 pills inside x=66..344, y=422..462
        let by = 422;
        let pw = 86;
        let gap = 10;
        let sx = (self.w - (3 * pw + 2 * gap)) / 2;
        let labels: [&[u8]; 3] = [b"FEED", b"PLAY", if self.sleeping { b"WAKE" } else { b"NAP" }];
        for i in 0..3 {
            let x0 = sx + i * (pw + gap);
            let active = i == 2 && self.sleeping;
            surf.card(
                Area::new(x0, by, x0 + pw, by + 40),
                20,
                if active { skin.accent } else { skin.surface },
            );
            surf.text_centered(
                x0 + pw / 2,
                by + 13,
                2,
                if active { skin.accent_ink } else { skin.ink },
                labels[i as usize],
            );
        }

        surf.dirty.take(self.w, self.h)
    }
}

impl SurfaceApp for Tamagotchi {
    fn init(&mut self, w: i32, h: i32, save: &SaveState) {
        Tamagotchi::init(self, w, h, save);
    }

    fn step(&mut self, input: &InputFrame, save: &mut SaveState) -> HapticCue {
        Tamagotchi::step(self, input, save)
    }

    fn render(&mut self, surf: &mut Surface) {
        let _ = Tamagotchi::render(self, surf, &SKIN_MONOCHROME);
    }
}
