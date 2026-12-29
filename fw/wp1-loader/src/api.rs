//! Hardware & UI ABI (v1.5) exposed by `wp1-loader` to standalone installable WP1 apps.
//! Standalone apps link against `ORIGIN = 0` and consume only `&Wp1Api` — zero stock firmware addresses.
#![allow(dead_code)]

use core::ffi::c_void;

pub type Obj = *mut c_void;

pub const WP1_LOADER_MAGIC: [u8; 4] = *b"WP1L";
pub const WP1_ABI_MAJOR: u16 = 1;
pub const WP1_ABI_MINOR: u16 = 5;
pub const FIRMWARE: [u8; 4] = [11, 0, 0, 57];

pub const SCREEN_WIDTH: u16 = 410;
pub const SCREEN_HEIGHT: u16 = 502;

pub const WP1_APP_SLOTS: usize = 16;
pub const WP1_APP_MAX_BYTES: u32 = 0x20000;

/// View & app lifecycle messages.
pub const MSG_VIEW_PRELOAD: u8 = 2;
pub const MSG_VIEW_LAYOUT: u8 = 3;
pub const MSG_VIEW_DELETE: u8 = 4;
pub const MSG_VIEW_KEY: u8 = 0x81;
pub const MSG_RELEASE: u8 = 0xF1;
pub const KEY_POWER_SHORT_UP: u32 = 0x0400_0001;

pub const TEXT_ALIGN_LEFT: u8 = 1;
pub const TEXT_ALIGN_CENTER: u8 = 2;

/// Stock `11.0.0.57` addresses verified in `docs/recon-wp1.md` (used internally by `wp1-loader`).
pub const VIEW_GET_DATA: u32 = 0x1011_4269;
pub const VIEW_STACK_GET_TOP: u32 = 0x1011_09A9;
pub const UI_VIEW_LAYOUT: u32 = 0x1014_8227;
pub const UI_VIEW_PAINT: u32 = 0x1014_824D;
pub const VIEW_STACK_PUSH_VIEW: u32 = 0x1014_884B;
pub const VIEW_STACK_POP: u32 = 0x1011_0C7D;
/// Shared `W1HK` SRAM hook table & zero-flash-wear BLE mailbox exposed by `wp1-stub` v4.
pub const HOOKS_SRAM_ADDR: u32 = 0x183F_0C40;
pub const STOCK_CRC32: u32 = 0x100A_4C11;
pub const STOCK_MEMCPY: u32 = 0x1013_271B;
pub const STOCK_MEMSET: u32 = 0x1013_2723;
pub const LV_DISP_GET_SCR_ACT: u32 = 0x100B_BAC9;
pub const LV_OBJ_CREATE: u32 = 0x100B_D6AD;
pub const LV_OBJ_DEL: u32 = 0x1013_8D67;
pub const LV_OBJ_INVALIDATE: u32 = 0x1013_7AD1;
/// `(obj, area)`: four i32, screen pixels, the last column and row included.
pub const LV_OBJ_INVALIDATE_AREA: u32 = 0x1013_7AA5;
/// `lv_obj_t.coords`, the same four i32.
pub const LV_OBJ_COORDS: usize = 0x14;
pub const LV_IMG_CREATE: u32 = 0x100C_CCF1;
pub const LV_IMG_SET_SRC: u32 = 0x100C_CD09;
pub const LV_OBJ_ADD_FLAG: u32 = 0x1013_6E77;
pub const LV_OBJ_CLEAR_FLAG: u32 = 0x1013_6EDB;
pub const LV_OBJ_SET_POS: u32 = 0x1013_7787;
pub const LV_OBJ_SET_SIZE: u32 = 0x1013_77FD;
pub const LV_OBJ_ALIGN: u32 = 0x1013_7855;
pub const LV_OBJ_ADD_STYLE: u32 = 0x100B_F175;
pub const LV_OBJ_ADD_EVENT_CB: u32 = 0x100B_BD91;
pub const LV_EVENT_GET_USER_DATA: u32 = 0x1013_6451;
pub const LV_EVENT_GET_CODE: u32 = 0x1013_6449;
pub const LV_INDEV_GET_ACT: u32 = 0x100B_C1A5;
/// Writes `lv_point_t` as two **i32** (this build has `LV_USE_LARGE_COORD`), not two i16.
pub const LV_INDEV_GET_POINT: u32 = 0x1013_6767;
/// The touch driver's last five samples as the panel reported them: 12-byte `{ u16 x, y, pressed, .. }`, then the
/// newest one's index. The driver writes it from the touch interrupt. What LVGL gets instead is a position
/// extrapolated to "now", which runs ahead of the finger and jumps back (good for scrolling, not for drawing).
pub const TP_SAMPLES: u32 = 0x1802_C800;
pub const TP_NEWEST: u32 = TP_SAMPLES + 0x54;
pub const LV_OBJ_SET_LOCAL_STYLE_PROP: u32 = 0x100B_F515;
pub const LV_LABEL_CREATE: u32 = 0x100C_D531;
pub const LV_LABEL_SET_TEXT: u32 = 0x100C_DCBD;
pub const LV_TIMER_CREATE: u32 = 0x100C_AC89;
pub const LV_TIMER_DEL: u32 = 0x100C_ACC9;
pub const LV_TIMER_LIST: u32 = 0x1802_DC8C;
pub const LV_TICK_GET: u32 = 0x1013_BE65;
pub const LV_STYLE_INIT: u32 = 0x1013_CAEB;
pub const LV_STYLE_RESET: u32 = 0x100C_A955;
pub const LV_STYLE_SET_BG_COLOR: u32 = 0x1013_CBB7;
pub const LV_STYLE_SET_BG_OPA: u32 = 0x1013_CBC9;
pub const LV_STYLE_SET_TEXT_COLOR: u32 = 0x1013_CBD1;
pub const LV_STYLE_SET_TEXT_OPA: u32 = 0x1013_CBE5;
pub const LV_STYLE_SET_TEXT_FONT: u32 = 0x1013_CBEF;
pub const LV_STYLE_SET_TEXT_ALIGN: u32 = 0x1013_CC03;
pub const LVGL_BITMAP_FONT_OPEN: u32 = 0x1011_BB51;
pub const LVGL_BITMAP_FONT_CLOSE: u32 = 0x1011_BC61;
pub const APP_MEM_MALLOC: u32 = 0x1013_DE53;
pub const APP_MEM_FREE: u32 = 0x1013_DE57;
pub const UI_MEM_RES_ALLOC: u32 = 0x1010_EBD5;
pub const UI_MEM_RES_FREE: u32 = 0x1010_EC01;
/// `RES` RAM is PSRAM behind a write-back cache with 32-byte lines (`0x18..`; uncached alias `0x1C..`). The display
/// engine reads PSRAM itself, so pixels the CPU wrote have to be cleaned out first: `(addr, size)`, then the wait.
/// Both take the cache mutex: UI thread only. The emulator has no cache and shows no difference.
pub const MEM_DCACHE_CLEAN: u32 = 0x1013_2173;
pub const MEM_DCACHE_SYNC: u32 = 0x100A_2FE5;
pub const FONT_PATH_32: u32 = 0x1015_B604;

pub const FS_OPEN: u32 = 0x100A_5F15;
pub const FS_CLOSE: u32 = 0x100A_60AD;
pub const FS_READ: u32 = 0x100A_60F9;
pub const FS_WRITE: u32 = 0x100A_6145;
pub const FS_SYNC: u32 = 0x100A_6229;
pub const FS_UNLINK: u32 = 0x100A_65C5;
pub const FS_O_READ: u8 = 1;
pub const FS_O_WRITE: u8 = 2;
pub const FS_O_CREATE: u8 = 0x10;

pub const PROP_ACCEL_GET: u32 = 0x1008_6D15;
pub const SET_HR_FLAG: u32 = 0x1008_56A9;
pub const HR_FLAG_SRAM: u32 = 0x1801_F0F4;
pub const PROP_HR_GET: u32 = 0x1008_6069;
pub const DEV_MOTOR: u32 = 0x1014_9F20;
pub const MOTOR_VIBRATE: u32 = 0x100A_012D;

pub const POWER_GET_CHARGE_STATUS: u32 = 0x1013_E5DD;
pub const POWER_GET_BAT_VOL_UV: u32 = 0x1013_E5E3;
pub const POWER_GET_BAT_CAPACITY: u32 = 0x1013_E5D7;

/// `wewear` BLE session: `*(u32*)WEWEAR_SESSION` -> `{ +0x04 bit0 = connected, +0x18 = stream handle }`.
pub const WEWEAR_SESSION: u32 = 0x1802_7EF4;
pub const BLE_SEND_DATA: u32 = 0x1008_8F29;

pub const SHARED_ADDR: u32 = 0x187F_FE40;
pub const SHARED_MAGIC: u32 = 0x3250_5731;
pub const PROOF_PATH: &[u8] = b"/NOR:/WP1OK.DAT\0";
pub const PROOF_LOADER: usize = 0;
pub const PROOFS: usize = 1 + WP1_APP_SLOTS;

#[repr(C)]
pub struct Shared {
    pub magic: u32,
    pub generation: u32,
    pub core_stale: u32,
    pub loader_stale: u32,
    pub owned: u32,
    pub quiet: u32,
    pub left: u32,
    pub left_at: u32,
    pub open_ms: u32,
    pub loader_block: *mut u8,
    pub loader_entry: u32,
    pub loader_ctx: *mut c_void,
    pub push_buf: *mut u8,
    pub push_slot: u32,
    pub push_len: u32,
    pub push_done: u32,
    pub hooks: *mut c_void,
}

/// Mailbox payload limits (`0x90A5`): host -> watch writes up to 240 B, a host poll returns up to 60 B.
pub const MSG_IN_MAX: u32 = 240;
pub const MSG_OUT_MAX: u32 = 60;

/// The most `store_save` takes.
pub const STORE_MAX: u32 = 0x1_0000;

pub const TOUCH_UP: u8 = 0;
pub const TOUCH_DOWN: u8 = 1;
pub const TOUCH_MOVE: u8 = 2;

/// One raw touch sample. `x`/`y` are screen pixels (`0..410`, `0..502`); `dx`/`dy` are the change since the
/// previous sample of the same press (0 on `TOUCH_DOWN`). `TOUCH_MOVE` repeats while a finger rests in place.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct TouchSample {
    pub x: i16,
    pub y: i16,
    pub dx: i16,
    pub dy: i16,
    pub state: u8,
    pub _pad: [u8; 3],
}

pub type TouchCb = extern "C" fn(*const TouchSample, Obj);

#[repr(C)]
#[derive(Copy, Clone)]
pub struct AccelSample {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct HrSummary {
    pub rest: u8,
    pub min: u8,
    pub max: u8,
    pub current: u8,
    pub valid_num: u16,
    pub enabled: u8,
    pub _pad: u8,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct BatteryInfo {
    pub percent: u8,
    pub charging: u8,
    pub mv: u16,
}

/// Entry signature for standalone WP1 apps stored in `/NOR:/WP1A00.BIN..WP1A15.BIN`.
pub type AppMain = extern "C" fn(
    api: *const Wp1Api,
    root: Obj,
    msg_id: u8,
    msg_data: *mut u8,
    app_ctx: *mut *mut c_void,
) -> i32;

#[repr(C)]
pub struct Wp1Api {
    pub magic: [u8; 4],
    pub abi_major: u16,
    pub abi_minor: u16,
    pub width: u16,
    pub height: u16,
    // Hardware & sensors
    pub read_accel: extern "C" fn(*mut AccelSample) -> i32,
    pub set_hr_enabled: extern "C" fn(u32),
    pub read_hr: extern "C" fn(*mut HrSummary) -> i32,
    pub motor_buzz: extern "C" fn(u32, u32) -> i32,
    pub read_battery: extern "C" fn(*mut BatteryInfo) -> i32,
    // Memory
    pub alloc: extern "C" fn(u32) -> *mut u8,
    pub free: extern "C" fn(*mut u8),
    // UI primitives (reuse loader's open stock bitmap font — zero stock addresses in apps)
    pub panel_create: extern "C" fn(Obj, i32, i32, i32, i32, u16, u16) -> Obj,
    pub label_create: extern "C" fn(Obj, i32, i32, i32, i32, *const u8, u16, u8) -> Obj,
    pub label_set_text: extern "C" fn(Obj, *const u8),
    pub button_create: extern "C" fn(Obj, i32, i32, i32, i32, *const u8, u16, u16, extern "C" fn(Obj), Obj) -> Obj,
    pub event_user_data: extern "C" fn(Obj) -> Obj,
    pub timer_create: extern "C" fn(extern "C" fn(Obj), u32, Obj) -> Obj,
    pub timer_del: extern "C" fn(Obj),
    pub timer_user_data: extern "C" fn(Obj) -> Obj,
    // ABI 1.2: Direct per-pixel RGB565 canvas surface backed by ui_mem RES RAM (up to full 410x502)
    pub canvas_create: extern "C" fn(Obj, i32, i32, u16, u16) -> Obj,
    pub canvas_pixels: extern "C" fn(Obj) -> *mut u16,
    pub canvas_flush: extern "C" fn(Obj),
    pub canvas_destroy: extern "C" fn(Obj),
    // ABI 1.3: raw touch on a `panel_create` object, delivered as (sample, user_data). Up to 4 per app;
    // the loader drops them when the app stops. Returns 0, -22 (bad argument) or -12 (no slot left).
    pub touch_attach: extern "C" fn(Obj, TouchCb, Obj) -> i32,
    // ABI 1.3: BLE mailbox (0x90A5).
    /// Takes the host's message out of `/NOR:/WP1MSG.IN`: its length, or 0 when there is none.
    /// Consuming one unlinks the file (a flash write); an empty poll only looks the name up.
    pub msg_poll: extern "C" fn(*mut u8, u32) -> i32,
    /// Stores 1..=60 bytes in `/NOR:/WP1MSG.OUT` until the host polls. Every call programs NOR (0.2-0.7 s on
    /// hardware, on the UI thread): for state that has to outlive the connection, never per frame.
    pub msg_send: extern "C" fn(*const u8, u32) -> i32,
    /// Sends 1..=60 bytes to the connected host at once as a 0x90A5 notification ("WP1M" + data, seq 0),
    /// without touching flash. Returns 0, -107 when no host is connected, -22 or -5.
    pub msg_stream: extern "C" fn(*const u8, u32) -> i32,
    // ABI 1.4: one file per app slot, gone only when it is overwritten.
    /// Reads what this slot saved last: the bytes read, or 0 when there is nothing.
    pub store_load: extern "C" fn(*mut u8, u32) -> i32,
    /// Replaces it (up to `STORE_MAX` bytes; 0 bytes delete it). Programs NOR on the UI thread: once when the app closes,
    /// not while it runs. A reset in the middle leaves a short file, so check what `store_load` returns.
    pub store_save: extern "C" fn(*const u8, u32) -> i32,
    /// `canvas_flush` for one part of the canvas (x, y, w, h). A small part is on screen sooner, and touches are read
    /// once per refresh.
    pub canvas_flush_area: extern "C" fn(Obj, i32, i32, i32, i32),
    /// Another colour for a `panel_create` object.
    pub panel_set_color: extern "C" fn(Obj, u16),
    /// Stock firmware version `[11, 0, 0, 57]` (ABI 1.5).
    pub firmware: [u8; 4],
}
