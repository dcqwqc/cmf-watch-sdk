use std::fmt::Write;

use openform_cards::draw::{self, Align};
use openform_cards::packet::{ARC, DRAG, HAPTIC, HEADER, RECT, TAP, TEXT, TOUCH_ZONE};
use openform_cards::raster::Area;
use openform_cards::profile::WATCH;
use openform_cards::tokens::{ACCENT, INK, MUTED, ON_ACCENT, PLATE};
use openform_cards::{HEIGHT, WIDTH};

pub const PRIMARY: u8 = 1;
pub const PREVIOUS: u8 = 2;
pub const NEXT: u8 = 3;
const BUZZ: u8 = 160;
const S: u8 = 0;
const M: u8 = 1;
const L: u8 = 2;
const XL: u8 = 3;
const DISPLAY_RADIUS: i32 = 100;
const CONTROL_RADIUS: u8 = 255;
const PANEL_RADIUS: u8 = 32;
const RING_WIDTH: u8 = 12;
const SIDE: i32 = 24;
pub const MAX_PACKET: usize = WATCH.max_payload as usize;

#[derive(Copy, Clone)]
pub enum Step {
    None,
    Tracks,
    Seconds(u8),
}

#[derive(Copy, Clone)]
pub enum Card<'a> {
    Clock { time: &'a str, date: &'a str, title: &'a str, when: &'a str },
    Lamp { name: &'a str, on: bool, level: u8 },
    Player { title: &'a str, sub: &'a str, playing: bool, position: Option<(u32, u32)>, step: Step },
    Timer { title: &'a str, sub: &'a str, running: bool, remaining: u32, total: u32 },
    Recipe { heading: &'a str, text: &'a str, running: bool, remaining: u32 },
    Value { value: &'a str, unit: &'a str, sentence: &'a str },
}

struct Short {
    buf: [u8; 32],
    n: usize,
}

impl Short {
    fn new(args: std::fmt::Arguments) -> Short {
        let mut s = Short { buf: [0; 32], n: 0 };
        let _ = s.write_fmt(args);
        s
    }

    fn get(&self) -> &str {
        std::str::from_utf8(&self.buf[..self.n]).unwrap_or("")
    }
}

impl Write for Short {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let end = self.n + s.len();
        self.buf.get_mut(self.n..end).ok_or(std::fmt::Error)?.copy_from_slice(s.as_bytes());
        self.n = end;
        Ok(())
    }
}

fn clock(secs: u32) -> Short {
    let secs = secs.min(359_999);
    if secs >= 3600 {
        Short::new(format_args!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60))
    } else {
        Short::new(format_args!("{}:{:02}", secs / 60, secs % 60))
    }
}

struct Out<'a> {
    buf: &'a mut [u8; MAX_PACKET],
    n: usize,
}

fn corners(a: Area) -> [u8; 8] {
    let mut out = [0; 8];
    for (dst, v) in out.chunks_exact_mut(2).zip([a.x0, a.y0, a.x1 - a.x0, a.y1 - a.y0]) {
        dst.copy_from_slice(&(v as u16).to_le_bytes());
    }
    out
}

impl Out<'_> {
    fn op(&mut self, code: u8, parts: &[&[u8]]) {
        let len: usize = parts.iter().map(|p| p.len()).sum();
        if self.n + 2 + len > MAX_PACKET || len > 255 {
            return;
        }
        self.buf[self.n] = code;
        self.buf[self.n + 1] = len as u8;
        self.n += 2;
        for p in parts {
            self.buf[self.n..self.n + p.len()].copy_from_slice(p);
            self.n += p.len();
        }
    }

    fn rect(&mut self, a: Area, color: u16, radius: u8) {
        self.op(RECT, &[&corners(a), &color.to_le_bytes(), &[radius]]);
    }

    fn zone(&mut self, a: Area, action: u8, gestures: u8) {
        self.op(TOUCH_ZONE, &[&corners(a), &[action, gestures]]);
        if action == PRIMARY {
            self.op(HAPTIC, &[&[action, BUZZ]]);
        }
    }

    fn arc(&mut self, center: (u16, u16), radius: u16, sweep: u16, color: u16, width: u8) {
        let mut p = [0; 13];
        for (dst, v) in p.chunks_exact_mut(2).zip([center.0, center.1, radius, 0, sweep, color]) {
            dst.copy_from_slice(&v.to_le_bytes());
        }
        p[12] = width;
        self.op(ARC, &[&p]);
    }

    fn text(&mut self, a: Area, color: u16, size: u8, align: Align, text: &str) {
        if text.is_empty() {
            return;
        }
        let lines = ((a.y1 - a.y0) / draw::line_height(size)).max(1) as usize;
        let (mut shown, mut cut) = draw::fit(text, size, a.x1 - a.x0, lines);
        let room = (MAX_PACKET - self.n).saturating_sub(13);
        if shown.len() + if cut { 3 } else { 0 } > room {
            let mut end = room.saturating_sub(3).min(shown.len());
            while !shown.is_char_boundary(end) {
                end -= 1;
            }
            shown = shown[..end].trim_end();
            cut = true;
            if shown.len() < 4 {
                return;
            }
        }
        let style = size | (align as u8) << 4;
        let tail: &[u8] = if cut { "…".as_bytes() } else { b"" };
        self.op(TEXT, &[&corners(a), &color.to_le_bytes(), &[style], shown.as_bytes(), tail]);
    }

    fn centered(&mut self, y: i32, side: i32, color: u16, size: u8, text: &str) {
        let a = Area::new(side, y, WIDTH - side, y + draw::line_height(size));
        self.text(a, color, size, Align::Center, text);
    }

    fn heading(&mut self, y: i32, side: i32, color: u16, text: &str) {
        if draw::width(M, text) <= WIDTH - 2 * side {
            self.centered(y + 4, side, color, M, text);
        } else {
            let a = Area::new(side, y, WIDTH - side, y + 2 * draw::line_height(S));
            self.text(a, color, S, Align::Center, text);
        }
    }
}

struct Player<'a> {
    title: &'a str,
    sub: &'a str,
    playing: bool,
    ring: Option<(u32, u32)>,
    step: Step,
    position: &'a str,
    position_size: u8,
}

fn player(o: &mut Out, p: Player) {
    const CENTER: (u16, u16) = (205, 296);
    if let Some((done, total)) = p.ring {
        let sweep = (done.min(total) as u64 * 360 / total.max(1) as u64) as u16;
        o.arc(CENTER, 112, 360, PLATE, RING_WIDTH);
        o.arc(CENTER, 112, sweep, ACCENT, RING_WIDTH);
    }
    let play = Area::new(130, 221, 280, 371);
    o.rect(play, ACCENT, CONTROL_RADIUS);
    o.centered_in(play, 281, ON_ACCENT, L, if p.playing { "Pause" } else { "Play" });
    o.zone(play, PRIMARY, TAP);
    let sides = [Area::new(16, 258, 92, 334), Area::new(WIDTH - 92, 258, WIDTH - 16, 334)];
    match p.step {
        Step::None => {}
        Step::Tracks => {
            for ((a, icon), action) in sides.into_iter().zip(["Back", "Next"]).zip([PREVIOUS, NEXT]) {
                o.centered_in(a, 284, INK, M, icon);
                o.zone(a, action, TAP);
            }
        }
        Step::Seconds(n) => {
            let labels = [Short::new(format_args!("−{n}")), Short::new(format_args!("+{n}"))];
            for ((a, label), action) in sides.into_iter().zip(&labels).zip([PREVIOUS, NEXT]) {
                o.centered_in(a, 287, INK, S, label.get());
                o.zone(a, action, TAP);
            }
        }
    }
    let y = if p.position_size == M { 414 } else { 420 };
    o.centered(y, 48, INK, p.position_size, p.position);
    o.heading(58, SIDE, INK, p.title);
    o.centered(136, SIDE, MUTED, S, p.sub);
}

impl Out<'_> {
    fn centered_in(&mut self, a: Area, y: i32, color: u16, size: u8, text: &str) {
        self.text(Area::new(a.x0, y, a.x1, y + draw::line_height(size)), color, size, Align::Center, text);
    }
}

pub fn compose(card: Card, surface_id: u8, revision: u16, ttl: u16, buf: &mut [u8; MAX_PACKET]) -> usize {
    let mut o = Out { buf, n: HEADER };
    match card {
        Card::Clock { time, date, title, when } => {
            let tall = draw::width(S, date) > WIDTH - 2 * 16;
            let drop = if tall { draw::line_height(S) - 6 } else { 0 };
            if time.chars().all(|c| draw::has(XL, c)) && draw::width(XL, time) <= WIDTH - 2 * 16 {
                o.centered(76, 16, INK, XL, time);
            } else {
                o.centered(120, SIDE, INK, L, time);
            }
            if !title.is_empty() {
                o.rect(Area::new(145, 290 + drop, 265, 294 + drop), PLATE, 2);
                o.centered(392 + drop, 48, ACCENT, S, when);
                o.heading(308 + drop, SIDE, INK, title);
            }
            let lines = if tall { 2 } else { 1 };
            o.text(Area::new(16, 236, WIDTH - 16, 236 + lines * draw::line_height(S)), MUTED, S, Align::Center, date);
        }
        Card::Lamp { name, on, level } => {
            let level = level.min(100) as i32;
            let tall = draw::width(S, name) > WIDTH - 80;
            let pill = Area::new(95, if tall { 138 } else { 104 }, 315, 392);
            o.rect(pill, PLATE, PANEL_RADIUS);
            if on {
                let least = 2 * PANEL_RADIUS as i32;
                let h = least + (pill.y1 - pill.y0 - least) * level / 100;
                o.rect(Area::new(pill.x0, pill.y1 - h, pill.x1, pill.y1), ACCENT, PANEL_RADIUS);
            }
            o.zone(pill, PRIMARY, TAP | DRAG);
            let value = Short::new(format_args!("{level} %"));
            o.centered(396, 60, INK, L, if on { value.get() } else { "Off" });
            let lines = if tall { 2 } else { 1 };
            o.text(Area::new(40, 58, WIDTH - 40, 58 + lines * draw::line_height(S)), MUTED, S, Align::Center, name);
        }
        Card::Player { title, sub, playing, position, step } => {
            let shown = position.map(|(at, total)| {
                Short::new(format_args!("{} / {}", clock(at).get(), clock(total).get()))
            });
            let position_text = shown.as_ref().map_or("", Short::get);
            let p = Player { title, sub, playing, ring: position, step, position: position_text, position_size: S };
            player(&mut o, p);
        }
        Card::Timer { title, sub, running, remaining, total } => {
            let left = clock(remaining);
            let ring = Some((total.saturating_sub(remaining), total));
            let p = Player {
                title,
                sub,
                playing: running,
                ring,
                step: Step::Seconds(30),
                position: left.get(),
                position_size: M,
            };
            player(&mut o, p);
        }
        Card::Recipe { heading, text, running, remaining } => {
            if remaining > 0 {
                let button = Area::new(65, 372, 345, 460);
                let inset = button.x0.max(HEIGHT - button.y1);
                o.rect(button, ACCENT, CONTROL_RADIUS.min((DISPLAY_RADIUS - inset) as u8));
                let icon = if running { "Pause" } else { "Play" };
                let label = Short::new(format_args!("{icon} {}", clock(remaining).get()));
                o.centered_in(button, 404, ON_ACCENT, M, label.get());
                o.zone(button, PRIMARY, TAP);
            }
            o.centered(58, 40, MUTED, S, heading);
            let a = Area::new(SIDE, 104, WIDTH - SIDE, 364);
            let room = ((a.y1 - a.y0) / draw::line_height(M)) as usize;
            let size = if draw::lines(text, M, a.x1 - a.x0) <= room { M } else { S };
            o.text(a, INK, size, Align::Center, text);
        }
        Card::Value { value, unit, sentence } => {
            let fits = |size| draw::width(size, value) <= WIDTH - 2 * SIDE;
            if value.chars().all(|c| draw::has(XL, c)) && fits(XL) {
                o.centered(96, 16, INK, XL, value);
            } else if fits(L) {
                o.centered(150, SIDE, INK, L, value);
            } else {
                o.heading(150, SIDE, INK, value);
            }
            let tall = draw::width(M, unit) > WIDTH - 2 * SIDE && draw::width(S, unit) > WIDTH - 2 * SIDE;
            o.heading(244, SIDE, MUTED, unit);
            let a = Area::new(44, if tall { 330 } else { 312 }, WIDTH - 44, 464);
            o.text(a, INK, S, Align::Center, sentence);
        }
    }
    let n = o.n;
    let head = [1, 1, surface_id, 0];
    o.buf[..4].copy_from_slice(&head);
    for (i, v) in [revision, 0, ttl, (n - HEADER) as u16].into_iter().enumerate() {
        o.buf[4 + 2 * i..6 + 2 * i].copy_from_slice(&v.to_le_bytes());
    }
    n
}
