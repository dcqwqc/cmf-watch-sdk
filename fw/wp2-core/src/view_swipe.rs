//! Cinder's interactive back swipe (docs/recon.md "Cinder: interactive back swipe"): a right drag that starts at the
//! left edge moves the focused stock view with the finger; let go past `BACK_AT` it slides out and the stock back key
//! pops it, else it slides back. The stub's gesture callbacks (fw/wp2-stub/src/swipe.rs) drive it; this is the math.

/// the gesture callbacks see a drag first after about 50 px of travel (the stock's gesture limit), so "starts at the
/// edge" is checked on that first point
pub const EDGE: i32 = 120;
/// let go this far right (px) and the view leaves
pub const BACK_AT: i32 = 130;
/// lv_timer period of the slide (ms)
pub const TICK_MS: u32 = 16;
/// ticks the view may stay off screen after the back key before it slides back (the view took the key itself)
pub const WAIT_TICKS: u8 = 30;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum State {
    Idle = 0,
    Drag = 1,
    Out = 2,
    Wait = 3,
    In = 4,
}

impl State {
    pub fn from(b: u8) -> State {
        match b {
            1 => State::Drag,
            2 => State::Out,
            3 => State::Wait,
            4 => State::In,
            _ => State::Idle,
        }
    }
}

/// the view's offset for a finger at `x` that started at `start`: never left of its place
pub fn offset(start: i32, x: i32) -> i32 {
    (x - start).max(0)
}

/// the next offset of a slide from `x` to `target`: a quarter of the way, at least 12 px, never past it
pub fn step(x: i32, target: i32) -> i32 {
    let d = target - x;
    let s = (d.abs() / 4).max(12).min(d.abs());
    x + s * d.signum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_and_slide() {
        assert_eq!(offset(60, 40), 0);
        assert_eq!(offset(60, 200), 140);
        // out from 140 to 466 and back from 100 to 0 end on the target in a few frames
        let (mut x, mut n) = (140, 0);
        while x != 466 {
            x = step(x, 466);
            n += 1;
        }
        assert!(n < 20, "{n} frames");
        let mut x = 100;
        for _ in 0..20 {
            x = step(x, 0);
        }
        assert_eq!(x, 0);
        assert_eq!(step(5, 0), 0);
        assert_eq!(State::from(3), State::Wait);
        assert_eq!(State::from(9), State::Idle);
    }
}
