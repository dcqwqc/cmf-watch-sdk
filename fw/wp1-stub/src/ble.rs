//! Clean-room WP1 BLE custom channel hook (`c1 = 0xFFFF`, `c2 = 0x90A0..=0x90A5`).
//!
//! Replaces `bl 0x10088ED8` (`wewear_ble_read_payload`) at `0x1008D268` in `wewear_ble_dispatcher`.
//! Preserves stock payload consumption and zero-static XIP rules (all buffers live on the stack).

use crate::symbols;
use core::ffi::c_void;
use core::mem::transmute;

type FsFile = [u8; 0x2C];

pub const CMD_INFO: u16 = 0x90A0;
pub const CMD_PUSH: u16 = 0x90A1;
pub const CMD_DELETE: u16 = 0x90A2;
pub const CMD_MOTOR: u16 = 0x90A3;
pub const CMD_OPEN: u16 = 0x90A4;
pub const CMD_MSG: u16 = 0x90A5;

const SLOT_LOADER: u8 = 0xFF;
const SLOT_CLEAR_GUARDS: u8 = 0xFE;
const MAX_CHUNK: usize = 240;
const MAX_SLOT_BYTES: u32 = 0x20000;
const MSG_MAILBOX_MAX: usize = 240;

const MSG_INBOX_PATH: *const u8 = b"/NOR:/WP1MSG.IN\0".as_ptr();
const MSG_OUTBOX_PATH: *const u8 = b"/NOR:/WP1MSG.OUT\0".as_ptr();

macro_rules! stock {
    ($addr:expr, fn($($t:ty),*) -> $r:ty) => {
        unsafe { transmute::<usize, extern "C" fn($($t),*) -> $r>($addr as usize) }
    };
}

/// Naked trampoline replacing `bl 0x10088ED8` at `0x1008D268`.
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wp1_ble_default() {
    core::arch::naked_asm!("mov r2, r5", "b.w {c}", c = sym wp1_ble_c)
}

extern "C" fn wp1_ble_c(buf: *mut u8, len: u32, frame: *const u8) -> i32 {
    let rc = stock!(symbols::BLE_READ_PAYLOAD, fn(*mut u8, u32) -> i32)(buf, len);
    if rc != 0 || buf.is_null() || frame.is_null() {
        return rc;
    }
    let cmd_id = unsafe { core::ptr::read_unaligned(frame.add(9) as *const u16) };
    if cmd_id < CMD_INFO || cmd_id > CMD_MSG {
        return 0;
    }
    let mut reply = [0u8; 64];
    let n = handle_command(cmd_id, buf, (len as usize).min(512), reply.as_mut_ptr(), 64);
    if n > 0 {
        send_reply(frame, cmd_id, reply.as_ptr(), n);
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn wp1_ble_handle(cmd_id: u16, payload: *const u8, len: u32, out: *mut u8, out_cap: u32) -> i32 {
    if out.is_null() || out_cap < 4 {
        return -22;
    }
    let plen = if payload.is_null() { 0 } else { (len as usize).min(512) };
    handle_command(cmd_id, payload, plen, out, (out_cap as usize).min(64)) as i32
}

fn handle_command(cmd_id: u16, p: *const u8, len: usize, out: *mut u8, out_cap: usize) -> usize {
    let status = match cmd_id {
        CMD_INFO => return cmd_info(out, out_cap),
        CMD_PUSH => cmd_push(p, len),
        CMD_DELETE => cmd_delete(p, len),
        CMD_MOTOR => {
            if len < 2 {
                -22
            } else {
                let rc = stock!(symbols::MOTOR_VIBRATE, fn(*const c_void, u32, u32) -> i32)(
                    symbols::DEV_MOTOR as *const c_void,
                    unsafe { *p } as u32,
                    unsafe { *p.add(1) } as u32,
                );
                if rc == 0 { 0 } else { -5 }
            }
        }
        CMD_OPEN => {
            let _ = stock!(symbols::VIEW_STACK_PUSH_VIEW, fn(u16, *const c_void) -> i32)(
                symbols::CUSTOM_VIEW_ID,
                core::ptr::null(),
            );
            0
        }
        CMD_MSG => return cmd_msg(p, len, out, out_cap),
        _ => return 0,
    };
    write_status(out, out_cap, status)
}

fn write_status(out: *mut u8, out_cap: usize, status: i8) -> usize {
    if out_cap < 4 {
        return 0;
    }
    let word = 0x0031_5057u32 | ((status as u8 as u32) << 24);
    unsafe { core::ptr::write_unaligned(out as *mut u32, word) };
    4
}

fn cmd_info(out: *mut u8, out_cap: usize) -> usize {
    if out_cap < 32 {
        return 0;
    }
    let pct = stock!(symbols::POWER_GET_BAT_CAPACITY, fn() -> i32)().clamp(0, 100) as u8;
    let uv = stock!(symbols::POWER_GET_BAT_VOL_UV, fn() -> i32)().max(0) as u32;
    let mv = (uv / 1000).min(65535) as u16;
    let chg = (stock!(symbols::POWER_GET_CHARGE_STATUS, fn() -> i32)() == 3) as u8;
    let hr_on = unsafe { core::ptr::read_volatile(symbols::HR_FLAG_SRAM as *const u8) & 1 };
    let loader_ok = crate::fs_exists(crate::LOADER_PATH) as u8;

    let mut mask = 0u16;
    let mut pbuf = core::mem::MaybeUninit::<[u8; 20]>::uninit();
    for slot in 0u8..16 {
        let p = target_path(slot, pbuf.as_mut_ptr() as *mut u8);
        if crate::fs_exists(p) {
            mask |= 1u16 << slot;
        }
    }

    let mut xyz = [0.0f32; 3];
    let _ = crate::wp1_read_accel_xyz(&mut xyz);

    let mut rec_ptr: *const u8 = core::ptr::null();
    let hr_rc = stock!(symbols::PROP_HR_GET, fn(*mut *const u8) -> i32)(&mut rec_ptr);
    let (bpm, valid) = if hr_rc >= 0 && !rec_ptr.is_null() {
        unsafe { (*rec_ptr.add(0x123), core::ptr::read_unaligned(rec_ptr.add(0x124) as *const u16)) }
    } else {
        (0, 0)
    };

    unsafe {
        let w = out as *mut u32;
        core::ptr::write_unaligned(w, 0x4231_5057); // "WP1B"
        core::ptr::write_unaligned(w.add(1), 1 | (1 << 8) | ((pct as u32) << 16) | ((chg as u32) << 24));
        core::ptr::write_unaligned(w.add(2), (mv as u32) | ((hr_on as u32) << 16) | ((loader_ok as u32) << 24));
        core::ptr::write_unaligned(w.add(3), mask as u32);
        core::ptr::write_unaligned(w.add(4), xyz[0].to_bits());
        core::ptr::write_unaligned(w.add(5), xyz[1].to_bits());
        core::ptr::write_unaligned(w.add(6), xyz[2].to_bits());
        core::ptr::write_unaligned(w.add(7), (bpm as u32) | ((valid as u32) << 16));
    }
    32
}

fn cmd_push(p: *const u8, len: usize) -> i8 {
    if len < 6 {
        return -22;
    }
    let slot = unsafe { *p };
    let flags = unsafe { *p.add(1) };
    let offset = unsafe { core::ptr::read_unaligned(p.add(2) as *const u32) };
    let dlen = len - 6;
    if dlen > MAX_CHUNK {
        return -22;
    }
    match offset.checked_add(dlen as u32) {
        Some(end) if end <= MAX_SLOT_BYTES => {}
        _ => return -22,
    }
    let mut path_buf = core::mem::MaybeUninit::<[u8; 20]>::uninit();
    let path = target_path(slot, path_buf.as_mut_ptr() as *mut u8);
    if path.is_null() {
        return -22;
    }
    let data = unsafe { core::slice::from_raw_parts(p.add(6), dlen) };
    crate::fs_write_file(path, offset, data, flags)
}

fn cmd_delete(p: *const u8, len: usize) -> i8 {
    if len == 0 {
        return -22;
    }
    let slot = unsafe { *p };
    if slot == SLOT_CLEAR_GUARDS {
        crate::fs_unlink(crate::GUARD_PATH);
        crate::fs_unlink(b"/NOR:/WP1APP.FLG\0".as_ptr());
        return 0;
    }
    let mut path_buf = core::mem::MaybeUninit::<[u8; 20]>::uninit();
    let path = target_path(slot, path_buf.as_mut_ptr() as *mut u8);
    if path.is_null() {
        return -22;
    }
    crate::fs_unlink(path);
    0
}

fn cmd_msg(p: *const u8, len: usize, out: *mut u8, out_cap: usize) -> usize {
    if len == 0 {
        return write_status(out, out_cap, -22);
    }
    match unsafe { *p } {
        0x01 => {
            let mlen = len - 1;
            if mlen > MSG_MAILBOX_MAX {
                return write_status(out, out_cap, -22);
            }
            let msg = unsafe { core::slice::from_raw_parts(p.add(1), mlen) };
            let st = crate::fs_write_file(MSG_INBOX_PATH, 0, msg, 3);
            write_status(out, out_cap, st)
        }
        0x02 => {
            if out_cap < 4 {
                return 0;
            }
            unsafe { core::ptr::write_unaligned(out as *mut u32, 0x4D31_5057) }; // "WP1M"
            let mut file = core::mem::MaybeUninit::<FsFile>::uninit();
            if crate::fs_open(file.as_mut_ptr(), MSG_OUTBOX_PATH, symbols::FS_O_READ) < 0 {
                return 4;
            }
            let cap = (out_cap - 4).min(60);
            let n = stock!(symbols::FS_READ, fn(*mut FsFile, *mut u8, usize) -> i32)(
                file.as_mut_ptr(),
                unsafe { out.add(4) },
                cap,
            );
            crate::fs_close(file.as_mut_ptr());
            4 + (if n > 0 { n as usize } else { 0 })
        }
        0x03 => {
            crate::fs_unlink(MSG_INBOX_PATH);
            crate::fs_unlink(MSG_OUTBOX_PATH);
            write_status(out, out_cap, 0)
        }
        _ => write_status(out, out_cap, -22),
    }
}

fn target_path(slot: u8, buf: *mut u8) -> *const u8 {
    if slot == SLOT_LOADER {
        crate::LOADER_PATH
    } else if slot < 16 {
        let p = b"/NOR:/WP1A00.BIN\0";
        let _ = stock!(symbols::STOCK_MEMCPY, fn(*mut u8, *const u8, usize) -> *mut u8)(
            buf,
            p.as_ptr(),
            p.len(),
        );
        unsafe {
            *buf.add(10) = b'0' + (slot / 10);
            *buf.add(11) = b'0' + (slot % 10);
        }
        buf
    } else {
        core::ptr::null()
    }
}

fn send_reply(req_frame: *const u8, cmd_id: u16, body: *const u8, body_len: usize) {
    let mut pkt = core::mem::MaybeUninit::<[u8; 11 + 64]>::uninit();
    let n = body_len.min(64);
    let pp = pkt.as_mut_ptr() as *mut u8;
    unsafe {
        *pp = 0xF5;
        core::ptr::write_unaligned(pp.add(1) as *mut u16, (n as u16).to_be());
        core::ptr::write_unaligned(pp.add(3) as *mut u16, 0xFFFF);
        let w5 = core::ptr::read_unaligned(req_frame.add(5) as *const u16);
        let w7 = core::ptr::read_unaligned(req_frame.add(7) as *const u16);
        core::ptr::write_unaligned(pp.add(5) as *mut u16, w5.to_be());
        core::ptr::write_unaligned(pp.add(7) as *mut u16, w7.to_be());
        core::ptr::write_unaligned(pp.add(9) as *mut u16, cmd_id.to_be());
    }
    let _ = stock!(symbols::STOCK_MEMCPY, fn(*mut u8, *const u8, usize) -> *mut u8)(
        unsafe { pp.add(11) },
        body,
        n,
    );
    let _ = stock!(symbols::BLE_SEND_DATA, fn(*const u8, u32) -> i32)(pp, (11 + n) as u32);
}
