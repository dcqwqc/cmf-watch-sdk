#![allow(dead_code)]

//! Shared zero-bloat Wp1Api 1.4/1.5 runner for any `SurfaceApp` game.
//! Runs at 60 Hz (`16 ms` tick) and flushes every disjoint dirty rect individually via `canvas_flush_area`.

#[path = "../../wp1-loader/src/api.rs"]
pub mod api;

use api::{AccelSample, Obj, TouchSample, Wp1Api, TOUCH_DOWN, TOUCH_MOVE, TOUCH_UP};
use core::ffi::c_void;
use core::mem::size_of;
use core::ptr::null_mut;
use core::slice;
use openform_arcade_core::raster::Surface;
use openform_arcade_core::{HapticCue, InputFrame, SaveState, SurfaceApp};

pub const W: i32 = api::SCREEN_WIDTH as i32;
pub const H: i32 = api::SCREEN_HEIGHT as i32;
const TICK_MS: u32 = 16; // ~60 Hz ultra-responsive loop

#[repr(C)]
struct Wp1App<G: SurfaceApp> {
    api: *const Wp1Api,
    back: Obj,
    canvas: Obj,
    pixels: *mut u16,
    timer: Obj,
    game: G,
    save: SaveState,
    initial_save: SaveState,
    touch_down: bool,
    pending_press: bool,
    pending_release: bool,
    touch_x: i16,
    touch_y: i16,
}

pub fn run_entry<G: SurfaceApp>(
    make: fn() -> G,
    api_ptr: *const Wp1Api,
    root: Obj,
    msg_id: u8,
    app_ctx: *mut *mut c_void,
) -> i32 {
    run_entry_mode::<G, false>(make, api_ptr, root, msg_id, app_ctx)
}

pub fn run_entry_tilt<G: SurfaceApp>(
    make: fn() -> G,
    api_ptr: *const Wp1Api,
    root: Obj,
    msg_id: u8,
    app_ctx: *mut *mut c_void,
) -> i32 {
    run_entry_mode::<G, true>(make, api_ptr, root, msg_id, app_ctx)
}

fn run_entry_mode<G: SurfaceApp, const TILT: bool>(
    make: fn() -> G,
    api_ptr: *const Wp1Api,
    root: Obj,
    msg_id: u8,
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
        api::MSG_VIEW_LAYOUT => layout::<G, TILT>(make, api, root, app_ctx),
        api::MSG_VIEW_DELETE => {
            let st = unsafe { *app_ctx } as *mut Wp1App<G>;
            if !st.is_null() {
                unsafe { *app_ctx = null_mut() };
                close(api, unsafe { &mut *st });
            }
            0
        }
        _ => 0,
    }
}

fn layout<G: SurfaceApp, const TILT: bool>(
    make: fn() -> G,
    api: &Wp1Api,
    root: Obj,
    app_ctx: *mut *mut c_void,
) -> i32 {
    let raw = (api.alloc)(size_of::<Wp1App<G>>() as u32);
    if raw.is_null() {
        return -12;
    }
    let s = unsafe { &mut *(raw as *mut Wp1App<G>) };
    s.api = api;
    unsafe { *app_ctx = raw as *mut c_void };

    s.back = (api.panel_create)(root, 0, 0, W, H, 0x0000, 0);
    if s.back.is_null() {
        return -12;
    }
    s.canvas = (api.canvas_create)(s.back, 0, 0, W as u16, H as u16);
    s.pixels = (api.canvas_pixels)(s.canvas);
    if s.pixels.is_null() {
        return -12;
    }

    let mut buf = [0u8; 64];
    let n = (api.store_load)(buf.as_mut_ptr(), buf.len() as u32);
    let save = if n >= 20 {
        SaveState::from_bytes(&buf[..n as usize]).unwrap_or_else(SaveState::new)
    } else {
        SaveState::new()
    };
    s.save = save;
    s.initial_save = save;

    s.game = make();
    s.game.init(W, H, &s.save);

    let rc = (api.touch_attach)(s.back, on_touch::<G>, raw as Obj);
    if rc != 0 {
        return rc;
    }

    let fb = unsafe { slice::from_raw_parts_mut(s.pixels, (W * H) as usize) };
    let mut surf = Surface::new(fb, W, H);
    s.game.render(&mut surf);
    (api.canvas_flush)(s.canvas);

    s.timer = (api.timer_create)(on_tick::<G, TILT>, TICK_MS, raw as Obj);
    0
}

fn close<G: SurfaceApp>(api: &Wp1Api, s: &mut Wp1App<G>) {
    if !s.timer.is_null() {
        (api.timer_del)(s.timer);
    }
    if s.save != s.initial_save {
        let bytes = s.save.to_bytes();
        let _ = (api.store_save)(bytes.as_ptr(), bytes.len() as u32);
    }
    if !s.canvas.is_null() {
        (api.canvas_destroy)(s.canvas);
    }
    (api.free)(s as *mut Wp1App<G> as *mut u8);
}

extern "C" fn on_touch<G: SurfaceApp>(sample: *const TouchSample, user: Obj) {
    if sample.is_null() || user.is_null() {
        return;
    }
    let (s, t) = unsafe { (&mut *(user as *mut Wp1App<G>), &*sample) };
    s.touch_x = t.x;
    s.touch_y = t.y;
    match t.state {
        TOUCH_DOWN => {
            s.touch_down = true;
            s.pending_press = true;
        }
        TOUCH_MOVE => {
            s.touch_down = true;
        }
        TOUCH_UP | _ => {
            s.touch_down = false;
            s.pending_release = true;
        }
    }
}

extern "C" fn on_tick<G: SurfaceApp, const TILT: bool>(timer: Obj) {
    if timer.is_null() {
        return;
    }
    let st = unsafe { *(timer as *const Obj).add(3) } as *mut Wp1App<G>;
    if st.is_null() {
        return;
    }
    let s = unsafe { &mut *st };
    let api = unsafe { &*s.api };

    let (tilt_x_mg, tilt_y_mg) = if TILT {
        let mut acc = AccelSample { x: 0.0, y: 0.0, z: 0.0 };
        let _ = (api.read_accel)(&mut acc);
        ((acc.x * 1000.0) as i16, (acc.y * 1000.0) as i16)
    } else {
        (0, 0)
    };

    let input = InputFrame {
        touch_down: s.touch_down,
        touch_just_pressed: s.pending_press,
        touch_just_released: s.pending_release,
        touch_x: s.touch_x,
        touch_y: s.touch_y,
        tilt_x_mg,
        tilt_y_mg,
        dt_ms: TICK_MS as u16,
    };
    s.pending_press = false;
    s.pending_release = false;

    let cue = s.game.step(&input, &mut s.save);

    let fb = unsafe { slice::from_raw_parts_mut(s.pixels, (W * H) as usize) };
    let mut surf = Surface::new(fb, W, H);
    s.game.render(&mut surf);

    let n = surf.dirty.finalize(W, H);
    for area in &surf.dirty.slice()[..n] {
        (api.canvas_flush_area)(
            s.canvas,
            area.x0,
            area.y0,
            area.x1 - area.x0,
            area.y1 - area.y0,
        );
    }

    match cue {
        HapticCue::None => {}
        HapticCue::Tap => { let _ = (api.motor_buzz)(70, 0); }
        HapticCue::Bounce => { let _ = (api.motor_buzz)(95, 0); }
        HapticCue::Score => { let _ = (api.motor_buzz)(115, 0); }
        HapticCue::Fail => { let _ = (api.motor_buzz)(190, 0); }
    }
}
