//! Pure 32-bit integer fixed-point math (`Q12`: 1.0 = 4096) for zero-FPU, zero-64-bit-div wearables.
//! Angle unit: `u16` full circle = `0..=65535`, where `0` = +X (3 o'clock),
//! `16384` = +Y (6 o'clock in screen coords), `32768` = -X, `49152` = -Y.

pub const Q12: i32 = 4096;

/// Quarter-wave sine table (65 entries for angles 0..=90 deg, scaled by 4096).
const SIN_Q1: [i16; 65] = [
    0, 101, 201, 302, 402, 502, 602, 701,
    800, 898, 995, 1092, 1189, 1285, 1380, 1474,
    1567, 1660, 1751, 1842, 1931, 2019, 2106, 2191,
    2276, 2359, 2440, 2520, 2598, 2675, 2751, 2824,
    2896, 2967, 3035, 3102, 3166, 3229, 3290, 3349,
    3406, 3461, 3513, 3564, 3612, 3659, 3703, 3745,
    3784, 3822, 3857, 3889, 3920, 3948, 3973, 3996,
    4017, 4036, 4052, 4065, 4076, 4085, 4091, 4095,
    4096,
];

/// Sine of `angle` (`0..=65535` = full turn) in Q12 (`-4096..=4096`) with linear interpolation.
#[inline]
pub fn sin_q12(angle: u16) -> i32 {
    let quadrant = (angle >> 14) & 3;
    let in_q = (angle & 0x3FFF) as usize;
    let idx = in_q >> 8;
    let frac = (in_q & 0xFF) as i32;

    let (a, b) = if (quadrant & 1) == 0 {
        (SIN_Q1[idx] as i32, SIN_Q1[idx + 1] as i32)
    } else {
        let i = 64 - idx;
        (SIN_Q1[i] as i32, SIN_Q1[i - 1] as i32)
    };
    let mag = a + (((b - a) * frac) >> 8);
    if quadrant >= 2 { -mag } else { mag }
}

/// Cosine of `angle` (`0..=65535` = full turn) in Q12 (`-4096..=4096`).
#[inline]
pub fn cos_q12(angle: u16) -> i32 {
    sin_q12(angle.wrapping_add(16384))
}

/// Pure bit-shift restoring 32-bit integer square root: ZERO divisions, zero `u64_div_rem`.
pub fn isqrt(mut n: u32) -> u32 {
    let mut res = 0u32;
    let mut bit = 1u32 << 30;
    while bit > n {
        bit >>= 2;
    }
    while bit != 0 {
        if n >= res + bit {
            n -= res + bit;
            res = (res >> 1) + bit;
        } else {
            res >>= 1;
        }
        bit >>= 2;
    }
    res
}

/// Pure 32-bit integer `atan2(y, x)` returning `0..=65535` (full circle), accurate to ~0.3 deg.
/// Uses hardware 32-bit `udiv` on Cortex-M4 (never pulls in 64-bit `__aeabi_uldivmod`).
pub fn atan2_u16(y: i32, x: i32) -> u16 {
    if x == 0 && y == 0 {
        return 0;
    }
    let mut ax = x.unsigned_abs();
    let mut ay = y.unsigned_abs();
    // Scale down if either exceeds 19 bits so `(min << 12)` never overflows u32
    while (ax | ay) >= (1 << 19) {
        ax >>= 2;
        ay >>= 2;
    }

    let (r_q12, swap) = if ax >= ay {
        (((ay << 12) / ax.max(1)) as i32, false)
    } else {
        (((ax << 12) / ay.max(1)) as i32, true)
    };
    let oct = (r_q12 * (10430 - ((2238 * r_q12) >> 12))) >> 12;
    let base = if swap { 16384 - oct } else { oct };

    let full = match (x >= 0, y >= 0) {
        (true, true) => base,
        (false, true) => 32768 - base,
        (false, false) => 32768 + base,
        (true, false) => 65536 - base,
    };
    (full & 0xFFFF) as u16
}

/// Signed shortest angular difference `a - b` in `-32768..=32767`.
#[inline]
pub fn angle_diff(a: u16, b: u16) -> i32 {
    (a.wrapping_sub(b) as i16) as i32
}

/// Deterministic PRNG (`xorshift32`).
#[derive(Copy, Clone)]
pub struct Rng(u32);

impl Rng {
    pub const fn new(seed: u32) -> Self {
        Self(if seed == 0 { 0xA3C5_9AC3 } else { seed })
    }

    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    pub fn range(&mut self, lo: i32, hi: i32) -> i32 {
        if hi <= lo {
            return lo;
        }
        let span = (hi - lo) as u32;
        lo + (self.next_u32() % span) as i32
    }
}
