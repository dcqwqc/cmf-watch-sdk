use sha2::{Digest, Sha256};

pub const NEEDED: u16 = 128;
pub const MEASURED: u16 = 512;
pub const MEASURED_SAMPLES: u16 = 4096;
pub const REPORT: usize = 16;
const MOVED: i32 = 4;
const CHANGED: i32 = 2;
const BUCKETS: usize = 64;

pub struct Pool {
    state: [u8; 32],
    pub bits: u16,
    pub samples: u16,
    moved: u16,
    last: (i32, i32),
    step: (i32, i32),
    down: bool,
    clock: u32,
    pub ms: u32,
    turns: [u16; BUCKETS],
    ticks: [u16; BUCKETS],
}

impl Pool {
    pub const EMPTY: Pool = Pool {
        state: [0; 32],
        bits: 0,
        samples: 0,
        moved: 0,
        last: (0, 0),
        step: (0, 0),
        down: false,
        clock: 0,
        ms: 0,
        turns: [0; BUCKETS],
        ticks: [0; BUCKETS],
    };

    fn absorb(&mut self, label: &[u8], data: &[u8]) {
        self.state = Sha256::new().chain_update(label).chain_update(self.state).chain_update(data).finalize().into();
    }

    pub fn sample(&mut self, pressed: bool, began: bool, x: i32, y: i32, clock: u32) {
        let mut data = [0; 17];
        data[0] = pressed as u8;
        data[1..5].copy_from_slice(&x.to_le_bytes());
        data[5..9].copy_from_slice(&y.to_le_bytes());
        data[9..13].copy_from_slice(&clock.to_le_bytes());
        data[13..].copy_from_slice(&self.ms.to_le_bytes());
        self.absorb(b"openform pool sample", &data);
        self.samples = self.samples.saturating_add(1);
        let tick = clock.wrapping_sub(self.clock) as usize % BUCKETS;
        self.ticks[tick] = self.ticks[tick].saturating_add(1);
        self.clock = clock;
        if began || !self.down {
            (self.last, self.step, self.down) = ((x, y), (0, 0), pressed);
            return;
        }
        self.down = pressed;
        let step = (x - self.last.0, y - self.last.1);
        if !pressed || (step.0.abs() < MOVED && step.1.abs() < MOVED) {
            return;
        }
        let turn = (step.0 - self.step.0, step.1 - self.step.1);
        let bucket = ((turn.0.clamp(-4, 3) + 4) * 8 + turn.1.clamp(-4, 3) + 4) as usize;
        self.turns[bucket] = self.turns[bucket].saturating_add(1);
        self.moved = self.moved.saturating_add(1);
        if turn.0.abs() >= CHANGED || turn.1.abs() >= CHANGED {
            self.bits = self.bits.saturating_add(1);
        }
        (self.last, self.step) = ((x, y), step);
    }

    pub fn tick(&mut self, ms: u32) {
        if self.down {
            self.ms = self.ms.saturating_add(ms);
        }
    }

    pub fn take(&mut self, label: &[u8]) -> [u8; 32] {
        let out = Sha256::new().chain_update(label).chain_update(self.state).finalize().into();
        self.absorb(b"openform pool next", label);
        out
    }

    pub fn report(&self) -> [u8; REPORT] {
        let mut out = [0; REPORT];
        let top = |h: &[u16]| h.iter().copied().max().unwrap_or(0);
        let used = |h: &[u16]| h.iter().filter(|&&n| n > 0).count() as u8;
        out[0..2].copy_from_slice(&self.samples.to_le_bytes());
        out[2..4].copy_from_slice(&self.moved.to_le_bytes());
        out[4..6].copy_from_slice(&self.bits.to_le_bytes());
        out[6..10].copy_from_slice(&self.ms.to_le_bytes());
        out[10..12].copy_from_slice(&top(&self.turns).to_le_bytes());
        out[12] = used(&self.turns);
        out[13..15].copy_from_slice(&top(&self.ticks).to_le_bytes());
        out[15] = used(&self.ticks);
        out
    }
}
