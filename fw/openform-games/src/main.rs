#![no_std]
#![no_main]

//! Thin Wp1Api 1.4/1.5 shell for `openform-arcade-core::GamesHub` (10 skinnable Docklys games).
//! - Side button inside a game returns to the Games menu; side button on the Games menu exits to Apps.
//! - Streams Chess UCI moves (`CHESS:<uci>`) over BLE `0x90A5` when Chess is in BRIDGE mode.

#[path = "../../wp1-loader/src/api.rs"]
mod api;

use api::{AccelSample, Obj, TouchSample, Wp1Api, TOUCH_DOWN, TOUCH_MOVE, TOUCH_UP};
use core::ffi::c_void;
use core::mem::size_of;
use core::panic::PanicInfo;
use core::ptr::null_mut;
use core::slice;
use openform_arcade_core::raster::Surface;
use openform_arcade_core::{GamesHub, HapticCue, InputFrame, SaveState};

const W: i32 = api::SCREEN_WIDTH as i32;
const H: i32 = api::SCREEN_HEIGHT as i32;
const TICK_MS: u32 = 25;

#[repr(C)]
struct Wp1GamesApp {
    api: *const Wp1Api,
    back: Obj,
    canvas: Obj,
    pixels: *mut u16,
    timer: Obj,
    hub: GamesHub,
    initial_save: SaveState,
    touch_down: bool,
    pending_press: bool,
    pending_release: bool,
    touch_x: i16,
    touch_y: i16,
    poll_div: u8,
    inbox: [u8; 32],
}

#[unsafe(no_mangle)]
#[unsafe(link_section = ".entry")]
pub extern "C" fn app_main(
    api_ptr: *const Wp1Api,
    root: Obj,
    msg_id: u8,
    msg_data: *mut u8,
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
            let st = unsafe { *app_ctx } as *mut Wp1GamesApp;
            if !st.is_null() {
                unsafe { *app_ctx = null_mut() };
                close(api, unsafe { &mut *st });
            }
            0
        }
        api::MSG_VIEW_KEY => {
            let key = msg_data as usize as u32;
            let st = unsafe { *app_ctx } as *mut Wp1GamesApp;
            if key == api::KEY_POWER_SHORT_UP && !st.is_null() {
                let s = unsafe { &mut *st };
                if s.hub.back_to_menu() {
                    let fb = unsafe { slice::from_raw_parts_mut(s.pixels, (W * H) as usize) };
                    let mut surf = Surface::new(fb, W, H);
                    let _ = s.hub.render(&mut surf);
                    (api.canvas_flush)(s.canvas);
                    return 1; // consumed: stayed in Games menu
                }
            }
            0
        }
        _ => 0,
    }
}

fn layout(api: &Wp1Api, root: Obj, app_ctx: *mut *mut c_void) -> i32 {
    let raw = (api.alloc)(size_of::<Wp1GamesApp>() as u32);
    if raw.is_null() {
        return -12;
    }
    let s = unsafe { &mut *(raw as *mut Wp1GamesApp) };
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
    let save = if n >= SaveState::BYTES as i32 {
        SaveState::from_bytes(&buf[..n as usize]).unwrap_or_else(SaveState::new)
    } else {
        SaveState::new()
    };
    s.initial_save = save;

    s.hub = GamesHub::new();
    s.hub.init(W, H, save);

    let rc = (api.touch_attach)(s.back, on_touch, raw as Obj);
    if rc != 0 {
        return rc;
    }

    let fb = unsafe { slice::from_raw_parts_mut(s.pixels, (W * H) as usize) };
    let mut surf = Surface::new(fb, W, H);
    let _ = s.hub.render(&mut surf);
    (api.canvas_flush)(s.canvas);

    s.timer = (api.timer_create)(on_tick, TICK_MS, raw as Obj);
    0
}

fn close(api: &Wp1Api, s: &mut Wp1GamesApp) {
    if !s.timer.is_null() {
        (api.timer_del)(s.timer);
    }
    if s.hub.save != s.initial_save {
        let bytes = s.hub.save.to_bytes();
        let _ = (api.store_save)(bytes.as_ptr(), bytes.len() as u32);
    }
    if !s.canvas.is_null() {
        (api.canvas_destroy)(s.canvas);
    }
    (api.free)(s as *mut Wp1GamesApp as *mut u8);
}

extern "C" fn on_touch(sample: *const TouchSample, user: Obj) {
    if sample.is_null() || user.is_null() {
        return;
    }
    let (s, t) = unsafe { (&mut *(user as *mut Wp1GamesApp), &*sample) };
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

extern "C" fn on_tick(timer: Obj) {
    if timer.is_null() {
        return;
    }
    let st = unsafe { *(timer as *const Obj).add(3) } as *mut Wp1GamesApp;
    if st.is_null() {
        return;
    }
    let s = unsafe { &mut *st };
    let api = unsafe { &*s.api };

    let mut acc = AccelSample { x: 0.0, y: 0.0, z: 0.0 };
    let _ = (api.read_accel)(&mut acc);

    // Poll BLE mailbox occasionally for incoming Chess.com/Lichess bridge UCI moves ("CHESS:e7e5")
    s.poll_div = s.poll_div.wrapping_add(1);
    if !s.touch_down && (s.poll_div % 20) == 0 {
        let n = (api.msg_poll)(s.inbox.as_mut_ptr(), s.inbox.len() as u32);
        if n >= 10 && &s.inbox[0..6] == b"CHESS:" {
            let _ = s.hub.apply_chess_uci(&s.inbox[6..10]);
        }
    }

    let input = InputFrame {
        touch_down: s.touch_down,
        touch_just_pressed: s.pending_press,
        touch_just_released: s.pending_release,
        touch_x: s.touch_x,
        touch_y: s.touch_y,
        tilt_x_mg: (acc.x * 1000.0) as i16,
        tilt_y_mg: (acc.y * 1000.0) as i16,
        dt_ms: TICK_MS as u16,
    };
    s.pending_press = false;
    s.pending_release = false;

    let cue = s.hub.step(&input);

    // Stream outbound Chess UCI move over BLE 0x90A5 ("CHESS:e2e4")
    if let Some(uci) = s.hub.take_chess_uci() {
        let mut pkt = [0u8; 10];
        pkt[0..6].copy_from_slice(b"CHESS:");
        pkt[6..10].copy_from_slice(&uci);
        let _ = (api.msg_stream)(pkt.as_ptr(), pkt.len() as u32);
    }

    let fb = unsafe { slice::from_raw_parts_mut(s.pixels, (W * H) as usize) };
    let mut surf = Surface::new(fb, W, H);
    let fallback = s.hub.render(&mut surf);
    let n = surf.dirty.finalize(W, H);
    if n > 0 {
        for area in &surf.dirty.slice()[..n] {
            (api.canvas_flush_area)(
                s.canvas,
                area.x0,
                area.y0,
                area.x1 - area.x0,
                area.y1 - area.y0,
            );
        }
    } else if let Some(dirty) = fallback {
        (api.canvas_flush_area)(
            s.canvas,
            dirty.x0,
            dirty.y0,
            dirty.x1 - dirty.x0,
            dirty.y1 - dirty.y0,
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

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
