mod compose;

use std::collections::VecDeque;
use std::slice;

use compose::{compose, Card, Step, MAX_PACKET};
use openform_cards::deck::Deck;
use openform_cards::draw::Align;
use openform_cards::packet::{self, Kind, Op, Ops, Reject};
use openform_cards::raster::Surface;
use openform_cards::port::{Host, Port};
use openform_cards::profile::{Profile, Shape, WATCH};
use openform_cards::{HEIGHT, WIDTH};

unsafe fn bytes<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 { &[] } else { unsafe { slice::from_raw_parts(ptr, len) } }
}

fn give(value: &[u8], out: *mut u8, cap: usize) -> usize {
    let n = value.len().min(cap);
    unsafe { std::ptr::copy_nonoverlapping(value.as_ptr(), out, n) };
    n
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofc_new(profile: *const u16) -> *mut Deck {
    let profile = if profile.is_null() {
        WATCH
    } else {
        let v = unsafe { slice::from_raw_parts(profile, 12) };
        Profile {
            width: v[0],
            height: v[1],
            density_ppi: v[2],
            shape: match v[3] {
                0 => Shape::Absent,
                1 => Shape::Rect { corner_radius: v[4] },
                _ => Shape::Round,
            },
            color_bits: v[5] as u8,
            inputs: v[6] as u8,
            max_payload: v[7],
            haptics: v[8] != 0,
            margin: v[9] as u8,
            top: v[10] as u8,
            bottom: v[11] as u8,
        }
    };
    let mut deck = Deck::new(profile);
    deck.welcome = false;
    Box::into_raw(Box::new(deck))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofc_event(deck: *mut Deck, ptr: *const u8, len: usize, revision: u16, out: *mut u8) -> usize {
    let result = unsafe { (*deck).check_event(bytes(ptr, len), revision) };
    give(result.err().unwrap_or("ok").as_bytes(), out, 16)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofc_free(deck: *mut Deck) {
    drop(unsafe { Box::from_raw(deck) });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofc_receive(deck: *mut Deck, ptr: *const u8, len: usize) -> u8 {
    unsafe { (*deck).receive(bytes(ptr, len)).err().map_or(0, |e| e as u8) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofc_tick(deck: *mut Deck, ms: u32) -> u8 {
    unsafe { (*deck).tick(ms) as u8 }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofc_link(deck: *mut Deck, up: u8) {
    unsafe { (*deck).set_link(up != 0) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofc_touch(deck: *mut Deck, state: u8, x: i32, y: i32, out: *mut u8) {
    let r = unsafe { (*deck).touch(state, x, y) };
    let mut v = [0; 11];
    v[..2].copy_from_slice(&[r.redraw as u8, r.buzz]);
    if let Some(e) = r.event {
        v[2] = 1;
        v[3..5].copy_from_slice(&[packet::OUT_ACTION, 0]);
        v[5..9].copy_from_slice(&e.bytes());
        v[9..].copy_from_slice(&e.revision.to_le_bytes());
    }
    give(&v, out, v.len());
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofc_ack(deck: *mut Deck, ptr: *const u8, len: usize, out: *mut u8) {
    let data = unsafe { bytes(ptr, len) };
    let status = unsafe { (*deck).receive(data) };
    give(&packet::ack_frame(0, data, status), out, 6);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofc_render(deck: *mut Deck, px: *mut u16) {
    unsafe { (*deck).render(&mut Surface::new(px, WIDTH, HEIGHT)) };
}

#[unsafe(no_mangle)]
pub extern "C" fn ofc_reason(code: u8, out: *mut u8, cap: usize) -> usize {
    give(Reject::name(code).as_bytes(), out, cap)
}

fn quote(text: &str) -> String {
    let mut s = String::from("\"");
    for c in text.chars() {
        if c == '"' || c == '\\' {
            s.push('\\');
        }
        s.push(c);
    }
    s + "\""
}

fn show(op: Op) -> String {
    let area = |a: openform_cards::raster::Area| {
        format!("\"x\":{},\"y\":{},\"w\":{},\"h\":{}", a.x0, a.y0, a.x1 - a.x0, a.y1 - a.y0)
    };
    match op {
        Op::Text { area: a, color, size, align, text } => {
            let align = match align {
                Align::Left => "left",
                Align::Center => "center",
                Align::Right => "right",
            };
            format!(
                "{{\"op\":\"text\",{},\"color\":{color},\"size\":{size},\"align\":\"{align}\",\"text\":{}}}",
                area(a),
                quote(text)
            )
        }
        Op::Rect { area: a, color, radius } => {
            format!("{{\"op\":\"rect\",{},\"color\":{color},\"radius\":{radius}}}", area(a))
        }
        Op::Line { from, to, color, width } => format!(
            "{{\"op\":\"line\",\"x0\":{},\"y0\":{},\"x1\":{},\"y1\":{},\"color\":{color},\"width\":{width}}}",
            from.0, from.1, to.0, to.1
        ),
        Op::Arc { center, radius, start, sweep, color, width } => format!(
            "{{\"op\":\"arc\",\"cx\":{},\"cy\":{},\"r\":{radius},\"start\":{start},\"sweep\":{sweep},\
             \"color\":{color},\"width\":{width}}}",
            center.0, center.1
        ),
        Op::Zone { area: a, action, gestures } => {
            format!("{{\"op\":\"touch_zone\",{},\"action_id\":{action},\"gestures\":{gestures}}}", area(a))
        }
        Op::Haptic { action, strength } => {
            format!("{{\"op\":\"haptic\",\"action_id\":{action},\"strength\":{strength}}}")
        }
    }
}

fn describe(data: &[u8]) -> Result<String, Reject> {
    let (h, body) = packet::header(data)?;
    let kind = match h.kind {
        Kind::Full => "full",
        Kind::Delta => "delta",
        Kind::Clear => "clear",
        Kind::Expire => "expire",
    };
    let mut ops = Vec::new();
    for item in Ops(body) {
        let (code, p) = item?;
        ops.push(if h.kind == Kind::Delta {
            let (index, rest) = p.split_first().ok_or(Reject::OpSize)?;
            format!("{{\"index\":{index},{}", &show(packet::op(code, rest)?)[1..])
        } else {
            show(packet::op(code, p)?)
        });
    }
    Ok(format!(
        "{{\"kind\":\"{kind}\",\"surface_id\":{},\"revision\":{},\"base_revision\":{},\"ttl_secs\":{},\"ops\":[{}]}}",
        h.surface_id,
        h.revision,
        h.base,
        h.ttl,
        ops.join(",")
    ))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofc_describe(ptr: *const u8, len: usize, out: *mut u8, cap: usize) -> usize {
    let text = describe(unsafe { bytes(ptr, len) })
        .unwrap_or_else(|e| format!("{{\"error\":\"{}\"}}", Reject::name(e as u8)));
    give(text.as_bytes(), out, cap)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofc_compose(
    id: u8,
    revision: u16,
    ttl: u16,
    spec: *const u8,
    len: usize,
    out: *mut u8,
) -> usize {
    let spec = String::from_utf8_lossy(unsafe { bytes(spec, len) }).into_owned();
    let f: Vec<&str> = spec.split('\x1f').collect();
    let s = |i: usize| f.get(i).copied().unwrap_or("");
    let n = |i: usize| s(i).parse::<u32>().unwrap_or(0);
    let step = match s(5) {
        "tracks" => Step::Tracks,
        "" => Step::None,
        _ => Step::Seconds(n(5) as u8),
    };
    let card = match s(0) {
        "clock" => Card::Clock { time: s(1), date: s(2), title: s(3), when: s(4) },
        "lamp" => Card::Lamp { name: s(1), on: n(2) != 0, level: n(3).min(255) as u8 },
        "player" => Card::Player {
            title: s(1),
            sub: s(2),
            playing: n(3) != 0,
            position: s(4).split_once('/').map(|(a, b)| (a.parse().unwrap_or(0), b.parse().unwrap_or(0))),
            step,
        },
        "timer" => Card::Timer { title: s(1), sub: s(2), running: n(3) != 0, remaining: n(4), total: n(5) },
        "recipe" => Card::Recipe { heading: s(1), text: s(2), running: n(3) != 0, remaining: n(4) },
        "value" => Card::Value { value: s(1), unit: s(2), sentence: s(3) },
        _ => return 0,
    };
    let mut buf = [0; MAX_PACKET];
    let size = compose(card, id, revision, ttl, &mut buf);
    give(&buf[..size], out, MAX_PACKET)
}

struct Desk {
    sent: VecDeque<Vec<u8>>,
    state: Vec<u8>,
    up: bool,
    save_ok: bool,
    saves: u32,
    buzz: u8,
    clock: u32,
}

impl Host for Desk {
    fn send(&mut self, bytes: &[u8]) -> bool {
        assert!(bytes.len() <= 60);
        if self.up {
            self.sent.push_back(bytes.to_vec());
        }
        self.up
    }

    fn save(&mut self, state: &[u8]) -> bool {
        self.saves += 1;
        if self.save_ok {
            self.state = state.to_vec();
        }
        self.save_ok
    }

    fn erase(&mut self) {
        self.state.clear();
    }

    fn buzz(&mut self, strength: u8) {
        self.buzz = strength;
    }

    fn battery(&mut self) -> (u8, u8) {
        (73, 1)
    }

    fn firmware(&mut self) -> [u8; 4] {
        [11, 0, 0, 57]
    }

    fn clock(&mut self) -> u32 {
        self.clock = self.clock.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.clock
    }
}

pub struct Sim {
    port: Port,
    desk: Desk,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofp_new(state: *const u8, len: usize) -> *mut Sim {
    let state = unsafe { bytes(state, len) }.to_vec();
    let port = Port::new(&state);
    let desk = Desk { sent: VecDeque::new(), state, up: true, save_ok: true, saves: 0, buzz: 0, clock: 0 };
    Box::into_raw(Box::new(Sim { port, desk }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofp_free(sim: *mut Sim) {
    drop(unsafe { Box::from_raw(sim) });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofp_set(sim: *mut Sim, up: u8, save_ok: u8) {
    let desk = unsafe { &mut (*sim).desk };
    (desk.up, desk.save_ok) = (up != 0, save_ok != 0);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofp_message(sim: *mut Sim, ptr: *const u8, len: usize) -> u8 {
    let Sim { port, desk } = unsafe { &mut *sim };
    port.message(desk, unsafe { bytes(ptr, len) }) as u8
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofp_touch(sim: *mut Sim, state: u8, x: i32, y: i32) -> u8 {
    let Sim { port, desk } = unsafe { &mut *sim };
    port.touch(desk, state, x, y) as u8
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofp_key(sim: *mut Sim, code: u32) -> u8 {
    let Sim { port, desk } = unsafe { &mut *sim };
    port.key(desk, code) as u8
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofp_tick(sim: *mut Sim, ms: u32) -> u8 {
    let Sim { port, desk } = unsafe { &mut *sim };
    port.tick(desk, ms) as u8
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofp_alive(sim: *mut Sim) -> u8 {
    let Sim { port, desk } = unsafe { &mut *sim };
    port.alive(desk) as u8
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofp_sent(sim: *mut Sim, out: *mut u8) -> usize {
    unsafe { (*sim).desk.sent.pop_front() }.map_or(0, |frame| give(&frame, out, 60))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofp_state(sim: *mut Sim, out: *mut u8) -> usize {
    give(unsafe { &(*sim).desk.state }, out, 256)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofp_code(sim: *mut Sim, out: *mut u8) -> usize {
    unsafe { (*sim).port.code() }.map_or(0, |text| give(&text, out, text.len()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofp_saves(sim: *mut Sim) -> u32 {
    unsafe { (*sim).desk.saves }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofp_buzz(sim: *mut Sim) -> u8 {
    unsafe { std::mem::take(&mut (*sim).desk.buzz) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ofp_render(sim: *mut Sim, px: *mut u16) {
    unsafe { (*sim).port.render(&mut Surface::new(px, WIDTH, HEIGHT)) };
}
