//! The back swipe follows the finger (as on the Watch 3 Pro). The stock's own back swipe (`view_gesture`, key
//! `KEY_BACK`) fires at the end of the swipe, too late to move anything, so the loader reads the touch itself: the
//! pointer indev, every UI tick (10 ms). A touch that starts near the panel's left rim and moves right (wp2_core::swipe)
//! takes the finger: LVGL waits for its release (`lv_indev_wait_release`: the app's objects get `PRESS_LOST` and
//! nothing more), the frame (the app's image or LVGL root, or the menu) moves with it over black, and the release
//! decides: past a third of the width or a flick slides it out and main.rs goes back as the stock key would, else it
//! springs back. The stock key of that swipe is swallowed (main.rs key). Watch Pro 2 only: the indev list is not
//! mapped on the Watch 3 Pro.
//!
//! The previous screen shows underneath (docs/recon.md "Back swipe: the previous screen underneath"): a back that pops
//! the stock view stack (the menu, or an app started from the stock list) moves the whole view instead of the frame and
//! makes the stack's previous view under it (wp2_core::underlay); a back to the menu draws the menu behind the app's
//! frame. Both slide in from a quarter of the width to the left, and the frame is cut to its circle.
//!
//! An app opened from the menu is the mirror (docs/recon.md "Open animation"): its frame stays hidden until the app
//! has its first screen up (app::READY), then slides in from the right over the menu, cut to its circle, while the
//! menu moves a quarter of the width to the left under it. The finger is not read meanwhile.
//!
//! UI thread only.
use core::ffi::c_void;
use core::ptr::{addr_of_mut, null_mut};
use crate::plat::stock::*;
use wp2_core::gfx::W;
use wp2_core::swipe::{at_edge, ease, goes_out, takes};
#[cfg(not(feature = "wp3"))]
use wp2_core::underlay::{self, under_x};
use wp2_core::underlay::Under;

type Obj = *mut c_void;

// lv_indev_t (8.3): driver at +0 (its type, u8, at +0: 1 = pointer), proc.state (u8, 1 = pressed) at +4
const INDEV_STATE: usize = 4;
const POINTER: u8 = 1;
const SLIDE_MS: u32 = 180;
// the open's slide (as the stub's open.rs) and how long it waits at most for the app's first screen
const OPEN_MS: u32 = 200;
const OPEN_WAIT_MS: u32 = 400;
// a stock back key this soon after the frame let the finger go is still that swipe's
const KEY_GRACE_MS: u32 = 500;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    // down near the rim: not clear yet whether it is a back swipe
    Maybe,
    // a touch that is not one: wait for its release
    Other,
    Drag,
    // eased from `from` to the edge (out) or to 0 (home), since `at`
    Out,
    Home,
    // out and handed over: the frame stays off the screen until the app (or the view) is gone
    Gone,
    // an app opens from the menu: its frame waits hidden for the app's first screen (since `at`), then slides in
    Wait,
    In,
}

/// What a back would show, so what goes under the frame while it moves.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Back {
    /// the stock view stack's previous view: the loader's whole view moves
    Pop,
    /// the menu (drawn behind the app's frame)
    Menu,
}

struct Swipe {
    indev: Obj,
    phase: Phase,
    obj: Obj,
    // the view that moves instead of `obj` (Back::Pop), 0: `obj` moves
    view: u32,
    menu: bool,
    // the frame is cut to its circle (Back::Menu): its own radius and clip_corner before
    cut: Option<[u32; 2]>,
    under: Under,
    x0: i32,
    y0: i32,
    x: i32,
    from: i32,
    at: u32,
    // finger at the last tick and its speed, px/s
    last: i32,
    last_at: u32,
    speed: i32,
    ended_at: u32,
}

static mut S: Swipe = Swipe {
    indev: null_mut(),
    phase: Phase::Idle,
    obj: null_mut(),
    view: 0,
    menu: false,
    cut: None,
    under: Under { view: 0, top: 0, order: 0, lowered: 0, cache: 0, _pad: 0 },
    x0: 0,
    y0: 0,
    x: 0,
    from: 0,
    at: 0,
    last: 0,
    last_at: 0,
    speed: 0,
    ended_at: 0,
};

fn s() -> &'static mut Swipe {
    unsafe { &mut *addr_of_mut!(S) }
}

/// The stock back key now is this swipe's (the release decides, not the key).
pub fn owns_key(now: u32) -> bool {
    let st = s();
    matches!(st.phase, Phase::Drag | Phase::Out | Phase::Home | Phase::Gone)
        || (st.ended_at != 0 && now.wrapping_sub(st.ended_at) < KEY_GRACE_MS)
}

/// The frame's x in its view: draws of the app (ui.rs flush) are shifted by it (0 while the whole view moves).
pub fn offset() -> i32 {
    let st = s();
    if st.obj.is_null() || st.view != 0 { 0 } else { st.x }
}

fn pointer() -> Obj {
    #[cfg(feature = "wp3")]
    return null_mut();
    #[cfg(not(feature = "wp3"))]
    {
        let st = s();
        if st.indev.is_null() {
            let mut i = stock!(wp2_core::stock::LV_INDEV_GET_NEXT, fn(Obj) -> Obj)(null_mut());
            while !i.is_null() && unsafe { **(i as *const *const u8) } != POINTER {
                i = stock!(wp2_core::stock::LV_INDEV_GET_NEXT, fn(Obj) -> Obj)(i);
            }
            st.indev = i;
        }
        st.indev
    }
}

fn read(indev: Obj) -> (bool, i32, i32) {
    let mut p = [0i32; 2];
    stock!(LV_INDEV_GET_POINT, fn(Obj, *mut i32))(indev, p.as_mut_ptr());
    (unsafe { *(indev as *const u8).add(INDEV_STATE) } != 0, p[0], p[1])
}

const SET_DRAG_POS: u32 = 0x1018_BFA9; // view_set_drag_pos(id, x, y), 1.0.0.73
/// The frame over the menu as the Watch 3 Pro draws a page that leaves: a circle (LVGL's clip_corner masks the
/// image or the root's children with it), the menu around it. `None`: back as it was.
#[cfg(not(feature = "wp3"))]
fn cut(obj: Obj, to: Option<[u32; 2]>) -> Option<[u32; 2]> {
    const LV_OBJ_GET_STYLE_PROP: u32 = 0x101C_6E07; // (obj, part, prop) -> value, 1.0.0.73 (docs/recon-lvgl.md)
    const LV_STYLE_CLIP_CORNER: u32 = 23; // 8.3 numbering
    const LV_RADIUS_CIRCLE: u32 = 0x7FFF;
    let set = |p, v| stock!(LV_OBJ_SET_LOCAL_STYLE_PROP, fn(Obj, u32, u32, u32))(obj, p, v, 0);
    let get = |p| stock!(LV_OBJ_GET_STYLE_PROP, fn(Obj, u32, u32) -> u32)(obj, 0, p);
    let was = [get(LV_STYLE_RADIUS), get(LV_STYLE_CLIP_CORNER)];
    let [r, c] = to.unwrap_or([LV_RADIUS_CIRCLE, 1]);
    set(LV_STYLE_RADIUS, r);
    set(LV_STYLE_CLIP_CORNER, c);
    Some(was)
}

fn place(x: i32) {
    let st = s();
    st.x = x.clamp(0, W as i32);
    if st.view != 0 {
        stock!(SET_DRAG_POS, fn(u32, i32, i32) -> i32)(st.view, st.x, 0);
        #[cfg(not(feature = "wp3"))]
        underlay::place(&mut st.under, st.x, W as i32);
        return;
    }
    stock!(LV_OBJ_SET_POS, fn(Obj, i32, i32))(st.obj, st.x, 0);
    #[cfg(not(feature = "wp3"))]
    if st.menu {
        crate::menu::lv::underlay(true, under_x(st.x, W as i32));
    }
}

/// What the frame uncovers comes, as the back would show it.
fn start(back: Back) {
    let st = s();
    #[cfg(not(feature = "wp3"))]
    match back {
        Back::Pop => {
            st.view = crate::display::view();
            underlay::open(&mut st.under, st.view as u16);
        }
        Back::Menu => {
            st.menu = true;
            st.cut = cut(st.obj, None);
            crate::menu::lv::underlay(true, under_x(0, W as i32));
        }
    }
    #[cfg(feature = "wp3")]
    let _ = (st, back);
}

/// The frame is home again: what it uncovered goes.
fn home() {
    let st = s();
    #[cfg(not(feature = "wp3"))]
    {
        if st.view != 0 {
            stock!(SET_DRAG_POS, fn(u32, i32, i32) -> i32)(st.view, 0, 0);
            underlay::close(&mut st.under);
        }
        if st.menu {
            crate::menu::lv::underlay(false, 0);
        }
        if let (Some(was), false) = (st.cut, st.obj.is_null()) {
            cut(st.obj, Some(was));
        }
    }
    (st.view, st.menu, st.cut) = (0, false, None);
}

/// The app's frame is held back: it shows when the open slides it in (lv.rs make_root, main.rs).
pub fn opening() -> bool {
    s().phase == Phase::Wait
}

/// An app starts from the menu: the menu stays until the app has its first screen up (open_tick).
#[cfg(not(feature = "wp3"))]
pub fn open(now: u32) {
    let st = s();
    (st.phase, st.at, st.obj, st.x) = (Phase::Wait, now, null_mut(), 0);
}

/// Every UI tick while an app opens (`frame`: the app's image or LVGL root, `ready`: app::READY). `true`: the open is
/// over (or none runs), the swipe reads the finger again.
pub fn open_tick(now: u32, frame: Obj, ready: bool) -> bool {
    let st = s();
    // a touch while it opens is eaten (the menu or the frame gets PRESS_LOST, no click); the frame is home at once
    let indev = pointer();
    let pressed = !indev.is_null() && matches!(st.phase, Phase::Wait | Phase::In) && read(indev).0;
    if pressed {
        stock!(LV_INDEV_WAIT_RELEASE, fn(Obj))(indev);
    }
    if st.phase == Phase::Wait {
        if !ready && !pressed && now.wrapping_sub(st.at) < OPEN_WAIT_MS {
            return false;
        }
        // the menu under the frame, a quarter to the left at the end; the frame at the right edge, cut
        crate::ui::show(true);
        crate::menu::lv::show(false);
        (st.phase, st.obj, st.at) = (Phase::In, frame, now);
        #[cfg(not(feature = "wp3"))]
        {
            st.menu = true;
            st.cut = cut(frame, None);
        }
    }
    if st.phase != Phase::In {
        return true;
    }
    // e2e: StubRam open_ms stretches it to catch frames in the middle (stub 19)
    let ram = crate::plat::stub_ram();
    let ms = if ram.version() >= 19 && ram.open_ms != 0 { u32::from(ram.open_ms) } else { OPEN_MS };
    let k = if pressed { 1000 } else { ease(now.wrapping_sub(st.at) * 1000 / ms) };
    place(W as i32 - W as i32 * k / 1000);
    if k < 1000 {
        return false;
    }
    home();
    (st.phase, st.obj) = (Phase::Idle, null_mut());
    true
}

/// What the tick tells main.rs.
#[derive(PartialEq, Eq)]
pub enum Step {
    No,
    /// the frame took the finger at this point: the app's touch ends there
    Took(i32, i32),
    /// the frame is out: go back now
    Back,
}

/// Every UI tick. `frame`: what a back swipe would drag now (the app's image or root, the menu), NULL if none may
/// start (no back swipe here, as main.rs decides); `back`: where it goes back to.
pub fn tick(now: u32, frame: Obj, back: Back) -> Step {
    let indev = pointer();
    if indev.is_null() {
        return Step::No;
    }
    let st = s();
    let (down, x, y) = read(indev);
    match st.phase {
        Phase::Idle => {
            if down {
                (st.x0, st.y0) = (x, y);
                st.phase = if !frame.is_null() && at_edge(x, y) { Phase::Maybe } else { Phase::Other };
            }
            Step::No
        }
        Phase::Other => {
            if !down {
                st.phase = Phase::Idle;
            }
            Step::No
        }
        Phase::Maybe => {
            if !down || frame.is_null() {
                st.phase = if down { Phase::Other } else { Phase::Idle };
                return Step::No;
            }
            match takes(x - st.x0, y - st.y0) {
                None => Step::No,
                Some(false) => {
                    st.phase = Phase::Other;
                    Step::No
                }
                Some(true) => {
                    stock!(LV_INDEV_WAIT_RELEASE, fn(Obj))(indev);
                    (st.phase, st.obj, st.last, st.last_at, st.speed) = (Phase::Drag, frame, x, now, 0);
                    start(back);
                    place(x - st.x0);
                    Step::Took(x, y)
                }
            }
        }
        Phase::Drag => {
            let dt = now.wrapping_sub(st.last_at);
            if dt >= 10 {
                // half the last tick's speed, half the history: one jittery read does not flick
                st.speed = (st.speed + (x - st.last) * 1000 / dt as i32) / 2;
                (st.last, st.last_at) = (x, now);
            }
            if down {
                place(x - st.x0);
                return Step::No;
            }
            let out = goes_out(st.x, st.speed, W as i32);
            (st.phase, st.from, st.at) = (if out { Phase::Out } else { Phase::Home }, st.x, now);
            Step::No
        }
        Phase::Out | Phase::Home => {
            let k = ease(now.wrapping_sub(st.at) * 1000 / SLIDE_MS);
            let to = if st.phase == Phase::Out { W as i32 } else { 0 };
            place(st.from + (to - st.from) * k / 1000);
            if k < 1000 {
                return Step::No;
            }
            st.ended_at = now | 1;
            if st.phase == Phase::Out {
                st.phase = Phase::Gone;
                return Step::Back;
            }
            home();
            (st.phase, st.obj) = (Phase::Idle, null_mut());
            Step::No
        }
        Phase::Gone | Phase::Wait | Phase::In => Step::No,
    }
}

/// The app stops while its frame still lives: the frame back at 0, the view too, and what it uncovered goes (the
/// menu stays where it is: it shows next, at 0).
pub fn reset() {
    let st = s();
    if !st.obj.is_null() && st.x != 0 && st.view == 0 {
        stock!(LV_OBJ_SET_POS, fn(Obj, i32, i32))(st.obj, 0, 0);
    }
    #[cfg(not(feature = "wp3"))]
    if st.menu {
        crate::menu::lv::underlay(true, 0);
        st.menu = false;
    }
    home();
    forget();
}

/// Without touching the object: it is about to go (the view is deleted), or the frame stays out until the stock's
/// pop draws the app list (the view and what is under it stay as they are). A finger still down waits for its release.
pub fn forget() {
    let st = s();
    if st.phase != Phase::Idle {
        st.phase = Phase::Other;
    }
    (st.obj, st.x, st.cut) = (null_mut(), 0, None);
}

/// The view is deleted: the indev is looked up again on the next one; a pop keeps what the swipe made under it.
pub fn clear() {
    forget();
    let st = s();
    #[cfg(not(feature = "wp3"))]
    underlay::settle(&mut st.under);
    (st.indev, st.phase, st.ended_at, st.view, st.menu) = (null_mut(), Phase::Idle, 0, 0, false);
}
