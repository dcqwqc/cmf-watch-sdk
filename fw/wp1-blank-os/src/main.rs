#![no_std]
#![no_main]

//! Stage 6 proof-of-life: standalone, zero-OEM bare-metal blank-canvas kernel for
//! CMF Watch Pro 1 (`ATS3085C` Cortex-M4F).
//!
//! Boots directly from XIP `0x10000200` inside `wp1-startup-probe` QEMU with ZERO stock
//! firmware bytes, initializes `UART_0` (`0x40038000`), announces its hardware profile, and
//! enters low-power `wfi`. Never flash to a sealed daily watch (donor hardware only).

use core::arch::asm;
use core::panic::PanicInfo;
use core::ptr::write_volatile;

const INITIAL_SP: u32 = 0x0101_0000;
const UART0_CTL: *mut u32 = 0x4003_8000 as *mut u32;
const UART0_TX: *mut u32 = 0x4003_8008 as *mut u32;

/// 512-byte Actions ACTH image header at `0x10000000` (payload size & checksums finalized by `fix_acth`).
#[repr(C)]
pub struct ActhHeader {
    magic: [u8; 8],
    load_addr: u32,
    name: [u8; 8],
    entry: unsafe extern "C" fn() -> !,
    img_size: u32,
    img_chksum: u32,
    hdr_chksum: u32,
    hdr_size: u16,
    _pad: [u8; 474],
}

unsafe impl Sync for ActhHeader {}

#[used]
#[unsafe(link_section = ".acth_header")]
pub static ACTH_HEADER: ActhHeader = ActhHeader {
    magic: *b"ACTHHTCA",
    load_addr: 0x1000_0000,
    name: *b"wp1os\0\0\0",
    entry: reset_handler,
    img_size: 0,
    img_chksum: 0,
    hdr_chksum: 0,
    hdr_size: 0x0200,
    _pad: [0; 474],
};

#[repr(C)]
pub union Vector {
    handler: unsafe extern "C" fn() -> !,
    reserved: u32,
}

unsafe impl Sync for Vector {}

#[used]
#[unsafe(link_section = ".vector_table")]
pub static VECTOR_TABLE: [Vector; 16] = [
    Vector { reserved: INITIAL_SP },
    Vector { handler: reset_handler },
    Vector { handler: default_trap }, // NMI
    Vector { handler: default_trap }, // HardFault
    Vector { handler: default_trap }, // MemManage
    Vector { handler: default_trap }, // BusFault
    Vector { handler: default_trap }, // UsageFault
    Vector { reserved: 0 },
    Vector { reserved: 0 },
    Vector { reserved: 0 },
    Vector { reserved: 0 },
    Vector { handler: default_trap }, // SVCall
    Vector { reserved: 0 },
    Vector { reserved: 0 },
    Vector { handler: default_trap }, // PendSV
    Vector { handler: default_trap }, // SysTick
];

fn uart_write_bytes(msg: &[u8]) {
    for &b in msg {
        unsafe { write_volatile(UART0_TX, u32::from(b)) };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn reset_handler() -> ! {
    unsafe { write_volatile(UART0_CTL, 0x0000_0003) };
    uart_write_bytes(b"\n[WP1-BLANK-OS] ATS3085C Cortex-M4F booted (zero OEM code)\n");
    uart_write_bytes(b"[WP1-BLANK-OS] Panel=410x502 ICNA3310 | NOR=32MiB | Accel=STK8321@0x1F | PPG=VC9202@0x33\n");
    uart_write_bytes(b"[WP1-BLANK-OS] Stage 6 blank-canvas kernel ready\n");
    loop {
        unsafe { asm!("wfi", options(nomem, nostack)) };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn default_trap() -> ! {
    uart_write_bytes(b"[WP1-BLANK-OS] EXCEPTION TRAP\n");
    loop {
        unsafe { asm!("wfi", options(nomem, nostack)) };
    }
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    uart_write_bytes(b"[WP1-BLANK-OS] PANIC\n");
    loop {}
}
