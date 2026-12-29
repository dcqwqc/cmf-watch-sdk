#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]

//! Relocatable NOR multi-app launcher & runtime for CMF Watch Pro 1 (D395 / `11.0.0.57`).
//!
//! - Scans `/NOR:/WP1A00.BIN` .. `/NOR:/WP1A15.BIN` for valid `WP2A` `KIND_APP` packages.
//! - Renders a native LVGL 410x502 launcher showing live battery % + clickable installed app rows.
//! - Tapping an app row arms an app-level Crash Guard (`/NOR:/WP1APP.FLG`), relocates the app into
//!   `ui_mem` `RES` RAM (`0x180F4800+`), passes `&API_TABLE` (`WP1L` ABI 1.5) so apps need zero
//!   stock firmware addresses, and runs it live.
//! - Side button while an app runs cleanly tears down the app, frees `RES` RAM, and returns to the
//!   launcher; side button on the launcher pops back to the stock watch UI.

mod api;
mod icons;
#[cfg(test)]
mod tests;

use api::{AccelSample, AppMain, BatteryInfo, HrSummary, Obj, Shared, TouchCb, TouchSample, Wp1Api, WP1_APP_SLOTS};
use icons::{ICON_BYTES, ICON_SZ};
#[cfg(not(test))]
use core::arch::asm;
use core::ffi::c_void;
use core::mem::{size_of, transmute};
#[cfg(not(test))]
use core::panic::PanicInfo;
use core::ptr::{null_mut, write_bytes};
use wp2_core::pkg::{self, HEADER_SIZE, KIND_APP};

type FsFile = [u8; 0x2C];

static ALLOC_TAG: [u8; 10] = *b"wp1_ld_ui\0";
static APP_ALLOC_TAG: [u8; 10] = *b"wp1_app_s\0";
static APP_GUARD_PATH: &[u8] = b"/NOR:/WP1APP.FLG\0";
static LOADER_PATH: &[u8] = b"/NOR:/WP1LOAD.BIN\0";
static CORE_PATH: &[u8] = b"/NOR:/WP1CORE.BIN\0";
static MSG_IN_PATH: &[u8] = b"/NOR:/WP1MSG.IN\0";
static MSG_OUT_PATH: &[u8] = b"/NOR:/WP1MSG.OUT\0";

// Strict monochrome OLED palette matching stock CMF Watch Pro 1 app list (zero colour, zero blue tint).
const BG_BLACK: u16 = 0x0000;    // #000000 true OLED black
const ICON_BG: u16 = 0x2945;     // #282828 fallback neutral charcoal circle
const TEXT_WHITE: u16 = 0xFFFF;  // #FFFFFF pure white
const TEXT_MUTED: u16 = 0x738E;  // #737373 pure neutral mid-grey

const AUTOSTART: &[u8] = b"OpenForm\0";
const SETTLED_MS: u32 = 10_000;
const LEFT_MS: u32 = 10_000;
const IN_PLACE_MAX: usize = 256;
const ICONS_KEPT_MS: u32 = 30_000;
const ICON_BATCH_MS: u32 = 25;
const ICONS_FIRST: usize = 5;
const ICONS_PER_BATCH: usize = 4;

const LV_ALIGN_CENTER: u8 = 9;
const LV_EVENT_PRESSED: u32 = 1;
const LV_EVENT_PRESSING: u32 = 2;
const LV_EVENT_PRESS_LOST: u32 = 3;
const LV_EVENT_CLICKED: u32 = 7;
const LV_EVENT_RELEASED: u32 = 8;
const LV_OBJ_FLAG_CLICKABLE: u32 = 0x2;
const LV_OBJ_FLAG_SCROLLABLE: u32 = 1 << 4;
const LV_OBJ_FLAG_PRESS_LOCK: u32 = 1 << 13;
const LV_OBJ_FLAG_GESTURE_BUBBLE: u32 = 1 << 15;
const TOUCH_HOOKS: usize = 4;
const LV_STYLE_BG_COLOR: u32 = 0x20;
const LV_STYLE_BG_OPA: u32 = 0x21;
const LV_STYLE_RADIUS: u32 = 0x60;
const LV_STYLE_TEXT_COLOR: u32 = 0x457;
const LV_STYLE_TEXT_OPA: u32 = 0x458;
const LV_STYLE_TEXT_FONT: u32 = 0x1459;
const LV_STYLE_TEXT_ALIGN: u32 = 0x145D;

macro_rules! stock {
    ($addr:expr, fn($($t:ty),*) -> $r:ty) => {
        unsafe { transmute::<usize, extern "C" fn($($t),*) -> $r>(stock_address($addr)) }
    };
}

#[cfg(not(test))]
fn stock_address(addr: u32) -> usize {
    addr as usize
}

#[cfg(test)]
use tests::stock_address;

/// Active loader pointer used only by `Wp1Api` UI callbacks while a loader view is mounted.
/// Lives in `.data` (relocated into writable `RES` RAM!).
static mut ACTIVE_LOADER: *mut LoaderState = null_mut();

const STOCK_SHORTCUTS: [(&[u8], u16); 7] = [
    (b"Settings\0", 0x0031),
    (b"Exercise\0", 0x0052),
    (b"Heart Rate\0", 0x006F),
    (b"Timer\0", 0x0048),
    (b"Alarm\0", 0x0068),
    (b"Flashlight\0", 0x006C),
    (b"Find Phone\0", 0x0030),
];
const MAX_DRAWER_ROWS: usize = WP1_APP_SLOTS + STOCK_SHORTCUTS.len();

/// Shared SRAM hook & zero-flash-wear BLE mailbox table exposed by `wp1-stub` v4 at `0x183F0C40`.
#[cfg(not(test))]
const W1HK_MAGIC: u32 = 0x4B48_3157;

#[cfg(not(test))]
fn shared() -> Option<&'static mut Shared> {
    let sh = api::SHARED_ADDR as *mut Shared;
    (sram_hooks().is_some() && unsafe { core::ptr::read_volatile(&raw const (*sh).magic) } == api::SHARED_MAGIC)
        .then(|| unsafe { &mut *sh })
}

#[cfg(test)]
use tests::shared;

fn owned() -> bool {
    shared().is_some_and(|sh| sh.owned != 0)
}

fn generation() -> u32 {
    shared().map_or(0, |sh| sh.generation)
}

struct Kept {
    slots: [SlotInfo; WP1_APP_SLOTS],
    slots_at: Option<u32>,
    proof: [u32; api::PROOFS],
    proof_read: bool,
    icons: *mut u8,
    icons_for: (u32, u8, u8),
    icons_timer: Obj,
}

const NOTHING_KEPT: Kept = Kept {
    slots: [SlotInfo { present: false, slot: 0, crc: 0, name: [0; 24] }; WP1_APP_SLOTS],
    slots_at: None,
    proof: [0; api::PROOFS],
    proof_read: false,
    icons: null_mut(),
    icons_for: (0, 0, 0),
    icons_timer: null_mut(),
};

static mut KEPT: Kept = NOTHING_KEPT;

fn kept() -> &'static mut Kept {
    unsafe { &mut *(&raw mut KEPT) }
}

#[repr(C)]
struct Wp1HooksSram {
    magic: u32,
    version: u32,
    on_view: usize,
    _on_key: usize,
    on_ble: usize,
    on_msg: usize,
    core_block: *mut u8,
    safe_mode: u8,
    applist_ram: u8,
    inbox_len: u16,
    outbox_len: u16,
    _pad: u16,
    inbox: [u8; 256],
    outbox: [u8; 256],
}

#[cfg(not(test))]
fn sram_hooks() -> Option<&'static mut Wp1HooksSram> {
    let ptr = api::HOOKS_SRAM_ADDR as *mut Wp1HooksSram;
    if unsafe { core::ptr::read_volatile(&(*ptr).magic) } == W1HK_MAGIC {
        Some(unsafe { &mut *ptr })
    } else {
        None
    }
}

#[cfg(test)]
fn sram_hooks() -> Option<&'static mut Wp1HooksSram> {
    None
}

#[derive(Copy, Clone)]
struct SlotInfo {
    present: bool,
    slot: u8,
    crc: u32,
    name: [u8; 24],
}

#[repr(C)]
struct RowClick {
    loader: *mut LoaderState,
    slot: u8,
    _pad: u8,
    stock_view: u16,
}

#[repr(C)]
struct TouchHook {
    cb: Option<TouchCb>,
    user: Obj,
    last_x: i16,
    last_y: i16,
    seen: u8,
}

#[repr(C)]
struct LoaderState {
    view_id: u16,
    running_slot: u8,
    app_guard_tripped: u8,
    scr: Obj,
    launcher_root: Obj,
    icon_buf: *mut u8,
    icon_timer: Obj,
    icon_done: u8,
    icon_total: u8,
    icon_objs: [Obj; MAX_DRAWER_ROWS],
    launch_timer: Obj,
    launch_slot: u8,
    hr_on: u8,
    guarded: u8,
    settled: u8,
    app_crc: u32,
    app_root: Obj,
    app_block: *mut u8,
    app_entry: u32,
    app_ctx: *mut c_void,
    guard_timer: Obj,
    font_open: u32,
    font: [u32; 16],
    slots: [SlotInfo; WP1_APP_SLOTS],
    row_clicks: [RowClick; MAX_DRAWER_ROWS],
    icon_dscs: [LvImgDsc; MAX_DRAWER_ROWS],
    initials: [[u8; 2]; MAX_DRAWER_ROWS],
    touch: [TouchHook; TOUCH_HOOKS],
}

// --- Wp1Api implementation ---

extern "C" fn api_read_accel(out: *mut AccelSample) -> i32 {
    if out.is_null() {
        return -22;
    }
    stock!(api::PROP_ACCEL_GET, fn(*mut AccelSample) -> i32)(out)
}

extern "C" fn api_set_hr_enabled(enable: u32) {
    let ld = unsafe { ACTIVE_LOADER };
    if !ld.is_null() {
        unsafe { (*ld).hr_on = (enable != 0) as u8 };
    }
    stock!(api::SET_HR_FLAG, fn(u32) -> ())((enable != 0) as u32);
}

extern "C" fn api_read_hr(out: *mut HrSummary) -> i32 {
    if out.is_null() {
        return -22;
    }
    let enabled = unsafe { core::ptr::read_volatile(api::HR_FLAG_SRAM as *const u8) & 1 };
    let mut rec_ptr: *const u8 = core::ptr::null();
    if stock!(api::PROP_HR_GET, fn(*mut *const u8) -> i32)(&mut rec_ptr) < 0 || rec_ptr.is_null() {
        unsafe {
            *out = HrSummary { rest: 0, min: 0, max: 0, current: 0, valid_num: 0, enabled, _pad: 0 };
        }
        return -5;
    }
    unsafe {
        (*out).rest = *rec_ptr.add(0x120);
        (*out).min = *rec_ptr.add(0x121);
        (*out).max = *rec_ptr.add(0x122);
        (*out).current = *rec_ptr.add(0x123);
        (*out).valid_num = core::ptr::read_unaligned(rec_ptr.add(0x124) as *const u16);
        (*out).enabled = enabled;
        (*out)._pad = 0;
    }
    0
}

extern "C" fn api_motor_buzz(strength: u32, pattern: u32) -> i32 {
    stock!(api::MOTOR_VIBRATE, fn(*const c_void, u32, u32) -> i32)(
        api::DEV_MOTOR as *const c_void,
        strength,
        pattern,
    )
}

extern "C" fn api_read_battery(out: *mut BatteryInfo) -> i32 {
    if out.is_null() {
        return -22;
    }
    let pct = stock!(api::POWER_GET_BAT_CAPACITY, fn() -> i32)().clamp(0, 100) as u8;
    let uv = stock!(api::POWER_GET_BAT_VOL_UV, fn() -> i32)().max(0) as u32;
    let chg = (stock!(api::POWER_GET_CHARGE_STATUS, fn() -> i32)() == 3) as u8;
    unsafe {
        (*out).percent = pct;
        (*out).charging = chg;
        (*out).mv = (uv / 1000).min(65535) as u16;
    }
    0
}

extern "C" fn api_alloc(size: u32) -> *mut u8 {
    let p = stock!(api::APP_MEM_MALLOC, fn(u32, *const u8) -> *mut u8)(size, APP_ALLOC_TAG.as_ptr());
    if !p.is_null() {
        unsafe { write_bytes(p, 0, size as usize) };
    }
    p
}

extern "C" fn api_free(ptr: *mut u8) {
    if !ptr.is_null() {
        stock!(api::APP_MEM_FREE, fn(*mut u8) -> ())(ptr);
    }
}

extern "C" fn api_panel_create(
    parent: Obj,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    rgb565: u16,
    radius: u16,
) -> Obj {
    let o = stock!(api::LV_OBJ_CREATE, fn(Obj) -> Obj)(parent);
    if !o.is_null() {
        stock!(api::LV_OBJ_SET_POS, fn(Obj, i32, i32) -> ())(o, x, y);
        stock!(api::LV_OBJ_SET_SIZE, fn(Obj, i32, i32) -> ())(o, w, h);
        local_style(o, LV_STYLE_BG_COLOR, rgb565 as u32);
        local_style(o, LV_STYLE_BG_OPA, 0xFF);
        if radius != 0 {
            local_style(o, LV_STYLE_RADIUS, radius as u32);
        }
    }
    o
}

extern "C" fn api_label_create(
    parent: Obj,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    text: *const u8,
    rgb565: u16,
    align: u8,
) -> Obj {
    let l = stock!(api::LV_LABEL_CREATE, fn(Obj) -> Obj)(parent);
    if !l.is_null() {
        stock!(api::LV_OBJ_SET_POS, fn(Obj, i32, i32) -> ())(l, x, y);
        stock!(api::LV_OBJ_SET_SIZE, fn(Obj, i32, i32) -> ())(l, w, h);
        let ld = unsafe { ACTIVE_LOADER };
        if !ld.is_null() && unsafe { (*ld).font_open != 0 } {
            local_style(l, LV_STYLE_TEXT_FONT, unsafe { (*ld).font.as_ptr() as u32 });
        }
        local_style(l, LV_STYLE_TEXT_COLOR, rgb565 as u32);
        local_style(l, LV_STYLE_TEXT_OPA, 0xFF);
        local_style(l, LV_STYLE_TEXT_ALIGN, align as u32);
        if !text.is_null() {
            stock!(api::LV_LABEL_SET_TEXT, fn(Obj, *const u8) -> ())(l, text);
        }
    }
    l
}

extern "C" fn api_label_set_text(lbl: Obj, text: *const u8) {
    if !lbl.is_null() && !text.is_null() {
        stock!(api::LV_LABEL_SET_TEXT, fn(Obj, *const u8) -> ())(lbl, text);
    }
}

extern "C" fn api_button_create(
    parent: Obj,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    text: *const u8,
    bg565: u16,
    txt565: u16,
    cb: extern "C" fn(Obj),
    user_data: Obj,
) -> Obj {
    let btn = api_panel_create(parent, x, y, w, h, bg565, 20);
    if !btn.is_null() {
        stock!(api::LV_OBJ_ADD_FLAG, fn(Obj, u32) -> ())(btn, LV_OBJ_FLAG_CLICKABLE);
        stock!(api::LV_OBJ_ADD_EVENT_CB, fn(Obj, extern "C" fn(Obj), u32, Obj) -> ())(
            btn,
            cb,
            LV_EVENT_CLICKED,
            user_data,
        );
        let lbl = api_label_create(btn, 0, 0, w, 40, text, txt565, api::TEXT_ALIGN_CENTER);
        if !lbl.is_null() {
            stock!(api::LV_OBJ_ALIGN, fn(Obj, u8, i32, i32) -> ())(lbl, LV_ALIGN_CENTER, 0, 0);
        }
    }
    btn
}

extern "C" fn api_event_user_data(event: Obj) -> Obj {
    if event.is_null() {
        return null_mut();
    }
    stock!(api::LV_EVENT_GET_USER_DATA, fn(Obj) -> Obj)(event)
}

extern "C" fn api_timer_create(cb: extern "C" fn(Obj), period_ms: u32, user_data: Obj) -> Obj {
    stock!(api::LV_TIMER_CREATE, fn(extern "C" fn(Obj), u32, Obj) -> Obj)(cb, period_ms, user_data)
}

extern "C" fn api_timer_del(timer: Obj) {
    if !timer.is_null() {
        stock!(api::LV_TIMER_DEL, fn(Obj) -> ())(timer);
    }
}

extern "C" fn api_timer_user_data(timer: Obj) -> Obj {
    if timer.is_null() {
        return null_mut();
    }
    unsafe { *(timer as *const Obj).add(3) }
}

/// LVGL 8 `lv_img_dsc_t` (verified from `lv_img_set_src` `0x100CCD08`):
/// `header = cf(5b) | (w(11b) << 10) | (h(11b) << 21)`, `cf = 4` (`LV_IMG_CF_TRUE_COLOR` RGB565).
#[repr(C)]
struct LvImgDsc {
    header: u32,
    data_size: u32,
    data: *const u8,
}

#[repr(C)]
struct CanvasHandle {
    img_obj: Obj,
    pixels: *mut u16,
    dsc: LvImgDsc,
}

/// Writes the canvas out of the CPU cache: the display engine reads PSRAM directly.
fn clean_pixels(dsc: &LvImgDsc) {
    stock!(api::MEM_DCACHE_CLEAN, fn(*const u8, u32) -> ())(dsc.data, dsc.data_size);
    stock!(api::MEM_DCACHE_SYNC, fn() -> ())();
}

extern "C" fn api_canvas_create(parent: Obj, x: i32, y: i32, w: u16, h: u16) -> Obj {
    if parent.is_null() || w == 0 || h == 0 || w > api::SCREEN_WIDTH || h > api::SCREEN_HEIGHT {
        return null_mut();
    }
    let byte_len = (w as u32) * (h as u32) * 2;
    let pixels = res_alloc(byte_len);
    if pixels.is_null() {
        return null_mut();
    }
    unsafe { write_bytes(pixels, 0, byte_len as usize) };

    let handle_raw = api_alloc(size_of::<CanvasHandle>() as u32);
    if handle_raw.is_null() {
        unsafe { res_free(pixels) };
        return null_mut();
    }
    let img = stock!(api::LV_IMG_CREATE, fn(Obj) -> Obj)(parent);
    if img.is_null() {
        api_free(handle_raw);
        unsafe { res_free(pixels) };
        return null_mut();
    }
    let ch = handle_raw as *mut CanvasHandle;
    unsafe {
        (*ch).img_obj = img;
        (*ch).pixels = pixels as *mut u16;
        (*ch).dsc = LvImgDsc {
            header: 4u32 | ((w as u32) << 10) | ((h as u32) << 21),
            data_size: byte_len,
            data: pixels as *const u8,
        };
        clean_pixels(&(*ch).dsc); // or the first frames show what the memory held before
    }
    stock!(api::LV_OBJ_SET_POS, fn(Obj, i32, i32) -> ())(img, x, y);
    stock!(api::LV_IMG_SET_SRC, fn(Obj, *const c_void) -> ())(
        img,
        unsafe { &(*ch).dsc as *const LvImgDsc as *const c_void },
    );
    ch as Obj
}

extern "C" fn api_canvas_pixels(canvas: Obj) -> *mut u16 {
    if canvas.is_null() {
        return null_mut();
    }
    unsafe { (*(canvas as *const CanvasHandle)).pixels }
}

extern "C" fn api_canvas_flush(canvas: Obj) {
    if canvas.is_null() {
        return;
    }
    let ch = unsafe { &*(canvas as *const CanvasHandle) };
    let img = ch.img_obj;
    if !img.is_null() {
        clean_pixels(&ch.dsc);
        stock!(api::LV_OBJ_INVALIDATE, fn(Obj) -> ())(img);
    }
}

extern "C" fn api_canvas_flush_area(canvas: Obj, x: i32, y: i32, w: i32, h: i32) {
    if canvas.is_null() {
        return;
    }
    let ch = unsafe { &*(canvas as *const CanvasHandle) };
    if ch.img_obj.is_null() {
        return;
    }
    let (cw, chh) = ((ch.dsc.header >> 10 & 0x7FF) as i32, (ch.dsc.header >> 21) as i32);
    let (x0, y0) = (x.max(0), y.max(0));
    let (x1, y1) = (x.saturating_add(w).min(cw), y.saturating_add(h).min(chh));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    // whole cache lines around the rows that changed
    let row = 2 * cw as u32;
    let from = (ch.pixels as u32 + row * y0 as u32) & !31;
    let end = (ch.pixels as u32 + row * y1 as u32 + 31) & !31;
    stock!(api::MEM_DCACHE_CLEAN, fn(*const u8, u32) -> ())(from as *const u8, end - from);
    stock!(api::MEM_DCACHE_SYNC, fn() -> ())();
    let at = unsafe { *((ch.img_obj as *const u8).add(api::LV_OBJ_COORDS) as *const [i32; 2]) };
    let area = [at[0] + x0, at[1] + y0, at[0] + x1 - 1, at[1] + y1 - 1];
    stock!(api::LV_OBJ_INVALIDATE_AREA, fn(Obj, *const [i32; 4]) -> ())(ch.img_obj, &area);
}

extern "C" fn api_panel_set_color(panel: Obj, rgb565: u16) {
    if !panel.is_null() {
        local_style(panel, LV_STYLE_BG_COLOR, rgb565 as u32);
    }
}

extern "C" fn api_canvas_destroy(canvas: Obj) {
    if canvas.is_null() {
        return;
    }
    let ch = canvas as *mut CanvasHandle;
    let img = unsafe { (*ch).img_obj };
    if !img.is_null() {
        stock!(api::LV_OBJ_DEL, fn(Obj) -> ())(img);
        unsafe { (*ch).img_obj = null_mut() };
    }
    let px = unsafe { (*ch).pixels as *mut u8 };
    if !px.is_null() {
        unsafe {
            res_free(px);
            (*ch).pixels = null_mut();
        }
    }
    api_free(canvas as *mut u8);
}

extern "C" fn api_touch_attach(obj: Obj, cb: TouchCb, user: Obj) -> i32 {
    let ld = unsafe { ACTIVE_LOADER };
    if obj.is_null() || ld.is_null() {
        return -22;
    }
    let hooks = unsafe { &mut (*ld).touch };
    let Some(hook) = hooks.iter_mut().find(|h| h.cb.is_none()) else {
        return -12;
    };
    *hook = TouchHook { cb: Some(cb), user, last_x: 0, last_y: 0, seen: 0 };
    let ud = hook as *mut TouchHook as Obj;
    // The object keeps the press when the finger leaves it, and drags neither scroll it nor become gestures.
    let clear = stock!(api::LV_OBJ_CLEAR_FLAG, fn(Obj, u32) -> ());
    clear(obj, LV_OBJ_FLAG_SCROLLABLE | LV_OBJ_FLAG_GESTURE_BUBBLE);
    let add = stock!(api::LV_OBJ_ADD_FLAG, fn(Obj, u32) -> ());
    add(obj, LV_OBJ_FLAG_CLICKABLE | LV_OBJ_FLAG_PRESS_LOCK);
    let on = stock!(api::LV_OBJ_ADD_EVENT_CB, fn(Obj, extern "C" fn(Obj), u32, Obj) -> ());
    for code in [LV_EVENT_PRESSED, LV_EVENT_PRESSING, LV_EVENT_PRESS_LOST, LV_EVENT_RELEASED] {
        on(obj, on_touch_event, code, ud);
    }
    0
}

fn on_screen(x: i32, y: i32) -> (i16, i16) {
    (x.clamp(0, api::SCREEN_WIDTH as i32 - 1) as i16, y.clamp(0, api::SCREEN_HEIGHT as i32 - 1) as i16)
}

/// The driver's newest sample: its place in the ring of five.
fn newest_sample() -> u8 {
    unsafe { core::ptr::read_volatile(api::TP_NEWEST as *const u8) }.min(4)
}

/// A sample as the panel reported it, if a finger was down.
fn raw_touch(index: u8) -> Option<(i16, i16)> {
    unsafe {
        let sample = (api::TP_SAMPLES as *const u32).add(3 * index as usize);
        let xy = core::ptr::read_volatile(sample); // x and y in one read: the interrupt can't split them
        let pressed = core::ptr::read_volatile(sample.add(1)) & 0xFFFF;
        (pressed != 0).then(|| on_screen((xy & 0xFFFF) as i32, (xy >> 16) as i32))
    }
}

fn lv_touch() -> (i16, i16) {
    let mut pt = [0i32; 2];
    let indev = stock!(api::LV_INDEV_GET_ACT, fn() -> Obj)();
    stock!(api::LV_INDEV_GET_POINT, fn(Obj, *mut [i32; 2]) -> ())(indev, &mut pt);
    on_screen(pt[0], pt[1])
}

extern "C" fn on_touch_event(event: Obj) {
    let hook = api_event_user_data(event) as *mut TouchHook;
    if hook.is_null() {
        return;
    }
    let h = unsafe { &mut *hook };
    let Some(cb) = h.cb else { return };
    let code = stock!(api::LV_EVENT_GET_CODE, fn(Obj) -> u32)(event) & 0xFF;
    let state = match code {
        LV_EVENT_PRESSED => api::TOUCH_DOWN,
        LV_EVENT_PRESSING => api::TOUCH_MOVE,
        LV_EVENT_RELEASED | LV_EVENT_PRESS_LOST => api::TOUCH_UP,
        _ => return,
    };
    let newest = newest_sample();
    match state {
        api::TOUCH_DOWN => {
            // no raw sample left: a tap that ended before LVGL got to it
            let (x, y) = raw_touch(newest).unwrap_or_else(lv_touch);
            (h.last_x, h.last_y) = (x, y);
            h.emit(cb, state, x, y);
        }
        api::TOUCH_MOVE => {
            // LVGL asks once per refresh, the panel reports more often: pass on what came in between. Read them
            // before the app draws, and at most three: the interrupt soon overwrites the oldest.
            let missed = ((newest + 5 - h.seen) % 5).clamp(1, 3);
            let samples = [2, 1, 0].map(|back| if back < missed { raw_touch((newest + 5 - back) % 5) } else { None });
            for (x, y) in samples.into_iter().flatten() {
                h.emit(cb, state, x, y);
            }
        }
        _ => h.emit(cb, state, h.last_x, h.last_y), // the finger is gone: where it was last seen
    }
    h.seen = newest;
}

impl TouchHook {
    fn emit(&mut self, cb: TouchCb, state: u8, x: i16, y: i16) {
        let sample = TouchSample { x, y, dx: x - self.last_x, dy: y - self.last_y, state, _pad: [0; 3] };
        (self.last_x, self.last_y) = (x, y);
        cb(&sample, self.user);
    }
}

extern "C" fn api_msg_poll(buf: *mut u8, cap: u32) -> i32 {
    if buf.is_null() || cap == 0 {
        return -22;
    }
    if let Some(hk) = sram_hooks() {
        let avail = unsafe { core::ptr::read_volatile(&hk.inbox_len) } as usize;
        if avail == 0 {
            return 0;
        }
        let n = avail.min(cap as usize).min(api::MSG_IN_MAX as usize);
        unsafe {
            core::ptr::copy_nonoverlapping(hk.inbox.as_ptr(), buf, n);
            core::ptr::write_volatile(&mut hk.inbox_len, 0);
        }
        return n as i32;
    }
    let mut file: FsFile = [0; 0x2C];
    if fs_open(&mut file, MSG_IN_PATH, api::FS_O_READ) < 0 {
        return 0;
    }
    let n = stock!(api::FS_READ, fn(*mut FsFile, *mut u8, usize) -> i32)(
        &mut file,
        buf,
        cap.min(api::MSG_IN_MAX) as usize,
    );
    fs_close(&mut file);
    // 0 bytes: the stub (BLE thread) has created the file but not written it yet. Leave it for the next poll.
    if n > 0 {
        fs_unlink(MSG_IN_PATH);
    }
    n
}

extern "C" fn api_msg_send(data: *const u8, len: u32) -> i32 {
    if data.is_null() || len == 0 || len > api::MSG_OUT_MAX {
        return -22;
    }
    if let Some(hk) = sram_hooks() {
        let n = len as usize;
        unsafe {
            core::ptr::copy_nonoverlapping(data, hk.outbox.as_mut_ptr(), n);
            core::ptr::write_volatile(&mut hk.outbox_len, n as u16);
        }
        return 0;
    }
    fs_unlink(MSG_OUT_PATH);
    let mut file: FsFile = [0; 0x2C];
    if fs_open(&mut file, MSG_OUT_PATH, api::FS_O_WRITE | api::FS_O_CREATE) < 0 {
        return -5;
    }
    let n = fs_write(&mut file, unsafe { core::slice::from_raw_parts(data, len as usize) });
    let rc = fs_sync(&mut file);
    fs_close(&mut file);
    if n == len as i32 && rc >= 0 { 0 } else { -5 }
}

extern "C" fn api_msg_stream(data: *const u8, len: u32) -> i32 {
    const HEAD: usize = 15; // 11-byte frame header + "WP1M"
    if data.is_null() || len == 0 || len > api::MSG_OUT_MAX {
        return -22;
    }
    let session = unsafe { core::ptr::read_volatile(api::WEWEAR_SESSION as *const u32) };
    if session == 0 {
        return -107;
    }
    let (flags, stream) = unsafe {
        (
            core::ptr::read_volatile((session + 4) as *const u8),
            core::ptr::read_volatile((session + 0x18) as *const u32),
        )
    };
    if flags & 1 == 0 || stream == 0 {
        return -107;
    }
    let n = len as usize;
    let mut pkt = [0u8; HEAD + api::MSG_OUT_MAX as usize];
    // F5 | len | c1 = FFFF | seq = 0 (unsolicited) | 1 | c2 = 90A5, all big-endian; then the poll reply's magic.
    pkt[..HEAD].copy_from_slice(&[
        0xF5, 0, (n + 4) as u8, 0xFF, 0xFF, 0, 0, 0, 1, 0x90, 0xA5, b'W', b'P', b'1', b'M',
    ]);
    pkt[HEAD..HEAD + n].copy_from_slice(unsafe { core::slice::from_raw_parts(data, n) });
    let rc = stock!(api::BLE_SEND_DATA, fn(*const u8, u32) -> i32)(pkt.as_ptr(), (HEAD + n) as u32);
    if rc == 0 { 0 } else { -5 }
}

/// `/NOR:/WP1Dnn.DAT` of the app that is running.
fn store_path() -> Option<[u8; 18]> {
    let ld = unsafe { ACTIVE_LOADER };
    if ld.is_null() {
        return None;
    }
    let slot = unsafe { (*ld).running_slot };
    if slot as usize >= WP1_APP_SLOTS {
        return None;
    }
    let mut p = *b"/NOR:/WP1D00.DAT\0\0";
    p[10] = b'0' + slot / 10;
    p[11] = b'0' + slot % 10;
    Some(p)
}

extern "C" fn api_store_load(buf: *mut u8, cap: u32) -> i32 {
    let Some(path) = store_path() else { return -22 };
    if buf.is_null() || cap == 0 {
        return -22;
    }
    let mut file: FsFile = [0; 0x2C];
    if fs_open(&mut file, &path, api::FS_O_READ) < 0 {
        return 0;
    }
    let read = stock!(api::FS_READ, fn(*mut FsFile, *mut u8, usize) -> i32);
    let mut n = 0;
    while n < cap {
        let got = read(&mut file, unsafe { buf.add(n as usize) }, (cap - n) as usize);
        if got <= 0 {
            break;
        }
        n += got as u32;
    }
    fs_close(&mut file);
    n as i32
}

fn holds_exactly(path: &[u8], len: usize) -> bool {
    let mut old = [0u8; IN_PLACE_MAX + 1];
    let mut file: FsFile = [0; 0x2C];
    if len > IN_PLACE_MAX || fs_open(&mut file, path, api::FS_O_READ) < 0 {
        return false;
    }
    let same = fs_read_exact(&mut file, &mut old[..len]) && !fs_read_exact(&mut file, &mut old[len..len + 1]);
    fs_close(&mut file);
    same
}

extern "C" fn api_store_save(data: *const u8, len: u32) -> i32 {
    let Some(path) = store_path() else { return -22 };
    if (data.is_null() && len != 0) || len > api::STORE_MAX {
        return -22;
    }
    if len == 0 || !holds_exactly(&path, len as usize) {
        fs_unlink(&path);
    }
    if len == 0 {
        return 0;
    }
    let mut file: FsFile = [0; 0x2C];
    if fs_open(&mut file, &path, api::FS_O_WRITE | api::FS_O_CREATE) < 0 {
        return -5;
    }
    let n = fs_write(&mut file, unsafe { core::slice::from_raw_parts(data, len as usize) });
    let rc = fs_sync(&mut file);
    fs_close(&mut file);
    if n == len as i32 && rc >= 0 { 0 } else { -5 }
}

#[used]
#[unsafe(link_section = ".api")]
pub static API_TABLE: Wp1Api = Wp1Api {
    magic: api::WP1_LOADER_MAGIC,
    abi_major: api::WP1_ABI_MAJOR,
    abi_minor: api::WP1_ABI_MINOR,
    width: api::SCREEN_WIDTH,
    height: api::SCREEN_HEIGHT,
    read_accel: api_read_accel,
    set_hr_enabled: api_set_hr_enabled,
    read_hr: api_read_hr,
    motor_buzz: api_motor_buzz,
    read_battery: api_read_battery,
    alloc: api_alloc,
    free: api_free,
    panel_create: api_panel_create,
    label_create: api_label_create,
    label_set_text: api_label_set_text,
    button_create: api_button_create,
    event_user_data: api_event_user_data,
    timer_create: api_timer_create,
    timer_del: api_timer_del,
    timer_user_data: api_timer_user_data,
    canvas_create: api_canvas_create,
    canvas_pixels: api_canvas_pixels,
    canvas_flush: api_canvas_flush,
    canvas_destroy: api_canvas_destroy,
    touch_attach: api_touch_attach,
    msg_poll: api_msg_poll,
    msg_send: api_msg_send,
    msg_stream: api_msg_stream,
    store_load: api_store_load,
    store_save: api_store_save,
    canvas_flush_area: api_canvas_flush_area,
    panel_set_color: api_panel_set_color,
    firmware: api::FIRMWARE,
};

// --- Relocatable entry point (offset 0) ---

#[unsafe(no_mangle)]
#[unsafe(link_section = ".entry")]
pub extern "C" fn loader_main(
    view_id: u16,
    msg_id: u8,
    msg_data: *mut u8,
    ctx_slot: *mut *mut c_void,
) -> i32 {
    let _ = &API_TABLE;
    match msg_id {
        api::MSG_VIEW_LAYOUT => unsafe { layout_loader(view_id, msg_data as *mut *mut c_void, ctx_slot) },
        api::MSG_VIEW_DELETE => {
            unsafe { delete_loader(ctx_slot) };
            0
        }
        api::MSG_VIEW_KEY => unsafe { handle_key(msg_data, ctx_slot) },
        api::MSG_RELEASE => {
            drop_kept_icons();
            0
        }
        _ => 0,
    }
}

unsafe fn layout_loader(
    view_id: u16,
    view_data: *mut *mut c_void,
    ctx_slot: *mut *mut c_void,
) -> i32 {
    if view_data.is_null() || ctx_slot.is_null() {
        return -22;
    }
    unsafe { delete_loader(ctx_slot) };

    let disp = unsafe { *view_data };
    let scr = stock!(api::LV_DISP_GET_SCR_ACT, fn(*mut c_void) -> Obj)(disp);
    if scr.is_null() {
        return -12;
    }

    let raw = stock!(api::APP_MEM_MALLOC, fn(u32, *const u8) -> *mut u8)(
        size_of::<LoaderState>() as u32,
        ALLOC_TAG.as_ptr(),
    );
    if raw.is_null() {
        return -12;
    }
    unsafe { write_bytes(raw, 0, size_of::<LoaderState>()) };
    let st = raw as *mut LoaderState;
    let s = unsafe { &mut *st };
    s.view_id = view_id;
    s.running_slot = 0xFF;
    s.scr = scr;
    keep_icons_for(0);
    unsafe {
        *ctx_slot = st as *mut c_void;
        ACTIVE_LOADER = st;
    }

    let font_rc = stock!(api::LVGL_BITMAP_FONT_OPEN, fn(*mut u32, u32) -> i32)(
        s.font.as_mut_ptr(),
        api::FONT_PATH_32,
    );
    s.font_open = (font_rc == 0) as u32;

    read_slots(s);
    if fs_exists(APP_GUARD_PATH) {
        fs_unlink(APP_GUARD_PATH);
        s.app_guard_tripped = 1;
    }
    let left = take_left_mark();
    let slot = if s.app_guard_tripped != 0 || left {
        None
    } else {
        autostart_slot(s).filter(|&sl| view_id == 0x00F0 || has_slot_store(sl))
    };
    if slot.is_none_or(|slot| !unsafe { launch_app_slot(s, slot, true) }) {
        build_launcher_ui(s);
    }
    stock!(api::UI_VIEW_PAINT, fn(u16) -> i32)(view_id);
    if !owned() {
        clear_boot_guard();
        start_core();
        if let Some(crc) = shared().and(package_crc(LOADER_PATH)) {
            mark_proven(api::PROOF_LOADER, crc);
        }
    }
    0
}

fn has_slot_store(slot: u8) -> bool {
    let mut path = *b"/NOR:/WP1D00.DAT\0";
    path[10] = b'0' + (slot / 10);
    path[11] = b'0' + (slot % 10);
    fs_exists(&path)
}

fn autostart_slot(s: &LoaderState) -> Option<u8> {
    s.slots.iter().find(|slot| slot.present && slot.name.starts_with(AUTOSTART)).map(|slot| slot.slot)
}

fn now_ms() -> u32 {
    stock!(api::LV_TICK_GET, fn() -> u32)()
}

fn leave_mark() {
    if let Some(sh) = shared() {
        (sh.left, sh.left_at) = (1, now_ms());
    }
}

fn take_left_mark() -> bool {
    shared().is_some_and(|sh| {
        let left = core::mem::take(&mut sh.left) != 0;
        left && now_ms().wrapping_sub(sh.left_at) < LEFT_MS
    })
}

fn package_crc(path: &[u8]) -> Option<u32> {
    let mut file: FsFile = [0; 0x2C];
    if fs_open(&mut file, path, api::FS_O_READ) < 0 {
        return None;
    }
    let mut raw = [0u8; HEADER_SIZE];
    let whole = fs_read_exact(&mut file, &mut raw);
    fs_close(&mut file);
    whole.then(|| rd_u32(&raw, 0x30))
}

fn proof() -> &'static mut [u32; api::PROOFS] {
    let kept = kept();
    if !kept.proof_read {
        kept.proof_read = true;
        kept.proof = [0; api::PROOFS];
        let mut file: FsFile = [0; 0x2C];
        if fs_open(&mut file, api::PROOF_PATH, api::FS_O_READ) >= 0 {
            let raw = unsafe {
                core::slice::from_raw_parts_mut(kept.proof.as_mut_ptr() as *mut u8, size_of::<[u32; api::PROOFS]>())
            };
            if !fs_read_exact(&mut file, raw) {
                raw.fill(0);
            }
            fs_close(&mut file);
        }
    }
    &mut kept.proof
}

fn mark_proven(what: usize, crc: u32) {
    let proof = proof();
    if proof[what] == crc {
        return;
    }
    proof[what] = crc;
    let mut file: FsFile = [0; 0x2C];
    if fs_open(&mut file, api::PROOF_PATH, api::FS_O_WRITE | api::FS_O_CREATE) >= 0 {
        let raw = unsafe {
            core::slice::from_raw_parts(proof.as_ptr() as *const u8, size_of::<[u32; api::PROOFS]>())
        };
        fs_write(&mut file, raw);
        fs_sync(&mut file);
        fs_close(&mut file);
    }
}

#[cfg(test)]
fn start_core() {}

#[cfg(not(test))]
fn start_core() {
    let Some(hk) = sram_hooks() else { return };
    if hk.safe_mode != 0 || shared().is_some_and(|sh| sh.core_stale == 0) {
        return;
    }
    let Ok(core) = load_package(CORE_PATH, pkg::KIND_LOADER) else { return };
    (hk.on_ble, hk.on_msg) = (0, 0);
    hk.core_block = core.block;
    let start: extern "C" fn(*mut Wp1HooksSram) -> i32 =
        unsafe { transmute(((core.block as u32 + core.entry) | 1) as usize) };
    if start(hk) != 0 {
        hk.core_block = null_mut();
        hk.on_view = 0;
        unsafe { res_free(core.block) };
    } else if let Some(sh) = shared() {
        sh.quiet = 1;
    }
}

fn clear_boot_guard() {
    let mut file: FsFile = [0; 0x2C];
    if stock!(api::FS_OPEN, fn(*mut FsFile, *const u8, u8) -> i32)(
        &mut file,
        b"/NOR:/WP1BOOT.FLG\0".as_ptr(),
        api::FS_O_READ,
    ) >= 0
    {
        let _ = stock!(api::FS_CLOSE, fn(*mut FsFile) -> i32)(&mut file);
        let _ = stock!(api::FS_UNLINK, fn(*const u8) -> i32)(b"/NOR:/WP1BOOT.FLG\0".as_ptr());
    }
}

unsafe fn delete_loader(ctx_slot: *mut *mut c_void) {
    if ctx_slot.is_null() {
        return;
    }
    let st = unsafe { *ctx_slot } as *mut LoaderState;
    if st.is_null() {
        return;
    }
    unsafe { *ctx_slot = null_mut() };
    let s = unsafe { &mut *st };

    let left = s.running_slot != 0xFF && autostart_slot(s) == Some(s.running_slot);
    unsafe { stop_running_app(s) };
    if left {
        leave_mark();
    }
    free_launcher_ui(s);
    keep_icons_for(ICONS_KEPT_MS);

    if s.font_open != 0 {
        stock!(api::LVGL_BITMAP_FONT_CLOSE, fn(*mut u32) -> ())(s.font.as_mut_ptr());
        s.font_open = 0;
    }
    if unsafe { ACTIVE_LOADER } == st {
        unsafe { ACTIVE_LOADER = null_mut() };
    }
    stock!(api::APP_MEM_FREE, fn(*mut u8) -> ())(st as *mut u8);
}

unsafe fn handle_key(msg_data: *mut u8, ctx_slot: *mut *mut c_void) -> i32 {
    if ctx_slot.is_null() {
        return 0;
    }
    let st = unsafe { *ctx_slot } as *mut LoaderState;
    if st.is_null() {
        return 0;
    }
    let s = unsafe { &mut *st };
    let key = msg_data as usize as u32;

    if s.running_slot != 0xFF && !s.app_block.is_null() {
        let entry = app_main(s.app_block, s.app_entry);
        let consumed = entry(&API_TABLE, s.app_root, api::MSG_VIEW_KEY, msg_data, &mut s.app_ctx);
        if consumed != 0 {
            return 0;
        }
        if key == api::KEY_POWER_SHORT_UP {
            unsafe { stop_running_app(s) };
            read_slots(s);
            build_launcher_ui(s);
            stock!(api::UI_VIEW_PAINT, fn(u16) -> i32)(s.view_id);
        }
        return 0;
    }

    if key == api::KEY_POWER_SHORT_UP {
        stock!(api::VIEW_STACK_POP, fn() -> i32)();
    }
    0
}

fn slot_path(slot: u8) -> [u8; 18] {
    let mut p = *b"/NOR:/WP1A00.BIN\0\0";
    p[10] = b'0' + (slot / 10);
    p[11] = b'0' + (slot % 10);
    p
}

fn read_slots(s: &mut LoaderState) {
    if !owned() {
        return scan_app_slots(s);
    }
    let (kept, now) = (kept(), generation());
    if kept.slots_at == Some(now) {
        s.slots = kept.slots;
        return;
    }
    scan_app_slots(s);
    kept.slots = s.slots;
    kept.slots_at = Some(now);
}

#[inline(never)]
fn scan_app_slots(s: &mut LoaderState) {
    let mut file: FsFile = [0; 0x2C];
    let mut raw = [0u8; HEADER_SIZE];
    for idx in 0..WP1_APP_SLOTS {
        s.slots[idx].present = false;
        s.slots[idx].slot = idx as u8;
        let path = slot_path(idx as u8);
        if fs_open(&mut file, &path, api::FS_O_READ) < 0 {
            continue;
        }
        let ok = fs_read_exact(&mut file, &mut raw);
        fs_close(&mut file);
        if !ok {
            continue;
        }
        let magic = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
        let abi = u16::from_le_bytes([raw[4], raw[5]]);
        let kind = raw[6];
        let image_size = u32::from_le_bytes([raw[0x24], raw[0x25], raw[0x26], raw[0x27]]);
        let hdr_crc = u32::from_le_bytes([raw[0x34], raw[0x35], raw[0x36], raw[0x37]]);
        if magic == 0x4132_5057
            && kind == KIND_APP
            && abi == 1
            && image_size > 0
            && image_size <= api::WP1_APP_MAX_BYTES
            && fast_crc32(0, &raw[..0x34]) == hdr_crc
        {
            s.slots[idx].present = true;
            s.slots[idx].name.copy_from_slice(&raw[8..32]);
            s.slots[idx].crc = rd_u32(&raw, 0x30);
        }
    }
}

fn free_launcher_ui(s: &mut LoaderState) {
    for timer in [&mut s.icon_timer, &mut s.launch_timer] {
        api_timer_del(core::mem::replace(timer, null_mut()));
    }
    if !s.launcher_root.is_null() {
        stock!(api::LV_OBJ_DEL, fn(Obj) -> ())(s.launcher_root);
        s.launcher_root = null_mut();
    }
    if s.icon_buf != kept().icons {
        unsafe { res_free(s.icon_buf) };
    }
    s.icon_buf = null_mut();
    s.icon_done = 0;
    s.icon_total = 0;
}

fn drop_kept_icons() {
    keep_icons_for(0);
    unsafe { res_free(core::mem::replace(&mut kept().icons, null_mut())) };
}

fn keep_icons_for(ms: u32) {
    let kept = kept();
    api_timer_del(core::mem::replace(&mut kept.icons_timer, null_mut()));
    if ms != 0 && !kept.icons.is_null() {
        kept.icons_timer = api_timer_create(on_icons_unused, ms, null_mut());
    }
}

extern "C" fn on_icons_unused(_timer: Obj) {
    drop_kept_icons();
}

fn is_pinned_top(name: &[u8; 24]) -> bool {
    let mut len = 0;
    while len < name.len() && name[len] != 0 {
        len += 1;
    }
    for needle in [b"vault".as_slice(), b"stealth".as_slice()] {
        if len >= needle.len() {
            for i in 0..=(len - needle.len()) {
                let mut ok = true;
                for j in 0..needle.len() {
                    let mut c = name[i + j];
                    if c >= b'A' && c <= b'Z' {
                        c += 32;
                    }
                    if c != needle[j] {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    return true;
                }
            }
        }
    }
    false
}

fn build_launcher_ui(s: &mut LoaderState) {
    free_launcher_ui(s);
    let root = api_panel_create(
        s.scr,
        0,
        0,
        api::SCREEN_WIDTH as i32,
        api::SCREEN_HEIGHT as i32,
        BG_BLACK,
        0,
    );
    s.launcher_root = root;
    if root.is_null() {
        return;
    }

    let clear_flags = stock!(api::LV_OBJ_CLEAR_FLAG, fn(Obj, u32) -> ());

    // Match stock applist_view: no clutter header in normal mode (only show banner on Crash Guard).
    let row_top: i32 = if s.app_guard_tripped != 0 {
        let lbl = api_label_create(root, 78, 26, 254, 44, b"Safe Mode\0".as_ptr(), TEXT_WHITE, api::TEXT_ALIGN_CENTER);
        if !lbl.is_null() {
            clear_flags(lbl, LV_OBJ_FLAG_CLICKABLE | LV_OBJ_FLAG_SCROLLABLE);
        }
        84
    } else {
        64
    };

    // Build display order: pin Stealth Vault at the very top, then remaining custom apps 0..15,
    // followed by the essential stock watch shortcuts (Settings, Exercise, Heart Rate, Timer, Alarm, Flashlight, Find Phone).
    let mut order = [0usize; WP1_APP_SLOTS];
    let mut custom_count = 0usize;
    for pass in 0..2 {
        for idx in 0..WP1_APP_SLOTS {
            if !s.slots[idx].present {
                continue;
            }
            let pinned = is_pinned_top(&s.slots[idx].name);
            if (pass == 0 && pinned) || (pass == 1 && !pinned) {
                order[custom_count] = idx;
                custom_count += 1;
            }
        }
    }
    let total = custom_count + STOCK_SHORTCUTS.len();
    s.icon_total = total as u8;
    s.icon_done = 0;
    let icons_for = (generation(), total as u8, custom_count as u8);
    if !kept().icons.is_null() && kept().icons_for == icons_for {
        s.icon_buf = kept().icons;
        s.icon_done = total as u8;
    } else {
        drop_kept_icons();
        s.icon_buf = res_alloc(((total + 1) * ICON_BYTES) as u32);
        if !s.icon_buf.is_null() {
            icons::fill_circle_backdrop(icon_pixels(s, total));
        }
    }

    // One continuous stock-exact vertical scrollable list:
    // 104x104 neutral circular pictogram icons centered at x=70, 120px row stride, labels at x=160.
    let mut count = 0usize;
    let st_ptr = s as *mut LoaderState;

    for pos in 0..total {
        let (slot_u8, stock_view, name_slice, name_ptr): (u8, u16, &[u8], *const u8) =
            if pos < custom_count {
                let idx = order[pos];
                (idx as u8, 0, &s.slots[idx].name, s.slots[idx].name.as_ptr())
            } else {
                let (label, vid) = STOCK_SHORTCUTS[pos - custom_count];
                (0xFF, vid, label, label.as_ptr())
            };
        let shown = count;
        count += 1;
        s.row_clicks[shown] = RowClick {
            loader: st_ptr,
            slot: slot_u8,
            _pad: 0,
            stock_view,
        };
        let rc_ptr = &mut s.row_clicks[shown] as *mut RowClick as Obj;
        let y = row_top + (shown as i32) * 120;

        let row = api_panel_create(root, 0, y, api::SCREEN_WIDTH as i32, 112, BG_BLACK, 0);
        if row.is_null() {
            continue;
        }
        clear_flags(row, LV_OBJ_FLAG_SCROLLABLE);
        local_style(row, LV_STYLE_BG_OPA, 0);
        stock!(api::LV_OBJ_ADD_FLAG, fn(Obj, u32) -> ())(row, LV_OBJ_FLAG_CLICKABLE);
        stock!(api::LV_OBJ_ADD_EVENT_CB, fn(Obj, extern "C" fn(Obj), u32, Obj) -> ())(
            row,
            on_app_row_click,
            LV_EVENT_CLICKED,
            rc_ptr,
        );

        if !s.icon_buf.is_null() {
            let img = stock!(api::LV_IMG_CREATE, fn(Obj) -> Obj)(row);
            s.icon_objs[shown] = img;
            if !img.is_null() {
                clear_flags(img, LV_OBJ_FLAG_CLICKABLE | LV_OBJ_FLAG_SCROLLABLE);
                stock!(api::LV_OBJ_SET_POS, fn(Obj, i32, i32) -> ())(img, 18, 4);
            }
        } else {
            let mut ch = name_slice[0];
            if ch >= b'a' && ch <= b'z' { ch -= 32; }
            if ch < 0x21 || ch > 0x7E { ch = b'A'; }
            s.initials[shown] = [ch, 0];
            let badge = api_panel_create(row, 18, 4, ICON_SZ as i32, ICON_SZ as i32, ICON_BG, (ICON_SZ / 2) as u16);
            if !badge.is_null() {
                clear_flags(badge, LV_OBJ_FLAG_CLICKABLE | LV_OBJ_FLAG_SCROLLABLE);
                let init_lbl = api_label_create(badge, 0, 0, ICON_SZ as i32, 38, s.initials[shown].as_ptr(), TEXT_WHITE, api::TEXT_ALIGN_CENTER);
                if !init_lbl.is_null() {
                    clear_flags(init_lbl, LV_OBJ_FLAG_CLICKABLE | LV_OBJ_FLAG_SCROLLABLE);
                    stock!(api::LV_OBJ_ALIGN, fn(Obj, u8, i32, i32) -> ())(init_lbl, LV_ALIGN_CENTER, 0, 0);
                }
            }
        }

        let name_lbl = api_label_create(
            row,
            160,
            38,
            236,
            38,
            name_ptr,
            TEXT_WHITE,
            api::TEXT_ALIGN_LEFT,
        );
        if !name_lbl.is_null() {
            clear_flags(name_lbl, LV_OBJ_FLAG_CLICKABLE | LV_OBJ_FLAG_SCROLLABLE);
        }
    }

    if !s.icon_buf.is_null() {
        if s.icon_done as usize == total {
            (0..total).for_each(|pos| show_icon(s, pos));
        } else {
            draw_icons(s, ICONS_FIRST);
            s.icon_timer = api_timer_create(on_icon_batch, ICON_BATCH_MS, st_ptr as Obj);
        }
    }

    if count == 0 {
        api_label_create(
            root,
            24,
            210,
            362,
            84,
            b"No apps\0".as_ptr(),
            TEXT_MUTED,
            api::TEXT_ALIGN_CENTER,
        );
    } else {
        // Bottom scroll clearance spacer so the last row scrolls cleanly above the rounded bottom bezel.
        let pad_y = row_top + (count as i32) * 120;
        let spacer = api_panel_create(root, 0, pad_y, 10, 96, BG_BLACK, 0);
        if !spacer.is_null() {
            clear_flags(spacer, LV_OBJ_FLAG_CLICKABLE | LV_OBJ_FLAG_SCROLLABLE);
        }
    }
}

fn icon_pixels(s: &LoaderState, pos: usize) -> &'static mut [u16] {
    unsafe { core::slice::from_raw_parts_mut(s.icon_buf.add(pos * ICON_BYTES) as *mut u16, ICON_SZ * ICON_SZ) }
}

fn show_icon(s: &mut LoaderState, pos: usize) {
    let img = s.icon_objs[pos];
    if img.is_null() {
        return;
    }
    s.icon_dscs[pos] = LvImgDsc {
        header: 4u32 | ((ICON_SZ as u32) << 10) | ((ICON_SZ as u32) << 21),
        data_size: ICON_BYTES as u32,
        data: icon_pixels(s, pos).as_ptr() as *const u8,
    };
    stock!(api::LV_IMG_SET_SRC, fn(Obj, *const c_void) -> ())(
        img,
        &s.icon_dscs[pos] as *const LvImgDsc as *const c_void,
    );
}

fn draw_icons(s: &mut LoaderState, count: usize) {
    let total = s.icon_total as usize;
    let from = s.icon_done as usize;
    let to = (from + count).min(total);
    if from == to {
        return;
    }
    for pos in from..to {
        let RowClick { slot, stock_view, .. } = s.row_clicks[pos];
        let name: &[u8] = match STOCK_SHORTCUTS.iter().find(|(_, view)| stock_view != 0 && *view == stock_view) {
            Some((label, _)) => label,
            None => &s.slots[slot as usize].name,
        };
        let px = icon_pixels(s, pos);
        copy_pixels(px, icon_pixels(s, total));
        icons::draw_app_glyph(name, px);
    }
    let first = icon_pixels(s, from).as_ptr() as *const u8;
    stock!(api::MEM_DCACHE_CLEAN, fn(*const u8, u32) -> ())(first, ((to - from) * ICON_BYTES) as u32);
    stock!(api::MEM_DCACHE_SYNC, fn() -> ())();
    (from..to).for_each(|pos| show_icon(s, pos));
    s.icon_done = to as u8;
}

fn copy_pixels(to: &mut [u16], from: &[u16]) {
    #[cfg(not(test))]
    stock!(api::STOCK_MEMCPY, fn(*mut u8, *const u8, usize) -> *mut u8)(
        to.as_mut_ptr() as *mut u8,
        from.as_ptr() as *const u8,
        2 * to.len(),
    );
    #[cfg(test)]
    to.copy_from_slice(from);
}

extern "C" fn on_icon_batch(timer: Obj) {
    let ld = api_timer_user_data(timer) as *mut LoaderState;
    if ld.is_null() {
        return;
    }
    let s = unsafe { &mut *ld };
    draw_icons(s, ICONS_PER_BATCH);
    if s.icon_done < s.icon_total {
        return;
    }
    s.icon_timer = null_mut();
    api_timer_del(timer);
    if owned() {
        let kept = kept();
        kept.icons = s.icon_buf;
        kept.icons_for = (generation(), s.icon_total, s.icon_total - STOCK_SHORTCUTS.len() as u8);
    }
}

extern "C" fn on_app_row_click(event: Obj) {
    let rc_ptr = api_event_user_data(event) as *mut RowClick;
    if rc_ptr.is_null() {
        return;
    }
    let (loader_ptr, slot, stock_view) = unsafe { ((*rc_ptr).loader, (*rc_ptr).slot, (*rc_ptr).stock_view) };
    if stock_view != 0 {
        let _ = stock!(api::VIEW_STACK_PUSH_VIEW, fn(u16, *const c_void) -> i32)(
            stock_view,
            core::ptr::null(),
        );
        return;
    }
    if loader_ptr.is_null() {
        return;
    }
    let s = unsafe { &mut *loader_ptr };
    if s.launch_timer.is_null() {
        s.launch_slot = slot;
        s.launch_timer = api_timer_create(on_launch, 1, loader_ptr as Obj);
    }
}

extern "C" fn on_launch(timer: Obj) {
    let ld = api_timer_user_data(timer) as *mut LoaderState;
    if ld.is_null() {
        return;
    }
    let s = unsafe { &mut *ld };
    s.launch_timer = null_mut();
    api_timer_del(timer);
    unsafe { launch_app_slot(s, s.launch_slot, false) };
    stock!(api::UI_VIEW_PAINT, fn(u16) -> i32)(s.view_id);
}

#[cfg(not(test))]
fn app_main(block: *mut u8, entry: u32) -> AppMain {
    unsafe { transmute(((block as u32 + entry) | 1) as usize) }
}

#[cfg(test)]
use tests::app_main;

#[inline(never)]
unsafe fn launch_app_slot(s: &mut LoaderState, slot: u8, by_itself: bool) -> bool {
    let Ok(app) = load_package(&slot_path(slot), KIND_APP) else { return false };
    s.guarded = (proof()[1 + slot as usize] != app.crc) as u8;
    if s.guarded != 0 && !arm_app_guard() && by_itself {
        fs_unlink(APP_GUARD_PATH);
        unsafe { res_free(app.block) };
        return false;
    }
    if !owned() {
        clear_boot_guard();
    }
    s.app_crc = app.crc;
    s.settled = 0;

    free_launcher_ui(s);

    let app_root = api_panel_create(
        s.scr,
        0,
        0,
        api::SCREEN_WIDTH as i32,
        api::SCREEN_HEIGHT as i32,
        BG_BLACK,
        0,
    );
    s.app_root = app_root;
    s.app_block = app.block;
    s.app_entry = app.entry;
    s.app_ctx = null_mut();
    s.running_slot = slot;
    s.app_guard_tripped = 0;

    let entry = app_main(app.block, app.entry);
    let rc = entry(&API_TABLE, app_root, api::MSG_VIEW_LAYOUT, null_mut(), &mut s.app_ctx);
    if rc != 0 {
        unsafe { stop_running_app(s) };
        build_launcher_ui(s);
    } else {
        s.guard_timer = api_timer_create(on_settled, SETTLED_MS, s as *mut LoaderState as Obj);
        if by_itself && s.guarded != 0 {
            s.guarded = 2;
        }
    }
    true
}

extern "C" fn on_settled(timer: Obj) {
    let ld = api_timer_user_data(timer) as *mut LoaderState;
    api_timer_del(timer);
    if ld.is_null() {
        return;
    }
    let s = unsafe { &mut *ld };
    s.guard_timer = null_mut();
    s.settled = 1;
    if s.guarded == 2 {
        drop_app_guard(s);
    }
}

fn drop_app_guard(s: &mut LoaderState) {
    if s.guarded == 0 {
        return;
    }
    s.guarded = 0;
    fs_unlink(APP_GUARD_PATH);
    if s.settled != 0 {
        mark_proven(1 + s.running_slot as usize, s.app_crc);
    }
}

unsafe fn stop_running_app(s: &mut LoaderState) {
    if s.running_slot != 0xFF && !s.app_block.is_null() {
        let entry = app_main(s.app_block, s.app_entry);
        let _ = entry(&API_TABLE, s.app_root, api::MSG_VIEW_DELETE, null_mut(), &mut s.app_ctx);
        unsafe { res_free(s.app_block) };
        api_timer_del(s.guard_timer);
        s.guard_timer = null_mut();
        drop_app_guard(s);
    }
    if !s.app_root.is_null() {
        stock!(api::LV_OBJ_DEL, fn(Obj) -> ())(s.app_root);
        s.app_root = null_mut();
    }
    s.app_block = null_mut();
    s.app_entry = 0;
    s.app_ctx = null_mut();
    s.running_slot = 0xFF;
    for hook in &mut s.touch {
        hook.cb = None;
    }
    if s.hr_on != 0 {
        api_set_hr_enabled(0);
    }
}

struct Loaded {
    block: *mut u8,
    entry: u32,
    crc: u32,
}

fn load_package(path: &[u8], kind: u8) -> Result<Loaded, ()> {
    let mut file: FsFile = [0; 0x2C];
    if fs_open(&mut file, path, api::FS_O_READ) < 0 {
        return Err(());
    }
    let res = load_open_package(&mut file, kind);
    fs_close(&mut file);
    res
}

fn load_open_package(file: &mut FsFile, kind: u8) -> Result<Loaded, ()> {
    let mut raw = [0u8; HEADER_SIZE];
    if !fs_read_exact(file, &mut raw) {
        return Err(());
    }
    raw[0x38] = 0;
    let hdr = pkg::parse_header(&raw).map_err(|_| ())?;
    if hdr.kind != kind
        || hdr.abi != 1
        || hdr.image_size == 0
        || hdr.image_size > api::WP1_APP_MAX_BYTES
        || hdr.entry >= hdr.image_size
        || hdr.reloc_count > hdr.image_size / 4
    {
        return Err(());
    }
    let block = res_alloc(hdr.image_size);
    if block.is_null() {
        return Err(());
    }
    let image = unsafe { core::slice::from_raw_parts_mut(block, hdr.image_size as usize) };
    if !fs_read_exact(file, image) {
        unsafe { res_free(block) };
        return Err(());
    }
    let mut crc = fast_crc32(0, image);
    let base = block as u32;
    let mut scratch = [0u8; 256];
    let mut left = 4 * hdr.reloc_count as usize;
    let mut next = 0usize;
    while left > 0 {
        let take = left.min(scratch.len());
        let chunk = &mut scratch[..take];
        if !fs_read_exact(file, chunk) {
            unsafe { res_free(block) };
            return Err(());
        }
        crc = fast_crc32(crc, chunk);
        if pkg::relocate(image, base, chunk, &mut next).is_err() {
            unsafe { res_free(block) };
            return Err(());
        }
        left -= take;
    }
    if crc != hdr.body_crc {
        unsafe { res_free(block) };
        return Err(());
    }
    // Flush relocated executable code out of ATS3085C SPI1/PSRAM D-cache before branching to RAM.
    #[cfg(not(test))]
    {
        stock!(api::MEM_DCACHE_CLEAN, fn(*const u8, u32) -> ())(block, hdr.image_size);
        stock!(api::MEM_DCACHE_SYNC, fn() -> ())();
        unsafe { asm!("dsb sy", "isb sy", options(nostack)) };
    }
    Ok(Loaded { block, entry: hdr.entry, crc: hdr.body_crc })
}

fn fast_crc32(init: u32, data: &[u8]) -> u32 {
    #[cfg(not(test))]
    {
        stock!(api::STOCK_CRC32, fn(u32, *const u8, usize) -> u32)(init, data.as_ptr(), data.len())
    }
    #[cfg(test)]
    {
        pkg::crc32(init, data)
    }
}

fn arm_app_guard() -> bool {
    let mut file: FsFile = [0; 0x2C];
    if fs_open(&mut file, APP_GUARD_PATH, api::FS_O_WRITE | api::FS_O_CREATE) < 0 {
        return false;
    }
    let written = fs_write(&mut file, b"WP1A") == 4 && fs_sync(&mut file) >= 0;
    fs_close(&mut file);
    written
}

fn rd_u32(buf: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
}

fn local_style(obj: Obj, prop: u32, val: u32) {
    stock!(api::LV_OBJ_SET_LOCAL_STYLE_PROP, fn(Obj, u32, u32, u32) -> ())(obj, prop, val, 0);
}

fn res_alloc(size: u32) -> *mut u8 {
    let alloc = stock!(api::UI_MEM_RES_ALLOC, fn(u32) -> *mut u8);
    let block = alloc(size);
    let ld = unsafe { ACTIVE_LOADER };
    if !block.is_null() || kept().icons.is_null() || (!ld.is_null() && unsafe { (*ld).icon_buf } == kept().icons) {
        return block;
    }
    drop_kept_icons();
    alloc(size)
}

unsafe fn res_free(ptr: *mut u8) {
    if !ptr.is_null() {
        stock!(api::UI_MEM_RES_FREE, fn(*mut u8) -> ())(ptr);
    }
}

fn fs_open(file: &mut FsFile, path: &[u8], flags: u8) -> i32 {
    *file = [0; 0x2C];
    stock!(api::FS_OPEN, fn(*mut FsFile, *const u8, u8) -> i32)(file, path.as_ptr(), flags)
}

fn fs_close(file: &mut FsFile) {
    let _ = stock!(api::FS_CLOSE, fn(*mut FsFile) -> i32)(file);
}

fn fs_read_exact(file: &mut FsFile, mut buf: &mut [u8]) -> bool {
    let f = stock!(api::FS_READ, fn(*mut FsFile, *mut u8, usize) -> i32);
    while !buf.is_empty() {
        let n = f(file, buf.as_mut_ptr(), buf.len());
        if n <= 0 {
            return false;
        }
        buf = &mut buf[n as usize..];
    }
    true
}

fn fs_write(file: &mut FsFile, buf: &[u8]) -> i32 {
    stock!(api::FS_WRITE, fn(*mut FsFile, *const u8, usize) -> i32)(file, buf.as_ptr(), buf.len())
}

fn fs_sync(file: &mut FsFile) -> i32 {
    stock!(api::FS_SYNC, fn(*mut FsFile) -> i32)(file)
}

fn fs_unlink(path: &[u8]) {
    let _ = stock!(api::FS_UNLINK, fn(*const u8) -> i32)(path.as_ptr());
}

fn fs_exists(path: &[u8]) -> bool {
    let mut file: FsFile = [0; 0x2C];
    if fs_open(&mut file, path, api::FS_O_READ) >= 0 {
        fs_close(&mut file);
        true
    } else {
        false
    }
}

#[cfg(not(test))]
#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
