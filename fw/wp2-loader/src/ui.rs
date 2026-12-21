use core::ffi::c_void;
use core::ptr::{addr_of_mut, null, null_mut};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use wp2_core::gfx::{self, Canvas, H, W};
use crate::plat::heap::{self, FB};
use wp2_core::layout::E_NOMEM;
use crate::plat::stock::*;

// LV_COLOR_DEPTH 16, LV_COLOR_16_SWAP 0 (docs/recon.md)
pub const FB_BYTES: u32 = (W * H * 2) as u32;
const CF_TRUE_COLOR: u32 = 4;
const FLAG_HIDDEN: u32 = 1;
const FLAG_CLICKABLE: u32 = 2;
pub const PRESSED: u32 = 1;
pub const PRESSING: u32 = 2;
pub const RELEASED: u32 = 8;
// vendor event: param points to the i32 crown step
pub const KNOB: u32 = 0x2D;

pub type Cb = extern "C" fn(*mut c_void);
type Obj = *mut c_void;

// gfx dirty box of the app's draw calls since its last present(); app thread only
pub static PENDING: AtomicU32 = AtomicU32::new(gfx::EMPTY);
// boxes present() (or launch: FULL) published since the tick took the last one
pub static PUBLISHED: AtomicU32 = AtomicU32::new(gfx::EMPTY);

// e2e counters (tests/test_demo_e2e.py): presents, flushes, flushed bytes, invalidated pixels
#[repr(C)]
pub struct FlushStats([AtomicU32; 4]);
pub static FLUSH_STATS: FlushStats = FlushStats([const { AtomicU32::new(0) }; 4]);

fn count(i: usize, n: u32) {
    FLUSH_STATS.0[i].fetch_add(n, Ordering::Relaxed);
}

pub fn count_present() {
    count(0, 1);
}

#[derive(Clone, Copy)]
#[repr(C)]
struct ImgDsc {
    header: u32,
    data_size: u32,
    data: *const u8,
}

const EMPTY_DSC: ImgDsc = ImgDsc { header: 0, data_size: 0, data: null() };

fn frame_image(data: *const u8) -> ImgDsc {
    ImgDsc { header: CF_TRUE_COLOR | (W as u32) << 10 | (H as u32) << 21, data_size: FB_BYTES, data }
}

// disp and front are read only by swap_frame (WP2)
#[cfg_attr(feature = "wp3", allow(dead_code))]
struct Ui {
    fb: *mut u8,
    disp: Obj,
    scr: Obj,
    input: Option<Cb>,
    img: Obj,
    timer: *mut c_void,
    dsc: [ImgDsc; 2],
    front: usize,
}

static mut UI: Ui = Ui {
    fb: null_mut(),
    disp: null_mut(),
    scr: null_mut(),
    input: None,
    img: null_mut(),
    timer: null_mut(),
    dsc: [EMPTY_DSC; 2],
    front: 0,
};

fn ui() -> &'static mut Ui {
    unsafe { &mut *addr_of_mut!(UI) }
}

// the figOS shell's view (StubRam.launch = LAUNCH_SHELL at PRELOAD): no image and no frame of ours; the shell draws
// into the view's own surface (display.rs) and touch and crown come from the screen
pub static SHELL: AtomicBool = AtomicBool::new(false);
// the view's surface (view data +4), WP2
pub static SURFACE: AtomicU32 = AtomicU32::new(0);
pub static VIEW_CTX: AtomicU32 = AtomicU32::new(0);

pub fn shell() -> bool {
    SHELL.load(Ordering::Relaxed)
}

pub fn preload(view_id: u32) -> i32 {
    let shell = crate::plat::stub_ram().launch == wp2_core::layout::LAUNCH_SHELL;
    SHELL.store(shell, Ordering::Relaxed);
    if shell {
        return stock!(VIEW_LAYOUT, fn(u32) -> i32)(view_id);
    }
    let fb = heap::alloc(FB, FB_BYTES, 0x40);
    if fb.is_null() {
        return E_NOMEM;
    }
    let rc = stock!(VIEW_LAYOUT, fn(u32) -> i32)(view_id);
    if rc < 0 {
        unsafe { heap::free(FB, fb) };
        return rc;
    }
    ui().fb = fb;
    rc
}

// returns the screen; the image starts hidden under the menu
pub fn layout(data: *mut c_void, input: Cb, tick: Cb) -> Obj {
    let u = ui();
    u.disp = unsafe { *(data as *const Obj) };
    let scr = stock!(LV_DISP_GET_SCR_ACT, fn(Obj) -> Obj)(u.disp);
    SURFACE.store(unsafe { *(data as *const u32).add(1) }, Ordering::Relaxed);
    VIEW_CTX.store(data as u32 - 0x1C, Ordering::Relaxed);
    if shell() {
        // an image without a source draws nothing; full size it takes touch and crown as the app's image does
        let hit = stock!(LV_IMG_CREATE, fn(Obj) -> Obj)(scr);
        stock!(LV_OBJ_SET_SIZE, fn(Obj, i32, i32))(hit, W as i32, H as i32);
        stock!(LV_OBJ_ADD_FLAG, fn(Obj, u32))(hit, FLAG_CLICKABLE);
        for filter in [PRESSED, PRESSING, RELEASED, KNOB] {
            stock!(LV_OBJ_ADD_EVENT_CB, fn(Obj, Cb, u32, *mut c_void) -> *mut c_void)(hit, input, filter, null_mut());
        }
        stock!(LV_DISP_ADD_KNOB_OBJ, fn(Obj))(hit);
        u.timer = stock!(LV_TIMER_CREATE, fn(Cb, u32, *mut c_void) -> *mut c_void)(tick, 10, null_mut());
        (u.scr, u.input) = (scr, Some(input));
        return scr;
    }
    u.front = 0;
    u.dsc[0] = frame_image(u.fb);
    u.img = stock!(LV_IMG_CREATE, fn(Obj) -> Obj)(scr);
    stock!(LV_IMG_SET_SRC, fn(Obj, *const ImgDsc))(u.img, &u.dsc[0]);
    stock!(LV_OBJ_ADD_FLAG, fn(Obj, u32))(u.img, FLAG_CLICKABLE | FLAG_HIDDEN);
    // a KNOB filter also registers the image as the display's knob object (crown events), docs/recon.md
    for filter in [PRESSED, PRESSING, RELEASED, KNOB] {
        stock!(LV_OBJ_ADD_EVENT_CB, fn(Obj, Cb, u32, *mut c_void) -> *mut c_void)(u.img, input, filter, null_mut());
    }
    // 10 ms: at 20 ms, 4-10 % of agent-glow's presents (33 ms frames) were merged into the next flush
    u.timer = stock!(LV_TIMER_CREATE, fn(Cb, u32, *mut c_void) -> *mut c_void)(tick, 10, null_mut());
    (u.scr, u.input) = (scr, Some(input));
    crate::status::attach(u.img);
    scr
}

pub fn image() -> Obj {
    ui().img
}

pub fn screen() -> Obj {
    ui().scr
}

// touch and crown of the image, also on the LVGL root; set by layout() before any app runs
pub fn input() -> Cb {
    ui().input.unwrap()
}

// shown: touch and crown go to the image (the app), or to the LVGL root once the app made one (the image stays hidden)
pub fn show(on: bool) {
    let (img, root) = (ui().img, crate::lv::root());
    if img.is_null() {
        return;
    }
    let obj = if root.is_null() {
        img
    } else {
        stock!(LV_OBJ_ADD_FLAG, fn(Obj, u32))(img, FLAG_HIDDEN);
        root
    };
    if on {
        stock!(LV_OBJ_CLEAR_FLAG, fn(Obj, u32))(obj, FLAG_HIDDEN);
        stock!(LV_DISP_ADD_KNOB_OBJ, fn(Obj))(obj);
    } else {
        stock!(LV_OBJ_ADD_FLAG, fn(Obj, u32))(obj, FLAG_HIDDEN);
    }
}

// The loader block is freed right after this returns: LVGL must keep no pointer into it.
pub fn delete() {
    let u = ui();
    if !u.timer.is_null() {
        stock!(LV_TIMER_DEL, fn(*mut c_void))(u.timer);
    }
    if !u.img.is_null() {
        stock!(LV_OBJ_DEL, fn(Obj))(u.img);
    }
    crate::status::detach();
    unsafe { heap::free(FB, u.fb) };
    u.fb = null_mut();
    u.disp = null_mut();
    u.scr = null_mut();
    u.input = None;
    u.img = null_mut();
    u.timer = null_mut();
}

/// Installs a complete frame once the GPU has finished with the current source.
/// If the wait fails, returns the submitted buffer without changing the source.
#[cfg(not(feature = "wp3"))]
pub fn swap_frame(back: *mut u8, release: impl FnOnce(*mut u8)) {
    crate::plat::load::sync_psram(back, FB_BYTES);
    if stock!(VG_LITE_FINISH, fn() -> i32)() != 0 {
        release(back);
        return;
    }

    let (old, disp, img, source) = {
        let u = ui();
        let old = core::mem::replace(&mut u.fb, back);
        u.front ^= 1;
        // Keep the installed descriptor unchanged until it has been detached.
        u.dsc[u.front] = frame_image(back);
        (old, u.disp, u.img, &raw const u.dsc[u.front])
    };
    stock!(LV_IMG_SET_SRC, fn(Obj, *const ImgDsc))(img, source);
    let bounds = [0, 0, W as i32 - 1, H as i32 - 1];
    stock!(LV_OBJ_INVALIDATE_AREA, fn(Obj, *const i32))(img, bounds.as_ptr());
    release(old);
    stock!(LV_REFR_NOW, fn(Obj))(disp);
}

pub fn invalidate() {
    flush(gfx::FULL);
}

// Writes rows y0..=y1 of the box back from the PSRAM cache, then invalidates the box (the image is at 0, 0).
pub fn flush(b: u32) {
    let u = ui();
    let Some([x0, y0, x1, y1]) = gfx::area(b) else { return };
    if u.img.is_null() {
        return;
    }
    let len = ((y1 + 1 - y0) * W * 2) as u32;
    crate::plat::load::sync_psram(unsafe { u.fb.add(y0 * W * 2) }, len);
    // absolute coordinates: the image is off 0 while the back swipe drags it (swipe.rs)
    let dx = crate::swipe::offset();
    let a = [x0 as i32 + dx, y0 as i32, x1 as i32 + dx, y1 as i32];
    stock!(LV_OBJ_INVALIDATE_AREA, fn(Obj, *const i32))(u.img, a.as_ptr());
    count(1, 1);
    count(2, len);
    count(3, ((x1 + 1 - x0) * (y1 + 1 - y0)) as u32);
}

/// UI thread: what the app published since the last call.
pub fn flush_published() {
    flush(PUBLISHED.swap(gfx::EMPTY, Ordering::Acquire));
}

/// UI thread: draws what is invalid now, not at LVGL's next timer.
#[cfg(not(feature = "wp3"))]
pub fn refresh() {
    stock!(LV_REFR_NOW, fn(Obj))(ui().disp);
}

// app thread: the part of the screen a draw call touched
pub fn mark(b: u32) {
    PENDING.store(gfx::merge(PENDING.load(Ordering::Relaxed), b), Ordering::Relaxed);
}

// none for the shell, which has no frame of ours
pub fn canvas() -> Option<Canvas<'static>> {
    let fb = ui().fb;
    (!fb.is_null()).then(|| Canvas { px: unsafe { core::slice::from_raw_parts_mut(fb as *mut u16, W * H) } })
}

pub fn event_code(e: *mut c_void) -> u32 {
    stock!(LV_EVENT_GET_CODE, fn(*mut c_void) -> u32)(e)
}

pub fn knob_step(e: *mut c_void) -> i32 {
    let p = stock!(LV_EVENT_GET_PARAM, fn(*mut c_void) -> *const i32)(e);
    if p.is_null() { 0 } else { unsafe { *p } }
}

// For PRESSED/RELEASED the event parameter is the active indev.
pub fn touch_point(e: *mut c_void) -> (i32, i32) {
    let indev = stock!(LV_EVENT_GET_PARAM, fn(*mut c_void) -> *mut c_void)(e);
    let mut p = [-1i32; 2];
    stock!(LV_INDEV_GET_POINT, fn(*mut c_void, *mut i32))(indev, p.as_mut_ptr());
    (p[0], p[1])
}
