//! Verified CMF Watch Pro 1 (D395 / 11.0.0.57) stock firmware symbol addresses.
//! Every address here is documented in `docs/recon-wp1.md`.
#![allow(dead_code)]

pub const SCREEN_WIDTH: u16 = 410;
pub const SCREEN_HEIGHT: u16 = 502;

/// In-place XIP flash cave between the vector table (0x10000200..0x10000340) and 0x10001000.
pub const STUB_ORIGIN: u32 = 0x1000_0340;
pub const STUB_MAX_BYTES: u32 = 0x0CC0;

/// Stock ROM/app memory & CRC-32 helpers (Thumb bit set) to keep the stub inside the 0xCC0 cave.
pub const STOCK_MEMCPY: u32 = 0x1013_271B;
pub const STOCK_MEMSET: u32 = 0x1013_2723;
pub const STOCK_CRC32: u32 = 0x100A_4C11;

/// Free custom view ID reserved for WP1 Custom Apps (lazy-entry only; never runs at boot).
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

/// Physical side button short-up event code (`KEY_POWER | KEY_TYPE_SHORT_UP`).
pub const KEY_POWER_SHORT_UP: u32 = 0x0400_0001;

/// Stock view table (`0x10037198..0x10037BE8`, 110 x 24-byte records) and view-stack APIs.
pub const VIEW_TABLE_START: u32 = 0x1003_7198;
pub const VIEW_TABLE_END: u32 = 0x1003_7BE8;
pub const VIEW_GET_DATA: u32 = 0x1011_4269;
pub const UI_VIEW_LAYOUT: u32 = 0x1014_8227;
pub const UI_VIEW_PAINT: u32 = 0x1014_824D;
pub const VIEW_STACK_PUSH_VIEW: u32 = 0x1014_884B;
pub const VIEW_STACK_JUMP_VIEW: u32 = 0x1014_8895;
pub const VIEW_STACK_POP: u32 = 0x1011_0C7D;
pub const APPLIST_VIEW_PROC: u32 = 0x1005_4A71;
pub const CALC_VIEW_PROC: u32 = 0x1007_FDBD;

/// Display, LVGL 8.x objects, styles, flags, timers, and stock bitmap fonts (Thumb bit set).
pub const DEV_DE_ACTS: u32 = 0x1014_9D80;
pub const DEV_LCDC_ACTS: u32 = 0x1014_9DA0;
pub const DEV_ICNA3310: u32 = 0x1014_9EA0;
pub const LV_DISP_GET_SCR_ACT: u32 = 0x100B_BAC9;
pub const LV_DISP_GET_LAYER_TOP: u32 = 0x100B_BB31;
pub const LV_OBJ_ADD_EVENT_CB: u32 = 0x100B_BD91;
pub const LV_EVENT_GET_INDEV: u32 = 0x100B_BDE9;
pub const LV_OBJ_CREATE: u32 = 0x100B_D6AD;
pub const LV_OBJ_DEL: u32 = 0x1013_8D67;
pub const LV_OBJ_ADD_FLAG: u32 = 0x1013_6E77;
pub const LV_OBJ_SET_POS: u32 = 0x1013_7787;
pub const LV_OBJ_SET_SIZE: u32 = 0x1013_77FD;
pub const LV_OBJ_ALIGN: u32 = 0x1013_7855;
pub const LV_OBJ_ADD_STYLE: u32 = 0x100B_F175;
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

/// Memory allocators: `app_mem` (64 KiB pool) and `ui_mem` RES (`0x2FC290` B at `0x180F4800`, returns NULL on OOM).
pub const APP_MEM_MALLOC: u32 = 0x1013_DE53;
pub const APP_MEM_FREE: u32 = 0x1013_DE57;
pub const UI_MEM_RES_ALLOC: u32 = 0x1010_EBD5;
pub const UI_MEM_RES_FREE: u32 = 0x1010_EC01;

/// Zephyr filesystem APIs (`/NOR:/` writable FAT12 `udisk` partition).
pub const FS_OPEN: u32 = 0x100A_5F15;
pub const FS_CLOSE: u32 = 0x100A_60AD;
pub const FS_READ: u32 = 0x100A_60F9;
pub const FS_WRITE: u32 = 0x100A_6145;
pub const FS_SEEK: u32 = 0x100A_6191;
pub const FS_SYNC: u32 = 0x100A_622B;
pub const FS_UNLINK: u32 = 0x100A_65C5;
pub const FS_STAT: u32 = 0x100A_667D;

pub const FS_O_READ: u8 = 1;
pub const FS_O_WRITE: u8 = 2;
pub const FS_O_CREATE: u8 = 0x10;

/// Verified SDFS font strings already present in stock `11.0.0.57` flash.
pub const FONT_PATH_32: u32 = 0x1015_B604; // "/NOR:A/font32.font"

/// Physical side button & touch controller devices.
pub const DEV_ONOFFKEY: u32 = 0x1014_9E00;
pub const DEV_CST820: u32 = 0x1014_9F00;
pub const DEV_CHSC1716: u32 = 0x1014_9EE0;

/// STK8321 3-axis accelerometer (`I2CMT_0`, I2C `0x1F`) & live XYZ SRAM buffer.
pub const DEV_I2CMT_0: u32 = 0x1014_9CE0;
pub const DESC_STK8321: u32 = 0x1015_397C;
pub const PROP_DISPATCH_GET: u32 = 0x1008_7B11;
pub const PROP_ACCEL_GET: u32 = 0x1008_6D15;
pub const ACCEL_XYZ_SRAM: u32 = 0x1801_F0F8;

/// VC9202 optical PPG (`I2CMT_1`, I2C `0x33`, GPIO63 IRQ) & HR state/getter.
pub const DEV_I2CMT_1: u32 = 0x1014_9CC0;
pub const DESC_VC9202: u32 = 0x1015_3ABC;
pub const SET_HR_FLAG: u32 = 0x1008_56A9;
pub const HR_FLAG_SRAM: u32 = 0x1801_F0F4;
pub const PROP_HR_GET: u32 = 0x1008_6069;

/// Motor PWM, power manager, BLE channel, mic recorder & SPI NOR flash.
pub const DEV_PWM: u32 = 0x1014_9E60;
pub const DEV_MOTOR: u32 = 0x1014_9F20;
pub const MOTOR_VIBRATE: u32 = 0x100A_012D;
pub const DEV_SPI_FLASH: u32 = 0x1014_9BC0;

pub const POWER_GET_CHARGE_STATUS: u32 = 0x1013_E5DD;
pub const POWER_GET_BAT_VOL_UV: u32 = 0x1013_E5E3;
pub const POWER_GET_BAT_CAPACITY: u32 = 0x1013_E5D7;
pub const PCM_RECORDER_START: u32 = 0x100D_EB69;

pub const BLE_DISPATCH_CALL: u32 = 0x1008_D268;
pub const BLE_READ_PAYLOAD: u32 = 0x1008_8ED9;
pub const BLE_SEND_DATA: u32 = 0x1008_8F29;
