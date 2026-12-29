//! Zero-heap AMOLED decoders (RLE1, RLE2, PAL4 16-color PackBits) + stealth zero-glow palette
//! + peripheral `HH:MM` clock camouflage + silent 1-pixel bottom edge progress indicator.
//!
//! Strict monochrome OLED neutral grey rule (`grey565`: `R == B, G == 2*R`) for stealth reading.

use crate::fsm::{EDGE_LEFT, EDGE_RIGHT, EDGE_W, SCREEN_H, SCREEN_W};

/// Pure neutral RGB565 grey (guaranteed zero colour cast on OLED).
#[inline]
pub const fn grey565(luma: u8) -> u16 {
    let r = (luma as u16) >> 3;
    let g = r << 1;
    (r << 11) | (g << 5) | r
}

/// 3 Stealth AMOLED Zero-Glow Presets (pure `#000000` background so pixels stay physically off).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DimPreset {
    /// Ultra-stealth dim classroom/exam mode (`#000000` -> `#383838`)
    StealthLow,
    /// Balanced desk reading (`#000000` -> `#505050`)
    StealthMid,
    /// Bright overhead lighting (`#000000` -> `#787878`)
    StealthHigh,
}

impl DimPreset {
    pub const fn lut_rgb565(self) -> [u16; 4] {
        match self {
            Self::StealthLow => [0x0000, grey565(24), grey565(40), grey565(56)],
            Self::StealthMid => [0x0000, grey565(32), grey565(56), grey565(80)],
            Self::StealthHigh => [0x0000, grey565(48), grey565(80), grey565(120)],
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::StealthLow => Self::StealthMid,
            Self::StealthMid => Self::StealthHigh,
            Self::StealthHigh => Self::StealthLow,
        }
    }

    pub const fn level_index(self) -> u8 {
        match self {
            Self::StealthLow => 1,
            Self::StealthMid => 2,
            Self::StealthHigh => 3,
        }
    }
}

/// Crisp 5x7 pixel font for digits `0..9`, `:` (10), and minimal uppercase labels.
pub const DIGITS_5X7: [[u8; 7]; 11] = [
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
    [0x00, 0x04, 0x04, 0x00, 0x04, 0x04, 0x00], // :
];

pub struct RleDecoder<'a> {
    data: &'a [u8],
    pos: usize,
    two_bit: bool,
    cur_val: u8,
    cur_rem: u16,
}

impl<'a> RleDecoder<'a> {
    pub const fn new_1bit(data: &'a [u8]) -> Self {
        Self { data, pos: 0, two_bit: false, cur_val: 0, cur_rem: 0 }
    }

    pub const fn new_2bit(data: &'a [u8]) -> Self {
        Self { data, pos: 0, two_bit: true, cur_val: 0, cur_rem: 0 }
    }

    #[inline]
    fn refill(&mut self) -> bool {
        if self.pos >= self.data.len() {
            return false;
        }
        let b = self.data[self.pos];
        self.pos += 1;
        if self.two_bit {
            self.cur_val = (b >> 6) & 0x03;
            self.cur_rem = ((b & 0x3F) as u16) + 1;
        } else {
            self.cur_val = if (b & 0x80) != 0 { 3 } else { 0 };
            self.cur_rem = ((b & 0x7F) as u16) + 1;
        }
        true
    }

    pub fn skip_pixels(&mut self, mut count: usize) {
        while count > 0 {
            if self.cur_rem == 0 && !self.refill() {
                break;
            }
            let take = count.min(self.cur_rem as usize);
            self.cur_rem -= take as u16;
            count -= take;
        }
    }

    pub fn decode_rgb565_row(&mut self, out: &mut [u16], lut: &[u16; 4]) {
        let mut idx = 0;
        while idx < out.len() {
            if self.cur_rem == 0 && !self.refill() {
                out[idx..].fill(lut[0]);
                break;
            }
            let take = (out.len() - idx).min(self.cur_rem as usize);
            let col = lut[(self.cur_val & 0x03) as usize];
            out[idx..idx + take].fill(col);
            idx += take;
            self.cur_rem -= take as u16;
        }
    }
}

/// Blit a `PAL4` (32-byte 16-entry RGB565 LE palette + 4-bit PackBits nibble stream) image
/// directly onto a full `410x502` RGB565 framebuffer at `(dst_x, dst_y)` with integer `scale` (1 or 2).
///
/// PackBits nibble stream:
/// - Control byte `c < 128`: literal `n = c + 1` pixels packed 2 nibbles per byte (high nibble first),
///   occupying `(n + 1) / 2` bytes immediately following `c`.
/// - Control byte `c >= 128`: run of `n = (c - 128) + 2` pixels (2..=129) repeating the next byte's low nibble.
pub fn blit_pal4(
    fb: &mut [u16],
    dst_x: i32,
    dst_y: i32,
    img_w: u16,
    img_h: u16,
    scale: u8,
    blob: &[u8],
) -> bool {
    if blob.len() < 32 || img_w == 0 || img_h == 0 {
        return false;
    }
    let sc = if scale >= 2 { 2i32 } else { 1i32 };
    let mut pal = [0u16; 16];
    for i in 0..16 {
        pal[i] = u16::from_le_bytes([blob[i * 2], blob[i * 2 + 1]]);
    }

    let total_px = (img_w as usize) * (img_h as usize);
    let w = img_w as usize;
    let mut pos = 32usize;
    let mut px_idx = 0usize;

    let mut put = |idx: usize, col: u16| {
        let sx = (idx % w) as i32;
        let sy = (idx / w) as i32;
        let x0 = dst_x + sx * sc;
        let y0 = dst_y + sy * sc;
        for dy in 0..sc {
            let py = y0 + dy;
            if py < 0 || py >= SCREEN_H {
                continue;
            }
            let row = (py as usize) * (SCREEN_W as usize);
            for dx in 0..sc {
                let px = x0 + dx;
                if px >= 0 && px < SCREEN_W {
                    fb[row + px as usize] = col;
                }
            }
        }
    };

    while pos < blob.len() && px_idx < total_px {
        let ctrl = blob[pos];
        pos += 1;
        if ctrl < 128 {
            let count = (ctrl as usize) + 1;
            let bytes_needed = (count + 1) / 2;
            if pos + bytes_needed > blob.len() {
                break;
            }
            for i in 0..count {
                if px_idx >= total_px {
                    break;
                }
                let byte = blob[pos + (i / 2)];
                let nib = if (i & 1) == 0 { (byte >> 4) & 0x0F } else { byte & 0x0F };
                put(px_idx, pal[nib as usize]);
                px_idx += 1;
            }
            pos += bytes_needed;
        } else {
            if pos >= blob.len() {
                break;
            }
            let count = (ctrl as usize - 128) + 2;
            let nib = (blob[pos] & 0x0F) as usize;
            pos += 1;
            let col = pal[nib];
            let end = (px_idx + count).min(total_px);
            while px_idx < end {
                put(px_idx, col);
                px_idx += 1;
            }
        }
    }
    true
}

/// Draw boring minimalist dim clock face (`HH:MM`) onto full 410x502 framebuffer.
pub fn render_stealth_clock(fb: &mut [u16], preset: DimPreset, hour: u8, minute: u8, show_dim_dots: bool) {
    let lut = preset.lut_rgb565();
    fb.fill(lut[0]);
    let glyphs = [
        (hour / 10) as usize,
        (hour % 10) as usize,
        10,
        (minute / 10) as usize,
        (minute % 10) as usize,
    ];
    let scale = 9i32;
    let x0 = (SCREEN_W - 270) / 2;
    let y0 = (SCREEN_H - 63) / 2;

    for (gi, &g_idx) in glyphs.iter().enumerate() {
        let glyph = DIGITS_5X7[g_idx.min(10)];
        for (gy, &bits) in glyph.iter().enumerate() {
            for gx in 0..5i32 {
                if (bits & (1 << (4 - gx))) != 0 {
                    let bx = x0 + (gi as i32) * 6 * scale + gx * scale;
                    let by = y0 + (gy as i32) * scale;
                    for dy in 0..scale {
                        let row = ((by + dy) as usize) * (SCREEN_W as usize);
                        let xs = bx as usize;
                        fb[row + xs..row + xs + scale as usize].fill(lut[3]);
                    }
                }
            }
        }
    }

    // Subtle 1..3 dim dots centered in corner-safe bottom band (x=194..216, y=474)
    if show_dim_dots {
        let lvl = preset.level_index() as usize;
        let row = 474usize * (SCREEN_W as usize);
        let x_start = (SCREEN_W as usize - (lvl * 10 - 6)) / 2;
        for d in 0..lvl {
            let x = x_start + d * 10;
            fb[row + x] = lut[2];
            fb[row + x + 1] = lut[2];
            fb[row + (SCREEN_W as usize) + x] = lut[2];
            fb[row + (SCREEN_W as usize) + x + 1] = lut[2];
        }
    }
}

/// Render an RLE1 or RLE2 card/strip onto full 410x502 framebuffer with corner-safe top-center
/// `HH:MM` camo clock and silent 1-pixel bottom edge progress indicator (`EDGE_LEFT..EDGE_RIGHT`).
pub fn render_rle_card(
    fb: &mut [u16],
    rle_blob: &[u8],
    two_bit: bool,
    scroll_y: u16,
    preset: DimPreset,
    hour: u8,
    minute: u8,
    card_idx: u16,
    card_total: u16,
    paused_pulse: bool,
) {
    let lut = preset.lut_rgb565();
    let mut dec = if two_bit {
        RleDecoder::new_2bit(rle_blob)
    } else {
        RleDecoder::new_1bit(rle_blob)
    };
    dec.skip_pixels((scroll_y as usize) * (SCREEN_W as usize));

    for y in 0..(SCREEN_H as usize) {
        let row_start = y * (SCREEN_W as usize);
        dec.decode_rgb565_row(&mut fb[row_start..row_start + SCREEN_W as usize], &lut);
    }

    // Corner-safe top-center dim clock camouflage (x=176..234, y=22..36)
    draw_camo_clock(fb, lut[2], hour, minute);

    // Corner-safe 1-pixel silent progress/pause bar strictly inside EDGE_LEFT..EDGE_RIGHT (y=484)
    let bar_row = 484usize * (SCREEN_W as usize);
    let x0 = EDGE_LEFT as usize;
    let x1 = EDGE_RIGHT as usize;
    fb[bar_row + x0..bar_row + x1].fill(lut[0]);
    if card_total > 0 {
        let w = ((((card_idx as u32) + 1) * (EDGE_W as u32)) / (card_total as u32))
            .min(EDGE_W as u32) as usize;
        let col = if paused_pulse { lut[3] } else { lut[1] };
        fb[bar_row + x0..bar_row + x0 + w].fill(col);
    }
}

pub fn draw_camo_clock(fb: &mut [u16], col: u16, hour: u8, minute: u8) {
    let glyphs = [
        (hour / 10) as usize,
        (hour % 10) as usize,
        10,
        (minute / 10) as usize,
        (minute % 10) as usize,
    ];
    // Centered in corner-safe top HUD strip: 5 glyphs * 12px = 58px wide -> x = 176..234, y = 22..36
    let x0 = (SCREEN_W as usize - 58) / 2;
    for (gi, &g_idx) in glyphs.iter().enumerate() {
        let glyph = DIGITS_5X7[g_idx.min(10)];
        for (gy, &bits) in glyph.iter().enumerate() {
            let py = 22 + gy * 2;
            let r0 = py * (SCREEN_W as usize);
            let r1 = (py + 1) * (SCREEN_W as usize);
            for gx in 0..5usize {
                if (bits & (1 << (4 - gx))) != 0 {
                    let px = x0 + gi * 12 + gx * 2;
                    fb[r0 + px] = col;
                    fb[r0 + px + 1] = col;
                    fb[r1 + px] = col;
                    fb[r1 + px + 1] = col;
                }
            }
        }
    }
}

/// Draw a tiny 5x7 uppercase ASCII word (`A-Z`, `0-9`, ` `, `:`, `/`, `-`, `.`) for minimal UI pills.
pub fn draw_micro_text(fb: &mut [u16], x0: i32, y0: i32, scale: i32, col: u16, text: &[u8]) {
    let mut cx = x0;
    for &ch in text {
        if let Some(g) = glyph_5x7(ch) {
            for (gy, &bits) in g.iter().enumerate() {
                for gx in 0..5i32 {
                    if (bits & (1 << (4 - gx))) != 0 {
                        for dy in 0..scale {
                            let py = y0 + (gy as i32) * scale + dy;
                            if py < 0 || py >= SCREEN_H { continue; }
                            let row = (py as usize) * (SCREEN_W as usize);
                            for dx in 0..scale {
                                let px = cx + gx * scale + dx;
                                if px >= 0 && px < SCREEN_W {
                                    fb[row + px as usize] = col;
                                }
                            }
                        }
                    }
                }
            }
        }
        cx += 6 * scale;
    }
}

fn glyph_5x7(ch: u8) -> Option<[u8; 7]> {
    let c = if ch.is_ascii_lowercase() { ch - 32 } else { ch };
    Some(match c {
        b'0'..=b'9' => DIGITS_5X7[(c - b'0') as usize],
        b':' => DIGITS_5X7[10],
        b'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        b'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        b'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        b'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        b'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        b'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        b'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        b'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        b'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        b'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        b'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        b'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        b'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        b'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        b'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        b'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        b'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        b'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        b'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        b'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        b'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        b'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        b'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        b'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        b'-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        b'/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        b'.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rle2_decode_and_skip_exact() {
        let encoded = [(0u8 << 6) | 3, (3u8 << 6) | 1, (1u8 << 6) | 1];
        let lut = DimPreset::StealthMid.lut_rgb565();
        let mut dec = RleDecoder::new_2bit(&encoded);
        dec.skip_pixels(3);
        let mut row = [0u16; 5];
        dec.decode_rgb565_row(&mut row, &lut);
        assert_eq!(row, [lut[0], lut[3], lut[3], lut[1], lut[1]]);
    }

    #[test]
    fn pal4_packbits_blits_with_2x_scale() {
        let mut blob = [0u8; 32 + 5];
        // palette[0] = 0x0000, palette[1] = 0xFFFF, palette[2] = 0x738E
        blob[2..4].copy_from_slice(&0xFFFFu16.to_le_bytes());
        blob[4..6].copy_from_slice(&0x738Eu16.to_le_bytes());
        // 2x2 image: literal 2 px [1, 2], then run of 2 px of [1]
        blob[32] = 1;    // literal 2 pixels -> 1 packed byte
        blob[33] = 0x12; // high=1, low=2
        blob[34] = 128;  // run of 2 pixels
        blob[35] = 0x01; // val=1
        let mut fb = [0u16; (SCREEN_W * SCREEN_H) as usize];
        assert!(blit_pal4(&mut fb, 10, 20, 2, 2, 2, &blob[..36]));
        // (10,20) & (11,21) -> pal[1] = 0xFFFF
        assert_eq!(fb[20 * SCREEN_W as usize + 10], 0xFFFF);
        assert_eq!(fb[21 * SCREEN_W as usize + 11], 0xFFFF);
        // (12,20) -> pal[2] = 0x738E
        assert_eq!(fb[20 * SCREEN_W as usize + 12], 0x738E);
        // (10,22) & (12,22) -> pal[1] = 0xFFFF
        assert_eq!(fb[22 * SCREEN_W as usize + 10], 0xFFFF);
        assert_eq!(fb[22 * SCREEN_W as usize + 12], 0xFFFF);
    }
}
