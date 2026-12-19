//! Cinder's open animation (header version 9, `push`; docs/recon.md "Open animation"). `wp2apps firmware` points the
//! view stack push's `bl` of the jump (0x101893EC in 0x10189398) at `wp2_push`. A push from a tap (inside LVGL's
//! input processing) from one plain view to another keeps the old view: the new one is created hidden, then put off
//! the screen to the right and shown, and once it has drawn it slides in over the old one, cut to its circle, while
//! the old one moves a quarter of the width to the left under it (wp2_core::underlay, as the back swipe). At the end
//! the old view is deleted, as the jump would have deleted it. Every other move of the stack (a pop, a reset to the
//! clock, a push from a notification, an alarm or the button, the face's view cache) stays the stock's.

use core::ffi::c_void;
use core::mem::transmute;
use wp2_core::layout::{stub_ram, StubRam};
use wp2_core::stock::{LV_INDEV_GET_NEXT, LV_INDEV_WAIT_RELEASE, LV_TIMER_CREATE, LV_TIMER_DEL, SYS_CLOCK_TICK_GET};
use wp2_core::swipe::ease;
use wp2_core::underlay::{self, Under};

// the view stack's jump (old entry, new entry) -> res; its globals and its log line
const JUMP: usize = 0x1018_91F9;
const JUMP_FROM: u32 = 0x3804_83A0;
const JUMP_TO: u32 = 0x3804_83A2;
const LOG: usize = 0x1014_C819;
const LOG_CODE: u32 = 0x02EC_6733;
const LOG_FMT: u32 = 0x1024_F364; // "view_stack: jump %d -> %d (res=%d)"
const CREATE: usize = 0x101D_72F5; // ui_view_create(id, presenter, flags): async, flags 0 = hidden
const SET_HIDDEN: usize = 0x1018_C3BD; // (id, hidden), ui_service thread
const SET_DRAG_POS: usize = 0x1018_BFA9; // (id, x, y)
const DISP_XRES: usize = 0x1018_E209;
// (x, y): where the focused view is, for the touch's coordinates; the focus update sets it to the view's corner
const INPUT_ORIGIN: usize = 0x1018_E931;
const INDEV_ACT: u32 = 0x3802_AED4; // LVGL's indev_act: set while LVGL processes an input device
// lv_indev_t (8.3): driver at +0 (its type, u8, at +0: 1 = pointer), proc.state (u8, 1 = pressed) at +4
const POINTER: u8 = 1;
const INDEV_STATE: usize = 4;

const CLOCK_VIEW: u16 = 0x10;
const NOTIFY_VIEW: u16 = 0x3E;
const LOADER_VIEW: u16 = 0xF0;

const TICK_MS: u32 = 16;
pub const SLIDE_MS: u32 = 200;
// the new view not in the list yet: the push is given up after this (the stock's create failed)
const CREATE_MS: u32 = 1500;
// shown off the screen: LVGL draws it on its next refresh
const PAINT_MS: u32 = 48;
// the loader's view stays hidden until its app's first frame is in it (StubRam open_ready): a view that is not focused
// is painted once when it is shown and not again before its focus (emulator, docs/recon.md "Open animation")
const LOADER_MS: u32 = 700;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Idle = 0,
    // the new view is created hidden; not in the list yet
    Create = 1,
    // shown at x = width, drawing
    Paint = 2,
    Slide = 3,
}

fn state(r: &StubRam) -> State {
    match r.open_state {
        1 => State::Create,
        2 => State::Paint,
        3 => State::Slide,
        _ => State::Idle,
    }
}

macro_rules! stock {
    ($addr:expr, fn($($t:ty),*) -> $r:ty) => {
        unsafe { transmute::<usize, extern "C" fn($($t),*) -> $r>($addr as usize) }
    };
}

fn now() -> u32 {
    stock!(SYS_CLOCK_TICK_GET as usize, fn() -> u64)() as u32
}

fn width() -> i32 {
    stock!(DISP_XRES, fn() -> i32)()
}

fn rd(a: u32) -> u32 {
    unsafe { (a as *const u32).read_volatile() }
}

/// An entry of the view stack: `{cache, group, presenter, u16 id, u16 main}`; a plain view has neither cache nor group.
fn plain(e: *const u32) -> Option<(u16, u32)> {
    if e.is_null() {
        return None;
    }
    let (cache, group, presenter) = unsafe { (*e, *e.add(1), *e.add(2)) };
    let id = unsafe { *(e.add(3) as *const u16) };
    (cache == 0 && group == 0 && id != 0).then_some((id, presenter))
}

/// views that open as they did: the face and its pages, the notifications, the loader's app pages
fn ordinary(id: u16) -> bool {
    !(100..=105).contains(&id) && !matches!(id, CLOCK_VIEW | NOTIFY_VIEW) && id < 0xF8
}

/// Replaces `bl 0x101891F8` in the stack's push/replace (0x10189398): r0 the old top entry (or NULL), r1 the new
/// entry, r7 the push flag (1 push, 0 replace the top).
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wp2_push() {
    core::arch::naked_asm!("mov r2, r7", "b.w {c}", c = sym push_c)
}

extern "C" fn push_c(old: *const u32, new: *const u32, push: u32) -> i32 {
    let ram = stub_ram();
    // a push while one slides: that one ends now
    finish(ram);
    let tap = rd(INDEV_ACT) != 0;
    let (Some((from, _)), Some((to, presenter))) = (plain(old), plain(new)) else {
        return jump(old, new);
    };
    if push != 1 || !tap || !ordinary(from) || !ordinary(to) || from == to || ram.swipe_state != 0
        || !underlay::alive(from)
    {
        return jump(old, new);
    }
    // the jump without its delete of the old view, the new one created hidden
    unsafe {
        (JUMP_FROM as *mut u16).write_volatile(from);
    }
    let res = stock!(CREATE, fn(u32, u32, u32) -> u8)(to as u32, presenter, 0) as i32;
    unsafe {
        (JUMP_TO as *mut u16).write_volatile(to);
    }
    stock!(LOG, fn(u32, u32, u32, u32, i32) -> ())(LOG_CODE, LOG_FMT, from as u32, to as u32, res);
    if res != 0 {
        // as the jump: the old view goes, the push is not done (the caller logs it)
        stock!(0x101D_7313usize, fn(u32) -> u8)(from as u32);
        return res;
    }
    ram.open_under = Under { view: from, top: to, ..Under::default() };
    ram.open_new = to;
    ram.open_ready = 0;
    ram.open_at = now();
    ram.open_state = State::Create as u8;
    if ram.open_timer == 0 {
        let t = stock!(LV_TIMER_CREATE, fn(extern "C" fn(*mut u8), u32, *mut c_void) -> *mut u8)(
            tick,
            TICK_MS,
            core::ptr::null_mut(),
        );
        ram.open_timer = t as u32;
        if t.is_null() {
            // no timer: no slide, the new view shows at once
            show(to, 0);
            finish(ram);
        }
    }
    0
}

fn jump(old: *const u32, new: *const u32) -> i32 {
    stock!(JUMP, fn(*const u32, *const u32) -> i32)(old, new)
}

fn show(id: u16, x: i32) {
    stock!(SET_DRAG_POS, fn(u32, i32, i32) -> i32)(id as u32, x, 0);
    stock!(SET_HIDDEN, fn(u32, u32) -> i32)(id as u32, 0);
}

/// An open that is under way ends now: the new view in its place, the old one gone (a pop or reset that took the
/// new view away keeps the old one if it is the stack's top again).
pub fn finish(ram: &mut StubRam) {
    if state(ram) == State::Idle {
        return;
    }
    let (new, old) = (ram.open_new, ram.open_under.view);
    let top = underlay::stack_top();
    if top == new && underlay::alive(new) {
        show(new, 0);
        // it took the focus off its place (underlay::focus): touches are offset from there until now
        stock!(INPUT_ORIGIN, fn(i32, i32) -> ())(0, 0);
        underlay::close(&mut ram.open_under);
    } else if top == old {
        stock!(SET_DRAG_POS, fn(u32, i32, i32) -> i32)(old as u32, 0, 0);
        underlay::keep(&mut ram.open_under);
    } else {
        underlay::close(&mut ram.open_under);
    }
    done(ram);
}

fn done(ram: &mut StubRam) {
    ram.open_state = State::Idle as u8;
    ram.open_new = 0;
    ram.open_under = Under::default();
    if ram.open_timer != 0 {
        stock!(LV_TIMER_DEL, fn(*mut u8) -> ())(ram.open_timer as *mut u8);
        ram.open_timer = 0;
    }
}

/// The finger is down: LVGL lets it be until its release (the old view, which still has the focus, gets PRESS_LOST
/// and no click). True if it was.
fn eat_press() -> bool {
    let mut i = stock!(LV_INDEV_GET_NEXT as usize, fn(*mut u8) -> *mut u8)(core::ptr::null_mut());
    while !i.is_null() && unsafe { **(i as *const *const u8) } != POINTER {
        i = stock!(LV_INDEV_GET_NEXT as usize, fn(*mut u8) -> *mut u8)(i);
    }
    if i.is_null() || unsafe { *i.add(INDEV_STATE) } == 0 {
        return false;
    }
    stock!(LV_INDEV_WAIT_RELEASE as usize, fn(*mut u8) -> ())(i);
    true
}

/// One step per LVGL timer tick, on the UI thread.
extern "C" fn tick(_timer: *mut u8) {
    let ram = stub_ram();
    let new = ram.open_new;
    let t = now().wrapping_sub(ram.open_at);
    // the stack moved on (a pop, the button, a reset): end here
    if underlay::stack_top() != new {
        return finish(ram);
    }
    // a touch while it opens is not the old view's: the new one is there at once (once it lives), the touch is eaten
    if eat_press() && state(ram) != State::Create {
        return finish(ram);
    }
    let w = width();
    match state(ram) {
        State::Create => {
            let waits = new == LOADER_VIEW && ram.open_ready == 0 && t < LOADER_MS;
            if underlay::alive(new) && !waits {
                show(new, w);
                (ram.open_state, ram.open_at) = (State::Paint as u8, now());
            } else if t >= CREATE_MS {
                finish(ram);
            }
        }
        State::Paint => {
            if t >= PAINT_MS {
                (ram.open_state, ram.open_at) = (State::Slide as u8, now());
                underlay::place(&mut ram.open_under, w, w);
            }
        }
        State::Slide => {
            let ms = if ram.open_ms != 0 { ram.open_ms as u32 } else { SLIDE_MS };
            let k = ease(t * 1000 / ms);
            let x = w - w * k / 1000;
            stock!(SET_DRAG_POS, fn(u32, i32, i32) -> i32)(new as u32, x, 0);
            // on the screen now: the focus, before LVGL draws (a view without it is not drawn again after its first
            // paint); the old view keeps its order
            underlay::focus(&mut ram.open_under);
            underlay::place(&mut ram.open_under, x, w);
            if k >= 1000 {
                ram.opens = ram.opens.wrapping_add(1);
                finish(ram);
            }
        }
        State::Idle => done(ram),
    }
}

/// Cinder's back swipe may not start while a view slides in.
pub fn busy() -> bool {
    stub_ram().open_state != State::Idle as u8
}
