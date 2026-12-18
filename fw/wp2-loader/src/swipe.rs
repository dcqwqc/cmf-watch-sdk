//! The back swipe follows the finger (as on the Watch 3 Pro). The stock's own back swipe (`view_gesture`, key
//! `KEY_BACK`) fires at the end of the swipe, too late to move anything, so the loader reads the touch itself: the
//! pointer indev, every UI tick (10 ms). A touch that starts near the panel's left rim and moves right (wp2_core::swipe)
//! takes the finger: LVGL waits for its release (`lv_indev_wait_release`: the app's objects get `PRESS_LOST` and
//! nothing more), the frame (the app's image or LVGL root, or the menu) moves with it over black, and the release
//! decides: past a third of the width or a flick slides it out and main.rs goes back as the stock key would, else it
//! springs back. The stock key of that swipe is swallowed (main.rs key). Watch Pro 2 only: the indev list is not
//! mapped on the Watch 3 Pro.
//!
//! UI thread only.
use core::ffi::c_void;
use core::ptr::{addr_of_mut, null_mut};
use crate::plat::stock::*;
use wp2_core::gfx::W;
use wp2_core::swipe::{at_edge, ease, goes_out, takes};

type Obj = *mut c_void;

// lv_indev_t (8.3): driver at +0 (its type, u8, at +0: 1 = pointer), proc.state (u8, 1 = pressed) at +4
const INDEV_STATE: usize = 4;
const POINTER: u8 = 1;
const SLIDE_MS: u32 = 180;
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
}

struct Swipe {
    indev: Obj,
    phase: Phase,
    obj: Obj,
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

/// The frame's x on the screen: draws of the app (ui.rs flush) are shifted by it.
pub fn offset() -> i32 {
    let st = s();
    if st.obj.is_null() { 0 } else { st.x }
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

fn place(x: i32) {
    let st = s();
    st.x = x.clamp(0, W as i32);
    stock!(LV_OBJ_SET_POS, fn(Obj, i32, i32))(st.obj, st.x, 0);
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
/// start (no back swipe here, as main.rs decides).
pub fn tick(now: u32, frame: Obj) -> Step {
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
            (st.phase, st.obj) = (Phase::Idle, null_mut());
            Step::No
        }
        Phase::Gone => Step::No,
    }
}

/// The app stops while its frame still lives: the frame back at 0.
pub fn reset() {
    let st = s();
    if !st.obj.is_null() && st.x != 0 {
        stock!(LV_OBJ_SET_POS, fn(Obj, i32, i32))(st.obj, 0, 0);
    }
    forget();
}

/// Without touching the object: it is about to go (the view is deleted), or the frame stays out until the stock's
/// pop draws the app list. A finger still down waits for its release.
pub fn forget() {
    let st = s();
    if st.phase != Phase::Idle {
        st.phase = Phase::Other;
    }
    (st.obj, st.x) = (null_mut(), 0);
}

/// The view is deleted: the indev is looked up again on the next one.
pub fn clear() {
    forget();
    let st = s();
    (st.indev, st.phase, st.ended_at) = (null_mut(), Phase::Idle, 0);
}
