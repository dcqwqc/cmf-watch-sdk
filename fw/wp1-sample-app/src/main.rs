#![no_std]
#![no_main]

//! Standalone relocatable Rust sample app for CMF Watch Pro 1 (`/NOR:/WP1A00.BIN`).
//!
//! Contains ZERO hardcoded stock firmware addresses: every display, sensor, battery, timer,
//! and motor operation goes strictly through the `&Wp1Api` table supplied by `wp1-loader`.

use core::ffi::c_void;
use core::mem::size_of;
use core::panic::PanicInfo;
use core::ptr::null_mut;

type Obj = *mut c_void;

const MSG_LAYOUT: u8 = 3;
const MSG_DELETE: u8 = 4;
const TEXT_ALIGN_LEFT: u8 = 1;
const TEXT_ALIGN_CENTER: u8 = 2;

// Strict monochrome RGB565 palette (pure OLED black, neutral greys, white).
const BG_BLACK: u16 = 0x0000;
const ROW_BG: u16 = 0x18C3;      // #181818 pure neutral dark grey
const ACCENT: u16 = 0xFFFF;      // #FFFFFF pure white
const TEXT_WHITE: u16 = 0xFFFF;
const TEXT_MUTED: u16 = 0x738E;  // #737373 pure neutral mid-grey

#[repr(C)]
#[derive(Copy, Clone)]
struct AccelSample {
    x: f32,
    y: f32,
    z: f32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct HrSummary {
    rest: u8,
    min: u8,
    max: u8,
    current: u8,
    valid_num: u16,
    enabled: u8,
    _pad: u8,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct BatteryInfo {
    percent: u8,
    charging: u8,
    mv: u16,
}

#[repr(C)]
pub struct Wp1Api {
    magic: [u8; 4],
    abi_major: u16,
    abi_minor: u16,
    width: u16,
    height: u16,
    read_accel: extern "C" fn(*mut AccelSample) -> i32,
    set_hr_enabled: extern "C" fn(u32),
    read_hr: extern "C" fn(*mut HrSummary) -> i32,
    motor_buzz: extern "C" fn(u32, u32) -> i32,
    read_battery: extern "C" fn(*mut BatteryInfo) -> i32,
    alloc: extern "C" fn(u32) -> *mut u8,
    free: extern "C" fn(*mut u8),
    panel_create: extern "C" fn(Obj, i32, i32, i32, i32, u16, u16) -> Obj,
    label_create: extern "C" fn(Obj, i32, i32, i32, i32, *const u8, u16, u8) -> Obj,
    label_set_text: extern "C" fn(Obj, *const u8),
    button_create: extern "C" fn(Obj, i32, i32, i32, i32, *const u8, u16, u16, extern "C" fn(Obj), Obj) -> Obj,
    event_user_data: extern "C" fn(Obj) -> Obj,
    timer_create: extern "C" fn(extern "C" fn(Obj), u32, Obj) -> Obj,
    timer_del: extern "C" fn(Obj),
    timer_user_data: extern "C" fn(Obj) -> Obj,
    canvas_create: extern "C" fn(Obj, i32, i32, u16, u16) -> Obj,
    canvas_pixels: extern "C" fn(Obj) -> *mut u16,
    canvas_flush: extern "C" fn(Obj),
    canvas_destroy: extern "C" fn(Obj),
}

const CANVAS_W: usize = 362;
const CANVAS_H: usize = 36;

#[repr(C)]
struct AppState {
    api: *const Wp1Api,
    sensor_label: Obj,
    bat_label: Obj,
    canvas: Obj,
    timer: Obj,
    sensor_buf: [u8; 96],
    bat_buf: [u8; 48],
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
    if &api.magic != b"WP1L" || api.abi_major != 1 {
        return -95;
    }

    match msg_id {
        MSG_LAYOUT => unsafe { on_layout(api, root, app_ctx) },
        MSG_DELETE => {
            unsafe { on_delete(api, app_ctx) };
            0
        }
        _ => 0,
    }
}

unsafe fn on_layout(api: &Wp1Api, root: Obj, app_ctx: *mut *mut c_void) -> i32 {
    let raw = (api.alloc)(size_of::<AppState>() as u32);
    if raw.is_null() {
        return -12;
    }
    let st = raw as *mut AppState;
    let s = unsafe { &mut *st };
    s.api = api as *const Wp1Api;
    unsafe { *app_ctx = st as *mut c_void };

    let bg = (api.panel_create)(root, 0, 0, api.width as i32, api.height as i32, BG_BLACK, 0);
    if bg.is_null() {
        return -12;
    }

    (api.label_create)(bg, 12, 20, 386, 44, b"Hardware Lab\0".as_ptr(), ACCENT, TEXT_ALIGN_CENTER);

    let bat_card = (api.panel_create)(bg, 24, 80, 362, 74, ROW_BG, 24);
    s.bat_label = (api.label_create)(bat_card, 16, 18, 330, 42, b"Battery ...\0".as_ptr(), TEXT_WHITE, TEXT_ALIGN_CENTER);

    let sens_card = (api.panel_create)(bg, 24, 166, 362, 168, ROW_BG, 24);
    s.sensor_label = (api.label_create)(sens_card, 20, 14, 322, 142, b"Sensors ...\0".as_ptr(), TEXT_MUTED, TEXT_ALIGN_LEFT);

    // Direct RGB565 per-pixel custom canvas bar (zero firmware addresses; ABI 1.2).
    if api.abi_minor >= 2 {
        let cv = (api.canvas_create)(bg, 24, 348, CANVAS_W as u16, CANVAS_H as u16);
        s.canvas = cv;
        let px = (api.canvas_pixels)(cv);
        if !px.is_null() {
            for y in 0..CANVAS_H {
                for x in 0..CANVAS_W {
                    let on_bar = y >= 10 && y < 26 && x >= 12 && x < CANVAS_W - 12;
                    let col = if on_bar && x < (CANVAS_W * 2) / 3 {
                        ACCENT
                    } else if on_bar {
                        0x4229
                    } else {
                        ROW_BG
                    };
                    unsafe { *px.add(y * CANVAS_W + x) = col };
                }
            }
            (api.canvas_flush)(cv);
        }
    }

    (api.button_create)(
        bg,
        45,
        396,
        320,
        66,
        b"Test Haptics\0".as_ptr(),
        ACCENT,
        BG_BLACK,
        on_buzz_tap,
        st as Obj,
    );

    (api.set_hr_enabled)(1);
    refresh(s);
    s.timer = (api.timer_create)(on_timer, 250, st as Obj);
    0
}

unsafe fn on_delete(api: &Wp1Api, app_ctx: *mut *mut c_void) {
    let st = unsafe { *app_ctx } as *mut AppState;
    if st.is_null() {
        return;
    }
    unsafe { *app_ctx = null_mut() };
    let s = unsafe { &mut *st };
    if !s.timer.is_null() {
        (api.timer_del)(s.timer);
        s.timer = null_mut();
    }
    if api.abi_minor >= 2 && !s.canvas.is_null() {
        (api.canvas_destroy)(s.canvas);
        s.canvas = null_mut();
    }
    (api.set_hr_enabled)(0);
    (api.free)(st as *mut u8);
}

extern "C" fn on_buzz_tap(event: Obj) {
    // We recover `st` via LVGL user_data without touching any firmware address directly,
    // by reading the standard WP1 event user_data slot (+0x0C).
    if event.is_null() {
        return;
    }
    let st = unsafe { *(event as *const Obj).add(3) } as *mut AppState;
    if !st.is_null() {
        let api = unsafe { &*(*st).api };
        let _ = (api.motor_buzz)(230, 0);
    }
}

extern "C" fn on_timer(timer: Obj) {
    if timer.is_null() {
        return;
    }
    let st = unsafe { *(timer as *const Obj).add(3) } as *mut AppState;
    if !st.is_null() {
        refresh(unsafe { &mut *st });
    }
}

fn refresh(s: &mut AppState) {
    let api = unsafe { &*s.api };

    let mut bat = BatteryInfo { percent: 0, charging: 0, mv: 0 };
    let _ = (api.read_battery)(&mut bat);
    let mut bw = BufWriter::new(&mut s.bat_buf);
    bw.str(b"BAT ");
    bw.uint(bat.percent as u32);
    bw.str(b"%  ");
    bw.uint(bat.mv as u32);
    bw.str(if bat.charging != 0 { b"mV CHG" } else { b"mV" });
    bw.finish();
    (api.label_set_text)(s.bat_label, s.bat_buf.as_ptr());

    let mut acc = AccelSample { x: 0.0, y: 0.0, z: 0.0 };
    let _ = (api.read_accel)(&mut acc);
    let mut hr = HrSummary { rest: 0, min: 0, max: 0, current: 0, valid_num: 0, enabled: 0, _pad: 0 };
    let _ = (api.read_hr)(&mut hr);

    let mut sw = BufWriter::new(&mut s.sensor_buf);
    sw.str(b"X ");
    sw.fixed2(acc.x);
    sw.str(b" Y ");
    sw.fixed2(acc.y);
    sw.str(b"\nZ ");
    sw.fixed2(acc.z);
    sw.str(b"\nHR ");
    sw.str(if hr.enabled != 0 { b"ON BPM " } else { b"OFF BPM " });
    sw.uint(hr.current as u32);
    sw.finish();
    (api.label_set_text)(s.sensor_label, s.sensor_buf.as_ptr());
}

struct BufWriter<'a> {
    buf: &'a mut [u8],
    pos: usize,
}

impl<'a> BufWriter<'a> {
    fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, pos: 0 }
    }
    fn byte(&mut self, b: u8) {
        if self.pos + 1 < self.buf.len() {
            self.buf[self.pos] = b;
            self.pos += 1;
        }
    }
    fn str(&mut self, s: &[u8]) {
        for &b in s {
            self.byte(b);
        }
    }
    fn uint(&mut self, mut v: u32) {
        let mut tmp = [0u8; 10];
        let mut n = 0;
        if v == 0 {
            self.byte(b'0');
            return;
        }
        while v > 0 && n < tmp.len() {
            tmp[n] = b'0' + (v % 10) as u8;
            v /= 10;
            n += 1;
        }
        while n > 0 {
            n -= 1;
            self.byte(tmp[n]);
        }
    }
    fn fixed2(&mut self, val: f32) {
        let scaled = if val >= 0.0 {
            (val * 100.0 + 0.5) as i32
        } else {
            (val * 100.0 - 0.5) as i32
        };
        let mag = if scaled < 0 {
            self.byte(b'-');
            scaled.unsigned_abs()
        } else {
            scaled as u32
        };
        self.uint(mag / 100);
        self.byte(b'.');
        let frac = mag % 100;
        self.byte(b'0' + (frac / 10) as u8);
        self.byte(b'0' + (frac % 10) as u8);
    }
    fn finish(&mut self) {
        self.buf[self.pos] = 0;
    }
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
