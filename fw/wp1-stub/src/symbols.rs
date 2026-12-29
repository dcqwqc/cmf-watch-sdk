//! Verified CMF Watch Pro 1 (D395 / 11.0.0.57) stock firmware symbol addresses.
//! Every address here is verified from `11.0.0.57` disassembly and `docs/recon-wp1.md`.
#![allow(dead_code)]

pub const SCREEN_WIDTH: u16 = 410;
pub const SCREEN_HEIGHT: u16 = 502;

/// In-place XIP flash cave between the vector table (0x10000200..0x10000340) and 0x10001000.
pub const STUB_ORIGIN: u32 = 0x1000_0340;
pub const STUB_MAX_BYTES: u32 = 0x0CC0;

/// Verified unreferenced SRAM control block window between `ui_mem` RES `sys_heap` (0x183F0C00)
/// and `ui_mem` FB start (0x183F1000). Explicitly zero-initialized by `wp1_boot_hook`.
pub const HOOKS_SRAM_ADDR: u32 = 0x183F_0C40;

/// Stock ROM/app memory & CRC-32 helpers (Thumb bit set) to keep the stub inside the 0xCC0 cave.
pub const STOCK_MEMCPY: u32 = 0x1013_271B;
pub const STOCK_MEMSET: u32 = 0x1013_2723;
pub const STOCK_CRC32: u32 = 0x100A_4C11;

/// Free custom view ID reserved for WP1 Custom Apps (`0x00F0`, replaces unused `test_longview`).
pub const CUSTOM_VIEW_ID: u16 = 0x00F0;

/// WP1 model byte in `WP2A` package header offset `0x38` (`wp2apps.package.LOADER_MODELS["wp1"]`).
pub const WP1_LOADER_MODEL: u8 = 3;
pub const WP1_LOADER_MAX_BYTES: u32 = 0x20000;

/// View lifecycle messages verified from `clocksel_subview` (`0x10080358`) and `calc_view` (`0x1007FDBC`).
pub const MSG_VIEW_PRELOAD: u8 = 2;
pub const MSG_VIEW_LAYOUT: u8 = 3;
pub const MSG_VIEW_DELETE: u8 = 4;
pub const MSG_VIEW_PAINT: u8 = 5;
pub const MSG_VIEW_FOCUS: u8 = 7;
pub const MSG_VIEW_DEFOCUS: u8 = 8;
pub const MSG_VIEW_KEY: u8 = 0x81;

/// Physical side button event codes.
pub const KEY_POWER_SHORT_UP: u32 = 0x0400_0001;
pub const KEY_POWER_LONG_DOWN: u32 = 0x0020_0001;

/// Stock view table (`0x10037198..0x10037BE8`, 110 x 24-byte records) and view-stack APIs.
pub const VIEW_TABLE_START: u32 = 0x1003_7198;
pub const VIEW_TABLE_END: u32 = 0x1003_7BE8;
pub const VIEW_GET_DATA: u32 = 0x1011_4269;
pub const VIEW_STACK_INIT: u32 = 0x1011_0969;
pub const UI_VIEW_LAYOUT: u32 = 0x1014_8227;
pub const UI_VIEW_PAINT: u32 = 0x1014_824D;
pub const VIEW_STACK_PUSH_VIEW: u32 = 0x1014_884B;
pub const VIEW_STACK_JUMP_VIEW: u32 = 0x1014_8895;
pub const VIEW_STACK_POP: u32 = 0x1011_0C7D;

/// Stock launcher key handler and user-facing view procs (for fallback dispatch).
pub const STOCK_LAUNCHER_KEY_HANDLE: u32 = 0x1004_8D59;
pub const STOCK_CLOCK_PROC: u32 = 0x1004_9AE5;
pub const STOCK_MAIN_PROC: u32 = 0x1004_A2C5;
pub const APPLIST_VIEW_PROC: u32 = 0x1005_4A71;
pub const STOCK_ACTIVITY_PROC: u32 = 0x1006_19D9;
pub const STOCK_WEATHER_PROC: u32 = 0x1006_314D;
pub const STOCK_HEART_PROC: u32 = 0x1007_1D7D;
pub const STOCK_SLEEP_PROC: u32 = 0x1007_5EAD;
pub const STOCK_MSG_PROC: u32 = 0x1007_87C5;
pub const STOCK_CALL_PROC: u32 = 0x1007_9AC1;
pub const STOCK_AOD_PROC: u32 = 0x1007_F171;

/// Display & minimal LVGL symbols for XIP safe-mode fallback.
pub const LV_DISP_GET_SCR_ACT: u32 = 0x100B_BAC9;
pub const LV_OBJ_CREATE: u32 = 0x100B_D6AD;
pub const LV_OBJ_DEL: u32 = 0x1013_8D67;
pub const LV_OBJ_SET_POS: u32 = 0x1013_7787;
pub const LV_OBJ_SET_SIZE: u32 = 0x1013_77FD;
pub const LV_OBJ_ALIGN: u32 = 0x1013_7855;
pub const LV_OBJ_ADD_STYLE: u32 = 0x100B_F175;
pub const LV_OBJ_SET_LOCAL_STYLE_PROP: u32 = 0x100B_F515;
pub const LV_LABEL_CREATE: u32 = 0x100C_D531;
pub const LV_LABEL_SET_TEXT: u32 = 0x100C_DCBD;
pub const LV_STYLE_INIT: u32 = 0x1013_CAEB;
pub const LV_STYLE_RESET: u32 = 0x100C_A955;
pub const LV_STYLE_SET_TEXT_OPA: u32 = 0x1013_CBE5;
pub const LV_STYLE_SET_TEXT_FONT: u32 = 0x1013_CBEF;
pub const LV_STYLE_SET_TEXT_ALIGN: u32 = 0x1013_CC03;
pub const LVGL_BITMAP_FONT_OPEN: u32 = 0x1011_BB51;
pub const LVGL_BITMAP_FONT_CLOSE: u32 = 0x1011_BC61;
pub const FONT_PATH_32: u32 = 0x1015_B604;

/// Memory allocators & cache maintenance: `app_mem` (64 KiB) and `ui_mem` RES (~3.0 MiB at `0x180F4800`).
pub const APP_MEM_MALLOC: u32 = 0x1013_DE53;
pub const APP_MEM_FREE: u32 = 0x1013_DE57;
pub const UI_MEM_RES_ALLOC: u32 = 0x1010_EBD5;
pub const UI_MEM_RES_FREE: u32 = 0x1010_EC01;
pub const MEM_DCACHE_CLEAN: u32 = 0x1013_2173;
pub const MEM_DCACHE_SYNC: u32 = 0x100A_2FE5;

/// Launcher main-loop `receive_msg(&msg, timeout)` call (`0x10049216` -> `0x1013DDA9`).
pub const RECEIVE_MSG: u32 = 0x1013_DDA9;

/// Zephyr filesystem APIs (`/NOR:/` writable FAT12 `udisk` partition).
pub const FS_OPEN: u32 = 0x100A_5F15;
pub const FS_CLOSE: u32 = 0x100A_60AD;
pub const FS_READ: u32 = 0x100A_60F9;
pub const FS_WRITE: u32 = 0x100A_6145;
pub const FS_SEEK: u32 = 0x100A_6191;
pub const FS_SYNC: u32 = 0x100A_6229;
pub const FS_UNLINK: u32 = 0x100A_65C5;
pub const FS_O_READ: u8 = 1;
pub const FS_O_WRITE: u8 = 2;
pub const FS_O_CREATE: u8 = 0x10;

/// Sensors, motor, and power APIs.
pub const PROP_ACCEL_GET: u32 = 0x1008_6D15;
pub const SET_HR_FLAG: u32 = 0x1008_56A9;
pub const HR_FLAG_SRAM: u32 = 0x1801_F0F4;
pub const PROP_HR_GET: u32 = 0x1008_6069;
pub const DEV_MOTOR: u32 = 0x1014_9F20;
pub const MOTOR_VIBRATE: u32 = 0x100A_012D;
pub const POWER_GET_CHARGE_STATUS: u32 = 0x1013_E5DD;
pub const POWER_GET_BAT_VOL_UV: u32 = 0x1013_E5E3;
pub const POWER_GET_BAT_CAPACITY: u32 = 0x1013_E5D7;

/// BLE dispatcher, payload IO, and stock ROM AES-128-CBC + K1 session crypto.
pub const BLE_DISPATCH_CALL: u32 = 0x1008_D268;
pub const BLE_READ_PAYLOAD: u32 = 0x1008_8ED9;
pub const BLE_SEND_DATA: u32 = 0x1008_8F29;
pub const WEWEAR_AUTHKEY_K1: u32 = 0x180D_84BC;     // 16-byte paired K1 (zero if unpaired)
pub const WEWEAR_SESSION_KEY: u32 = 0x1800_D147;    // 16-byte per-connection AES session key
pub const WEWEAR_ENCRYPT: u32 = 0x1008_9749;        // fn(*mut u16, *const u8, u16, *const u8) -> *mut u8
pub const WEWEAR_DECRYPT: u32 = 0x1008_980D;        // fn(*mut u16, *const u8, u16, *const u8) -> *mut u8
