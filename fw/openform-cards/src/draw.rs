use crate::font::{Face, Glyph, DATA, FACES};
use crate::packet::Op;
use crate::raster::{lerp, Area, Mix, Surface};
use crate::{HEIGHT, WIDTH};

#[derive(Copy, Clone, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

const ELLIPSIS: char = '…';
const CELLS: [i32; 4] = [9, 12, 15, 18];

fn face(size: u8) -> &'static Face {
    &FACES[(size as usize).min(FACES.len() - 1)]
}

pub fn line_height(size: u8) -> i32 {
    face(size).line
}

pub fn has(size: u8, c: char) -> bool {
    face(size).glyphs.binary_search_by_key(&(c as u32), |g| g.code as u32).is_ok()
}

fn glyph(size: u8, c: char) -> Option<&'static Glyph> {
    let glyphs = face(size).glyphs;
    let find = |c: char| glyphs.binary_search_by_key(&(c as u32), |g| g.code as u32).ok();
    find(c).or_else(|| find('?')).map(|i| &glyphs[i])
}

fn advance(size: u8, c: char) -> i32 {
    glyph(size, c).map_or(0, |g| g.advance as i32)
}

pub fn width(size: u8, text: &str) -> i32 {
    text.chars().map(|c| advance(size, c)).sum()
}

pub fn line(text: &str, size: u8, max: i32) -> (&str, &str) {
    let text = text.trim_start_matches(' ');
    let mut used = 0;
    let mut space = None;
    for (i, c) in text.char_indices() {
        if c == ' ' {
            space = Some(i);
        }
        used += advance(size, c);
        if used > max && i > 0 {
            let cut = space.unwrap_or(i);
            return (text[..cut].trim_end_matches(' '), text[cut..].trim_start_matches(' '));
        }
    }
    (text.trim_end_matches(' '), "")
}

pub fn lines(text: &str, size: u8, max: i32) -> usize {
    let mut rest = text;
    let mut n = 0;
    while !rest.trim_start_matches(' ').is_empty() {
        rest = line(rest, size, max).1;
        n += 1;
    }
    n
}

pub fn fit(text: &str, size: u8, max: i32, count: usize) -> (&str, bool) {
    let mut rest = text;
    for n in 0..count {
        let (shown, after) = line(rest, size, max);
        if after.is_empty() {
            return (text, false);
        }
        if n + 1 == count {
            let start = shown.as_ptr() as usize - text.as_ptr() as usize;
            let room = max - advance(size, ELLIPSIS);
            let mut used = 0;
            let mut end = 0;
            for (i, c) in rest.trim_start_matches(' ').char_indices() {
                used += advance(size, c);
                if used > room {
                    break;
                }
                end = i + c.len_utf8();
            }
            return (text[..start + end].trim_end_matches(' '), true);
        }
        rest = after;
    }
    ("", !text.is_empty())
}

fn plot(s: &mut Surface, x: i32, y: i32, color: u16, level: u8) {
    let c = s.clip;
    if x < c.x0.max(0) || x >= c.x1.min(WIDTH) || y < c.y0.max(0) || y >= c.y1.min(HEIGHT) {
        return;
    }
    let p = unsafe { &mut *s.px.add((y * WIDTH + x) as usize) };
    *p = if level >= 3 { color } else { lerp(*p, color, level as i32 * 85) };
}

fn put(s: &mut Surface, g: &Glyph, x: i32, y: i32, color: u16) {
    let (w, h) = (g.w as i32, g.h as i32);
    let (x0, y0) = (x + g.x as i32, y + g.y as i32);
    let mut at = g.at as usize;
    let mut i = 0;
    while i < w * h {
        let Some(&run) = DATA.get(at) else { return };
        at += 1;
        let (level, n) = (run >> 6, (run & 63) as i32 + 1);
        if level > 0 {
            for k in i..(i + n).min(w * h) {
                plot(s, x0 + k % w, y0 + k / w, color, level);
            }
        }
        i += n;
    }
}

fn run(s: &mut Surface, text: &str, size: u8, mut x: i32, y: i32, color: u16) -> i32 {
    for c in text.chars() {
        if let Some(g) = glyph(size, c) {
            put(s, g, x, y, color);
            x += g.advance as i32;
        }
    }
    x
}

pub fn text(s: &mut Surface, area: Area, color: u16, size: u8, align: Align, text: &str) {
    let (w, h) = (area.x1 - area.x0, line_height(size));
    let count = ((area.y1 - area.y0) / h).max(1) as usize;
    let outer = s.clip;
    s.clip = area;
    let natural = width(size, text);
    if natural > w && text.chars().count() as i32 * CELLS[size as usize & 3] <= w {
        let mut used = 0;
        for c in text.chars() {
            if let Some(g) = glyph(size, c) {
                put(s, g, area.x0 + used * w / natural, area.y0, color);
                used += g.advance as i32;
            }
        }
        s.clip = outer;
        return;
    }
    let mut rest = text;
    for n in 0..count {
        if rest.trim_start_matches(' ').is_empty() {
            break;
        }
        let (mut shown, after) = line(rest, size, w);
        let mut more = false;
        if n + 1 == count && !after.is_empty() {
            (shown, more) = fit(rest.trim_start_matches(' '), size, w, 1);
        }
        let used = width(size, shown) + if more { advance(size, ELLIPSIS) } else { 0 };
        let x = area.x0 + match align {
            Align::Left => 0,
            Align::Center => ((w - used) / 2).max(0),
            Align::Right => (w - used).max(0),
        };
        let y = area.y0 + n as i32 * h;
        let end = run(s, shown, size, x, y, color);
        if more {
            run(s, "…", size, end, y, color);
        }
        rest = after;
    }
    s.clip = outer;
}

pub fn rect(s: &mut Surface, a: Area, color: u16, radius: i32) {
    let r = radius.min((a.x1 - a.x0 - 1) / 2).min((a.y1 - a.y0 - 1) / 2);
    if r <= 0 {
        s.fill(a, color);
    } else {
        s.card(a, r, color);
    }
}

const SIN: [u16; 91] = [
    0, 286, 572, 857, 1143, 1428, 1713, 1997, 2280, 2563, 2845, 3126, 3406, 3686, 3964, 4240, 4516, 4790, 5063, 5334,
    5604, 5872, 6138, 6402, 6664, 6924, 7182, 7438, 7692, 7943, 8192, 8438, 8682, 8923, 9162, 9397, 9630, 9860,
    10087, 10311, 10531, 10749, 10963, 11174, 11381, 11585, 11786, 11982, 12176, 12365, 12551, 12733, 12911, 13085,
    13255, 13421, 13583, 13741, 13894, 14044, 14189, 14330, 14466, 14598, 14726, 14849, 14968, 15082, 15191, 15296,
    15396, 15491, 15582, 15668, 15749, 15826, 15897, 15964, 16026, 16083, 16135, 16182, 16225, 16262, 16294, 16322,
    16344, 16362, 16374, 16382, 16384,
];

fn sin(deg: i32) -> i32 {
    let d = deg.rem_euclid(360);
    let q = |d: i32| SIN[if d <= 90 { d } else { 180 - d } as usize] as i32;
    if d <= 180 { q(d) } else { -q(d - 180) }
}

fn arc(s: &mut Surface, center: (i32, i32), radius: i32, start: i32, sweep: i32, color: u16, width: u8) {
    if sweep == 0 {
        return;
    }
    let half = width as i32 / 2;
    let r = (radius - half) * 4;
    let at = |deg: i32| {
        (center.0 * 4 + (r * sin(deg) + 8192 >> 14), center.1 * 4 - (r * sin(deg + 90) + 8192 >> 14))
    };
    let mut from = 0;
    while from < sweep {
        let to = (from + 4).min(sweep);
        s.line(at(start + from), at(start + to), half, color, Mix::Blend);
        from = to;
    }
}

pub fn op(s: &mut Surface, item: Op) {
    match item {
        Op::Text { area, color, size, align, text: value } => text(s, area, color, size, align, value),
        Op::Rect { area, color, radius } => rect(s, area, color, radius as i32),
        Op::Line { from, to, color, width } => {
            let q = |p: (i32, i32)| (p.0 * 4, p.1 * 4);
            s.line(q(from), q(to), width as i32 / 2, color, Mix::Blend);
        }
        Op::Arc { center, radius, start, sweep, color, width } => {
            arc(s, center, radius, start, sweep, color, width)
        }
        Op::Zone { .. } | Op::Haptic { .. } => {}
    }
}

pub fn dim(s: &mut Surface, area: Area, radius: i32) {
    let a = area.cut(WIDTH, HEIGHT);
    let r = radius.min((a.x1 - a.x0 - 1) / 2).min((a.y1 - a.y0 - 1) / 2).max(0);
    for y in a.y0..a.y1 {
        for x in a.x0..a.x1 {
            let dx = (a.x0 + r - x).max(x - (a.x1 - 1 - r)).max(0);
            let dy = (a.y0 + r - y).max(y - (a.y1 - 1 - r)).max(0);
            if dx * dx + dy * dy > r * r {
                continue;
            }
            unsafe {
                let p = s.px.add((y * WIDTH + x) as usize);
                if *p != crate::tokens::CANVAS {
                    *p -= (*p >> 2) & 0x39E7;
                }
            }
        }
    }
}
