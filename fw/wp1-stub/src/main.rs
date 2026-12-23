#![no_std]
#![no_main]

//! Minimal clean-room stub for CMF Watch Pro 1 (D395 / `11.0.0.57`).
//!
//! Appended at `0x1019B880` inside the `fw0_sys` partition tail (`0x4780` B budget).
//! Safety design: lazy-entry only — stock Zephyr, watch face, and BLE OTA (`ota_view`)
//! boot completely unmodified; custom code executes only when `wp1_view_proc` is entered.

mod symbols;

use core::panic::PanicInfo;

pub const VIEW_NAME: [u8; 13] = *b"wp1_app_view\0";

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
}

unsafe impl Sync for StubHeader {}

#[used]
#[unsafe(link_section = ".header")]
pub static HEADER: StubHeader = StubHeader {
    magic: *b"WP1S",
    version: 1,
    screen_w: symbols::SCREEN_WIDTH,
    screen_h: symbols::SCREEN_HEIGHT,
    custom_view_id: symbols::CUSTOM_VIEW_ID,
    reserved: 0,
    view_proc: wp1_view_proc,
    view_name: &VIEW_NAME,
    read_accel_xyz: wp1_read_accel_xyz,
    set_hr_enabled: wp1_set_hr_enabled,
};

/// Lazy-entry view callback scaffold for view `0x00F0`.
/// Next milestone wires `/NOR:/wp1apps/loader.bin` dispatch + Crash Guard here.
#[unsafe(no_mangle)]
pub extern "C" fn wp1_view_proc(_view_id: u16, msg_id: u8, _msg_data: *mut u8) -> i32 {
    match msg_id {
        2 | 3 | 4 | 5 | 7 | 8 => 0,
        _ => 0,
    }
}

/// Reads the live STK8321 3-axis accelerometer floats via stock `prop 0x2A` (`0x10086D15`).
#[unsafe(no_mangle)]
pub extern "C" fn wp1_read_accel_xyz(out: *mut [f32; 3]) -> i32 {
    if out.is_null() {
        return -22;
    }
    let getter: extern "C" fn(*mut [f32; 3]) -> i32 =
        unsafe { core::mem::transmute(symbols::PROP_ACCEL_GET as usize) };
    getter(out)
}

/// Toggles VC9202 heart-rate measurement via stock `set_hr_flag` (`0x100856A9`).
#[unsafe(no_mangle)]
pub extern "C" fn wp1_set_hr_enabled(enable: u32) {
    let setter: extern "C" fn(u32) =
        unsafe { core::mem::transmute(symbols::SET_HR_FLAG as usize) };
    setter(if enable != 0 { 1 } else { 0 });
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
