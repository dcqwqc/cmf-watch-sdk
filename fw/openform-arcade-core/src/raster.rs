//! Zero-`isqrt`, zero-`atan2`-per-pixel integer RGB565 rasterizer + multi-rect `DirtyList`.
//!
//! Optimized for Cortex-M4F (soft-float) + PSRAM write-back cache + QSPI AMOLED:
//! - Per-pixel AA uses squared-distance linear edge bands (`inv_2r` precomputed outside loops).
//! - Arc/paddle raster uses 2D half-plane cross products (zero trig/sqrt per pixel).
//! - `DirtyList` keeps up to 8 disjoint rectangles so `canvas_flush_area` never flushes empty black space.
//! - Strict monochrome OLED palette: pure `#000000`, pure `#FFFFFF`, and true neutral greys (`R == B, G == 2*R`).

use crate::math::{cos_q12, sin_q12, Q12};

/// Pure neutral RGB565 grey from `0..=255` (guaranteed zero colour cast on OLED).
pub const fn grey565(luma: u8) -> u16 {
    let r = (luma as u16) >> 3;
    let g = r << 1;
    (r << 11) | (g << 5) | r
}

// Strict monochrome OLED palette (zero colour, zero blue tint)
pub const BLACK: u16 = 0x0000;
pub const WHITE: u16 = 0xFFFF;
pub const RING_GREY: u16 = grey565(64);   // #404040 clean ring track
pub const RING_DIM: u16 = grey565(34);    // #222222 dimmed ring on miss
pub const SCORE_GREY: u16 = grey565(84);  // #545454 calm center score behind ball
pub const GREY: u16 = grey565(120);       // #787878 muted neutral grey
pub const DIM_LINE: u16 = grey565(46);    // #2E2E2E subtle line
pub const ROW_BG: u16 = grey565(32);      // #202020 dark neutral pill
pub const SILVER: u16 = grey565(184);     // #B8B8B8 light neutral grey
pub const SLATE_MID: u16 = grey565(96);   // #606060 mid grey

/// Screen rectangle `[x0, x1) x [y0, y1)`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Area {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Area {
    pub const fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    #[inline]
    pub const fn at(p: (i32, i32), r: i32) -> Self {
        Self::new(p.0 - r, p.1 - r, p.0 + r + 1, p.1 + r + 1)
    }

    #[inline]
    pub fn union(self, other: Self) -> Self {
        Self::new(
            self.x0.min(other.x0),
            self.y0.min(other.y0),
            self.x1.max(other.x1),
            self.y1.max(other.y1),
        )
    }

    #[inline]
    pub fn cut(self, w: i32, h: i32) -> Self {
        Self::new(
            self.x0.max(0),
            self.y0.max(0),
            self.x1.min(w),
            self.y1.min(h),
        )
    }

    #[inline]
    pub fn meets(self, o: Self) -> bool {
        self.x0 < o.x1 && o.x0 < self.x1 && self.y0 < o.y1 && o.y0 < self.y1
    }

    #[inline]
    pub fn near(self, o: Self, pad: i32) -> bool {
        self.x0 - pad < o.x1 && o.x0 - pad < self.x1 && self.y0 - pad < o.y1 && o.y0 - pad < self.y1
    }

    #[inline]
    pub fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
}

pub const MAX_DIRTY: usize = 8;

/// Stack-allocated list of disjoint dirty rectangles so QSPI flushes only changed sprites.
#[derive(Copy, Clone)]
pub struct DirtyList {
    items: [Area; MAX_DIRTY],
    len: usize,
}

impl DirtyList {
    pub const fn new() -> Self {
        Self {
            items: [Area::new(0, 0, 0, 0); MAX_DIRTY],
            len: 0,
        }
    }

    pub fn add(&mut self, a: Area) {
        if a.is_empty() {
            return;
        }
        // Merge with an existing nearby/overlapping rect to avoid duplicate QSPI work
        for i in 0..self.len {
            if self.items[i].near(a, 6) {
                self.items[i] = self.items[i].union(a);
                return;
            }
        }
        if self.len < MAX_DIRTY {
            self.items[self.len] = a;
            self.len += 1;
        } else {
            // Merge into the closest/last slot if saturated
            self.items[MAX_DIRTY - 1] = self.items[MAX_DIRTY - 1].union(a);
        }
    }

    #[inline]
    pub fn slice(&self) -> &[Area] {
        &self.items[..self.len]
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Clips all rects to `(w, h)` and returns how many non-empty rects remain.
    pub fn finalize(&mut self, w: i32, h: i32) -> usize {
        let mut out = 0usize;
        for i in 0..self.len {
            let c = self.items[i].cut(w, h);
            if !c.is_empty() {
                self.items[out] = c;
                out += 1;
            }
        }
        self.len = out;
        out
    }

    /// Backwards-compatible union take for single-rect callers.
    pub fn take(&mut self, w: i32, h: i32) -> Option<Area> {
        let n = self.finalize(w, h);
        if n == 0 {
            return None;
        }
        let mut acc = self.items[0];
        for i in 1..n {
            acc = acc.union(self.items[i]);
        }
        self.len = 0;
        Some(acc)
    }
}

/// Fast RGB565 blend (`k` in `0..=256`). Uses monochrome fast path when channels are neutral.
#[inline(always)]
pub fn lerp565(from: u16, to: u16, k: i32) -> u16 {
    if k <= 0 {
        return from;
    }
    if k >= 256 {
        return to;
    }
    let fr = (from >> 11) as i32;
    let fg = ((from >> 5) & 0x3F) as i32;
    let fb = (from & 0x1F) as i32;
    let tr = (to >> 11) as i32;
    let tg = ((to >> 5) & 0x3F) as i32;
    let tb = (to & 0x1F) as i32;
    let r = fr + (((tr - fr) * k + 128) >> 8);
    let g = fg + (((tg - fg) * k + 128) >> 8);
    let b = fb + (((tb - fb) * k + 128) >> 8);
    ((r << 11) | (g << 5) | b) as u16
}

/// Mutable view over an RGB565 framebuffer.
pub struct Surface<'a> {
    pub px: &'a mut [u16],
    pub w: i32,
    pub h: i32,
    pub dirty: DirtyList,
}

impl<'a> Surface<'a> {
    pub fn new(px: &'a mut [u16], w: i32, h: i32) -> Self {
        Self { px, w, h, dirty: DirtyList::new() }
    }

    pub fn clear(&mut self, color: u16) {
        self.px.fill(color);
        self.dirty.clear();
        self.dirty.add(Area::new(0, 0, self.w, self.h));
    }

    #[inline(always)]
    pub fn put(&mut self, x: i32, y: i32, color: u16) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            self.px[(y * self.w + x) as usize] = color;
        }
    }

    pub fn fill(&mut self, area: Area, color: u16) {
        let a = area.cut(self.w, self.h);
        if a.is_empty() {
            return;
        }
        let w = self.w as usize;
        let x0 = a.x0 as usize;
        let x1 = a.x1 as usize;
        for y in a.y0 as usize..a.y1 as usize {
            let row = y * w;
            self.px[row + x0..row + x1].fill(color);
        }
        self.dirty.add(a);
    }

    /// Ultra-fast zero-`isqrt`, zero-division-per-pixel anti-aliased disc.
    pub fn disc_aa(&mut self, c: (i32, i32), r: i32, color: u16) {
        if r <= 0 {
            self.put(c.0, c.1, color);
            self.dirty.add(Area::at(c, 1));
            return;
        }
        let a = Area::at(c, r + 1).cut(self.w, self.h);
        if a.is_empty() {
            return;
        }
        let r_in = (r - 1).max(0);
        let r_in2 = r_in * r_in;
        let r_out2 = (r + 1) * (r + 1);
        let r2_plus = r * r + r;
        let inv_2r = (256 * 256) / (2 * r).max(1);
        let w = self.w as usize;

        for y in a.y0..a.y1 {
            let dy = y - c.1;
            let dy2 = dy * dy;
            let row = (y as usize) * w;
            for x in a.x0..a.x1 {
                let dx = x - c.0;
                let d2 = dx * dx + dy2;
                if d2 <= r_in2 {
                    self.px[row + x as usize] = color;
                } else if d2 < r_out2 {
                    let cov = (((r2_plus - d2) * inv_2r) >> 8).clamp(0, 256);
                    let idx = row + x as usize;
                    self.px[idx] = lerp565(self.px[idx], color, cov);
                }
            }
        }
        self.dirty.add(a);
    }

    #[inline]
    pub fn disc(&mut self, c: (i32, i32), r: i32, color: u16) {
        self.disc_aa(c, r, color);
    }

    /// Zero-`isqrt` anti-aliased ring centered at `c`, midline radius `r_mid`, half-width `half_w`.
    pub fn ring_aa(&mut self, c: (i32, i32), r_mid: i32, half_w: i32, color: u16) {
        let box_ = Area::at(c, r_mid + half_w + 2);
        self.paint_ring_region(box_, c, r_mid, half_w, color, None);
    }

    /// Ultra-fast zero-`isqrt`, zero-`atan2` ring + rounded-cap paddle compositor over `region`.
    /// Uses 2D half-plane cross products for angular membership and squared-distance linear AA.
    pub fn paint_ring_region(
        &mut self,
        region: Area,
        c: (i32, i32),
        r_mid: i32,
        half_w: i32,
        ring_col: u16,
        paddle: Option<(u16, u16, u16)>,
    ) {
        let a = region.cut(self.w, self.h);
        if a.is_empty() {
            return;
        }
        let ro = r_mid + half_w;
        let ri = (r_mid - half_w).max(1);
        let ro_out2 = (ro + 1) * (ro + 1);
        let ro_in2 = (ro - 1) * (ro - 1);
        let ri_out2 = (ri + 1) * (ri + 1);
        let ri_in2 = (ri - 1) * (ri - 1);
        let ro2_plus = ro * ro + ro;
        let ri2_minus = ri * ri - ri;
        let inv_2ro = (256 * 256) / (2 * ro).max(1);
        let inv_2ri = (256 * 256) / (2 * ri).max(1);

        let hw_in2 = (half_w - 1).max(0) * (half_w - 1).max(0);
        let hw_out2 = (half_w + 1) * (half_w + 1);
        let hw2_plus = half_w * half_w + half_w;
        let inv_2hw = (256 * 256) / (2 * half_w).max(1);

        // Precompute half-plane edge rays and rounded end-cap centers once per call
        let pad_info = paddle.map(|(ang, span, pcol)| {
            let a0 = ang.wrapping_sub(span);
            let a1 = ang.wrapping_add(span);
            let c0 = cos_q12(a0);
            let s0 = sin_q12(a0);
            let c1 = cos_q12(a1);
            let s1 = sin_q12(a1);
            let cap0 = ((c0 * r_mid) / Q12, (s0 * r_mid) / Q12);
            let cap1 = ((c1 * r_mid) / Q12, (s1 * r_mid) / Q12);
            (c0, s0, c1, s1, cap0, cap1, pcol)
        });

        let w = self.w as usize;
        for y in a.y0..a.y1 {
            let dy = y - c.1;
            let dy2 = dy * dy;
            let row = (y as usize) * w;
            for x in a.x0..a.x1 {
                let dx = x - c.0;
                let d2 = dx * dx + dy2;
                if d2 >= ro_out2 || d2 <= ri_in2 {
                    self.px[row + x as usize] = BLACK;
                    continue;
                }
                let r_cov = if d2 <= ro_in2 && d2 >= ri_out2 {
                    256
                } else if d2 > ro_in2 {
                    (((ro2_plus - d2) * inv_2ro) >> 8).clamp(0, 256)
                } else {
                    (((d2 - ri2_minus) * inv_2ri) >> 8).clamp(0, 256)
                };

                let mut px_col = if r_cov >= 256 {
                    ring_col
                } else {
                    lerp565(BLACK, ring_col, r_cov)
                };

                if let Some((c0, s0, c1, s1, cap0, cap1, pcol)) = pad_info {
                    // Inside [a0, a1] iff cross(ray0, p) >= 0 and cross(p, ray1) >= 0 (span < 180 deg)
                    let side0 = dx * s0 - dy * c0; // <= 0 means CW of a0 (inside)
                    let side1 = dx * s1 - dy * c1; // >= 0 means CCW of a1 (inside)
                    if side0 <= 0 && side1 >= 0 {
                        px_col = if r_cov >= 256 {
                            pcol
                        } else {
                            lerp565(BLACK, pcol, r_cov)
                        };
                    } else {
                        // Rounded end-caps at a0 and a1 (no sqrt!)
                        let e0x = dx - cap0.0;
                        let e0y = dy - cap0.1;
                        let e1x = dx - cap1.0;
                        let e1y = dy - cap1.1;
                        let e2 = (e0x * e0x + e0y * e0y).min(e1x * e1x + e1y * e1y);
                        if e2 <= hw_in2 {
                            px_col = pcol;
                        } else if e2 < hw_out2 {
                            let p_cov = (((hw2_plus - e2) * inv_2hw) >> 8).clamp(0, 256);
                            px_col = lerp565(px_col, pcol, p_cov);
                        }
                    }
                }
                self.px[row + x as usize] = px_col;
            }
        }
        self.dirty.add(a);
    }

    /// Tiny bounding box around a single angle point on the ring (for incremental cap-only updates).
    #[inline]
    pub fn ring_tip_box(c: (i32, i32), r_mid: i32, half_w: i32, ang: u16, extra_pad: i32) -> Area {
        let px = c.0 + (cos_q12(ang) * r_mid) / Q12;
        let py = c.1 + (sin_q12(ang) * r_mid) / Q12;
        Area::at((px, py), half_w + extra_pad)
    }

    /// Zero-`isqrt`, zero-64-bit-div anti-aliased line segment in quarter-pixels (`a`, `b` in 4x px).
    #[inline(never)]
    pub fn line_q(&mut self, a: (i32, i32), b: (i32, i32), r_q: i32, color: u16) {
        let pad = (r_q + 7) / 4 + 1;
        let bb = Area::new(
            a.0.min(b.0) / 4 - pad,
            a.1.min(b.1) / 4 - pad,
            a.0.max(b.0) / 4 + pad + 1,
            a.1.max(b.1) / 4 + pad + 1,
        )
        .cut(self.w, self.h);
        if bb.is_empty() {
            return;
        }
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        // Max screen diagonal in qpx is ~2600 -> len2 <= 6.8M, safely fits in u32 (hardware udiv!)
        let len2 = ((dx * dx) + (dy * dy)) as u32;
        let rq = r_q.max(2);
        let r2 = rq * rq;
        let r_out2 = (rq + 4) * (rq + 4);
        let inv_2r_q8 = (32 * 256) / rq;
        let w = self.w as usize;

        for y in bb.y0..bb.y1 {
            let py = 4 * y - a.1;
            let row = (y as usize) * w;
            for x in bb.x0..bb.x1 {
                let px = 4 * x - a.0;
                let dot = px * dx + py * dy;
                let d2 = if dot <= 0 || len2 == 0 {
                    px * px + py * py
                } else if (dot as u32) >= len2 {
                    let ex = px - dx;
                    let ey = py - dy;
                    ex * ex + ey * ey
                } else {
                    let cross = (px * dy - py * dx).unsigned_abs();
                    if cross > 46000 {
                        continue;
                    }
                    ((cross * cross) / len2) as i32
                };
                if d2 >= r_out2 {
                    continue;
                }
                let cov = 128 + (((r2 - d2) * inv_2r_q8) >> 8);
                if cov <= 0 {
                    continue;
                }
                let idx = row + x as usize;
                self.px[idx] = if cov >= 256 {
                    color
                } else {
                    lerp565(self.px[idx], color, cov)
                };
            }
        }
        self.dirty.add(bb);
    }

    /// Thick anti-aliased line segment (pixel coordinates).
    #[inline]
    pub fn line(&mut self, a: (i32, i32), b: (i32, i32), half_w: i32, color: u16) {
        self.line_q((a.0 * 4, a.1 * 4), (b.0 * 4, b.1 * 4), half_w.max(1) * 4, color);
    }

    /// Quadratic Bezier curve in quarter-pixels (`a` -> `b` pulled toward `c`).
    #[inline(never)]
    pub fn curve_q(&mut self, a: (i32, i32), c: (i32, i32), b: (i32, i32), r_q: i32, color: u16) {
        let span = (c.0 - a.0).abs().max((c.1 - a.1).abs()) + (b.0 - c.0).abs().max((b.1 - c.1).abs());
        let n = (span / 36).clamp(3, 10);
        let nn = n * n;
        let half = nn / 2;
        let mut from = a;
        for t in 1..=n {
            let u = n - t;
            let uu = u * u;
            let ut2 = 2 * u * t;
            let tt = t * t;
            let to = (
                (uu * a.0 + ut2 * c.0 + tt * b.0 + half) / nn,
                (uu * a.1 + ut2 * c.1 + tt * b.1 + half) / nn,
            );
            self.line_q(from, to, r_q, color);
            from = to;
        }
    }

    /// Clean thin geometric vector digits (`0`..`9`), driven by a compact `.rodata` stroke table (~280 B).
    #[inline(never)]
    pub fn big_number_centered(&mut self, cx: i32, cy: i32, h: i32, stroke_q: i32, color: u16, mut val: u32) {
        let mut digits = [0u8; 10];
        let mut len = 0usize;
        if val == 0 {
            digits[0] = 0;
            len = 1;
        } else {
            while val > 0 && len < digits.len() {
                digits[len] = (val % 10) as u8;
                val /= 10;
                len += 1;
            }
            digits[..len].reverse();
        }
        let w = (h * 56) / 100;
        let gap = (h * 22) / 100;
        let total_w = (len as i32) * w + ((len as i32 - 1).max(0)) * gap;
        let x0 = cx - total_w / 2;
        let y0 = cy - h / 2;
        for i in 0..len {
            let dx = x0 + (i as i32) * (w + gap);
            self.vector_digit(dx, y0, w, h, stroke_q, color, digits[i]);
        }
    }

    fn vector_digit(&mut self, x0: i32, y0: i32, w: i32, h: i32, r_q: i32, col: u16, d: u8) {
        let pt = |u: u8, v: u8| -> (i32, i32) {
            (x0 * 4 + (u as i32 * w * 4) / 100, y0 * 4 + (v as i32 * h * 4) / 100)
        };
        let (start, end) = DIGIT_RANGES[(d as usize).min(9)];
        for &(kind, u0, v0, u1, v1, u2, v2) in &DIGIT_STROKES[start as usize..end as usize] {
            if kind == 0 {
                self.line_q(pt(u0, v0), pt(u1, v1), r_q, col);
            } else {
                self.curve_q(pt(u0, v0), pt(u1, v1), pt(u2, v2), r_q, col);
            }
        }
    }

    /// Rounded pill/card.
    pub fn card(&mut self, a: Area, r: i32, color: u16) {
        let r = r.min((a.x1 - a.x0) / 2).min((a.y1 - a.y0) / 2).max(0);
        if r == 0 {
            self.fill(a, color);
            return;
        }
        self.fill(Area::new(a.x0 + r, a.y0, a.x1 - r, a.y1), color);
        self.fill(Area::new(a.x0, a.y0 + r, a.x1, a.y1 - r), color);
        self.disc_aa((a.x0 + r, a.y0 + r), r, color);
        self.disc_aa((a.x1 - r - 1, a.y0 + r), r, color);
        self.disc_aa((a.x0 + r, a.y1 - r - 1), r, color);
        self.disc_aa((a.x1 - r - 1, a.y1 - r - 1), r, color);
    }

    /// Crisp 5x7 HUD text for small secondary labels (`BEST`, `HP`, `WIN`).
    pub fn text(&mut self, x: i32, y: i32, scale: i32, color: u16, s: &[u8]) {
        let scale = scale.max(1);
        let adv = 6 * scale;
        let mut cx = x;
        for &ch in s {
            let glyph = glyph_5x7(ch);
            for row in 0..7 {
                let bits = glyph[row];
                for col in 0..5 {
                    if (bits >> (4 - col)) & 1 != 0 {
                        self.fill(
                            Area::new(
                                cx + col * scale,
                                y + (row as i32) * scale,
                                cx + (col + 1) * scale,
                                y + (row as i32 + 1) * scale,
                            ),
                            color,
                        );
                    }
                }
            }
            cx += adv;
        }
    }

    pub fn text_centered(&mut self, cx: i32, y: i32, scale: i32, color: u16, s: &[u8]) {
        let w = (s.len() as i32 * 6 - 1).max(0) * scale.max(1);
        self.text(cx - w / 2, y, scale, color, s);
    }

    pub fn number_centered(&mut self, cx: i32, y: i32, scale: i32, color: u16, mut val: u32) {
        let mut buf = [0u8; 10];
        let mut len = 0usize;
        if val == 0 {
            buf[0] = b'0';
            len = 1;
        } else {
            while val > 0 && len < buf.len() {
                buf[len] = b'0' + (val % 10) as u8;
                val /= 10;
                len += 1;
            }
            buf[..len].reverse();
        }
        self.text_centered(cx, y, scale, color, &buf[..len]);
    }
}

/// Compact `.rodata` stroke table for geometric digits 0..=9: `(kind: 0=line/1=curve, u0, v0, u1, v1, u2, v2)`.
const DIGIT_RANGES: [(u8, u8); 10] = [
    (0, 6), (6, 9), (9, 14), (14, 20), (20, 23),
    (23, 29), (29, 35), (35, 37), (37, 45), (45, 51),
];

const DIGIT_STROKES: [(u8, u8, u8, u8, u8, u8, u8); 51] = [
    // 0 (0..6)
    (1, 50, 0, 100, 0, 100, 35), (0, 100, 35, 100, 65, 0, 0),
    (1, 100, 65, 100, 100, 50, 100), (1, 50, 100, 0, 100, 0, 65),
    (0, 0, 65, 0, 35, 0, 0), (1, 0, 35, 0, 0, 50, 0),
    // 1 (6..9)
    (0, 24, 18, 56, 0, 0, 0), (0, 56, 0, 56, 100, 0, 0), (0, 24, 100, 88, 100, 0, 0),
    // 2 (9..14)
    (1, 8, 26, 10, 0, 52, 0), (1, 52, 0, 96, 0, 96, 26),
    (1, 96, 26, 96, 48, 58, 66), (0, 58, 66, 4, 100, 0, 0), (0, 4, 100, 98, 100, 0, 0),
    // 3 (14..20)
    (1, 10, 20, 14, 0, 52, 0), (1, 52, 0, 94, 0, 94, 24),
    (1, 94, 24, 94, 48, 48, 48), (1, 48, 48, 98, 48, 98, 74),
    (1, 98, 74, 98, 100, 50, 100), (1, 50, 100, 10, 100, 6, 80),
    // 4 (20..23)
    (0, 74, 100, 74, 0, 0, 0), (0, 74, 0, 4, 68, 0, 0), (0, 4, 68, 98, 68, 0, 0),
    // 5 (23..29)
    (0, 92, 0, 16, 0, 0, 0), (0, 16, 0, 12, 46, 0, 0),
    (1, 12, 46, 34, 34, 58, 36), (1, 58, 36, 98, 40, 98, 68),
    (1, 98, 68, 98, 100, 50, 100), (1, 50, 100, 12, 100, 8, 82),
    // 6 (29..35)
    (1, 88, 14, 78, 0, 52, 0), (1, 52, 0, 4, 0, 4, 56),
    (1, 4, 56, 4, 100, 52, 100), (1, 52, 100, 98, 100, 98, 68),
    (1, 98, 68, 98, 38, 52, 38), (1, 52, 38, 8, 38, 4, 64),
    // 7 (35..37)
    (0, 6, 0, 96, 0, 0, 0), (0, 96, 0, 34, 100, 0, 0),
    // 8 (37..45)
    (1, 50, 0, 92, 0, 92, 24), (1, 92, 24, 92, 48, 50, 48),
    (1, 50, 48, 8, 48, 8, 24), (1, 8, 24, 8, 0, 50, 0),
    (1, 50, 48, 98, 48, 98, 74), (1, 98, 74, 98, 100, 50, 100),
    (1, 50, 100, 2, 100, 2, 74), (1, 2, 74, 2, 48, 50, 48),
    // 9 (45..51)
    (1, 12, 86, 22, 100, 48, 100), (1, 48, 100, 96, 100, 96, 44),
    (1, 96, 44, 96, 0, 48, 0), (1, 48, 0, 2, 0, 2, 32),
    (1, 2, 32, 2, 62, 48, 62), (1, 48, 62, 92, 62, 96, 36),
];

/// Compact `.rodata` 5x7 font table (41 glyphs x 7 bytes = 287 bytes; replaces ~1 KB match tree).
/// Index layout: 0..10 = '0'..'9', 10..36 = 'A'..'Z', 36='-', 37=':', 38='/', 39='.', 40='+'.
const FONT_5X7: [[u8; 7]; 41] = [
    [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E], // 0
    [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E], // 1
    [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F], // 2
    [0x0E, 0x11, 0x01, 0x06, 0x01, 0x11, 0x0E], // 3
    [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02], // 4
    [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E], // 5
    [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E], // 6
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08], // 7
    [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E], // 8
    [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C], // 9
    [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11], // A
    [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E], // B
    [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E], // C
    [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E], // D
    [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F], // E
    [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10], // F
    [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F], // G
    [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11], // H
    [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E], // I
    [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C], // J
    [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11], // K
    [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F], // L
    [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11], // M
    [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11], // N
    [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E], // O
    [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10], // P
    [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D], // Q
    [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11], // R
    [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E], // S
    [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04], // T
    [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E], // U
    [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04], // V
    [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11], // W
    [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11], // X
    [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04], // Y
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F], // Z
    [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00], // -
    [0x00, 0x04, 0x04, 0x00, 0x04, 0x04, 0x00], // :
    [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10], // /
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C], // .
    [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00], // +
];

#[inline]
fn glyph_5x7(ch: u8) -> [u8; 7] {
    let c = if ch >= b'a' && ch <= b'z' { ch - 32 } else { ch };
    let idx = if c >= b'0' && c <= b'9' {
        (c - b'0') as usize
    } else if c >= b'A' && c <= b'Z' {
        10 + (c - b'A') as usize
    } else {
        match c {
            b'-' => 36,
            b':' => 37,
            b'/' => 38,
            b'.' => 39,
            b'+' => 40,
            _ => return [0; 7],
        }
    };
    FONT_5X7[idx]
}
