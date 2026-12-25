#![no_std]
#![no_main]

#[path = "../../wp1-loader/src/api.rs"]
mod api;

use api::{Obj, TouchSample, Wp1Api};
use core::ffi::c_void;
use core::mem::size_of;
use core::panic::PanicInfo;
use core::ptr::null_mut;
use openform_cards::deck::{Deck, Reaction};
use openform_cards::raster::Surface;
use openform_cards::{packet, HEIGHT, WIDTH};

const TICK_MS: u32 = 100;
const POLL_TICKS: u8 = 3;
const PROBE_TICKS: u8 = 20;

const OUT_ACTION: u8 = 1;
const OUT_ACK: u8 = 2;
const OUT_ALIVE: u8 = 3;

struct App {
    api: &'static Wp1Api,
    canvas: Obj,
    page: Surface,
    timer: Obj,
    finger: bool,
    poll: u8,
    probe: u8,
    deck: Deck,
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
                close(api, st);
            }
            0
        }
        _ => 0,
    }
}

fn layout(api: &'static Wp1Api, root: Obj, app_ctx: *mut *mut c_void) -> i32 {
    let raw = (api.alloc)(size_of::<App>() as u32) as *mut App;
    if raw.is_null() {
        return -12;
    }
    let back = (api.panel_create)(root, 0, 0, WIDTH, HEIGHT, 0, 0);
    let canvas = if back.is_null() { null_mut() } else { (api.canvas_create)(back, 0, 0, WIDTH as u16, HEIGHT as u16) };
    let px = if canvas.is_null() { null_mut() } else { (api.canvas_pixels)(canvas) };
    if px.is_null() {
        if !canvas.is_null() {
            (api.canvas_destroy)(canvas);
        }
        (api.free)(raw as *mut u8);
        return -12;
    }
    unsafe {
        core::ptr::addr_of_mut!((*raw).api).write(api);
        core::ptr::addr_of_mut!((*raw).canvas).write(canvas);
        core::ptr::addr_of_mut!((*raw).page).write(Surface::new(px, WIDTH, HEIGHT));
        core::ptr::addr_of_mut!((*raw).timer).write(null_mut());
        core::ptr::addr_of_mut!((*raw).finger).write(false);
        core::ptr::addr_of_mut!((*raw).poll).write(0);
        core::ptr::addr_of_mut!((*raw).probe).write(0);
        core::ptr::addr_of_mut!((*raw).deck).write(Deck::new());
        core::ptr::addr_of_mut!((*raw).inbox).write_bytes(0, 1);
        *app_ctx = raw as *mut c_void;
    }
    let s = unsafe { &mut *raw };
    let rc = (api.touch_attach)(back, on_touch, raw as Obj);
    if rc != 0 {
        return rc;
    }
    let _ = (api.msg_poll)(s.inbox.as_mut_ptr(), s.inbox.len() as u32);
    probe(s);
    draw(s);
    s.timer = (api.timer_create)(on_tick, TICK_MS, raw as Obj);
    0
}

fn close(api: &Wp1Api, raw: *mut App) {
    let s = unsafe { &mut *raw };
    if !s.timer.is_null() {
        (api.timer_del)(s.timer);
    }
    (api.canvas_destroy)(s.canvas);
    unsafe { core::ptr::write_bytes(raw as *mut u8, 0, size_of::<App>()) };
    (api.free)(raw as *mut u8);
}

fn draw(s: &mut App) {
    s.deck.render(&mut s.page);
    (s.api.canvas_flush)(s.canvas);
}

fn send(s: &App, bytes: &[u8]) -> i32 {
    (s.api.msg_stream)(bytes.as_ptr(), bytes.len() as u32)
}

fn probe(s: &mut App) -> bool {
    let up = send(s, &[OUT_ALIVE, s.deck.count()]) == 0;
    s.deck.set_link(up)
}

fn react(s: &mut App, r: Reaction) {
    if r.buzz != 0 {
        let _ = (s.api.motor_buzz)(r.buzz as u32, 0);
    }
    if let Some(e) = r.event {
        let q = e.revision.to_le_bytes();
        if send(s, &[OUT_ACTION, e.surface_id, e.action_id, e.gesture, e.value as u8, q[0], q[1]]) != 0 {
            s.deck.set_link(false);
        }
    }
    if r.redraw {
        draw(s);
    }
}

extern "C" fn on_touch(sample: *const TouchSample, user: Obj) {
    if sample.is_null() || user.is_null() {
        return;
    }
    let (s, t) = unsafe { (&mut *(user as *mut App), &*sample) };
    s.finger = t.state != api::TOUCH_UP;
    let r = s.deck.touch(t.state, t.x as i32, t.y as i32);
    react(s, r);
}

extern "C" fn on_tick(timer: Obj) {
    if timer.is_null() {
        return;
    }
    let st = unsafe { *(timer as *const Obj).add(3) } as *mut App;
    if st.is_null() {
        return;
    }
    let s = unsafe { &mut *st };
    let mut redraw = s.deck.tick(TICK_MS);
    s.probe += 1;
    if s.probe >= PROBE_TICKS {
        s.probe = 0;
        redraw |= probe(s);
    }
    s.poll += 1;
    if s.poll >= POLL_TICKS && !s.finger {
        s.poll = 0;
        redraw |= receive(s);
    }
    if redraw {
        draw(s);
    }
}

fn receive(s: &mut App) -> bool {
    let n = (s.api.msg_poll)(s.inbox.as_mut_ptr(), s.inbox.len() as u32);
    if n <= 0 {
        return false;
    }
    let n = (n as usize).min(s.inbox.len());
    let bytes = &s.inbox[..n];
    let status = s.deck.receive(bytes).err().map_or(0, |e| e as u8);
    let (id, rev) = if n >= packet::HEADER { (bytes[2], [bytes[4], bytes[5]]) } else { (0, [0, 0]) };
    let linked = send(s, &[OUT_ACK, id, rev[0], rev[1], status]) == 0;
    let changed = s.deck.set_link(linked);
    status == 0 || changed
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
