#![no_std]
#![no_main]

//! Relocatable loader scaffold for CMF Watch Pro 1 (D395 / `11.0.0.57`).
//!
//! Linked at `ORIGIN = 0` with `--emit-relocs` and `+no-movt` so `wp1-stub` can load
//! it into UI memory on demand from `/NOR:/wp1apps/`.

mod api;

use api::{AccelSample, HrSummary, Wp1Api};
use core::panic::PanicInfo;

extern "C" fn api_read_accel(out: *mut AccelSample) -> i32 {
    if out.is_null() {
        return -22;
    }
    let getter: extern "C" fn(*mut AccelSample) -> i32 =
        unsafe { core::mem::transmute(api::PROP_ACCEL_GET as usize) };
    getter(out)
}

extern "C" fn api_set_hr_enabled(enable: u32) {
    let setter: extern "C" fn(u32) =
        unsafe { core::mem::transmute(api::SET_HR_FLAG as usize) };
    setter(if enable != 0 { 1 } else { 0 });
}

extern "C" fn api_read_hr(out: *mut HrSummary) -> i32 {
    if out.is_null() {
        return -22;
    }
    let getter: extern "C" fn(*mut *const u8) -> i32 =
        unsafe { core::mem::transmute(api::PROP_HR_GET as usize) };
    let mut rec_ptr: *const u8 = core::ptr::null();
    if getter(&mut rec_ptr) < 0 || rec_ptr.is_null() {
        return -5;
    }
    unsafe {
        (*out).rest = *rec_ptr.add(0x120);
        (*out).min = *rec_ptr.add(0x121);
        (*out).max = *rec_ptr.add(0x122);
        (*out).current = *rec_ptr.add(0x123);
        (*out).valid_num = core::ptr::read_unaligned(rec_ptr.add(0x124) as *const u16);
    }
    0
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
};

/// Relocatable entry point placed at offset 0 (`.entry`).
#[unsafe(no_mangle)]
#[unsafe(link_section = ".entry")]
pub extern "C" fn loader_main(_view_id: u16, msg_id: u8, _msg_data: *mut u8) -> i32 {
    match msg_id {
        2 | 3 | 4 | 5 | 7 | 8 => 0,
        _ => 0,
    }
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
