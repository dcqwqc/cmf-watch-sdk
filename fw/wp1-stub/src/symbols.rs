//! Verified CMF Watch Pro 1 (D395 / 11.0.0.57) stock firmware symbol addresses.
//! Every address here is documented in `docs/recon-wp1.md`.
#![allow(dead_code)]

pub const SCREEN_WIDTH: u16 = 410;
pub const SCREEN_HEIGHT: u16 = 502;

/// Appended XIP flash origin directly after stock `app.bin` (`0x19B880` bytes).
pub const STUB_ORIGIN: u32 = 0x1019_B880;
pub const STUB_MAX_BYTES: u32 = 0x4780;

/// Free custom view ID reserved for WP1 Custom Apps (lazy-entry only; never runs at boot).
pub const CUSTOM_VIEW_ID: u16 = 0x00F0;

/// Stock view table (`0x10037198..0x10037BE8`, 110 x 24-byte records).
pub const VIEW_TABLE_START: u32 = 0x1003_7198;
pub const VIEW_TABLE_END: u32 = 0x1003_7BE8;
pub const VIEW_GET_DATA: u32 = 0x1011_4269;
pub const APPLIST_VIEW_PROC: u32 = 0x1005_4A71;
pub const CALC_VIEW_PROC: u32 = 0x1007_FDBD;

/// Display & LVGL 8.x entry points (Thumb bit set).
pub const DEV_DE_ACTS: u32 = 0x1014_9D80;
pub const DEV_LCDC_ACTS: u32 = 0x1014_9DA0;
pub const DEV_ICNA3310: u32 = 0x1014_9EA0;
pub const LV_DISP_GET_SCR_ACT: u32 = 0x100B_BAC9;
pub const LV_DISP_GET_LAYER_TOP: u32 = 0x100B_BB31;
pub const LV_OBJ_ADD_EVENT_CB: u32 = 0x100B_BD91;
pub const LV_EVENT_GET_INDEV: u32 = 0x100B_BDE9;
pub const LV_OBJ_CREATE: u32 = 0x100B_D6AD;
pub const LV_OBJ_SET_SIZE: u32 = 0x1013_77FD;
pub const LV_OBJ_ALIGN: u32 = 0x1013_7855;
pub const LV_LABEL_SET_TEXT: u32 = 0x100C_DCBD;
pub const LV_TIMER_DEL: u32 = 0x100C_ACC9;
pub const APP_MEM_MALLOC: u32 = 0x1013_DE53;
pub const APP_MEM_FREE: u32 = 0x1013_DE57;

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

/// Motor PWM & SPI NOR flash.
pub const DEV_PWM: u32 = 0x1014_9E60;
pub const DEV_MOTOR: u32 = 0x1014_9F20;
pub const DEV_SPI_FLASH: u32 = 0x1014_9BC0;
