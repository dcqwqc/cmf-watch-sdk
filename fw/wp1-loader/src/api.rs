//! Hardware API definitions exposed by `wp1-loader` to installable WP1 apps.
#![allow(dead_code)]

pub const WP1_LOADER_MAGIC: [u8; 4] = *b"WP1L";
pub const WP1_ABI_MAJOR: u16 = 1;
pub const WP1_ABI_MINOR: u16 = 0;

pub const SCREEN_WIDTH: u16 = 410;
pub const SCREEN_HEIGHT: u16 = 502;

/// Stock `11.0.0.57` addresses verified in `docs/recon-wp1.md`.
pub const LV_DISP_GET_SCR_ACT: u32 = 0x100B_BAC9;
pub const LV_OBJ_CREATE: u32 = 0x100B_D6AD;
pub const LV_OBJ_SET_SIZE: u32 = 0x1013_77FD;
pub const LV_OBJ_ALIGN: u32 = 0x1013_7855;
pub const LV_OBJ_ADD_EVENT_CB: u32 = 0x100B_BD91;
pub const LV_LABEL_SET_TEXT: u32 = 0x100C_DCBD;
pub const PROP_ACCEL_GET: u32 = 0x1008_6D15;
pub const SET_HR_FLAG: u32 = 0x1008_56A9;
pub const PROP_HR_GET: u32 = 0x1008_6069;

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
}

#[repr(C)]
pub struct Wp1Api {
    pub magic: [u8; 4],
    pub abi_major: u16,
    pub abi_minor: u16,
    pub width: u16,
    pub height: u16,
    pub read_accel: extern "C" fn(*mut AccelSample) -> i32,
    pub set_hr_enabled: extern "C" fn(u32),
    pub read_hr: extern "C" fn(*mut HrSummary) -> i32,
}
