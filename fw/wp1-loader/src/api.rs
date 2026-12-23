//! Hardware & UI ABI (v1.1) exposed by `wp1-loader` to standalone installable WP1 apps.
//! Standalone apps link against `ORIGIN = 0` and consume only `&Wp1Api` — zero stock firmware addresses.
#![allow(dead_code)]

use core::ffi::c_void;

pub type Obj = *mut c_void;

pub const WP1_LOADER_MAGIC: [u8; 4] = *b"WP1L";
pub const WP1_ABI_MAJOR: u16 = 1;
pub const WP1_ABI_MINOR: u16 = 2;

pub const SCREEN_WIDTH: u16 = 410;
pub const SCREEN_HEIGHT: u16 = 502;

pub const WP1_APP_SLOTS: usize = 16;
pub const WP1_APP_MAX_BYTES: u32 = 0x20000;

/// View & app lifecycle messages.
pub const MSG_VIEW_LAYOUT: u8 = 3;
pub const MSG_VIEW_DELETE: u8 = 4;
pub const MSG_VIEW_KEY: u8 = 0x81;
pub const KEY_POWER_SHORT_UP: u32 = 0x0400_0001;

pub const TEXT_ALIGN_LEFT: u8 = 1;
pub const TEXT_ALIGN_CENTER: u8 = 2;

/// Stock `11.0.0.57` addresses verified in `docs/recon-wp1.md` (used internally by `wp1-loader`).
pub const UI_VIEW_PAINT: u32 = 0x1014_824D;
pub const VIEW_STACK_POP: u32 = 0x1011_0C7D;
pub const LV_DISP_GET_SCR_ACT: u32 = 0x100B_BAC9;
pub const LV_OBJ_CREATE: u32 = 0x100B_D6AD;
pub const LV_OBJ_DEL: u32 = 0x1013_8D67;
pub const LV_OBJ_INVALIDATE: u32 = 0x1013_7AD1;
pub const LV_IMG_CREATE: u32 = 0x100C_CCF1;
pub const LV_IMG_SET_SRC: u32 = 0x100C_CD09;
pub const LV_OBJ_ADD_FLAG: u32 = 0x1013_6E77;
pub const LV_OBJ_SET_POS: u32 = 0x1013_7787;
pub const LV_OBJ_SET_SIZE: u32 = 0x1013_77FD;
pub const LV_OBJ_ALIGN: u32 = 0x1013_7855;
pub const LV_OBJ_ADD_STYLE: u32 = 0x100B_F175;
pub const LV_OBJ_ADD_EVENT_CB: u32 = 0x100B_BD91;
pub const LV_EVENT_GET_USER_DATA: u32 = 0x1013_6451;
pub const LV_OBJ_SET_LOCAL_STYLE_PROP: u32 = 0x100B_F515;
pub const LV_LABEL_CREATE: u32 = 0x100C_D531;
pub const LV_LABEL_SET_TEXT: u32 = 0x100C_DCBD;
pub const LV_TIMER_CREATE: u32 = 0x100C_AC89;
pub const LV_TIMER_DEL: u32 = 0x100C_ACC9;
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
pub const FONT_PATH_32: u32 = 0x1015_B604;

pub const FS_OPEN: u32 = 0x100A_5F15;
pub const FS_CLOSE: u32 = 0x100A_60AD;
pub const FS_READ: u32 = 0x100A_60F9;
pub const FS_WRITE: u32 = 0x100A_6145;
pub const FS_SYNC: u32 = 0x100A_622B;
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
}
