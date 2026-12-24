#![no_std]
#![no_main]

//! Clean-room firmware stub for CMF Watch Pro 1 (D395 / `11.0.0.57`).
//!
//! Appended at `0x1019B880` inside the `fw0_sys` partition tail (`0x4780` B budget, shared with
//! the relocated 111-entry view table).
//!
//! Safety design:
//! - Lazy-entry only: stock Zephyr, watch face, and BLE OTA (`ota_view`) boot 100% unmodified.
//! - `wp1_applist_proc` hooks `applist_view` (`0x0012`) in the relocated table only, adding a
//!   floating "WP1 APPS" button on `root` (never touching `scroll_cont`'s 20-child array).
//! - `wp1_view_proc` (`0x00F0`) runs a Crash Guard (`/NOR:/WP1BOOT.FLG`), loads and relocates
//!   `/NOR:/WP1LOAD.BIN` (`WP2A`, model=3) into `ui_mem` RES RAM (`0x180F4800+`), and cleanly
//!   falls back to a built-in XIP sensor/safe-mode screen if the loader is absent, corrupt, or
//!   tripped Crash Guard.

mod ble;
mod symbols;

use core::arch::asm;
use core::ffi::c_void;
use core::mem::{size_of, transmute};
use core::panic::PanicInfo;
use core::ptr::{null_mut, write_bytes};
use wp2_core::pkg::{self, HEADER_SIZE, KIND_LOADER};

type Obj = *mut c_void;
type FsFile = [u8; 0x2C];
type LoaderMain = extern "C" fn(u16, u8, *mut u8, *mut *mut c_void) -> i32;

pub const VIEW_NAME: [u8; 13] = *b"wp1_app_view\0";
static ALLOC_TAG: [u8; 10] = *b"wp1_state\0";
pub(crate) static LOADER_PATH: &[u8] = b"/NOR:/WP1LOAD.BIN\0";
pub(crate) static GUARD_PATH: &[u8] = b"/NOR:/WP1BOOT.FLG\0";

// RGB565 palette for built-in XIP fallback & applist button.
const BG_SLATE: u16 = 0x10C4;    // #101824
const CARD_NAVY: u16 = 0x1947;   // #182838
const ACCENT_MINT: u16 = 0x5F17; // #5CE1B8
const GUARD_RED: u16 = 0xE228;   // #E04440 (Crash Guard safe-mode alert)
const TEXT_WHITE: u16 = 0xFFFF;
const TEXT_MUTED: u16 = 0x9CF3;

const LV_ALIGN_CENTER: u8 = 9;
const LV_TEXT_ALIGN_CENTER: u8 = 2;
const LV_TEXT_ALIGN_LEFT: u8 = 1;
const LV_EVENT_CLICKED: u32 = 7;
const LV_OBJ_FLAG_CLICKABLE: u32 = 0x2;
const LV_STYLE_BG_COLOR: u32 = 0x20;
const LV_STYLE_BG_OPA: u32 = 0x21;
const LV_STYLE_RADIUS: u32 = 0x60;
const LV_STYLE_TEXT_COLOR: u32 = 0x457;
const REFRESH_MS: u32 = 250;

const MODE_FALLBACK_MISSING: u8 = 0;
const MODE_FALLBACK_BAD: u8 = 1;
const MODE_CRASH_GUARD: u8 = 2;
const MODE_LOADER_RAM: u8 = 3;

#[repr(C)]
pub struct StubHeader {
    pub magic: [u8; 4],
    pub version: u32,
    pub screen_w: u16,
    pub screen_h: u16,
    pub custom_view_id: u16,
    pub reserved: u16,
    pub view_proc: extern "C" fn(u16, u8, *mut u8) -> i32,
    pub view_name: &'static [u8; 13],
    pub read_accel_xyz: extern "C" fn(*mut [f32; 3]) -> i32,
    pub set_hr_enabled: extern "C" fn(u32),
    /// Header v2: hooks `applist_view` (`0x0012`) in the relocated view table.
    pub applist_proc: extern "C" fn(u16, u8, *mut u8) -> i32,
    /// Header v3: replaces `bl 0x10088ED8` at `0x1008D268` in `wewear_ble_dispatcher`.
    pub ble_default: unsafe extern "C" fn(),
    /// Header v3: direct command handler (`0x90A0..=0x90A4`) for offline/QEMU verification.
    pub ble_handle: extern "C" fn(u16, *const u8, u32, *mut u8, u32) -> i32,
}

unsafe impl Sync for StubHeader {}

#[used]
#[unsafe(link_section = ".header")]
pub static HEADER: StubHeader = StubHeader {
    magic: *b"WP1S",
    version: 3,
    screen_w: symbols::SCREEN_WIDTH,
    screen_h: symbols::SCREEN_HEIGHT,
    custom_view_id: symbols::CUSTOM_VIEW_ID,
    reserved: 0,
    view_proc: wp1_view_proc,
    view_name: &VIEW_NAME,
    read_accel_xyz: wp1_read_accel_xyz,
    set_hr_enabled: wp1_set_hr_enabled,
    applist_proc: wp1_applist_proc,
    ble_default: ble::wp1_ble_default,
    ble_handle: ble::wp1_ble_handle,
};

/// Zero writable statics: per-instance state is allocated via `app_mem_malloc` and stored at
/// `view_data->user_data` (`+0x0C`).
#[repr(C)]
struct StubSession {
    mode: u8,
    _pad: [u8; 3],
    loader_block: *mut u8,
    loader_entry: u32,
    loader_ctx: *mut c_void,
    fallback: FallbackUi,
}

#[repr(C)]
struct FallbackUi {
    root: Obj,
    accel_label: Obj,
    hr_label: Obj,
    timer: Obj,
    font_open: u32,
    font: [u32; 16],
    style_bg: [u32; 4],
    style_card: [u32; 4],
    style_title: [u32; 4],
    style_body: [u32; 4],
    style_hint: [u32; 4],
    accel_buf: [u8; 64],
    hr_buf: [u8; 64],
}

macro_rules! stock {
    ($addr:expr, fn($($t:ty),*) -> $r:ty) => {
        unsafe { transmute::<usize, extern "C" fn($($t),*) -> $r>($addr as usize) }
    };
}

/// Hooks stock `applist_view` (`0x0012`) to add a one-tap "WP1 APPS" pill on `root` (`[data+0]`).
/// Leaves `scroll_cont` (`[data+4]`) and its 20-element scroll handler completely untouched.
#[unsafe(no_mangle)]
pub extern "C" fn wp1_applist_proc(view_id: u16, msg_id: u8, msg_data: *mut u8) -> i32 {
    let rc = stock!(symbols::APPLIST_VIEW_PROC, fn(u16, u8, *mut u8) -> i32)(
        view_id, msg_id, msg_data,
    );
    if msg_id == symbols::MSG_VIEW_LAYOUT && rc == 0 {
        unsafe { attach_applist_pill(view_id) };
    }
    rc
}

unsafe fn attach_applist_pill(view_id: u16) {
    let view_data = stock!(symbols::VIEW_GET_DATA, fn(u16) -> *mut *mut c_void)(view_id);
    if view_data.is_null() {
        return;
    }
    let applist_data = unsafe { *view_data.add(3) } as *mut u8;
    if applist_data.is_null() {
        return;
    }
    let root = unsafe { *(applist_data as *const Obj) };
    if root.is_null() {
        return;
    }
    let btn = stock!(symbols::LV_OBJ_CREATE, fn(Obj) -> Obj)(root);
    if btn.is_null() {
        return;
    }
    stock!(symbols::LV_OBJ_SET_POS, fn(Obj, i32, i32) -> ())(btn, 55, 428);
    stock!(symbols::LV_OBJ_SET_SIZE, fn(Obj, i32, i32) -> ())(btn, 300, 58);
    local_style(btn, LV_STYLE_BG_COLOR, CARD_NAVY as u32);
    local_style(btn, LV_STYLE_BG_OPA, 0xFF);
    local_style(btn, LV_STYLE_RADIUS, 24);
    stock!(symbols::LV_OBJ_ADD_FLAG, fn(Obj, u32) -> ())(btn, LV_OBJ_FLAG_CLICKABLE);
    stock!(symbols::LV_OBJ_ADD_EVENT_CB, fn(Obj, extern "C" fn(Obj), u32, Obj) -> ())(
        btn,
        on_applist_wp1_click,
        LV_EVENT_CLICKED,
        null_mut(),
    );

    let lbl = stock!(symbols::LV_LABEL_CREATE, fn(Obj) -> Obj)(btn);
    if !lbl.is_null() {
        // Reuse applist_view's already-initialized text style + font at offset +0x4F4.
        let stock_text_style = unsafe { applist_data.add(0x4F4) } as *const u32;
        stock!(symbols::LV_OBJ_ADD_STYLE, fn(Obj, *const u32, u32) -> ())(lbl, stock_text_style, 0);
        local_style(lbl, LV_STYLE_TEXT_COLOR, ACCENT_MINT as u32);
        stock!(symbols::LV_LABEL_SET_TEXT, fn(Obj, *const u8) -> ())(lbl, b"WP1 APPS\0".as_ptr());
        stock!(symbols::LV_OBJ_ALIGN, fn(Obj, u8, i32, i32) -> ())(lbl, LV_ALIGN_CENTER, 0, 0);
    }
}

extern "C" fn on_applist_wp1_click(_event: Obj) {
    stock!(symbols::VIEW_STACK_PUSH_VIEW, fn(u16, *const c_void) -> i32)(
        symbols::CUSTOM_VIEW_ID,
        core::ptr::null(),
    );
}

/// Lazy-entry view callback for view `0x00F0` (`wp1_app_view`).
#[unsafe(no_mangle)]
pub extern "C" fn wp1_view_proc(view_id: u16, msg_id: u8, msg_data: *mut u8) -> i32 {
    let view_data = stock!(symbols::VIEW_GET_DATA, fn(u16) -> *mut *mut c_void)(view_id);
    match msg_id {
        symbols::MSG_VIEW_PRELOAD => {
            stock!(symbols::UI_VIEW_LAYOUT, fn(u16) -> i32)(view_id)
        }
        symbols::MSG_VIEW_LAYOUT => unsafe { layout_session(view_id, view_data) },
        symbols::MSG_VIEW_DELETE => {
            unsafe { delete_session(view_id, view_data) };
            0
        }
        _ => unsafe { forward_or_handle(view_id, msg_id, msg_data, view_data) },
    }
}

/// Reads the live STK8321 3-axis accelerometer floats via stock `prop 0x2A` (`0x10086D15`).
#[unsafe(no_mangle)]
pub extern "C" fn wp1_read_accel_xyz(out: *mut [f32; 3]) -> i32 {
    if out.is_null() {
        return -22;
    }
    stock!(symbols::PROP_ACCEL_GET, fn(*mut [f32; 3]) -> i32)(out)
}

/// Toggles VC9202 heart-rate measurement via stock `set_hr_flag` (`0x100856A9`).
#[unsafe(no_mangle)]
pub extern "C" fn wp1_set_hr_enabled(enable: u32) {
    stock!(symbols::SET_HR_FLAG, fn(u32) -> ())(if enable != 0 { 1 } else { 0 });
}

unsafe fn forward_or_handle(
    view_id: u16,
    msg_id: u8,
    msg_data: *mut u8,
    view_data: *mut *mut c_void,
) -> i32 {
    if !view_data.is_null() {
        let sess = unsafe { *view_data.add(3) } as *mut StubSession;
        if !sess.is_null() {
            let s = unsafe { &mut *sess };
            if s.mode == MODE_LOADER_RAM && !s.loader_block.is_null() {
                let entry: LoaderMain = unsafe {
                    transmute(((s.loader_block as u32 + s.loader_entry) | 1) as usize)
                };
                return entry(view_id, msg_id, msg_data, &mut s.loader_ctx);
            }
        }
    }
    if msg_id == symbols::MSG_VIEW_KEY
        && (msg_data as usize as u32) == symbols::KEY_POWER_SHORT_UP
    {
        stock!(symbols::VIEW_STACK_POP, fn() -> i32)();
    }
    0
}

unsafe fn layout_session(view_id: u16, view_data: *mut *mut c_void) -> i32 {
    if view_data.is_null() {
        return -22;
    }
    unsafe { delete_session(view_id, view_data) };

    let raw = stock!(symbols::APP_MEM_MALLOC, fn(u32, *const u8) -> *mut u8)(
        size_of::<StubSession>() as u32,
        ALLOC_TAG.as_ptr(),
    );
    if raw.is_null() {
        return -12;
    }
    unsafe { write_bytes(raw, 0, size_of::<StubSession>()) };
    let sess = raw as *mut StubSession;
    let s = unsafe { &mut *sess };
    unsafe { *view_data.add(3) = sess as *mut c_void };

    // 1. Crash Guard: if a previous loader launch left /NOR:/WP1BOOT.FLG behind, refuse RAM exec.
    if fs_exists(GUARD_PATH) {
        fs_unlink(GUARD_PATH);
        s.mode = MODE_CRASH_GUARD;
        return unsafe { layout_fallback(view_id, view_data, s) };
    }

    // 2. Attempt to load and relocate /NOR:/WP1LOAD.BIN into ui_mem RES RAM.
    match load_wp1_loader_ram() {
        Ok((block, entry_off)) => {
            s.loader_block = block;
            s.loader_entry = entry_off;
            s.mode = MODE_LOADER_RAM;

            // Arm Crash Guard before jumping into relocated RAM code. The loader (or fallback
            // on early return) clears /NOR:/WP1BOOT.FLG only after UI/BLE init completes;
            // a hard crash/hang leaves the flag set so the next boot enters XIP safe mode.
            let armed = arm_crash_guard();
            let entry: LoaderMain =
                unsafe { transmute(((block as u32 + entry_off) | 1) as usize) };
            let rc = entry(
                view_id,
                symbols::MSG_VIEW_LAYOUT,
                view_data as *mut u8,
                &mut s.loader_ctx,
            );
            if rc == 0 {
                return 0;
            }
            if armed {
                fs_unlink(GUARD_PATH);
            }
            // Loader reported layout failure: release RAM block and fall back cleanly.
            unsafe { res_free(block) };
            s.loader_block = null_mut();
            s.loader_entry = 0;
            s.loader_ctx = null_mut();
            s.mode = MODE_FALLBACK_BAD;
            unsafe { layout_fallback(view_id, view_data, s) }
        }
        Err(mode) => {
            s.mode = mode;
            unsafe { layout_fallback(view_id, view_data, s) }
        }
    }
}

unsafe fn delete_session(view_id: u16, view_data: *mut *mut c_void) {
    if view_data.is_null() {
        return;
    }
    let sess = unsafe { *view_data.add(3) } as *mut StubSession;
    if sess.is_null() {
        return;
    }
    unsafe { *view_data.add(3) = null_mut() };
    let s = unsafe { &mut *sess };

    if s.mode == MODE_LOADER_RAM && !s.loader_block.is_null() {
        let entry: LoaderMain =
            unsafe { transmute(((s.loader_block as u32 + s.loader_entry) | 1) as usize) };
        let _ = entry(view_id, symbols::MSG_VIEW_DELETE, null_mut(), &mut s.loader_ctx);
        unsafe { res_free(s.loader_block) };
        s.loader_block = null_mut();
        s.loader_entry = 0;
        s.loader_ctx = null_mut();
    } else {
        unsafe { delete_fallback(&mut s.fallback) };
    }

    stock!(symbols::APP_MEM_FREE, fn(*mut u8) -> ())(sess as *mut u8);
}

fn load_wp1_loader_ram() -> Result<(*mut u8, u32), u8> {
    let mut file: FsFile = [0; 0x2C];
    if fs_open(&mut file, LOADER_PATH, symbols::FS_O_READ) < 0 {
        return Err(MODE_FALLBACK_MISSING);
    }
    let res = load_open_loader(&mut file);
    fs_close(&mut file);
    res
}

fn load_open_loader(file: &mut FsFile) -> Result<(*mut u8, u32), u8> {
    let mut raw = [0u8; HEADER_SIZE];
    if !fs_read_exact(file, &mut raw) {
        return Err(MODE_FALLBACK_BAD);
    }
    // Check WP1 model byte (offset 0x38 == 3) before clearing it for wp2_core::pkg::parse_header.
    if raw[0x38] != symbols::WP1_LOADER_MODEL {
        return Err(MODE_FALLBACK_BAD);
    }
    raw[0x38] = 0;
    let hdr = pkg::parse_header(&raw).map_err(|_| MODE_FALLBACK_BAD)?;
    if hdr.kind != KIND_LOADER
        || hdr.abi != 1
        || hdr.image_size == 0
        || hdr.image_size > symbols::WP1_LOADER_MAX_BYTES
        || hdr.entry >= hdr.image_size
        || hdr.reloc_count > hdr.image_size / 4
    {
        return Err(MODE_FALLBACK_BAD);
    }

    let block = res_alloc(hdr.image_size);
    if block.is_null() {
        return Err(MODE_FALLBACK_BAD);
    }

    let image = unsafe { core::slice::from_raw_parts_mut(block, hdr.image_size as usize) };
    if !fs_read_exact(file, image) {
        unsafe { res_free(block) };
        return Err(MODE_FALLBACK_BAD);
    }

    let mut crc = pkg::crc32(0, image);
    let base = block as u32;
    let mut scratch = [0u8; 256];
    let mut left = 4 * hdr.reloc_count as usize;
    let mut next = 0usize;
    while left > 0 {
        let take = left.min(scratch.len());
        let chunk = &mut scratch[..take];
        if !fs_read_exact(file, chunk) {
            unsafe { res_free(block) };
            return Err(MODE_FALLBACK_BAD);
        }
        crc = pkg::crc32(crc, chunk);
        if pkg::relocate(image, base, chunk, &mut next).is_err() {
            unsafe { res_free(block) };
            return Err(MODE_FALLBACK_BAD);
        }
        left -= take;
    }
    if crc != hdr.body_crc {
        unsafe { res_free(block) };
        return Err(MODE_FALLBACK_BAD);
    }

    unsafe { asm!("dsb sy", "isb sy", options(nostack)) };
    Ok((block, hdr.entry))
}

fn arm_crash_guard() -> bool {
    let mut file: FsFile = [0; 0x2C];
    if fs_open(
        &mut file,
        GUARD_PATH,
        symbols::FS_O_WRITE | symbols::FS_O_CREATE,
    ) < 0
    {
        return false;
    }
    let _ = fs_write(&mut file, b"WP1G");
    let _ = fs_sync(&mut file);
    fs_close(&mut file);
    true
}

fn res_alloc(size: u32) -> *mut u8 {
    stock!(symbols::UI_MEM_RES_ALLOC, fn(u32) -> *mut u8)(size)
}

unsafe fn res_free(ptr: *mut u8) {
    if !ptr.is_null() {
        stock!(symbols::UI_MEM_RES_FREE, fn(*mut u8) -> ())(ptr);
    }
}

pub(crate) fn fs_open(file: &mut FsFile, path: &[u8], flags: u8) -> i32 {
    *file = [0; 0x2C];
    stock!(symbols::FS_OPEN, fn(*mut FsFile, *const u8, u8) -> i32)(file, path.as_ptr(), flags)
}

pub(crate) fn fs_close(file: &mut FsFile) {
    let _ = stock!(symbols::FS_CLOSE, fn(*mut FsFile) -> i32)(file);
}

fn fs_read_exact(file: &mut FsFile, mut buf: &mut [u8]) -> bool {
    let f = stock!(symbols::FS_READ, fn(*mut FsFile, *mut u8, usize) -> i32);
    while !buf.is_empty() {
        let n = f(file, buf.as_mut_ptr(), buf.len());
        if n <= 0 {
            return false;
        }
        buf = &mut buf[n as usize..];
    }
    true
}

pub(crate) fn fs_write(file: &mut FsFile, buf: &[u8]) -> i32 {
    stock!(symbols::FS_WRITE, fn(*mut FsFile, *const u8, usize) -> i32)(
        file,
        buf.as_ptr(),
        buf.len(),
    )
}

pub(crate) fn fs_sync(file: &mut FsFile) -> i32 {
    stock!(symbols::FS_SYNC, fn(*mut FsFile) -> i32)(file)
}

pub(crate) fn fs_unlink(path: &[u8]) {
    let _ = stock!(symbols::FS_UNLINK, fn(*const u8) -> i32)(path.as_ptr());
}

pub(crate) fn fs_exists(path: &[u8]) -> bool {
    let mut file: FsFile = [0; 0x2C];
    if fs_open(&mut file, path, symbols::FS_O_READ) >= 0 {
        fs_close(&mut file);
        true
    } else {
        false
    }
}

fn local_style(obj: Obj, prop: u32, val: u32) {
    stock!(symbols::LV_OBJ_SET_LOCAL_STYLE_PROP, fn(Obj, u32, u32, u32) -> ())(obj, prop, val, 0);
}

// --- Built-in XIP fallback / Crash Guard safe-mode screen ---

unsafe fn layout_fallback(
    view_id: u16,
    view_data: *mut *mut c_void,
    sess: &mut StubSession,
) -> i32 {
    let disp = unsafe { *view_data };
    let scr = stock!(symbols::LV_DISP_GET_SCR_ACT, fn(*mut c_void) -> Obj)(disp);
    if scr.is_null() {
        return -12;
    }

    let is_guard = sess.mode == MODE_CRASH_GUARD;
    let header_text: &[u8] = match sess.mode {
        MODE_CRASH_GUARD => b"CRASH GUARD SAFE\0",
        MODE_FALLBACK_BAD => b"LOADER CRC/ERR\0",
        _ => b"WP1 SENSORS\0",
    };
    let title_color = if is_guard { GUARD_RED } else { ACCENT_MINT };

    let s = &mut sess.fallback;
    let font_rc = stock!(symbols::LVGL_BITMAP_FONT_OPEN, fn(*mut u32, u32) -> i32)(
        s.font.as_mut_ptr(),
        symbols::FONT_PATH_32,
    );
    s.font_open = (font_rc == 0) as u32;

    init_panel_style(s.style_bg.as_mut_ptr(), BG_SLATE);
    init_panel_style(s.style_card.as_mut_ptr(), CARD_NAVY);
    init_text_style(s.style_title.as_mut_ptr(), s, title_color, LV_TEXT_ALIGN_CENTER);
    init_text_style(s.style_body.as_mut_ptr(), s, TEXT_WHITE, LV_TEXT_ALIGN_LEFT);
    init_text_style(s.style_hint.as_mut_ptr(), s, TEXT_MUTED, LV_TEXT_ALIGN_CENTER);

    let root = stock!(symbols::LV_OBJ_CREATE, fn(Obj) -> Obj)(scr);
    if root.is_null() {
        unsafe { delete_fallback(s) };
        return -12;
    }
    s.root = root;
    stock!(symbols::LV_OBJ_SET_SIZE, fn(Obj, i32, i32) -> ())(
        root,
        symbols::SCREEN_WIDTH as i32,
        symbols::SCREEN_HEIGHT as i32,
    );
    stock!(symbols::LV_OBJ_ALIGN, fn(Obj, u8, i32, i32) -> ())(root, LV_ALIGN_CENTER, 0, 0);
    stock!(symbols::LV_OBJ_ADD_STYLE, fn(Obj, *const u32, u32) -> ())(
        root,
        s.style_bg.as_ptr(),
        0,
    );

    let title = make_label(root, 12, 28, 386, 44, s.style_title.as_ptr());
    if !title.is_null() {
        stock!(symbols::LV_LABEL_SET_TEXT, fn(Obj, *const u8) -> ())(title, header_text.as_ptr());
    }

    let accel_card = make_card(root, 24, 92, 362, 168, s.style_card.as_ptr());
    if !accel_card.is_null() {
        s.accel_label = make_label(accel_card, 16, 16, 330, 136, s.style_body.as_ptr());
    }

    let hr_card = make_card(root, 24, 278, 362, 136, s.style_card.as_ptr());
    if !hr_card.is_null() {
        s.hr_label = make_label(hr_card, 16, 16, 330, 104, s.style_body.as_ptr());
    }

    let hint = make_label(root, 20, 436, 370, 40, s.style_hint.as_ptr());
    if !hint.is_null() {
        stock!(symbols::LV_LABEL_SET_TEXT, fn(Obj, *const u8) -> ())(
            hint,
            b"SIDE BTN: EXIT\0".as_ptr(),
        );
    }

    wp1_set_hr_enabled(1);
    update_sensor_labels(s);

    let ui_ptr = s as *mut FallbackUi as Obj;
    s.timer = stock!(symbols::LV_TIMER_CREATE, fn(extern "C" fn(Obj), u32, Obj) -> Obj)(
        refresh_timer_cb,
        REFRESH_MS,
        ui_ptr,
    );

    stock!(symbols::UI_VIEW_PAINT, fn(u16) -> i32)(view_id);
    0
}

unsafe fn delete_fallback(s: &mut FallbackUi) {
    if !s.timer.is_null() {
        stock!(symbols::LV_TIMER_DEL, fn(Obj) -> ())(s.timer);
        s.timer = null_mut();
    }
    wp1_set_hr_enabled(0);

    if !s.root.is_null() {
        stock!(symbols::LV_OBJ_DEL, fn(Obj) -> ())(s.root);
        s.root = null_mut();
    }

    for style in [
        s.style_bg.as_mut_ptr(),
        s.style_card.as_mut_ptr(),
        s.style_title.as_mut_ptr(),
        s.style_body.as_mut_ptr(),
        s.style_hint.as_mut_ptr(),
    ] {
        stock!(symbols::LV_STYLE_RESET, fn(*mut u32) -> ())(style);
    }

    if s.font_open != 0 {
        stock!(symbols::LVGL_BITMAP_FONT_CLOSE, fn(*mut u32) -> ())(s.font.as_mut_ptr());
        s.font_open = 0;
    }
}

extern "C" fn refresh_timer_cb(timer: Obj) {
    if timer.is_null() {
        return;
    }
    let st = unsafe { *(timer as *const Obj).add(3) } as *mut FallbackUi;
    if !st.is_null() {
        update_sensor_labels(unsafe { &mut *st });
    }
}

fn init_panel_style(style: *mut u32, color565: u16) {
    stock!(symbols::LV_STYLE_INIT, fn(*mut u32) -> ())(style);
    stock!(symbols::LV_STYLE_SET_BG_COLOR, fn(*mut u32, u16) -> ())(style, color565);
    stock!(symbols::LV_STYLE_SET_BG_OPA, fn(*mut u32, u8) -> ())(style, 0xFF);
}

fn init_text_style(style: *mut u32, s: &FallbackUi, color565: u16, align: u8) {
    stock!(symbols::LV_STYLE_INIT, fn(*mut u32) -> ())(style);
    if s.font_open != 0 {
        stock!(symbols::LV_STYLE_SET_TEXT_FONT, fn(*mut u32, *const u32) -> ())(
            style,
            s.font.as_ptr(),
        );
    }
    stock!(symbols::LV_STYLE_SET_TEXT_COLOR, fn(*mut u32, u16) -> ())(style, color565);
    stock!(symbols::LV_STYLE_SET_TEXT_OPA, fn(*mut u32, u8) -> ())(style, 0xFF);
    stock!(symbols::LV_STYLE_SET_TEXT_ALIGN, fn(*mut u32, u8) -> ())(style, align);
}

fn make_card(parent: Obj, x: i32, y: i32, w: i32, h: i32, style: *const u32) -> Obj {
    let o = stock!(symbols::LV_OBJ_CREATE, fn(Obj) -> Obj)(parent);
    if !o.is_null() {
        stock!(symbols::LV_OBJ_SET_POS, fn(Obj, i32, i32) -> ())(o, x, y);
        stock!(symbols::LV_OBJ_SET_SIZE, fn(Obj, i32, i32) -> ())(o, w, h);
        stock!(symbols::LV_OBJ_ADD_STYLE, fn(Obj, *const u32, u32) -> ())(o, style, 0);
    }
    o
}

fn make_label(parent: Obj, x: i32, y: i32, w: i32, h: i32, style: *const u32) -> Obj {
    let l = stock!(symbols::LV_LABEL_CREATE, fn(Obj) -> Obj)(parent);
    if !l.is_null() {
        stock!(symbols::LV_OBJ_SET_POS, fn(Obj, i32, i32) -> ())(l, x, y);
        stock!(symbols::LV_OBJ_SET_SIZE, fn(Obj, i32, i32) -> ())(l, w, h);
        stock!(symbols::LV_OBJ_ADD_STYLE, fn(Obj, *const u32, u32) -> ())(l, style, 0);
    }
    l
}

fn update_sensor_labels(s: &mut FallbackUi) {
    let mut xyz = [0.0f32; 3];
    let _ = wp1_read_accel_xyz(&mut xyz);

    let mut w = BufWriter::new(&mut s.accel_buf);
    w.str(b"STK8321 ACCEL\nX ");
    w.fixed2(xyz[0]);
    w.str(b"\nY ");
    w.fixed2(xyz[1]);
    w.str(b"  Z ");
    w.fixed2(xyz[2]);
    w.finish();
    if !s.accel_label.is_null() {
        stock!(symbols::LV_LABEL_SET_TEXT, fn(Obj, *const u8) -> ())(
            s.accel_label,
            s.accel_buf.as_ptr(),
        );
    }

    let hr_on = unsafe { core::ptr::read_volatile(symbols::HR_FLAG_SRAM as *const u8) & 1 };
    let mut rec_ptr: *const u8 = core::ptr::null();
    let hr_rc = stock!(symbols::PROP_HR_GET, fn(*mut *const u8) -> i32)(&mut rec_ptr);
    let (bpm, valid) = if hr_rc >= 0 && !rec_ptr.is_null() {
        unsafe {
            (
                *rec_ptr.add(0x123),
                core::ptr::read_unaligned(rec_ptr.add(0x124) as *const u16),
            )
        }
    } else {
        (0, 0)
    };

    let mut hw = BufWriter::new(&mut s.hr_buf);
    hw.str(b"VC9202 HR: ");
    hw.str(if hr_on != 0 { b"ON\nBPM " } else { b"OFF\nBPM " });
    hw.uint(bpm as u32);
    hw.str(b"  N ");
    hw.uint(valid as u32);
    hw.finish();
    if !s.hr_label.is_null() {
        stock!(symbols::LV_LABEL_SET_TEXT, fn(Obj, *const u8) -> ())(
            s.hr_label,
            s.hr_buf.as_ptr(),
        );
    }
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
