#![no_std]
#![no_main]

//! Stage 6 proof-of-life: standalone, zero-OEM bare-metal blank-canvas OS kernel for
//! CMF Watch Pro 1 (`ATS3085C` Cortex-M4F).
//!
//! Boots directly from XIP `0x10000200` inside `wp1-startup-probe` QEMU with ZERO stock
//! firmware bytes, initializes `UART_0` (`0x40038000`) AND the real ATS3085C QSPI LCDC +
//! ICNA3310 AMOLED hardware registers (`0x40064000`, DMA1 `0x4001C200`), paints a full
//! 410x502 RGB565 blank-canvas geometric grid directly to the panel, and enters `wfi`.
//! Never flash to a sealed daily watch (donor hardware only).

use core::arch::asm;
use core::panic::PanicInfo;
use core::ptr::write_volatile;

const INITIAL_SP: u32 = 0x0101_0000;
const SCREEN_W: usize = 410;
const SCREEN_H: usize = 502;
const PANEL_COL_OFFSET: u32 = 44;

// ATS3085C hardware MMIO registers verified from wp1-startup-probe & 11.0.0.57 boot recon.
const UART0_CTL: *mut u32 = 0x4003_8000 as *mut u32;
const UART0_TX: *mut u32 = 0x4003_8008 as *mut u32;

const DMA1_CTL: *mut u32 = 0x4001_C200 as *mut u32;
const DMA1_SRC: *mut u32 = 0x4001_C208 as *mut u32;

const LCDC_SIZE: *mut u32 = 0x4006_4008 as *mut u32;
const LCDC_DATA: *mut u32 = 0x4006_4020 as *mut u32;
const LCDC_CTL: *mut u32 = 0x4006_402C as *mut u32;
const LCDC_CMD: *mut u32 = 0x4006_4034 as *mut u32;

/// Contiguous RGB565 framebuffer in ATS3085C RAM (`410 * 502 * 2 = 411,640` bytes).
const FB_ADDR: u32 = 0x1800_0000;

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

fn panel_cmd(cmd: u8, value: u32) {
    unsafe {
        write_volatile(LCDC_CTL, 0x1000_0000);
        write_volatile(LCDC_CMD, (cmd as u32) << 8);
        write_volatile(LCDC_DATA, value);
    }
}

fn render_blank_canvas_frame() {
    // Pure white Swiss-grid canvas with muted pastel sage/sky geometric bands (RGB565).
    const WHITE: u16 = 0xFFFF;
    const GRID_LINE: u16 = 0xE73C;    // subtle #E4E6E4 hairline
    const PASTEL_SAGE: u16 = 0xAF35;  // desaturated pastel sage #A8E4A8
    const PASTEL_SKY: u16 = 0xAE7E;   // desaturated pastel sky #A8CEF0
    const CHARCOAL: u16 = 0x2124;     // crisp dark bar #202420

    let fb = FB_ADDR as *mut u16;
    for y in 0..SCREEN_H {
        let row_base = y * SCREEN_W;
        for x in 0..SCREEN_W {
            let color = if (40..120).contains(&y) && (36..374).contains(&x) {
                PASTEL_SAGE
            } else if (148..292).contains(&y) && (36..374).contains(&x) {
                PASTEL_SKY
            } else if (320..364).contains(&y) && (36..374).contains(&x) {
                CHARCOAL
            } else if x % 40 == 0 || y % 40 == 0 {
                GRID_LINE
            } else {
                WHITE
            };
            unsafe { write_volatile(fb.add(row_base + x), color) };
        }
    }

    // Wake ICNA3310 AMOLED panel, set full brightness and 410x502 window (col offset 44).
    panel_cmd(0xFE, 0);
    panel_cmd(0x11, 0);
    panel_cmd(0x29, 0);
    panel_cmd(0x51, 255);
    panel_cmd(0x2A, (PANEL_COL_OFFSET << 16) | (PANEL_COL_OFFSET + (SCREEN_W as u32) - 1));
    panel_cmd(0x2B, (SCREEN_H as u32) - 1);

    // DMA1 -> QSPI LCDC full-frame RGB565 transfer.
    unsafe {
        write_volatile(LCDC_SIZE, (((SCREEN_H as u32) - 1) << 16) | ((SCREEN_W as u32) - 1));
        write_volatile(DMA1_CTL, 0x0000_9600);
        write_volatile(DMA1_SRC, FB_ADDR);
        write_volatile(LCDC_CTL, 0x8000_0000);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn reset_handler() -> ! {
    unsafe { write_volatile(UART0_CTL, 0x0000_0003) };
    uart_write_bytes(b"\n[WP1-BLANK-OS] ATS3085C Cortex-M4F booted (zero OEM code)\n");
    render_blank_canvas_frame();
    uart_write_bytes(b"[WP1-BLANK-OS] 410x502 ICNA3310 RGB565 frame presented via DMA1+LCDC\n");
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
