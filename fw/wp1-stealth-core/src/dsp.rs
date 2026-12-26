//! Pure 32-bit integer fixed-point Dual-Band STK8321 DSP for 1-handed Stealth Desk Mode.
//!
//! Zero FPU, zero `libm`, zero 64-bit divisions (`Q10`: `1.0g = 1024`).
//! Works cleanly at both 100 Hz LVGL timer polling (`dt_ms = 10`) and 400 Hz raw FIFO bursts.
//!
//! - **Band 1 (Low-Pass gravity vector)**: Tracks wrist orientation for relative neutral reading cone,
//!   passive auto-hide (`> 25 deg` for `150 ms`), and subtle outward forearm roll (`~18 deg` return).
//! - **Band 2 (High-Pass impulse stream)**: Extracts crisp 15..55 ms bone/tendon shockwaves from
//!   silent thumb-index pinches or light 3 mm fingertip desk taps.
//! - **Stationarity Gate**: Accepts a tap spike ONLY while inside the calibrated reading cone AND
//!   both pre-tap sliding 250 ms LP gravity-drift energy and instantaneous LP sway stay quiet.
//!   Tap impulses themselves are gated out of the stationarity ring so tap #1 never blocks tap #2.

/// Fixed-point 1.0g in Q10 units.
pub const ONE_G: i32 = 1024;
const STAT_WIN: usize = 25; // 250 ms @ 100 Hz

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureEvent {
    SingleTap,
    DoubleTap,
    OutwardRoll,
    PostureEntered,
    PostureDropped,
}

#[derive(Debug, Clone, Copy)]
pub struct DspConfig {
    /// High-pass impulse threshold in Q10 g units (`1024 = 1.0g`).
    /// Default `115` (~0.112g post-HP) captures light silent desk taps / firm pinches.
    pub tap_thresh_q10: i32,
    /// Max average LP gravity-drift squared over 250 ms stationarity window (Q10^2).
    pub stationarity_max_e: u32,
    /// Cosine of cone half-angle in Q10 (`cos(25 deg) * 1024 = 928`).
    pub cone_cos_min_q10: i32,
    /// Debounce ms outside cone before passive auto-hide (`PostureDropped`).
    pub drop_debounce_ms: u32,
    /// Hold ms inside cone before firing `PostureEntered`.
    pub enter_hold_ms: u32,
    /// Refractory period ms after an impulse to suppress finger bounce.
    pub refractory_ms: u32,
    /// Window ms to wait for a second tap before committing `SingleTap`.
    pub double_tap_window_ms: u32,
    /// Smoothed LP |dx| threshold in Q10 for ~18-20 deg quick outward forearm roll.
    pub roll_sin_q10: i32,
    /// Return threshold in Q10 (`sin(7 deg) * 1024 = 125`).
    pub roll_return_q10: i32,
    /// Max ms for roll-and-return gesture.
    pub roll_return_max_ms: u32,
}

impl Default for DspConfig {
    fn default() -> Self {
        Self {
            tap_thresh_q10: 115,
            stationarity_max_e: 45,
            cone_cos_min_q10: 928, // ~25 deg
            drop_debounce_ms: 150,
            enter_hold_ms: 300,
            refractory_ms: 120,
            double_tap_window_ms: 350,
            roll_sin_q10: 235,     // ~18-20 deg physical twist after LP smoothing
            roll_return_q10: 125,  // ~7 deg return
            roll_return_max_ms: 500,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Vec3i {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl Vec3i {
    #[inline]
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    #[inline]
    pub fn norm_sq(self) -> u32 {
        (self.x * self.x + self.y * self.y + self.z * self.z) as u32
    }

    #[inline]
    pub fn norm(self) -> i32 {
        isqrt32(self.norm_sq()) as i32
    }

    #[inline]
    pub fn normalized_q10(self) -> Self {
        let n = self.norm();
        if n < 16 {
            Self::new(0, 0, ONE_G)
        } else {
            Self::new((self.x * ONE_G) / n, (self.y * ONE_G) / n, (self.z * ONE_G) / n)
        }
    }

    #[inline]
    pub fn dot_q10(self, o: Self) -> i32 {
        (self.x * o.x + self.y * o.y + self.z * o.z) >> 10
    }
}

/// Bit-shift restoring 32-bit integer square root (zero divisions, zero u64).
#[inline]
pub fn isqrt32(mut n: u32) -> u32 {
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

pub struct Stk8321Dsp {
    pub cfg: DspConfig,
    /// Low-pass gravity vector (Q10)
    lp: Vec3i,
    /// Previous LP sample for velocity/stationarity estimation
    prev_lp: Vec3i,
    /// Medium-fast LP (~16 Hz) for impulse band-pass separation
    hp_base: Vec3i,
    initialized: bool,

    /// Relative neutral reading unit vector (Q10), set dynamically on unlock
    neutral_u: Vec3i,
    neutral_calibrated: bool,

    /// Sliding 250 ms stationarity energy ring (stores non-impulse LP delta squared)
    stat_ring: [u32; STAT_WIN],
    stat_idx: usize,
    stat_sum: u32,
    stat_accum_ms: u32,

    /// Posture state
    in_cone: bool,
    outside_ms: u32,
    inside_ms: u32,

    /// Tap state machine
    now_ms: u32,
    refractory_until_ms: u32,
    pending_tap_ms: Option<u32>,
    peak_active_ms: u32,

    /// Forearm outward roll tracker
    roll_departed_ms: Option<u32>,
}

impl Stk8321Dsp {
    pub const fn new(cfg: DspConfig) -> Self {
        let unit = Vec3i::new(0, 0, ONE_G);
        Self {
            cfg,
            lp: unit,
            prev_lp: unit,
            hp_base: unit,
            initialized: false,
            neutral_u: unit,
            neutral_calibrated: false,
            stat_ring: [0; STAT_WIN],
            stat_idx: 0,
            stat_sum: 0,
            stat_accum_ms: 0,
            in_cone: false,
            outside_ms: 0,
            inside_ms: 0,
            now_ms: 0,
            refractory_until_ms: 0,
            pending_tap_ms: None,
            peak_active_ms: 0,
            roll_departed_ms: None,
        }
    }

    /// Lock current wrist orientation as `0 deg` neutral reading posture.
    pub fn calibrate_neutral_now(&mut self) {
        self.neutral_u = self.lp.normalized_q10();
        self.neutral_calibrated = true;
        self.in_cone = true;
        self.outside_ms = 0;
        self.inside_ms = self.cfg.enter_hold_ms;
        self.roll_departed_ms = None;
        self.pending_tap_ms = None;
    }

    pub fn is_in_cone(&self) -> bool {
        self.in_cone
    }

    pub fn stationarity_energy(&self) -> u32 {
        self.stat_sum / (STAT_WIN as u32)
    }

    pub fn last_lp(&self) -> Vec3i {
        self.lp
    }

    /// Push one float acceleration sample in `g` (directly from `Wp1Api::read_accel`).
    pub fn push_f32(&mut self, x: f32, y: f32, z: f32, dt_ms: u32) -> Option<GestureEvent> {
        let q = Vec3i::new(
            (x * ONE_G as f32) as i32,
            (y * ONE_G as f32) as i32,
            (z * ONE_G as f32) as i32,
        );
        self.push_q10(q, dt_ms)
    }

    /// Push one Q10 acceleration sample (`1024 = 1.0g`).
    pub fn push_q10(&mut self, raw: Vec3i, dt_ms: u32) -> Option<GestureEvent> {
        let dt = dt_ms.max(1);
        self.now_ms = self.now_ms.wrapping_add(dt);

        if !self.initialized {
            self.lp = raw;
            self.prev_lp = raw;
            self.hp_base = raw;
            self.initialized = true;
            return None;
        }

        // Snapshot pre-sample stationarity BEFORE updating LP with a potential tap impulse
        let pre_stat_energy = self.stationarity_energy();

        // Rate-adaptive IIR shifts:
        // At 100 Hz (dt=10ms): LP shift=3 (alpha=1/8), HP-base shift=1 (alpha=1/2)
        // At 400 Hz (dt<=4ms): LP shift=4 (alpha=1/16), HP-base shift=2 (alpha=1/4)
        let (lp_shift, hp_shift) = if dt <= 4 { (4, 2) } else { (3, 1) };

        let hp = Vec3i::new(
            raw.x - self.hp_base.x,
            raw.y - self.hp_base.y,
            raw.z - self.hp_base.z,
        );
        let hp_mag = hp.norm();

        self.lp.x += (raw.x - self.lp.x) >> lp_shift;
        self.lp.y += (raw.y - self.lp.y) >> lp_shift;
        self.lp.z += (raw.z - self.lp.z) >> lp_shift;

        self.hp_base.x += (raw.x - self.hp_base.x) >> hp_shift;
        self.hp_base.y += (raw.y - self.hp_base.y) >> hp_shift;
        self.hp_base.z += (raw.z - self.hp_base.z) >> hp_shift;

        // Lateral gravity drift (X/Y plane sway) separates arm slides from Z-axis desk taps.
        let past_refrac = self.now_ms.wrapping_sub(self.refractory_until_ms) < 0x8000_0000;
        let is_tap_burst = hp_mag >= self.cfg.tap_thresh_q10;

        self.stat_accum_ms += dt;
        let mut cur_sway_e = 0u32;
        if self.stat_accum_ms >= 10 {
            self.stat_accum_ms -= 10;
            let d = Vec3i::new(
                self.lp.x - self.prev_lp.x,
                self.lp.y - self.prev_lp.y,
                self.lp.z - self.prev_lp.z,
            );
            self.prev_lp = self.lp;
            cur_sway_e = (d.x * d.x + d.y * d.y) as u32;
            // Don't let an accepted tap's Z-shockwave pollute stationarity for the 2nd tap of a DoubleTap
            let ring_e = if !past_refrac || is_tap_burst { cur_sway_e } else { d.norm_sq() };
            let old = self.stat_ring[self.stat_idx];
            self.stat_sum = self.stat_sum.wrapping_sub(old).wrapping_add(ring_e);
            self.stat_ring[self.stat_idx] = ring_e;
            self.stat_idx = (self.stat_idx + 1) % STAT_WIN;
        }

        // 1. Commit pending SingleTap once double-tap window expires
        if let Some(t0) = self.pending_tap_ms {
            if self.now_ms.wrapping_sub(t0) >= self.cfg.double_tap_window_ms {
                self.pending_tap_ms = None;
                return Some(GestureEvent::SingleTap);
            }
        }

        if !self.neutral_calibrated {
            return None;
        }

        // 2. Relative Neutral Cone & Outward Forearm Roll detection
        let cur_u = self.lp.normalized_q10();
        let cos_tilt = cur_u.dot_q10(self.neutral_u);
        let roll_dx = (cur_u.x - self.neutral_u.x).abs();

        if self.in_cone {
            if roll_dx >= self.cfg.roll_sin_q10 && self.roll_departed_ms.is_none() {
                self.roll_departed_ms = Some(self.now_ms);
            } else if let Some(t_dep) = self.roll_departed_ms {
                let elapsed = self.now_ms.wrapping_sub(t_dep);
                if roll_dx <= self.cfg.roll_return_q10 && elapsed >= 50 && elapsed <= self.cfg.roll_return_max_ms {
                    self.roll_departed_ms = None;
                    self.pending_tap_ms = None;
                    self.refractory_until_ms = self.now_ms.wrapping_add(250);
                    return Some(GestureEvent::OutwardRoll);
                } else if elapsed > self.cfg.roll_return_max_ms {
                    self.roll_departed_ms = None;
                }
            }
        }

        if cos_tilt < self.cfg.cone_cos_min_q10 {
            self.inside_ms = 0;
            self.outside_ms = self.outside_ms.saturating_add(dt);
            if self.in_cone && self.outside_ms >= self.cfg.drop_debounce_ms && self.roll_departed_ms.is_none() {
                self.in_cone = false;
                self.pending_tap_ms = None;
                return Some(GestureEvent::PostureDropped);
            }
        } else {
            self.outside_ms = 0;
            self.inside_ms = self.inside_ms.saturating_add(dt);
            if !self.in_cone && self.inside_ms >= self.cfg.enter_hold_ms {
                self.in_cone = true;
                return Some(GestureEvent::PostureEntered);
            }
        }

        // 3. Stationarity-Gated Micro-Tap Detector
        let stationary = pre_stat_energy <= self.cfg.stationarity_max_e
            && cur_sway_e <= self.cfg.stationarity_max_e * 2;

        if self.in_cone && stationary && past_refrac && is_tap_burst {
            self.peak_active_ms = self.peak_active_ms.saturating_add(dt);
            if self.peak_active_ms <= 60 {
                self.refractory_until_ms = self.now_ms.wrapping_add(self.cfg.refractory_ms);
                self.peak_active_ms = 0;
                if let Some(t0) = self.pending_tap_ms {
                    if self.now_ms.wrapping_sub(t0) <= self.cfg.double_tap_window_ms {
                        self.pending_tap_ms = None;
                        return Some(GestureEvent::DoubleTap);
                    }
                }
                self.pending_tap_ms = Some(self.now_ms);
            }
        } else if hp_mag < (self.cfg.tap_thresh_q10 >> 1) {
            self.peak_active_ms = 0;
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_calibrated(desk: Vec3i) -> Stk8321Dsp {
        let mut dsp = Stk8321Dsp::new(DspConfig::default());
        for _ in 0..40 {
            dsp.push_q10(desk, 10);
        }
        dsp.calibrate_neutral_now();
        for _ in 0..30 {
            dsp.push_q10(desk, 10);
        }
        dsp
    }

    #[test]
    fn single_and_double_micro_taps_at_100hz() {
        let desk = Vec3i::new(50, 150, 1012);
        let mut dsp = make_calibrated(desk);

        // Single light desk tap (+0.26g = +266 Q10 for 20ms)
        let mut got = None;
        for s in [266, 200, -110] {
            if let Some(e) = dsp.push_q10(Vec3i::new(desk.x, desk.y, desk.z + s), 10) {
                got = Some(e);
            }
        }
        for _ in 0..45 {
            if let Some(e) = dsp.push_q10(desk, 10) {
                got = Some(e);
            }
        }
        assert_eq!(got, Some(GestureEvent::SingleTap));

        // Double tap (two taps 180ms apart)
        let mut got2 = None;
        for _ in 0..2 {
            for s in [270, 210, -120] {
                if let Some(e) = dsp.push_q10(Vec3i::new(desk.x, desk.y, desk.z + s), 10) {
                    got2 = Some(e);
                }
            }
            for _ in 0..16 {
                if let Some(e) = dsp.push_q10(desk, 10) {
                    got2 = Some(e);
                }
            }
        }
        assert_eq!(got2, Some(GestureEvent::DoubleTap));
    }

    #[test]
    fn rejects_arm_slide_bumps_and_triggers_passive_autohide() {
        let desk = Vec3i::new(50, 150, 1012);
        let mut dsp = make_calibrated(desk);

        // Simulate arm sliding / writing sway with sudden bumps
        let mut false_tap = false;
        for i in 0..60i32 {
            let sway = ((i % 12) - 6) * 45;
            let bump = if i == 30 || i == 45 { 240 } else { 0 };
            if matches!(
                dsp.push_q10(Vec3i::new(desk.x + sway, desk.y, desk.z + bump), 10),
                Some(GestureEvent::SingleTap | GestureEvent::DoubleTap)
            ) {
                false_tap = true;
            }
        }
        assert!(!false_tap, "stationarity gate must reject arm-slide bumps");

        // Passive wrist drop ~40 deg away -> PostureDropped
        let flat = Vec3i::new(50, 740, 705);
        let mut dropped = false;
        for _ in 0..35 {
            if dsp.push_q10(flat, 10) == Some(GestureEvent::PostureDropped) {
                dropped = true;
            }
        }
        assert!(dropped, "must passively auto-hide when wrist drops");
        assert!(!dsp.is_in_cone());

        // Return to desk posture for 350 ms -> PostureEntered
        let mut entered = false;
        for _ in 0..45 {
            if dsp.push_q10(desk, 10) == Some(GestureEvent::PostureEntered) {
                entered = true;
            }
        }
        assert!(entered, "must re-enter cone when held in reading posture");
    }

    #[test]
    fn detects_outward_forearm_roll_deck_switch() {
        let desk = Vec3i::new(0, 150, 1013);
        let mut dsp = make_calibrated(desk);
        // Smooth 22 deg X roll out and back over 240 ms
        let roll_seq = [
            120, 240, 360, 410, 420, 420, 410, 390, 360, 320,
            260, 200, 140, 80, 40, 10, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        let mut rolled = false;
        for &rx in &roll_seq {
            let rz = isqrt32((ONE_G * ONE_G - rx * rx - 150 * 150).max(0) as u32) as i32;
            if dsp.push_q10(Vec3i::new(rx, 150, rz), 10) == Some(GestureEvent::OutwardRoll) {
                rolled = true;
            }
        }
        assert!(rolled, "outward roll-and-return must trigger deck switch");
    }
}
