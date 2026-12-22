//! The page dots at 6 o'clock while the face's pages move (Cinder, docs/recon.md "Page dots"): the geometry, the
//! pixels and when they show. Drawn as figOS's `fig_page_indicator`: a dark band along the rim, a faint dot per page
//! and a bright one that stretches between two as the pages move. Pure, host-tested; fw/wp2-stub/src/dots.rs puts
//! them on the panel.

use crate::underlay::isqrt;

/// The panel, which is also a page's width in `pos`.
pub const W: i32 = 466;
/// The home list's most pages: the face, 7 cards and the music page.
pub const MAX: i32 = 9;
/// The dots stay this long after the last move (ms), then fade.
pub const HOLD: u32 = 2000;
const FADE_IN: u32 = 120;
const FADE_OUT: u32 = 250;

// 1/16 px from here on
const ONE: i32 = 16;
/// the circle the dots sit on
const R: i32 = 223 * ONE;
const DOT: i32 = 6 * ONE;
const BAND: i32 = 12 * ONE;
/// between two dots along the circle, and the band's reach past the last one
const STEP: i32 = 20 * ONE;
const REACH: i32 = 3 * ONE;
// opacities, 0..=255
const BAND_A: i32 = 217;
const IDLE_A: i32 = 76;

/// The point `s` along the circle from 6 o'clock (right is positive), from the panel's centre.
fn at(s: i32) -> (i32, i32) {
    // the angle s / R stays under 0.4: sin and cos by their series, in 1/65536
    let t = i64::from(s) * 65536 / i64::from(R);
    let t2 = t * t >> 16;
    let sin = t - (t * t2 >> 16) / 6;
    let cos = 65536 - t2 / 2 + (t2 * t2 >> 16) / 24;
    ((i64::from(R) * sin >> 16) as i32, (i64::from(R) * cos >> 16) as i32)
}

fn dist(x: i32, y: i32) -> i32 {
    isqrt((x * x + y * y) as u32) as i32
}

/// How much of a pixel whose centre is `d` away a disc of radius `r` covers, 0..=255.
fn cover(d: i32, r: i32) -> i32 {
    ((r + ONE / 2 - d) * 255 / ONE).clamp(0, 255)
}

/// Where the middle of dot `i` of `n` is along the circle; `f`: px of a page (0..W) on the way to the next one.
fn along(n: i32, i: i32, f: i32) -> i32 {
    (2 * i - (n - 1)) * STEP / 2 + f * STEP / W
}

/// A dot's disc drawn out along the circle: from (x, y) by (dx, dy). At most 12 px of a 223 px circle, so the chord is
/// within 0.1 px of it.
#[derive(Clone, Copy)]
struct Dot {
    x: i32,
    y: i32,
    dx: i32,
    dy: i32,
}

impl Dot {
    fn new(a: i32, b: i32) -> Dot {
        let ((x, y), (bx, by)) = (at(a), at(b));
        Dot { x, y, dx: bx - x, dy: by - y }
    }

    fn cover(&self, x: i32, y: i32) -> i32 {
        let (x, y) = (x - self.x, y - self.y);
        // off its box: most pixels
        if x < -2 * DOT || x > self.dx + 2 * DOT {
            return 0;
        }
        let len = self.dx * self.dx + self.dy * self.dy;
        let t = if len == 0 { 0 } else { (x * self.dx + y * self.dy).clamp(0, len) * 256 / len };
        cover(dist(x - self.dx * t / 256, y - self.dy * t / 256), DOT)
    }
}

/// The box around the dots of `n` pages on the panel: x, y, width, height, all even (the panel takes even areas).
pub fn area(n: i32) -> (i32, i32, i32, i32) {
    let (ex, ey) = at(along(n, n - 1, 0) + REACH);
    // the middle is odd (233): an odd half makes even sides
    let half = ((ex + BAND) / ONE + 2) | 1;
    let top = (W / 2 + (ey - BAND) / ONE - 1) & !1;
    (W / 2 - half, top, 2 * half, W - top)
}

/// A pixel over the pages: how much of them it hides, and how much white it adds (never more than it hides).
pub type Px = [u8; 2];

fn over([hides, white]: Px, w: i32) -> Px {
    let mix = |v: u8| (w + i32::from(v) * (255 - w) / 255) as u8;
    [mix(hides), mix(white)]
}

/// The part that stays while the pages move (the band and the faint dots), once per show: a row of `area` after
/// the other.
pub fn mask(n: i32, out: &mut [Px]) {
    let (x0, y0, w, _) = area(n);
    let end = along(n, n - 1, 0) + REACH;
    let (ex, ey) = at(end);
    let idle: [Dot; MAX as usize] = core::array::from_fn(|i| Dot::new(along(n, i as i32, 0), along(n, i as i32, 0)));
    for (k, px) in out.iter_mut().enumerate() {
        let (x, y) = centre(x0 + k as i32 % w, y0 + k as i32 / w);
        // past its ends the band is round
        let off = if x.abs() * ey <= y * ex { (dist(x, y) - R).abs() } else { dist(x.abs() - ex, y - ey) };
        *px = [(cover(off, BAND) * BAND_A / 255) as u8, 0];
        for dot in &idle[..n.clamp(0, MAX) as usize] {
            let c = dot.cover(x, y);
            if c != 0 {
                *px = over(*px, c * IDLE_A / 255);
            }
        }
    }
}

/// The centre of the panel's pixel (x, y) from the panel's centre.
fn centre(x: i32, y: i32) -> (i32, i32) {
    ((2 * x + 1 - W) * ONE / 2, (2 * y + 1 - W) * ONE / 2)
}

/// The dots over `px`, the RGB565 pixels of the pages in `area(n)`. `pos`: the pages' place in px, 0 the first one,
/// `W` the second; past the last one it is on its way round to the first. `alpha`: 0..=255 of the whole.
pub fn draw(n: i32, mask: &[Px], pos: i32, alpha: u8, px: &mut [u16]) {
    let (x0, y0, w, _) = area(n);
    let (page, f) = (pos.div_euclid(W), pos.rem_euclid(W));
    // the bright dot and its opacity; round the end it leaves the last dot and comes up in the first
    let lit = if page < n - 1 {
        // drawn out most (0.6 of a step) halfway between two pages
        let (s, out) = (along(n, page, f), f * (W - f) / (W * W / 4 / 64) * STEP * 3 / 5 / 64);
        [(Dot::new(s - out / 2, s + out / 2), 255), (Dot::new(s, s), 0)]
    } else {
        let (last, first) = (along(n, n - 1, 0), along(n, 0, 0));
        [(Dot::new(last, last), 255 * (W - f) / W), (Dot::new(first, first), 255 * f / W)]
    };
    for (k, (px, &still)) in px.iter_mut().zip(mask).enumerate() {
        if still[0] == 0 {
            continue; // off the band
        }
        let (x, y) = centre(x0 + k as i32 % w, y0 + k as i32 / w);
        let mut p = still;
        for (dot, o) in &lit {
            if *o != 0 {
                p = over(p, dot.cover(x, y) * o / 255);
            }
        }
        *px = blend(*px, p, alpha);
    }
}

fn blend(under: u16, [hides, white]: Px, alpha: u8) -> u16 {
    let of = |v: u8| u32::from(v) * u32::from(alpha) / 255;
    let (keep, add) = (255 - of(hides), of(white));
    let ch = |shift: u32, max: u32| (((u32::from(under) >> shift & max) * keep + max * add + 127) / 255) << shift;
    (ch(11, 31) | ch(5, 63) | ch(0, 31)) as u16
}

/// When the dots show: from a move of the pages until `HOLD` after the last one. All 0: not on the pages.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Show {
    /// the pages' last place + 1, 0 = not on the pages
    last: i32,
    moved: u32,
    at: u32,
    pub alpha: u8,
    on: u8,
    _pad: [u8; 2],
}

impl Show {
    /// The pages are at `pos` now, None: another screen is on top (the dots go at once).
    pub fn seen(&mut self, pos: Option<i32>, now: u32) {
        let Some(pos) = pos else {
            *self = Show::default();
            return;
        };
        if self.last != 0 && self.last != pos + 1 {
            if self.on == 0 && self.alpha == 0 {
                self.at = now;
            }
            (self.on, self.moved) = (1, now);
        }
        self.last = pos + 1;
        self.step(now);
    }

    fn step(&mut self, now: u32) {
        if self.on != 0 && now.wrapping_sub(self.moved) >= HOLD {
            // the fade starts where the hold ends, however late this step comes
            (self.on, self.at) = (0, self.moved.wrapping_add(HOLD));
        }
        let ms = if self.on != 0 { FADE_IN } else { FADE_OUT };
        let by = (now.wrapping_sub(self.at).min(ms) * 255 / ms) as u8;
        if by != 0 {
            self.alpha = if self.on != 0 { self.alpha.saturating_add(by) } else { self.alpha.saturating_sub(by) };
            self.at = now;
        }
    }

    pub fn showing(&self) -> bool {
        self.on != 0 || self.alpha != 0
    }

    /// Long past the hold and the fade, or off the pages: no frame came to end it.
    pub fn over(&self, now: u32) -> bool {
        now.wrapping_sub(self.moved) >= 2 * HOLD
    }

    /// The pages are at rest in the first moments of a fade or in the middle of one: the dots need a new frame.
    pub fn fading(&self, now: u32) -> bool {
        if self.on != 0 { self.alpha != 255 || now.wrapping_sub(self.moved) >= HOLD } else { self.alpha != 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn masked(n: i32) -> Vec<Px> {
        let (_, _, w, h) = area(n);
        let mut m = vec![[0; 2]; (w * h) as usize];
        mask(n, &mut m);
        m
    }

    fn drawn(n: i32, pos: i32, alpha: u8, under: u16) -> (Vec<u16>, i32) {
        let m = masked(n);
        let mut px = vec![under; m.len()];
        draw(n, &m, pos, alpha, &mut px);
        (px, area(n).2)
    }

    /// The white pixels' middle along x, on the panel.
    fn lit(n: i32, m: &[Px], pos: i32) -> i32 {
        let (x0, _, w, _) = area(n);
        let mut px = vec![0; m.len()];
        draw(n, m, pos, 255, &mut px);
        let on: Vec<i32> = (0..px.len()).filter(|&k| px[k] == 0xFFFF).map(|k| x0 + k as i32 % w).collect();
        assert!(!on.is_empty(), "{n} {pos}");
        on.iter().sum::<i32>() / on.len() as i32
    }

    #[test]
    fn the_box_is_even_and_on_the_panel() {
        for n in 2..=MAX {
            let (x, y, w, h) = area(n);
            assert!([x, y, w, h].iter().all(|v| v % 2 == 0), "{n}: {x} {y} {w} {h}");
            assert!(x > 0 && y > 0 && x + w < W && y + h == W);
            // symmetric, and nothing is cut at its sides or its top
            assert_eq!(x + w, W - x);
            let (px, w) = drawn(n, 0, 255, 0xFFFF);
            for (k, &p) in px.iter().enumerate() {
                if k as i32 % w == 0 || k as i32 % w == w - 1 || (k as i32) < w {
                    assert_eq!(p, 0xFFFF, "{n}: {k}");
                }
            }
        }
    }

    #[test]
    fn the_bright_dot_follows_the_pages() {
        for n in 2..=MAX {
            let (m, mut before) = (masked(n), 0);
            for pos in (0..=(n - 1) * W).step_by(29) {
                let x = lit(n, &m, pos);
                assert!(x >= before, "{n} {pos}");
                before = x;
            }
            // the first is as far left of the middle as the last is right of it
            assert!((lit(n, &m, 0) + lit(n, &m, (n - 1) * W) - (W - 1)).abs() <= 1, "{n}");
        }
        assert!((lit(3, &masked(3), W) - W / 2).abs() <= 1);
    }

    #[test]
    fn round_the_end_the_last_fades_into_the_first() {
        let near = |pos: i32, x: i32| {
            let (px, w) = drawn(3, pos, 255, 0);
            let (x0, y0, ..) = area(3);
            px[((233 + 223 - 1 - y0) * w + x - x0) as usize] & 31
        };
        let (first, last) = (233 - 20, 233 + 20);
        assert!(near(2 * W + 40, last) > 25 && near(2 * W + 40, first) < 14);
        assert!(near(3 * W - 40, last) < 14 && near(3 * W - 40, first) > 25);
        // no jump where it closes
        let (end, start) = (drawn(3, 3 * W - 1, 255, 0).0, drawn(3, 0, 255, 0).0);
        assert!(end.iter().zip(&start).all(|(a, b)| (i32::from(a & 31) - i32::from(b & 31)).abs() <= 1));
    }

    #[test]
    fn transparent_leaves_the_page() {
        assert!(drawn(4, 100, 0, 0xA5C3).0.iter().all(|&p| p == 0xA5C3));
        // the band is dark on a white page
        let (px, w) = drawn(4, 0, 255, 0xFFFF);
        assert!(px[(8 * w + w / 2) as usize] & 31 < 8 || px[(12 * w + w / 2) as usize] & 31 < 8);
    }

    #[test]
    fn shows_on_a_move_and_goes_after_the_hold() {
        let mut s = Show::default();
        s.seen(Some(0), 1000);
        s.seen(Some(0), 5000);
        assert!(!s.showing(), "a face that only ticks shows none");
        for t in 0..20 {
            s.seen(Some(t * 20), 6000 + t as u32 * 16);
        }
        assert_eq!(s.alpha, 255);
        let last = 6000 + 19 * 16;
        s.seen(Some(380), last + HOLD - 1);
        assert_eq!((s.alpha, s.fading(last + HOLD - 1)), (255, false));
        assert!(s.fading(last + HOLD));
        s.seen(Some(380), last + HOLD + FADE_OUT / 2);
        assert!((100..160).contains(&s.alpha), "{}", s.alpha);
        // a move in the fade brings them back from where they are
        let half = s.alpha;
        s.seen(Some(381), last + HOLD + FADE_OUT / 2 + 16);
        assert!(s.alpha > half);
        s.seen(Some(381), last + 3 * HOLD);
        assert!(!s.showing());
        // small steps get there too
        s.seen(Some(400), 60_000);
        for t in 0..400 {
            s.seen(Some(400), 60_000 + t * 7);
        }
        assert!(!s.showing());
    }

    #[test]
    fn another_screen_ends_it_and_coming_back_shows_none() {
        let mut s = Show::default();
        s.seen(Some(0), 0);
        s.seen(Some(100), 100);
        s.seen(Some(200), 200);
        assert!(s.showing());
        s.seen(None, 210);
        assert!(!s.showing());
        s.seen(Some(466), 300);
        assert!(!s.showing());
    }
}
