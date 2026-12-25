//! Smooth lines on an RGB565 surface, integers only: the firmware target is built without the FPU.
//! Line ends are quarter pixels, so a curve cut into short lines doesn't wobble.

/// `x1` and `y1` are the first column and row outside.
#[derive(Copy, Clone)]
pub struct Area {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Area {
    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Area {
        Area { x0, y0, x1, y1 }
    }

    pub fn at(p: (i32, i32), r: i32) -> Area {
        Area::new(p.0 - r, p.1 - r, p.0 + r + 1, p.1 + r + 1)
    }

    /// Grown to hold `r` pixels around another point.
    pub fn with(self, p: (i32, i32), r: i32) -> Area {
        let o = Area::at(p, r);
        Area::new(self.x0.min(o.x0), self.y0.min(o.y0), self.x1.max(o.x1), self.y1.max(o.y1))
    }

    pub fn cut(self, w: i32, h: i32) -> Area {
        Area::new(self.x0.max(0), self.y0.max(0), self.x1.min(w), self.y1.min(h))
    }

    pub fn meets(self, o: Area) -> bool {
        self.x0 < o.x1 && o.x0 < self.x1 && self.y0 < o.y1 && o.y0 < self.y1
    }
}

const PIECE: i32 = 96; // quarter pixels: longer lines are drawn in pieces, or `cross * cross` leaves u32

#[derive(Copy, Clone, PartialEq)]
pub enum Mix {
    /// The brighter of what is there and what the pen leaves. Pieces of a stroke overlap: drawing an edge twice
    /// must not make it heavier, and a replayed stroke has to look like the first time.
    Ink,
    /// Black, with a hard edge.
    Erase,
    Blend,
}

#[derive(Copy, Clone)]
pub struct Surface {
    pub px: *mut u16,
    w: i32,
    h: i32,
    pub clip: Area,
}

impl Surface {
    pub fn new(px: *mut u16, w: i32, h: i32) -> Surface {
        Surface { px, w, h, clip: Area::new(0, 0, w, h) }
    }

    fn visible(&self, a: Area) -> Area {
        let a = a.cut(self.w, self.h);
        Area::new(a.x0.max(self.clip.x0), a.y0.max(self.clip.y0), a.x1.min(self.clip.x1), a.y1.min(self.clip.y1))
    }

    pub fn fill(&mut self, area: Area, color: u16) {
        let a = self.visible(area);
        for y in a.y0..a.y1 {
            for x in a.x0..a.x1 {
                unsafe { *self.px.add((y * self.w + x) as usize) = color };
            }
        }
    }

    pub fn disc(&mut self, at: (i32, i32), r: i32, color: u16) {
        let p = (at.0 * 4, at.1 * 4);
        self.piece(p, p, r, color, Mix::Blend);
    }

    /// A filled rectangle with round corners.
    pub fn card(&mut self, a: Area, r: i32, color: u16) {
        self.fill(Area::new(a.x0 + r, a.y0, a.x1 - r, a.y1), color);
        self.fill(Area::new(a.x0, a.y0 + r, a.x1, a.y1 - r), color);
        for x in [a.x0 + r, a.x1 - r - 1] {
            for y in [a.y0 + r, a.y1 - r - 1] {
                self.disc((x, y), r, color);
            }
        }
    }

    /// A quadratic curve from `a` to `b`, pulled towards `c`.
    pub fn curve(&mut self, a: (i32, i32), c: (i32, i32), b: (i32, i32), r: i32, color: u16, mix: Mix) {
        let span = (c.0 - a.0).abs().max((c.1 - a.1).abs()) + (b.0 - c.0).abs().max((b.1 - c.1).abs());
        let n = (span / 24).clamp(1, 32);
        let at = |t: i32, a: i32, c: i32, b: i32| {
            let u = n - t;
            (u * u * a + 2 * u * t * c + t * t * b + n * n / 2) / (n * n)
        };
        let mut from = a;
        for t in 1..=n {
            let to = (at(t, a.0, c.0, b.0), at(t, a.1, c.1, b.1));
            self.line(from, to, r, color, mix);
            from = to;
        }
    }

    /// A line with round ends, `r` pixels to each side.
    pub fn line(&mut self, a: (i32, i32), b: (i32, i32), r: i32, color: u16, mix: Mix) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let n = (dx.abs().max(dy.abs()) + PIECE - 1) / PIECE;
        if n <= 1 {
            return self.piece(a, b, r, color, mix);
        }
        for i in 0..n {
            let at = |i: i32| (a.0 + dx * i / n, a.1 + dy * i / n);
            self.piece(at(i), at(i + 1), r, color, mix);
        }
    }

    fn piece(&mut self, a: (i32, i32), b: (i32, i32), r: i32, color: u16, mix: Mix) {
        let box_ = self.visible(Area::new(
            a.0.min(b.0) / 4 - r - 1,
            a.1.min(b.1) / 4 - r - 1,
            a.0.max(b.0) / 4 + r + 3,
            a.1.max(b.1) / 4 + r + 3,
        ));
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = dx * dx + dy * dy;
        let rq = 4 * r.max(1);
        let r2 = rq * rq;
        for y in box_.y0..box_.y1 {
            let py = 4 * y - a.1;
            for x in box_.x0..box_.x1 {
                let px = 4 * x - a.0;
                // squared distance to the line, in quarter pixels
                let dot = px * dx + py * dy;
                let d2 = if dot <= 0 {
                    px * px + py * py
                } else if dot >= len2 {
                    (px - dx) * (px - dx) + (py - dy) * (py - dy)
                } else {
                    let cross = (px * dy - py * dx).unsigned_abs();
                    (cross * cross / len2 as u32) as i32
                };
                // 0..=256 across the one pixel around the edge; (r2 - d2) / 2r is the distance to it, near enough
                let cover = 128 + (r2 - d2) * 32 / rq;
                if cover <= 0 {
                    continue;
                }
                let p = unsafe { &mut *self.px.add((y * self.w + x) as usize) };
                *p = match mix {
                    Mix::Erase if cover < 128 => continue,
                    Mix::Erase => 0,
                    _ if cover >= 256 => color,
                    Mix::Ink => brighter(*p, lerp(0, color, cover)),
                    Mix::Blend => lerp(*p, color, cover),
                };
            }
        }
    }
}

fn split(c: u16) -> [i32; 3] {
    [(c >> 11) as i32, (c >> 5 & 0x3F) as i32, (c & 0x1F) as i32]
}

fn join(c: [i32; 3]) -> u16 {
    (c[0] << 11 | c[1] << 5 | c[2]) as u16
}

pub fn lerp(from: u16, to: u16, k: i32) -> u16 {
    let (a, b) = (split(from), split(to));
    join(core::array::from_fn(|i| a[i] + ((b[i] - a[i]) * k + 128 >> 8)))
}

fn brighter(a: u16, b: u16) -> u16 {
    let (a, b) = (split(a), split(b));
    join(core::array::from_fn(|i| a[i].max(b[i])))
}
