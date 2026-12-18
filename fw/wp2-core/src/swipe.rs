//! The loader's back swipe that follows the finger (fw/wp2-loader/src/swipe.rs): where it may start, when it takes
//! the finger, where the release sends the frame. Pure, host-tested.

const R: i32 = 233; // the round panel's radius and centre (466 px)
/// From the panel's left rim, px: a touch that starts here may be a back swipe
pub const EDGE: i32 = 48;
/// The finger has moved this far right (and mostly sideways) when the frame takes it
pub const SLOP: i32 = 16;
/// px per second at the release that sends the frame out from anywhere past SLOP
pub const FLICK: i32 = 900;

/// A touch down at (x, y) is near the round panel's left rim.
pub fn at_edge(x: i32, y: i32) -> bool {
    let dy = (y - R).clamp(-R, R);
    let rim = R - isqrt((R * R - dy * dy) as u32) as i32;
    x - rim <= EDGE
}

fn isqrt(n: u32) -> u32 {
    let mut r = 0u32;
    while (r + 1) * (r + 1) <= n {
        r += 1;
    }
    r
}

/// From the touch down, the finger moved (dx, dy): `Some(true)` the frame takes it, `Some(false)` it is not a back
/// swipe (it scrolls, or goes left), `None` not yet clear.
pub fn takes(dx: i32, dy: i32) -> Option<bool> {
    if dx >= SLOP && dx > 2 * dy.abs() {
        Some(true)
    } else if dy.abs() >= SLOP || dx <= -SLOP {
        Some(false)
    } else {
        None
    }
}

/// At the release the frame is at `x` (0..=width) and moves at `speed` px/s: out (back) or home.
pub fn goes_out(x: i32, speed: i32, width: i32) -> bool {
    x >= width / 3 || (speed >= FLICK && x >= SLOP)
}

/// `t` 0..=1000 of the slide -> 0..=1000 of the way, ease-out cubic.
pub fn ease(t: u32) -> i32 {
    let r = 1000 - i64::from(t.min(1000));
    (1000 - r * r * r / 1_000_000) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_follows_the_rim() {
        assert!(at_edge(40, 233));
        assert!(!at_edge(60, 233));
        // near the top the rim is far in: x 120 at y 40 is still at the edge
        assert!(at_edge(120, 40));
        assert!(!at_edge(233, 233));
    }

    #[test]
    fn takes_a_sideways_drag_only() {
        assert_eq!(takes(5, 2), None);
        assert_eq!(takes(20, 3), Some(true));
        assert_eq!(takes(20, 15), None);
        assert_eq!(takes(10, 20), Some(false));
        assert_eq!(takes(-20, 0), Some(false));
    }

    #[test]
    fn release() {
        assert!(goes_out(160, 0, 466));
        assert!(!goes_out(100, 200, 466));
        assert!(goes_out(60, 1200, 466));
        assert!(!goes_out(10, 1200, 466));
    }

    #[test]
    fn ease_ends() {
        assert_eq!(ease(0), 0);
        assert_eq!(ease(1000), 1000);
        assert_eq!(ease(5000), 1000);
        assert!(ease(500) > 800);
    }
}
