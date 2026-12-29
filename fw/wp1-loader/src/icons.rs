//! Studio-grade `104x104` anti-aliased monochrome circular app icons for `wp1-loader`.
//!
//! Optimizations:
//! - 4-way quadrant symmetry for the circular backdrop (4x fewer distance evaluations).
//! - Quarter-pixel SDF anti-aliasing (`disc_q`, `ring_q`, `arc_q`, `line_q`, `rrect_q`) —
//!   silky smooth curves & diagonals with zero `isqrt`, zero `atan2`, zero FPU, zero 64-bit div.
//! - Zero heap allocations: renders directly into the loader's single contiguous `RES` RAM buffer.

pub const ICON_SZ: usize = 104;
pub const ICON_BYTES: usize = ICON_SZ * ICON_SZ * 2;

const BG_BLACK: u16 = 0x0000;
const CIRCLE_BG: u16 = 0x2945; // #282828 pure neutral stock-brightness charcoal (R==B, G==2*R)
const WHITE: u16 = 0xFFFF;
const MID_GREY: u16 = 0x7BEF;  // #7B7B7B clean neutral secondary tone inside icons

#[inline(always)]
fn lerp565(from: u16, to: u16, k: i32) -> u16 {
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

struct IconCanvas<'a> {
    px: &'a mut [u16],
}

impl<'a> IconCanvas<'a> {
    #[inline(always)]
    fn blend_at(&mut self, x: i32, y: i32, col: u16, cov: i32) {
        let i = (y as usize) * ICON_SZ + (x as usize);
        self.px[i] = if cov >= 256 {
            col
        } else {
            lerp565(self.px[i], col, cov)
        };
    }

    /// 4-way symmetric anti-aliased `104x104` circle backdrop with bulk span fills (~15x faster).
    #[inline(never)]
    fn clear_circle(&mut self) {
        let half = (ICON_SZ / 2) as i32; // 52
        let r2 = 101i32; // 50.5 px radius in half-pixels
        let r_in2 = (r2 - 2) * (r2 - 2);
        let r_out2 = (r2 + 2) * (r2 + 2);
        let r2_plus = r2 * r2 + 2 * r2;
        let inv_4r = (256 * 256) / (4 * r2);

        for y in 0..half {
            let dy = 2 * y - 103;
            let dy2 = dy * dy;
            let r_top = (y as usize) * ICON_SZ;
            let r_bot = (ICON_SZ - 1 - y as usize) * ICON_SZ;
            if dy2 >= r_out2 {
                self.px[r_top..r_top + ICON_SZ].fill(BG_BLACK);
                self.px[r_bot..r_bot + ICON_SZ].fill(BG_BLACK);
                continue;
            }
            for x in 0..half {
                let dx = 2 * x - 103;
                let d2 = dx * dx + dy2;
                let xl = x as usize;
                let xr = ICON_SZ - 1 - xl;
                if d2 <= r_in2 {
                    self.px[r_top + xl..r_top + xr + 1].fill(CIRCLE_BG);
                    self.px[r_bot + xl..r_bot + xr + 1].fill(CIRCLE_BG);
                    break;
                }
                let c = if d2 >= r_out2 {
                    BG_BLACK
                } else {
                    let cov = (((r2_plus - d2) * inv_4r) >> 8).clamp(0, 256);
                    lerp565(BG_BLACK, CIRCLE_BG, cov)
                };
                self.px[r_top + xl] = c;
                self.px[r_top + xr] = c;
                self.px[r_bot + xl] = c;
                self.px[r_bot + xr] = c;
            }
        }
    }

    /// Quarter-pixel anti-aliased disc (`cx, cy, r` in quarter-pixels, i.e., `px * 4`).
    #[inline(never)]
    fn disc_q(&mut self, cx: i32, cy: i32, r_q: i32, col: u16) {
        let s = ICON_SZ as i32;
        let pad = (r_q + 7) / 4 + 1;
        let x0 = (cx / 4 - pad).max(0);
        let y0 = (cy / 4 - pad).max(0);
        let x1 = (cx / 4 + pad + 1).min(s);
        let y1 = (cy / 4 + pad + 1).min(s);
        let r2 = r_q * r_q;
        let r_out2 = (r_q + 4) * (r_q + 4);
        let inv_2r_q8 = (32 * 256) / r_q.max(2);

        for y in y0..y1 {
            let dy = 4 * y + 2 - cy;
            let dy2 = dy * dy;
            for x in x0..x1 {
                let dx = 4 * x + 2 - cx;
                let d2 = dx * dx + dy2;
                if d2 >= r_out2 {
                    continue;
                }
                let cov = 128 + (((r2 - d2) * inv_2r_q8) >> 8);
                if cov > 0 {
                    self.blend_at(x, y, col, cov);
                }
            }
        }
    }

    #[inline(always)]
    fn disc(&mut self, cx: i32, cy: i32, r: i32, col: u16) {
        self.disc_q(cx * 4, cy * 4, r * 4, col);
    }

    /// Quarter-pixel anti-aliased ring (`r_mid`, `hw` in quarter-pixels).
    #[inline(never)]
    fn ring_q(&mut self, cx: i32, cy: i32, r_mid: i32, hw: i32, col: u16) {
        let s = ICON_SZ as i32;
        let ro = r_mid + hw;
        let ri = (r_mid - hw).max(4);
        let pad = (ro + 7) / 4 + 1;
        let x0 = (cx / 4 - pad).max(0);
        let y0 = (cy / 4 - pad).max(0);
        let x1 = (cx / 4 + pad + 1).min(s);
        let y1 = (cy / 4 + pad + 1).min(s);
        let ro2 = ro * ro;
        let ri2 = ri * ri;
        let ro_out2 = (ro + 4) * (ro + 4);
        let ri_in2 = (ri - 4).max(0) * (ri - 4).max(0);
        let inv_2ro = (32 * 256) / ro.max(2);
        let inv_2ri = (32 * 256) / ri.max(2);

        for y in y0..y1 {
            let dy = 4 * y + 2 - cy;
            let dy2 = dy * dy;
            for x in x0..x1 {
                let dx = 4 * x + 2 - cx;
                let d2 = dx * dx + dy2;
                if d2 >= ro_out2 || d2 <= ri_in2 {
                    continue;
                }
                let cov_o = (128 + (((ro2 - d2) * inv_2ro) >> 8)).clamp(0, 256);
                let cov_i = (128 + (((d2 - ri2) * inv_2ri) >> 8)).clamp(0, 256);
                let cov = cov_o.min(cov_i);
                if cov > 0 {
                    self.blend_at(x, y, col, cov);
                }
            }
        }
    }

    /// Smooth bottom paddle arc for Circle Pong: exact circular arc in `dy > 0, |dx| <= dy * slope` + AA end-caps.
    #[inline(never)]
    fn bottom_arc_q(&mut self, cx: i32, cy: i32, r_mid: i32, hw: i32, col: u16) {
        let s = ICON_SZ as i32;
        let ro = r_mid + hw;
        let ri = (r_mid - hw).max(4);
        let pad = (ro + 7) / 4 + 1;
        let x0 = (cx / 4 - pad).max(0);
        let y0 = (cy / 4).max(0);
        let x1 = (cx / 4 + pad + 1).min(s);
        let y1 = (cy / 4 + pad + 1).min(s);
        let ro2 = ro * ro;
        let ri2 = ri * ri;
        let ro_out2 = (ro + 4) * (ro + 4);
        let ri_in2 = (ri - 4).max(0) * (ri - 4).max(0);
        let inv_2ro = (32 * 256) / ro.max(2);
        let inv_2ri = (32 * 256) / ri.max(2);

        // +/- 32 deg from bottom (6 o'clock): sin(32) ~= 0.53, cos(32) ~= 0.85, tan(32) ~= 5/8
        for y in y0..y1 {
            let dy = 4 * y + 2 - cy;
            if dy <= 0 {
                continue;
            }
            let dy2 = dy * dy;
            for x in x0..x1 {
                let dx = 4 * x + 2 - cx;
                if dx.abs() * 8 > dy * 5 {
                    continue;
                }
                let d2 = dx * dx + dy2;
                if d2 >= ro_out2 || d2 <= ri_in2 {
                    continue;
                }
                let cov_o = (128 + (((ro2 - d2) * inv_2ro) >> 8)).clamp(0, 256);
                let cov_i = (128 + (((d2 - ri2) * inv_2ri) >> 8)).clamp(0, 256);
                let cov = cov_o.min(cov_i);
                if cov > 0 {
                    self.blend_at(x, y, col, cov);
                }
            }
        }
        // Exact rounded end-caps at +/- 32 deg
        let cap_dx = (r_mid * 53) / 100;
        let cap_dy = (r_mid * 85) / 100;
        self.disc_q(cx - cap_dx, cy + cap_dy, hw, col);
        self.disc_q(cx + cap_dx, cy + cap_dy, hw, col);
    }

    fn rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, col: u16) {
        let s = ICON_SZ as i32;
        let ax0 = x0.max(0);
        let ay0 = y0.max(0);
        let ax1 = x1.min(s);
        let ay1 = y1.min(s);
        for y in ay0..ay1 {
            let row = (y as usize) * ICON_SZ;
            self.px[row + ax0 as usize..row + ax1 as usize].fill(col);
        }
    }

    /// Anti-aliased rounded rectangle (`x0..x1`, `y0..y1`, corner radius `r`).
    #[inline(never)]
    fn rrect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, r: i32, col: u16) {
        let r = r.min((x1 - x0) / 2).min((y1 - y0) / 2).max(0);
        if r == 0 {
            self.rect(x0, y0, x1, y1, col);
            return;
        }
        self.rect(x0 + r, y0, x1 - r, y1, col);
        self.rect(x0, y0 + r, x1, y1 - r, col);
        let rq = r * 4;
        self.disc_q((x0 + r) * 4, (y0 + r) * 4, rq, col);
        self.disc_q((x1 - r) * 4, (y0 + r) * 4, rq, col);
        self.disc_q((x0 + r) * 4, (y1 - r) * 4, rq, col);
        self.disc_q((x1 - r) * 4, (y1 - r) * 4, rq, col);
    }

    /// Quarter-pixel anti-aliased rounded-cap line segment (zero `isqrt`, zero 64-bit div).
    #[inline(never)]
    fn line_q(&mut self, ax: i32, ay: i32, bx: i32, by: i32, r_q: i32, col: u16) {
        let s = ICON_SZ as i32;
        let pad = (r_q + 7) / 4 + 1;
        let x0 = (ax.min(bx) / 4 - pad).max(0);
        let y0 = (ay.min(by) / 4 - pad).max(0);
        let x1 = (ax.max(bx) / 4 + pad + 1).min(s);
        let y1 = (ay.max(by) / 4 + pad + 1).min(s);
        let dx = bx - ax;
        let dy = by - ay;
        let len2 = (dx * dx + dy * dy) as u32;
        let r2 = r_q * r_q;
        let r_out2 = (r_q + 4) * (r_q + 4);
        let inv_2r_q8 = (32 * 256) / r_q.max(2);

        for y in y0..y1 {
            let py = 4 * y + 2 - ay;
            for x in x0..x1 {
                let px = 4 * x + 2 - ax;
                let dot = px * dx + py * dy;
                let d2 = if dot <= 0 || len2 == 0 {
                    px * px + py * py
                } else if (dot as u32) >= len2 {
                    let ex = px - dx;
                    let ey = py - dy;
                    ex * ex + ey * ey
                } else {
                    let cross = (px * dy - py * dx).unsigned_abs();
                    ((cross * cross) / len2) as i32
                };
                if d2 >= r_out2 {
                    continue;
                }
                let cov = 128 + (((r2 - d2) * inv_2r_q8) >> 8);
                if cov > 0 {
                    self.blend_at(x, y, col, cov);
                }
            }
        }
    }

    #[inline(always)]
    fn line(&mut self, ax: i32, ay: i32, bx: i32, by: i32, r_q: i32, col: u16) {
        self.line_q(ax * 4, ay * 4, bx * 4, by * 4, r_q, col);
    }
}

fn contains_ci(name: &[u8], needle: &[u8]) -> bool {
    let mut len = 0;
    while len < name.len() && name[len] != 0 {
        len += 1;
    }
    if len < needle.len() {
        return false;
    }
    for s in 0..=(len - needle.len()) {
        let mut ok = true;
        for i in 0..needle.len() {
            let mut a = name[s + i];
            let mut b = needle[i];
            if a >= b'A' && a <= b'Z' { a += 32; }
            if b >= b'A' && b <= b'Z' { b += 32; }
            if a != b {
                ok = false;
                break;
            }
        }
        if ok {
            return true;
        }
    }
    false
}

/// Renders only the 4-way symmetric anti-aliased `104x104` circular backdrop into `out_px`.
/// Call once into icon 0, then `memcpy` into icons `1..N` before calling `draw_app_glyph`.
#[inline(never)]
pub fn fill_circle_backdrop(out_px: &mut [u16]) {
    let mut c = IconCanvas { px: out_px };
    c.clear_circle();
}

/// Renders a studio-grade anti-aliased `104x104` monochrome circular icon for `name`.
#[allow(dead_code)]
#[inline(never)]
pub fn render_app_icon(name: &[u8], out_px: &mut [u16]) {
    fill_circle_backdrop(out_px);
    draw_app_glyph(name, out_px);
}

/// Draws only the crisp white/grey pictogram for `name` onto a pre-filled `104x104` backdrop.
#[inline(never)]
pub fn draw_app_glyph(name: &[u8], out_px: &mut [u16]) {
    let mut c = IconCanvas { px: out_px };
    let mid = 52 * 4; // exact center (52.0, 52.0) in quarter-pixels

    if contains_ci(name, b"circle") {
        // Circle Pong: exact smooth ring + curved bottom paddle arc + crisp ball
        c.ring_q(mid, mid, 23 * 4, 11, MID_GREY);
        c.bottom_arc_q(mid, mid, 23 * 4, 12, WHITE);
        c.disc_q(56 * 4, 46 * 4, 19, WHITE);
    } else if contains_ci(name, b"tetris") || contains_ci(name, b"block") {
        // Tetris: classic balanced T-tetromino (4 crisp rounded squares)
        let b = 13;
        let g = 3;
        let x0 = 52 - (3 * b + 2 * g) / 2;
        let y0 = 37;
        for i in 0..3 {
            let x = x0 + i * (b + g);
            c.rrect(x, y0, x + b, y0 + b, 3, WHITE);
        }
        let mx = x0 + (b + g);
        c.rrect(mx, y0 + b + g, mx + b, y0 + 2 * b + g, 3, WHITE);
    } else if contains_ci(name, b"snake") {
        // Snake: smooth rounded S-path + crisp food orb
        c.line(33, 66, 63, 66, 14, WHITE);
        c.line(63, 66, 63, 52, 14, WHITE);
        c.line(63, 52, 39, 52, 14, WHITE);
        c.line(39, 52, 39, 38, 14, WHITE);
        c.line(39, 38, 56, 38, 14, WHITE);
        c.disc_q(71 * 4, 38 * 4, 18, WHITE);
    } else if contains_ci(name, b"2048") {
        // 2048: 2x2 balanced rounded tiles with tonal contrast
        c.rrect(31, 31, 50, 50, 5, WHITE);
        c.rrect(54, 31, 73, 50, 5, MID_GREY);
        c.rrect(31, 54, 50, 73, 5, MID_GREY);
        c.rrect(54, 54, 73, 73, 5, WHITE);
    } else if contains_ci(name, b"chess") {
        // Chess: clean geometric pawn silhouette (head, collar, tapered stem, base)
        c.disc_q(mid, 35 * 4, 34, WHITE);
        c.rrect(41, 45, 63, 50, 2, WHITE);
        c.rrect(44, 50, 60, 65, 3, WHITE);
        c.rrect(34, 65, 70, 73, 4, WHITE);
    } else if contains_ci(name, b"mine") {
        // Minesweeper: crisp sea mine with 8 AA spikes + specular glint
        c.line(52, 29, 52, 75, 9, WHITE);
        c.line(29, 52, 75, 52, 9, WHITE);
        c.line(36, 36, 68, 68, 9, WHITE);
        c.line(68, 36, 36, 68, 9, WHITE);
        c.disc_q(mid, mid, 50, WHITE);
        c.disc_q(48 * 4, 48 * 4, 11, CIRCLE_BG);
    } else if contains_ci(name, b"sudoku") {
        // Sudoku: crisp rounded outer frame + inner 3x3 grid
        c.rrect(30, 30, 74, 74, 6, WHITE);
        c.rrect(34, 34, 70, 70, 3, CIRCLE_BG);
        c.rect(45, 34, 48, 70, WHITE);
        c.rect(56, 34, 59, 70, WHITE);
        c.rect(34, 45, 70, 48, WHITE);
        c.rect(34, 56, 70, 59, WHITE);
    } else if contains_ci(name, b"tic") {
        // Tic Tac Toe: crisp AA X + AA O ring
        c.line(31, 43, 47, 59, 12, WHITE);
        c.line(47, 43, 31, 59, 12, WHITE);
        c.ring_q(66 * 4, 51 * 4, 34, 11, WHITE);
    } else if contains_ci(name, b"hex") {
        // Hex Pulse: clean regular hexagon with one open gate + player orb
        let v = [(52, 28), (73, 40), (73, 64), (52, 76), (31, 64), (31, 40)];
        for i in 1..6 {
            let a = v[i];
            let b = v[(i + 1) % 6];
            c.line(a.0, a.1, b.0, b.1, 11, WHITE);
        }
        c.line(v[0].0, v[0].1, v[1].0, v[1].1, 9, MID_GREY);
        c.disc_q(mid, mid, 19, WHITE);
    } else if contains_ci(name, b"bash") || contains_ci(name, b"watch") {
        // Watch Bash: 4 rounded arena paddles + center ball
        c.rrect(39, 30, 65, 36, 3, WHITE);
        c.rrect(39, 68, 65, 74, 3, WHITE);
        c.rrect(30, 39, 36, 65, 3, MID_GREY);
        c.rrect(68, 39, 74, 65, 3, MID_GREY);
        c.disc_q(mid, mid, 19, WHITE);
    } else if contains_ci(name, b"maze") {
        // Maze: clean labyrinth frame + exit gap + steel marble
        c.rrect(30, 30, 74, 74, 6, WHITE);
        c.rrect(34, 34, 70, 70, 3, CIRCLE_BG);
        c.rect(58, 70, 68, 75, CIRCLE_BG);
        c.rect(34, 46, 56, 50, WHITE);
        c.rect(52, 46, 56, 62, WHITE);
        c.rect(42, 58, 46, 70, WHITE);
        c.disc_q(41 * 4, 40 * 4, 15, WHITE);
    } else if contains_ci(name, b"pet") {
        // Pet: smooth capsule companion with rounded ears & expressive eyes
        c.disc(40, 37, 7, WHITE);
        c.disc(64, 37, 7, WHITE);
        c.rrect(33, 39, 71, 69, 15, WHITE);
        c.disc_q(45 * 4, 52 * 4, 11, CIRCLE_BG);
        c.disc_q(59 * 4, 52 * 4, 11, CIRCLE_BG);
    } else if contains_ci(name, b"canvas") {
        // OpenForm Canvas: smooth diagonal stylus + ink stroke
        c.line(40, 64, 66, 38, 15, WHITE);
        c.disc_q(36 * 4, 68 * 4, 11, WHITE);
        c.line(48, 70, 69, 70, 8, MID_GREY);
    } else if contains_ci(name, b"card") {
        // Openform Cards: layered rounded cards with text hairlines
        c.rrect(38, 30, 73, 60, 7, MID_GREY);
        c.rrect(31, 40, 66, 73, 7, WHITE);
        c.rect(38, 52, 58, 55, CIRCLE_BG);
        c.rect(38, 59, 52, 62, CIRCLE_BG);
    } else if contains_ci(name, b"vault") || contains_ci(name, b"stealth") {
        // Stealth Vault: minimalist geometric padlock silhouette (shackle ring + body + keyhole)
        c.ring_q(mid, 41 * 4, 42, 13, WHITE);
        c.rect(36, 44, 68, 52, CIRCLE_BG);
        c.rrect(32, 47, 72, 74, 6, WHITE);
        c.disc_q(mid, 58 * 4, 15, CIRCLE_BG);
        c.rect(50, 58, 54, 68, CIRCLE_BG);
    } else if contains_ci(name, b"lab") || contains_ci(name, b"hardware") {
        // Hardware Lab: precision microchip with symmetric pins
        for d in [-10, 0, 10] {
            c.rect(52 + d - 1, 29, 52 + d + 2, 75, WHITE);
            c.rect(29, 52 + d - 1, 75, 52 + d + 2, WHITE);
        }
        c.rrect(36, 36, 68, 68, 6, WHITE);
        c.rrect(43, 43, 61, 61, 3, CIRCLE_BG);
    } else if contains_ci(name, b"setting") {
        // Settings: crisp 8-tooth gear ring
        c.line(52, 29, 52, 75, 13, WHITE);
        c.line(29, 52, 75, 52, 13, WHITE);
        c.line(36, 36, 68, 68, 13, WHITE);
        c.line(68, 36, 36, 68, 13, WHITE);
        c.disc_q(mid, mid, 68, WHITE);
        c.disc_q(mid, mid, 32, CIRCLE_BG);
    } else if contains_ci(name, b"exercise") || contains_ci(name, b"sport") {
        // Exercise: bold athletic energy bolt
        c.line(56, 30, 41, 53, 14, WHITE);
        c.line(41, 53, 57, 53, 12, WHITE);
        c.line(57, 53, 46, 74, 14, WHITE);
    } else if contains_ci(name, b"heart") {
        // Heart Rate: smooth geometric monochrome heart
        c.disc_q(42 * 4, 44 * 4, 42, WHITE);
        c.disc_q(62 * 4, 44 * 4, 42, WHITE);
        c.line(35, 49, 52, 71, 20, WHITE);
        c.line(69, 49, 52, 71, 20, WHITE);
        c.disc_q(52 * 4, 54 * 4, 34, WHITE);
    } else if contains_ci(name, b"timer") {
        // Timer: crisp stopwatch dial + crown + hand
        c.rect(46, 28, 58, 32, WHITE);
        c.ring_q(mid, 55 * 4, 72, 11, WHITE);
        c.line(52, 55, 52, 43, 10, WHITE);
        c.line(52, 55, 62, 55, 10, WHITE);
    } else if contains_ci(name, b"alarm") {
        // Alarm: clean bell silhouette + clapper
        c.disc_q(mid, 45 * 4, 52, WHITE);
        c.rrect(39, 45, 65, 64, 4, WHITE);
        c.rrect(33, 61, 71, 67, 3, WHITE);
        c.disc_q(mid, 71 * 4, 16, WHITE);
    } else if contains_ci(name, b"flash") {
        // Flashlight: sleek vertical torch + beam rays
        c.rrect(44, 46, 60, 74, 4, WHITE);
        c.rrect(39, 38, 65, 48, 3, WHITE);
        c.line(52, 27, 52, 33, 8, MID_GREY);
        c.line(39, 30, 43, 34, 8, MID_GREY);
        c.line(65, 30, 61, 34, 8, MID_GREY);
    } else if contains_ci(name, b"find") || contains_ci(name, b"phone") {
        // Find Phone: clean handset outline + broadcast waves
        c.rrect(39, 31, 65, 73, 6, WHITE);
        c.rrect(43, 36, 61, 65, 3, CIRCLE_BG);
        c.disc_q(mid, 69 * 4, 7, CIRCLE_BG);
        c.disc_q(mid, 50 * 4, 12, WHITE);
    } else {
        // Clean geometric fallback
        c.rrect(35, 35, 69, 69, 9, WHITE);
        c.disc(52, 52, 6, CIRCLE_BG);
    }
}
