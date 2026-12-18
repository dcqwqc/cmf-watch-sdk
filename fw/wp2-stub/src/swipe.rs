//! Cinder's interactive back swipe (header version 8, `gesture`; docs/recon.md "Cinder: interactive back swipe").
//! `wp2apps firmware` points the literal the stock registers its gesture callbacks with (`0x10189144`, the stock
//! table `0x101FD85C`) at `GESTURE`. A right drag that starts at the left edge, in a stock view the back key pops, is
//! ours: the view follows the finger; let go past `BACK_AT` it slides out and gets the stock back key, else it slides
//! back. Every other gesture goes to the stock callbacks, which keep the face, cards and control centre as they are.
//! Stub 18: the stack's previous view is created under the dragged one and slides in with it (wp2_core::underlay).

use core::ffi::c_void;
use core::mem::transmute;
use wp2_core::layout::stub_ram;
use wp2_core::stock::{LV_TIMER_CREATE, LV_TIMER_DEL};
use wp2_core::underlay;
use wp2_core::view_swipe::{offset, step, State, BACK_AT, EDGE, TICK_MS, WAIT_TICKS};

#[repr(C)]
pub struct Gesture {
    pub begin: extern "C" fn(*mut u8) -> i32,
    pub scroll: extern "C" fn(*mut u8),
    pub end: extern "C" fn(*mut u8),
}

pub static GESTURE: Gesture = Gesture { begin, scroll, end };

// the stock gesture.c callbacks (Actions SDK framework/display/ui_service/gesture.c)
const STOCK_BEGIN: usize = 0x1018_900D;
const STOCK_SCROLL: usize = 0x101D_7D01;
const STOCK_END: usize = 0x1018_8E69;
// view manager
const DISP_XRES: usize = 0x1018_E209;
const FOCUSED: usize = 0x1018_C045;
const DRAGGABLE: usize = 0x1018_C699; // (dir, *towards_screen) -> view id or 0
const SET_DRAG_POS: usize = 0x1018_BFA9; // (view, x, y)
const STACK_DEPTH: usize = 0x1018_949D;
const STACK_TOP: usize = 0x1018_94A9;
// msg_manager_send_async_msg("ui_service", &app_msg)
const SEND_ASYNC: usize = 0x1014_64B5;
const UI_SERVICE: usize = 0x1024_D3DB;
const MSG_KEY_INPUT: u8 = 7;
const KEY_BACK: u32 = 0xFFFF_0071; // KEY_GESTURE_RIGHT as the launcher sees it (docs/recon.md "Back navigation")

// input_dev_t of the pointer (docs/recon.md): runtime scroll_dir, view ids, act_point
const DIR: usize = 0x21;
const PRE_VIEW: usize = 0x24;
const CURRENT_VIEW: usize = 0x26;
const LAST_VIEW: usize = 0x28;
const VIEW: usize = 0x2A;
const RELATED_VIEW: usize = 0x2C;
const ACT_X: usize = 0x30;
const SCROLL_START_X: usize = 0x3C;
const LAST_SCROLL_OFF: usize = 0x48;
const DROP_RIGHT: i8 = 4;

const CLOCK_VIEW: u16 = 0x10;
const NOTIFY_VIEW: u16 = 0x3E;
const LOADER_VIEW: u16 = 0xF0;

macro_rules! stock {
    ($addr:expr, fn($($t:ty),*) -> $r:ty) => {
        unsafe { transmute::<usize, extern "C" fn($($t),*) -> $r>($addr as usize) }
    };
}

fn rd16(dev: *mut u8, at: usize) -> i16 {
    unsafe { (dev.add(at) as *const i16).read_unaligned() }
}

fn wr16(dev: *mut u8, at: usize, v: u16) {
    unsafe { (dev.add(at) as *mut u16).write_unaligned(v) }
}

/// a view the stock back key pops: on top of a stack of two or more, not the face's pages (the launcher leaves
/// 100..105 alone), the notifications or the loader's own views (the loader handles its back swipe itself)
fn back_view(view: u16) -> bool {
    view != 0
        && !(100..=105).contains(&view)
        && !matches!(view, CLOCK_VIEW | NOTIFY_VIEW | LOADER_VIEW)
        && view < 0xF8 // the loader's app pages
        && stock!(STACK_DEPTH, fn() -> i32)() >= 2
        && stock!(STACK_TOP, fn() -> u32)() as u16 == view
        && stock!(DRAGGABLE, fn(u32, *mut u8) -> i32)(DROP_RIGHT as u32, core::ptr::null_mut()) == 0
}

extern "C" fn begin(dev: *mut u8) -> i32 {
    let ram = stub_ram();
    let dir = unsafe { *(dev.add(DIR) as *const i8) };
    let x = rd16(dev, ACT_X) as i32;
    if dir == DROP_RIGHT && x < EDGE && State::from(ram.swipe_state) == State::Idle && !crate::open::busy() {
        let view = stock!(FOCUSED, fn() -> u32)() as u16;
        if back_view(view) {
            ram.swipe_view = view;
            ram.swipe_start = x as i16;
            ram.swipe_x = 0;
            ram.swipe_state = State::Drag as u8;
            // the runtime as the stock's drop branch leaves it: this view alone, at its place
            for at in [PRE_VIEW, LAST_VIEW, RELATED_VIEW, LAST_SCROLL_OFF] {
                wr16(dev, at, 0);
            }
            wr16(dev, VIEW, view);
            wr16(dev, CURRENT_VIEW, view);
            wr16(dev, SCROLL_START_X, x as u16);
            underlay::open(&mut ram.swipe_under, view);
            return 0;
        }
    }
    stock!(STOCK_BEGIN, fn(*mut u8) -> i32)(dev)
}

/// the dragged view at `x`, the previous one under it
fn move_to(ram: &mut wp2_core::layout::StubRam, x: i32) {
    stock!(SET_DRAG_POS, fn(u32, i32, i32) -> i32)(ram.swipe_view as u32, x, 0);
    underlay::place(&mut ram.swipe_under, x, stock!(DISP_XRES, fn() -> i32)());
}

extern "C" fn scroll(dev: *mut u8) {
    let ram = stub_ram();
    if State::from(ram.swipe_state) != State::Drag {
        return stock!(STOCK_SCROLL, fn(*mut u8) -> ())(dev);
    }
    let x = offset(ram.swipe_start as i32, rd16(dev, ACT_X) as i32);
    ram.swipe_x = x as i16;
    wr16(dev, LAST_SCROLL_OFF, x as u16);
    move_to(ram, x);
}

extern "C" fn end(dev: *mut u8) {
    let ram = stub_ram();
    if State::from(ram.swipe_state) != State::Drag {
        return stock!(STOCK_END, fn(*mut u8) -> ())(dev);
    }
    ram.swipe_state = if ram.swipe_x as i32 >= BACK_AT { State::Out } else { State::In } as u8;
    if ram.swipe_timer == 0 {
        let t = stock!(LV_TIMER_CREATE, fn(extern "C" fn(*mut u8), u32, *mut c_void) -> *mut u8)(
            tick,
            TICK_MS,
            core::ptr::null_mut(),
        );
        ram.swipe_timer = t as u32;
        if t.is_null() {
            // no timer: put the view back at once rather than leave it half off screen
            stock!(SET_DRAG_POS, fn(u32, i32, i32) -> i32)(ram.swipe_view as u32, 0, 0);
            underlay::close(&mut ram.swipe_under);
            ram.swipe_state = State::Idle as u8;
        }
    }
}

/// the slide after the finger is up, one step per LVGL timer tick on the UI thread
extern "C" fn tick(_timer: *mut u8) {
    let ram = stub_ram();
    let view = ram.swipe_view;
    let x = ram.swipe_x as i32;
    match State::from(ram.swipe_state) {
        State::Out => {
            let target = stock!(DISP_XRES, fn() -> i32)();
            let next = step(x, target);
            ram.swipe_x = next as i16;
            move_to(ram, next);
            if next == target {
                ram.swipe_state = State::Wait as u8;
                ram.swipe_wait = 0;
                ram.swipe_backs = ram.swipe_backs.wrapping_add(1);
                back_key();
            }
        }
        State::Wait => {
            if stock!(FOCUSED, fn() -> u32)() as u16 != view {
                // popped: the view is gone with its offset, the one underneath is the stack's now
                underlay::keep(&mut ram.swipe_under);
                return done(ram);
            }
            ram.swipe_wait += 1;
            if ram.swipe_wait >= WAIT_TICKS {
                ram.swipe_state = State::In as u8; // the view kept the key: bring it back
            }
        }
        State::In => {
            let next = step(x, 0);
            ram.swipe_x = next as i16;
            move_to(ram, next);
            if next == 0 {
                underlay::close(&mut ram.swipe_under);
                done(ram);
            }
        }
        State::Drag => {}
        State::Idle => {
            underlay::close(&mut ram.swipe_under);
            done(ram)
        }
    }
}

fn done(ram: &mut wp2_core::layout::StubRam) {
    ram.swipe_state = State::Idle as u8;
    if ram.swipe_timer != 0 {
        stock!(LV_TIMER_DEL, fn(*mut u8) -> ())(ram.swipe_timer as *mut u8);
        ram.swipe_timer = 0;
    }
}

/// the stock back key, as a right swipe sends it: the view's key handler first, then the launcher's pop
fn back_key() {
    // struct app_msg { u16 sender; u8 type; u8 cmd; u8 reserve; u8 pad[3]; u32 value; callback; sync_sem }
    let mut msg = [0u32; 5];
    msg[0] = (MSG_KEY_INPUT as u32) << 16;
    msg[2] = KEY_BACK;
    stock!(SEND_ASYNC, fn(usize, *mut u32) -> i32)(UI_SERVICE, msg.as_mut_ptr());
}
