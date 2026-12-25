#![no_std]
#![no_main]

//! OpenForm Canvas: a full-screen page to draw on, for CMF Watch Pro 1. Needs `Wp1Api` 1.4; contains no stock
//! firmware addresses.
//!
//! The dot at the bottom opens the tray: colours, pen sizes, eraser, undo, clear. A finger that rests in place clears
//! as well; undo brings the drawing back. The drawing is kept as strokes, not pixels: undo replays them, and one
//! write when the app closes saves them for the next time.
//!
//! With a BLE host connected it also streams touches and draws what the host sends. Every packet is little-endian
//! and starts with `MAGIC`.
//!   watch -> host (`msg_stream`, up to 60 B): MAGIC, type, u16 seq, then
//!     TOUCH: up to 14 u32 points, `x | y << 12 | state << 24` (drawing only, not the tray)
//!     ACK:   u16 host seq, u8 ops done, u8 ok
//!     EVENT: u8 code (READY adds u16 width, u16 height)
//!     PEN:   u16 colour, u8 radius: how the next strokes look (colour 0 = eraser)
//!   host -> watch (`msg_poll`, up to 240 B): MAGIC, u16 seq, then ops (see `run_ops`).
//!     Anything that doesn't start with MAGIC is shown as status text, so `wp2apps wp1 send-msg` works too.

#[path = "../../wp1-loader/src/api.rs"]
mod api;
mod raster;

use api::{Obj, TouchSample, Wp1Api, TOUCH_DOWN, TOUCH_MOVE, TOUCH_UP};
use core::ffi::c_void;
use core::mem::size_of;
use core::panic::PanicInfo;
use core::ptr::null_mut;
use raster::{Area, Mix, Surface};

const W: i32 = api::SCREEN_WIDTH as i32;
const H: i32 = api::SCREEN_HEIGHT as i32;

const BLACK: u16 = 0x0000;
const STATUS: u16 = 0x9CF3;
const MAX_R: i32 = 24;

const COLORS: [u16; 6] = [0xFFFF, 0x5F17, 0x47BF, 0xFCC0, 0xFA49, 0xB49F]; // white, mint, cyan, amber, red, violet
const PEN_R: [i32; 3] = [2, 4, 10];
const ERASER_R: [i32; 3] = [9, 16, 24];

const DOT_X: i32 = W / 2;
const DOT_Y: i32 = 480;
const DOT_R: i32 = 14;
const DOT_REACH: i32 = 36; // a finger is wider than the dot

const TRAY_H: i32 = 200;
const TRAY_Y: i32 = H - TRAY_H;
const CELL_W: i32 = 62;
const CELL_X: i32 = 50; // centre of the first of six columns
const ROW_Y: [i32; 2] = [56, 136]; // row centres inside the tray
const CARD: u16 = 0x2124;
const ICON: u16 = 0xDEFB;
const IDLE_DOT: u16 = 0x8410; // the dot while erasing

const MAGIC: u8 = 0x01;
const OUT_TOUCH: u8 = 1;
const OUT_ACK: u8 = 2;
const OUT_EVENT: u8 = 3;
const OUT_PEN: u8 = 4;
const EV_READY: u8 = 1;
const EV_CLEARED: u8 = 2;
const EV_EXIT: u8 = 3;
const EV_UNDONE: u8 = 4;

const OP_CLEAR: u8 = 1;
const OP_LINE: u8 = 2;
const OP_RECT: u8 = 3;
const OP_DOT: u8 = 4;
const OP_TEXT: u8 = 5;
const OP_BUZZ: u8 = 6;
const OP_OUTBOX: u8 = 7;
const OP_HELLO: u8 = 8;

const TICK_MS: u32 = 50;
const POLL_TICKS: u8 = 5; // inbox look-up every 250 ms, never while a finger is down
const HOLD_TICKS: u8 = 24; // 1.2 s in place clears the canvas
const HOLD_SLOP: i32 = 12; // px from where the finger landed: a resting finger wanders
const POINTS: usize = 14;

// The drawing: u32 words. A head (top bit set) says what follows, points are `x | y << 12`.
const HEAD: u32 = 1 << 31;
const KIND: u32 = 7 << 29;
const STROKE: u32 = HEAD; // | radius << 16 | colour, then its points
const RECT: u32 = HEAD | 1 << 29; // | colour, then two points: corner and size
const CLEAR: u32 = HEAD | 2 << 29; // | colour: nothing before it shows
const INK_MAX: usize = 8192;
const SAVE_HEAD: usize = 4; // words before the drawing in the saved file
const SAVE_MAGIC: u32 = u32::from_le_bytes(*b"INK1");

#[derive(Copy, Clone, PartialEq)]
enum Finger {
    Up,
    Drawing,
    Tray, // whatever it does until it lifts belongs to the tray
    Done, // this press has cleared the canvas or filled the memory
}

#[derive(Copy, Clone)]
struct Pen {
    color: u16,
    r: i32,
    last: (i32, i32),
    mid: (i32, i32),
}

#[repr(C)]
struct App {
    api: *const Wp1Api,
    canvas: Obj,
    page: Surface,
    back: Obj,
    dot: Obj,
    status: Obj,
    timer: Obj,
    tray: Obj,
    file: *mut u32, // SAVE_HEAD words, then the drawing
    len: usize,
    start: usize, // where the stroke being drawn begins
    pen: Pen,
    down: (i32, i32),
    color: u8,
    size: u8,
    erasing: bool,
    changed: bool,
    moved: bool,
    finger: Finger,
    host_seen: bool,
    seq: u16,
    host_seq: u16,
    sent_pen: u32,
    hold: u8,
    poll: u8,
    n: u8,
    points: [u32; POINTS],
    text: [u8; 64],
    inbox: [u8; api::MSG_IN_MAX as usize],
}

#[unsafe(no_mangle)]
#[unsafe(link_section = ".entry")]
pub extern "C" fn app_main(
    api_ptr: *const Wp1Api,
    root: Obj,
    msg_id: u8,
    _msg_data: *mut u8,
    app_ctx: *mut *mut c_void,
) -> i32 {
    if api_ptr.is_null() || app_ctx.is_null() {
        return -22;
    }
    let api = unsafe { &*api_ptr };
    if api.magic != api::WP1_LOADER_MAGIC || api.abi_major != 1 || api.abi_minor < 4 {
        return -95;
    }
    match msg_id {
        api::MSG_VIEW_LAYOUT => layout(api, root, app_ctx),
        api::MSG_VIEW_DELETE => {
            let st = unsafe { *app_ctx } as *mut App;
            if !st.is_null() {
                unsafe { *app_ctx = null_mut() };
                close(api, unsafe { &mut *st });
            }
            0
        }
        _ => 0,
    }
}

fn layout(api: &Wp1Api, root: Obj, app_ctx: *mut *mut c_void) -> i32 {
    let raw = (api.alloc)(size_of::<App>() as u32); // zeroed
    if raw.is_null() {
        return -12;
    }
    // From here on the loader sends MSG_VIEW_DELETE after an error, so `close` cleans up.
    let s = unsafe { &mut *(raw as *mut App) };
    s.api = api;
    unsafe { *app_ctx = raw as *mut c_void };
    s.finger = Finger::Up;
    s.color = 1;
    s.size = 1;

    s.back = (api.panel_create)(root, 0, 0, W, H, BLACK, 0);
    if s.back.is_null() {
        return -12;
    }
    s.canvas = (api.canvas_create)(s.back, 0, 0, W as u16, H as u16);
    s.page = Surface::new((api.canvas_pixels)(s.canvas), W, H);
    s.file = (api.alloc)(((SAVE_HEAD + INK_MAX) * 4) as u32) as *mut u32;
    if s.page.px.is_null() || s.file.is_null() {
        return -12;
    }
    load(s);

    s.dot = (api.panel_create)(s.back, DOT_X - DOT_R, DOT_Y - DOT_R, 2 * DOT_R, 2 * DOT_R, dot_color(s), DOT_R as u16);
    s.status = (api.label_create)(s.back, 12, 24, 386, 44, b"\0".as_ptr(), STATUS, api::TEXT_ALIGN_CENTER);
    for obj in [s.back, s.dot] {
        let rc = (api.touch_attach)(obj, on_touch, raw as Obj);
        if rc != 0 {
            return rc;
        }
    }
    s.timer = (api.timer_create)(on_tick, TICK_MS, raw as Obj);
    event(s, EV_READY);
    0
}

fn close(api: &Wp1Api, s: &mut App) {
    if !s.timer.is_null() {
        (api.timer_del)(s.timer);
        send_points(s);
        event(s, EV_EXIT);
    }
    save(s);
    close_tray(s);
    if !s.canvas.is_null() {
        (api.canvas_destroy)(s.canvas);
    }
    (api.free)(s.file as *mut u8);
    (api.free)(s as *mut App as *mut u8);
}

// --- touch ---

extern "C" fn on_touch(sample: *const TouchSample, user: Obj) {
    if sample.is_null() || user.is_null() {
        return;
    }
    let (s, t) = unsafe { (&mut *(user as *mut App), &*sample) };
    let at = (t.x as i32, t.y as i32);
    match t.state {
        TOUCH_DOWN => {
            if !s.tray.is_null() && at.1 >= TRAY_Y {
                s.finger = Finger::Tray;
                pick(s, at.0, at.1 - TRAY_Y);
                return;
            }
            if s.tray.is_null() && (at.0 - DOT_X).abs() <= DOT_REACH && at.1 >= DOT_Y - DOT_REACH {
                s.finger = Finger::Tray;
                open_tray(s);
                return;
            }
            close_tray(s); // a stroke that starts beside the tray closes it
            begin(s, at);
            if s.finger != Finger::Drawing {
                return; // no room left
            }
        }
        TOUCH_MOVE => {
            if s.finger != Finger::Drawing || (t.dx == 0 && t.dy == 0) {
                return;
            }
            s.moved |= (at.0 - s.down.0).abs().max((at.1 - s.down.1).abs()) > HOLD_SLOP;
            if !extend(s, at) {
                // the page filled up under the finger: the stroke ends where it still fitted
                s.finger = Finger::Done;
                lift(s);
                let last = s.pen.last;
                return stream(s, last, TOUCH_UP);
            }
        }
        _ => {
            let drew = s.finger == Finger::Drawing;
            s.finger = Finger::Up;
            if !drew {
                return;
            }
            lift(s);
        }
    }
    stream(s, at, t.state);
}

fn begin(s: &mut App, at: (i32, i32)) {
    s.down = at;
    s.moved = false;
    s.hold = 0;
    let size = s.size as usize;
    let (color, r) = if s.erasing { (BLACK, ERASER_R[size]) } else { (COLORS[s.color as usize], PEN_R[size]) };
    s.start = s.len;
    if !record(s, &[STROKE | (r as u32) << 16 | color as u32, word(at)]) {
        s.finger = Finger::Done;
        return;
    }
    s.finger = Finger::Drawing;
    s.pen = Pen::down(&mut s.page, color, r, at);
    flush(s, Area::at(at, r + 2));
}

fn extend(s: &mut App, at: (i32, i32)) -> bool {
    if !record(s, &[word(at)]) {
        return false;
    }
    let r = s.pen.r + 2;
    let area = Area::at(s.pen.mid, r).with(s.pen.last, r).with(at, r); // the curve stays between these three
    s.pen.go(&mut s.page, at);
    flush(s, area);
    true
}

fn lift(s: &mut App) {
    s.pen.up(&mut s.page);
    let r = s.pen.r + 2;
    flush(s, Area::at(s.pen.mid, r).with(s.pen.last, r));
}

/// Adds to the drawing. Without room it first forgets what a clear has hidden, then says so.
fn record(s: &mut App, words: &[u32]) -> bool {
    if s.len + words.len() > INK_MAX {
        let hidden = last_clear(ink(s));
        if hidden == 0 {
            set_status(s, b"PAGE FULL: UNDO OR CLEAR");
            let _ = (unsafe { &*s.api }.motor_buzz)(160, 0);
            return false;
        }
        let all = unsafe { core::slice::from_raw_parts_mut(s.file.add(SAVE_HEAD), INK_MAX) };
        all.copy_within(hidden..s.len, 0);
        s.len -= hidden;
        s.start = s.start.saturating_sub(hidden);
        if s.len + words.len() > INK_MAX {
            return false;
        }
    }
    for &w in words {
        unsafe { *s.file.add(SAVE_HEAD + s.len) = w };
        s.len += 1;
    }
    s.changed = true;
    true
}

// --- the drawing ---

fn word(at: (i32, i32)) -> u32 {
    at.0 as u32 & 0xFFF | (at.1 as u32 & 0xFFF) << 12
}

fn point(w: u32) -> (i32, i32) {
    ((w & 0xFFF) as i32, (w >> 12 & 0xFFF) as i32)
}

/// The words drawn so far. They live in their own block: nothing `raster` writes overlaps them.
fn ink(s: &App) -> &'static [u32] {
    unsafe { core::slice::from_raw_parts(s.file.add(SAVE_HEAD), s.len) }
}

fn last_clear(ink: &[u32]) -> usize {
    ink.iter().rposition(|w| w & KIND == CLEAR).unwrap_or(0)
}

fn blank(s: &App) -> bool {
    ink(s).last().is_none_or(|w| w & (KIND | 0xFFFF) == CLEAR)
}

impl Pen {
    fn down(page: &mut Surface, color: u16, r: i32, at: (i32, i32)) -> Pen {
        page.line(q(at), q(at), r, color, mix(color));
        Pen { color, r, last: at, mid: at }
    }

    /// Fast strokes come as few, distant points: a curve from the middle of one gap to the middle of the next, bent
    /// towards the point between them, has no corners.
    fn go(&mut self, page: &mut Surface, at: (i32, i32)) {
        let mid = ((self.last.0 + at.0) / 2, (self.last.1 + at.1) / 2);
        page.curve(q(self.mid), q(self.last), q(mid), self.r, self.color, mix(self.color));
        (self.mid, self.last) = (mid, at);
    }

    fn up(&mut self, page: &mut Surface) {
        page.line(q(self.mid), q(self.last), self.r, self.color, mix(self.color)); // the last half gap
    }
}

fn q(p: (i32, i32)) -> (i32, i32) {
    (p.0 * 4, p.1 * 4)
}

fn mix(color: u16) -> Mix {
    if color == BLACK { Mix::Erase } else { Mix::Ink }
}

/// Draws one item, head and points, the same way it was drawn the first time.
fn draw(page: &mut Surface, item: &[u32]) {
    let (color, r) = (item[0] as u16, (item[0] >> 16 & 0x3F) as i32);
    match (item[0] & KIND, &item[1..]) {
        (STROKE, [first, rest @ ..]) => {
            let mut pen = Pen::down(page, color, r, point(*first));
            for &w in rest {
                pen.go(page, point(w));
            }
            if !rest.is_empty() {
                pen.up(page);
            }
        }
        (RECT, [corner, size]) => {
            let ((x, y), (w, h)) = (point(*corner), point(*size));
            page.fill(Area::new(x, y, x + w, y + h), color);
        }
        (CLEAR, _) => page.fill(Area::new(0, 0, W, H), color),
        _ => {}
    }
}

fn extent(item: &[u32]) -> Area {
    let r = (item[0] >> 16 & 0x3F) as i32 + 2;
    match (item[0] & KIND, &item[1..]) {
        (STROKE, [first, rest @ ..]) => rest.iter().fold(Area::at(point(*first), r), |a, &w| a.with(point(w), r)),
        (RECT, [corner, size]) => {
            let ((x, y), (w, h)) = (point(*corner), point(*size));
            Area::new(x, y, x + w, y + h)
        }
        _ => Area::new(0, 0, W, H),
    }
}

/// Rebuilds one part of the page from the strokes.
fn redraw(s: &mut App, area: Area) {
    let all = ink(s);
    let all = &all[last_clear(all)..];
    s.page.clip = area.cut(W, H);
    s.page.fill(area, BLACK);
    let mut from = 0;
    while from < all.len() {
        let end = all[from + 1..].iter().position(|w| w & HEAD != 0).map_or(all.len(), |n| from + 1 + n);
        let item = &all[from..end];
        if extent(item).meets(area) {
            draw(&mut s.page, item);
        }
        from = end;
    }
    s.page.clip = Area::new(0, 0, W, H);
    flush(s, area);
}

fn undo(s: &mut App) {
    let all = ink(s);
    let Some(at) = all.iter().rposition(|w| w & HEAD != 0) else { return };
    let area = extent(&all[at..]);
    s.len = at;
    s.changed = true;
    redraw(s, area);
    set_status(s, b"");
    event(s, EV_UNDONE);
}

fn clear(s: &mut App) {
    if !blank(s) {
        if !record(s, &[CLEAR]) {
            s.len = 0; // no room to remember it: this one can't be undone
        }
        s.page.fill(Area::new(0, 0, W, H), BLACK);
        flush(s, Area::new(0, 0, W, H));
    }
    set_status(s, b"");
    let _ = (unsafe { &*s.api }.motor_buzz)(120, 0);
    event(s, EV_CLEARED);
}

fn flush(s: &App, area: Area) {
    let a = area.cut(W, H);
    if a.x1 > a.x0 && a.y1 > a.y0 {
        (unsafe { &*s.api }.canvas_flush_area)(s.canvas, a.x0, a.y0, a.x1 - a.x0, a.y1 - a.y0);
    }
}

fn checksum(words: &[u32]) -> u32 {
    words.iter().fold(0x811C_9DC5, |h, &w| (h ^ w).wrapping_mul(0x0100_0193).rotate_left(5))
}

fn load(s: &mut App) {
    let n = (unsafe { &*s.api }.store_load)(s.file as *mut u8, ((SAVE_HEAD + INK_MAX) * 4) as u32);
    let head = unsafe { core::slice::from_raw_parts(s.file, SAVE_HEAD) };
    let (len, tools) = (head[1] as usize, head[3]);
    if n < (SAVE_HEAD * 4) as i32 || head[0] != SAVE_MAGIC || len > INK_MAX || n as usize != (SAVE_HEAD + len) * 4 {
        return;
    }
    s.len = len;
    let ok = checksum(ink(s)) == head[2] && ink(s).first().is_none_or(|w| w & HEAD != 0);
    if !ok {
        s.len = 0; // a save the battery or a reset cut short
        return;
    }
    s.color = (tools & 0xFF).min(5) as u8;
    s.size = (tools >> 8 & 0xFF).min(2) as u8;
    redraw(s, Area::new(0, 0, W, H));
}

fn save(s: &mut App) {
    if !s.changed || s.file.is_null() {
        return;
    }
    s.changed = false;
    let kept = &ink(s)[last_clear(ink(s))..];
    let kept = kept.strip_prefix(&[CLEAR]).unwrap_or(kept); // a new page is black anyway
    let (sum, len) = (checksum(kept), kept.len());
    unsafe {
        core::ptr::copy(kept.as_ptr(), s.file.add(SAVE_HEAD), len);
        let head = core::slice::from_raw_parts_mut(s.file, SAVE_HEAD);
        head.copy_from_slice(&[SAVE_MAGIC, len as u32, sum, s.color as u32 | (s.size as u32) << 8]);
    }
    s.len = len;
    let _ = (unsafe { &*s.api }.store_save)(s.file as *const u8, ((SAVE_HEAD + len) * 4) as u32);
}

// --- tray ---

fn dot_color(s: &App) -> u16 {
    if s.erasing { IDLE_DOT } else { COLORS[s.color as usize] }
}

fn open_tray(s: &mut App) {
    let api = unsafe { &*s.api };
    s.tray = (api.canvas_create)(s.back, 0, TRAY_Y, W as u16, TRAY_H as u16);
    paint_tray(s);
}

fn close_tray(s: &mut App) {
    if !s.tray.is_null() {
        (unsafe { &*s.api }.canvas_destroy)(s.tray);
        s.tray = null_mut();
    }
}

fn paint_tray(s: &App) {
    let api = unsafe { &*s.api };
    let px = (api.canvas_pixels)(s.tray);
    if px.is_null() {
        return;
    }
    let mut t = Surface::new(px, W, TRAY_H);
    t.fill(Area::new(0, 0, W, TRAY_H), BLACK);
    t.card(Area::new(8, 4, W - 8, TRAY_H - 8), 34, CARD);
    let x = |i: usize| CELL_X + CELL_W * i as i32;
    let ring = |t: &mut Surface, i: usize, row: usize| {
        t.disc((x(i), ROW_Y[row]), 27, ICON);
        t.disc((x(i), ROW_Y[row]), 24, CARD);
    };
    for (i, &color) in COLORS.iter().enumerate() {
        if !s.erasing && i == s.color as usize {
            ring(&mut t, i, 0);
        }
        t.disc((x(i), ROW_Y[0]), 19, color);
    }
    ring(&mut t, s.size as usize, 1);
    for (i, r) in [3, 6, 11].into_iter().enumerate() {
        t.disc((x(i), ROW_Y[1]), r, ICON);
    }
    if s.erasing {
        ring(&mut t, 3, 1);
    }
    let y = ROW_Y[1];
    let mut icon = |i: usize, r: i32, color: u16, path: &[(i32, i32)]| {
        for pair in path.windows(2) {
            let at = |p: (i32, i32)| q((x(i) + p.0, y + p.1));
            t.line(at(pair[0]), at(pair[1]), r, color, Mix::Blend);
        }
    };
    // eraser: a slanted block with its sleeve
    icon(3, 8, ICON, &[(-6, 6), (7, -7)]);
    icon(3, 1, CARD, &[(-9, -5), (5, 9)]);
    // undo: an arrow that turns back
    icon(4, 2, ICON, &[(-10, -5), (4, -5), (9, -3), (12, 2), (9, 8), (4, 10), (-5, 10)]);
    icon(4, 2, ICON, &[(-4, -12), (-11, -5), (-4, 2)]);
    // clear: a bin
    icon(5, 2, ICON, &[(-13, -9), (13, -9)]);
    icon(5, 2, ICON, &[(-4, -13), (4, -13)]);
    icon(5, 2, ICON, &[(-9, -9), (-7, 13), (7, 13), (9, -9)]);
    (api.canvas_flush)(s.tray);
}

/// A touch inside the tray. Colours, sizes and undo keep it open, so they can be tried one after the other.
fn pick(s: &mut App, x: i32, y: i32) {
    let i = ((x - CELL_X + CELL_W / 2) / CELL_W).clamp(0, 5) as u8;
    let api = unsafe { &*s.api };
    if y < (ROW_Y[0] + ROW_Y[1]) / 2 {
        s.color = i;
        s.erasing = false;
    } else {
        match i {
            0..=2 => s.size = i,
            3 => s.erasing = !s.erasing,
            4 => undo(s),
            _ => {
                close_tray(s);
                clear(s);
                return;
            }
        }
    }
    (api.panel_set_color)(s.dot, dot_color(s));
    paint_tray(s);
}

// --- timer and host ---

extern "C" fn on_tick(timer: Obj) {
    if timer.is_null() {
        return;
    }
    // lv_timer_t.user_data, as in wp1-sample-app
    let st = unsafe { *(timer as *const Obj).add(3) } as *mut App;
    if st.is_null() {
        return;
    }
    let s = unsafe { &mut *st };
    send_points(s);
    if s.finger == Finger::Drawing && !s.moved {
        s.hold += 1;
        if s.hold >= HOLD_TICKS {
            // the mark the resting finger made isn't part of the drawing
            let mark = extent(&ink(s)[s.start..]);
            s.len = s.start;
            redraw(s, mark);
            s.finger = Finger::Done;
            clear(s);
        }
    }
    if s.finger != Finger::Up {
        return;
    }
    s.poll += 1;
    if s.poll >= POLL_TICKS {
        s.poll = 0;
        receive(s);
    }
}

fn receive(s: &mut App) {
    let api = unsafe { &*s.api };
    let n = (api.msg_poll)(s.inbox.as_mut_ptr(), s.inbox.len() as u32);
    if n <= 0 {
        return;
    }
    let msg = s.inbox; // ops change the app while they read the message
    let msg = &msg[..(n as usize).min(msg.len())];
    if msg[0] != MAGIC {
        set_status(s, msg);
        ack(s, 0, 1, true, false);
        return;
    }
    if msg.len() < 3 {
        return;
    }
    let seq = u16::from_le_bytes([msg[1], msg[2]]);
    // A host that missed the ACK sends the same packet again: confirm it, don't draw it twice.
    let repeat = s.host_seen && seq == s.host_seq;
    let (done, ok, outbox) = if repeat { (0, true, false) } else { run_ops(s, &msg[3..]) };
    s.host_seen = true;
    s.host_seq = seq;
    ack(s, seq, done, ok, outbox);
}

/// Runs ops until the end or the first one that is malformed or finds the page full: (ops done, all fine, ACK also
/// goes to the outbox). What the host draws is part of the drawing: undo and saving cover it.
fn run_ops(s: &mut App, mut p: &[u8]) -> (u8, bool, bool) {
    let (mut done, mut outbox, mut ok) = (0u8, false, true);
    while let Some((&op, a)) = p.split_first() {
        let need = match op {
            OP_CLEAR => 2,
            OP_LINE => 11,
            OP_RECT => 10,
            OP_DOT => 7,
            OP_TEXT => 1 + a.first().map_or(0, |&n| n as usize),
            OP_BUZZ => 1,
            OP_OUTBOX | OP_HELLO => 0,
            _ => usize::MAX,
        };
        if a.len() < need {
            ok = false;
            break;
        }
        let u = |i: usize| u16::from_le_bytes([a[i], a[i + 1]]);
        let at = |i: usize| word(((u(i) as i32).min(W), (u(i + 2) as i32).min(H)));
        let stroke = |r: u8, color: u16| STROKE | ((r as i32).min(MAX_R) as u32) << 16 | color as u32;
        ok = match op {
            OP_CLEAR => add(s, &[CLEAR | u(0) as u32]),
            OP_LINE => add(s, &[stroke(a[10], u(8)), at(0), at(4)]),
            OP_RECT => add(s, &[RECT | u(8) as u32, at(0), at(4)]),
            OP_DOT => add(s, &[stroke(a[4], u(5)), at(0)]),
            OP_TEXT => {
                set_status(s, &a[1..need]);
                true
            }
            OP_BUZZ => {
                let _ = (unsafe { &*s.api }.motor_buzz)(a[0] as u32, 0);
                true
            }
            OP_OUTBOX => {
                outbox = true;
                true
            }
            _ => {
                event(s, EV_READY);
                s.sent_pen = 0;
                true
            }
        };
        if !ok {
            break;
        }
        done += 1;
        p = &a[need..];
    }
    (done, ok, outbox)
}

fn add(s: &mut App, item: &[u32]) -> bool {
    if !record(s, item) {
        return false;
    }
    draw(&mut s.page, item);
    flush(s, extent(item));
    true
}

/// Shows up to 63 bytes, cut at a character boundary, control bytes as spaces.
fn set_status(s: &mut App, text: &[u8]) {
    if text.is_empty() && s.text[0] == 0 {
        return;
    }
    let mut n = text.len().min(s.text.len() - 1);
    while n > 0 && n < text.len() && text[n] & 0xC0 == 0x80 {
        n -= 1;
    }
    for (dst, &b) in s.text.iter_mut().zip(&text[..n]) {
        *dst = if b < 0x20 { b' ' } else { b };
    }
    s.text[n] = 0;
    (unsafe { &*s.api }.label_set_text)(s.status, s.text.as_ptr());
}

fn stream(s: &mut App, at: (i32, i32), state: u8) {
    if state == TOUCH_DOWN {
        let pen = 1 << 31 | (s.pen.r as u32) << 16 | s.pen.color as u32;
        if pen != s.sent_pen {
            let c = s.pen.color.to_le_bytes();
            if send(s, OUT_PEN, &[c[0], c[1], s.pen.r as u8], false) == 0 {
                s.sent_pen = pen;
            }
        }
    }
    if s.n as usize == POINTS {
        send_points(s);
    }
    s.points[s.n as usize] = word(at) | (state as u32) << 24;
    s.n += 1;
    if state == TOUCH_UP {
        send_points(s);
    }
}

fn send_points(s: &mut App) {
    if s.n == 0 {
        return;
    }
    let mut body = [0u8; POINTS * 4];
    let n = s.n as usize;
    for (dst, p) in body.chunks_exact_mut(4).zip(&s.points[..n]) {
        dst.copy_from_slice(&p.to_le_bytes());
    }
    s.n = 0;
    let _ = send(s, OUT_TOUCH, &body[..n * 4], false);
}

fn event(s: &mut App, code: u8) {
    let (w, h) = (W.to_le_bytes(), H.to_le_bytes());
    let body = [code, w[0], w[1], h[0], h[1]];
    let _ = send(s, OUT_EVENT, if code == EV_READY { &body } else { &body[..1] }, false);
}

fn ack(s: &mut App, seq: u16, done: u8, ok: bool, outbox: bool) {
    let q = seq.to_le_bytes();
    let _ = send(s, OUT_ACK, &[q[0], q[1], done, ok as u8], outbox);
}

/// Without a connected host the packet is dropped: the canvas works on its own.
fn send(s: &mut App, kind: u8, body: &[u8], outbox: bool) -> i32 {
    let mut pkt = [0u8; api::MSG_OUT_MAX as usize];
    s.seq = s.seq.wrapping_add(1);
    let q = s.seq.to_le_bytes();
    pkt[..4].copy_from_slice(&[MAGIC, kind, q[0], q[1]]);
    pkt[4..4 + body.len()].copy_from_slice(body);
    let len = 4 + body.len() as u32;
    let api = unsafe { &*s.api };
    if outbox {
        let _ = (api.msg_send)(pkt.as_ptr(), len);
    }
    (api.msg_stream)(pkt.as_ptr(), len)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
