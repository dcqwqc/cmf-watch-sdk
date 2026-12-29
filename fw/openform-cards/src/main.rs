#![no_std]
#![no_main]

#[path = "../../wp1-loader/src/api.rs"]
mod api;

use api::{Obj, TouchSample, Wp1Api};
use core::ffi::c_void;
use core::mem::size_of;
use core::panic::PanicInfo;
use core::ptr::null_mut;
use openform_cards::port::{Host, Port};
use openform_cards::raster::{Area, Surface};
use openform_cards::seal::STATE;
use openform_cards::{tokens, HEIGHT, MAILBOX, WIDTH};

const TICK_MS: u32 = 100;
const POLL_TICKS: u8 = 3;
const PROBE_TICKS: u8 = 20;
const DEMCR: *mut u32 = 0xE000_EDFC as *mut u32;
const DWT_CTRL: *mut u32 = 0xE000_1000 as *mut u32;
const DWT_CYCCNT: *const u32 = 0xE000_1004 as *const u32;
const SYST_CVR: *const u32 = 0xE000_E018 as *const u32;

fn enable_cycle_counter() {
    unsafe {
        let demcr = core::ptr::read_volatile(DEMCR);
        core::ptr::write_volatile(DEMCR, demcr | (1 << 24));
        let ctrl = core::ptr::read_volatile(DWT_CTRL);
        core::ptr::write_volatile(DWT_CTRL, ctrl | 1);
    }
}

struct App {
    api: &'static Wp1Api,
    canvas: Obj,
    page: Surface,
    timer: Obj,
    finger: bool,
    poll: u8,
    probe: u8,
    last_ms: u32,
    port: Port,
    inbox: [u8; MAILBOX],
}

struct Watch(&'static Wp1Api);

impl Host for Watch {
    fn send(&mut self, bytes: &[u8]) -> bool {
        (self.0.msg_stream)(bytes.as_ptr(), bytes.len() as u32) == 0
    }

    fn save(&mut self, state: &[u8]) -> bool {
        (self.0.store_save)(state.as_ptr(), state.len() as u32) == 0
    }

    fn erase(&mut self) {
        let _ = (self.0.store_save)([0; STATE].as_ptr(), STATE as u32);
        let _ = (self.0.store_save)([0; STATE].as_ptr(), 0);
    }

    fn buzz(&mut self, strength: u8) {
        let _ = (self.0.motor_buzz)(strength as u32, 0);
    }

    fn battery(&mut self) -> (u8, u8) {
        let mut out = api::BatteryInfo { percent: 0, charging: 0, mv: 0 };
        if (self.0.read_battery)(&mut out) == 0 { (out.percent, out.charging) } else { (255, 0) }
    }

    fn firmware(&mut self) -> [u8; 4] {
        if self.0.abi_minor >= 5 { self.0.firmware } else { [0; 4] }
    }

    fn clock(&mut self) -> u32 {
        unsafe { core::ptr::read_volatile(DWT_CYCCNT) ^ core::ptr::read_volatile(SYST_CVR) }
    }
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
            let st = unsafe { *app_ctx } as *mut App;
            if !st.is_null() {
                unsafe { *app_ctx = null_mut() };
                close(api, st);
            }
            0
        }
        api::MSG_VIEW_KEY => {
            let st = unsafe { *app_ctx } as *mut App;
            if st.is_null() {
                return 0;
            }
            let s = unsafe { &mut *st };
            let consumed = s.port.key(&mut Watch(api), msg_data as usize as u32);
            if consumed {
                draw(s);
            }
            consumed as i32
        }
        _ => 0,
    }
}

#[inline(never)]
fn layout(api: &'static Wp1Api, root: Obj, app_ctx: *mut *mut c_void) -> i32 {
    enable_cycle_counter();
    let raw = (api.alloc)(size_of::<App>() as u32) as *mut App;
    if raw.is_null() {
        return -12;
    }
    let back = (api.panel_create)(root, 0, 0, WIDTH, HEIGHT, tokens::CANVAS, 0);
    let canvas = if back.is_null() { null_mut() } else { (api.canvas_create)(back, 0, 0, WIDTH as u16, HEIGHT as u16) };
    let px = if canvas.is_null() { null_mut() } else { (api.canvas_pixels)(canvas) };
    if px.is_null() {
        if !canvas.is_null() {
            (api.canvas_destroy)(canvas);
        }
        (api.free)(raw as *mut u8);
        return -12;
    }
    let mut state = [0u8; STATE + 1];
    let n = (api.store_load)(state.as_mut_ptr(), state.len() as u32).clamp(0, state.len() as i32) as usize;
    unsafe {
        Port::new_in(&mut *(&raw mut (*raw).port).cast(), &state[..n]);
        state.fill(0);
        core::ptr::addr_of_mut!((*raw).api).write(api);
        core::ptr::addr_of_mut!((*raw).canvas).write(canvas);
        core::ptr::addr_of_mut!((*raw).page).write(Surface::new(px, WIDTH, HEIGHT));
        core::ptr::addr_of_mut!((*raw).timer).write(null_mut());
        core::ptr::addr_of_mut!((*raw).finger).write(false);
        core::ptr::addr_of_mut!((*raw).poll).write(0);
        core::ptr::addr_of_mut!((*raw).probe).write(0);
        core::ptr::addr_of_mut!((*raw).last_ms).write(0);
        *app_ctx = raw as *mut c_void;
    }
    let s = unsafe { &mut *raw };
    let rc = (api.touch_attach)(back, on_touch, raw as Obj);
    if rc != 0 {
        return rc;
    }
    let _ = (api.msg_poll)(s.inbox.as_mut_ptr(), s.inbox.len() as u32);
    s.port.alive(&mut Watch(api));
    draw(s);
    s.timer = (api.timer_create)(on_tick, TICK_MS, raw as Obj);
    if s.timer.is_null() {
        return -12;
    }
    s.last_ms = last_run(s.timer);
    0
}

fn close(api: &Wp1Api, raw: *mut App) {
    let s = unsafe { &mut *raw };
    if !s.timer.is_null() {
        (api.timer_del)(s.timer);
    }
    s.page.fill(Area::new(0, 0, WIDTH, HEIGHT), 0);
    (api.canvas_destroy)(s.canvas);
    unsafe { core::ptr::write_bytes(raw as *mut u8, 0, size_of::<App>()) };
    (api.free)(raw as *mut u8);
}

fn draw(s: &mut App) {
    s.port.render(&mut s.page);
    (s.api.canvas_flush)(s.canvas);
}

fn last_run(timer: Obj) -> u32 {
    unsafe { *(timer as *const u32).add(1) }
}

extern "C" fn on_touch(sample: *const TouchSample, user: Obj) {
    if sample.is_null() || user.is_null() {
        return;
    }
    let (s, t) = unsafe { (&mut *(user as *mut App), &*sample) };
    s.finger = t.state != api::TOUCH_UP;
    if s.port.touch(&mut Watch(s.api), t.state, t.x as i32, t.y as i32) {
        draw(s);
    }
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
    let now = last_run(timer);
    let mut redraw = s.port.tick(&mut Watch(s.api), now.wrapping_sub(s.last_ms).max(TICK_MS));
    s.last_ms = now;
    s.probe += 1;
    if s.probe >= PROBE_TICKS {
        s.probe = 0;
        redraw |= s.port.alive(&mut Watch(s.api));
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

#[inline(never)]
fn receive(s: &mut App) -> bool {
    let n = (s.api.msg_poll)(s.inbox.as_mut_ptr(), s.inbox.len() as u32);
    if n <= 0 {
        return false;
    }
    let n = (n as usize).min(s.inbox.len());
    s.port.message(&mut Watch(s.api), &s.inbox[..n])
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
