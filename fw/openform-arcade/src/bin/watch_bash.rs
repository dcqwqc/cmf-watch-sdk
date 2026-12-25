#![no_std]
#![no_main]

//! Standalone hyper-optimized pure B&W Watch Bash for CMF Watch Pro 1.

#[path = "../shell.rs"]
mod shell;

use core::ffi::c_void;
use core::panic::PanicInfo;
use openform_arcade_core::watch_bash::WatchBash;
use shell::api::{Obj, Wp1Api};

#[unsafe(no_mangle)]
#[unsafe(link_section = ".entry")]
pub extern "C" fn app_main(
    api_ptr: *const Wp1Api,
    root: Obj,
    msg_id: u8,
    _msg_data: *mut u8,
    app_ctx: *mut *mut c_void,
) -> i32 {
    shell::run_entry(WatchBash::new, api_ptr, root, msg_id, app_ctx)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
