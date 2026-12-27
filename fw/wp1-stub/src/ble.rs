//! Clean-room WP1 BLE custom channel hook (`c1 = 0xFFFF`, `c2 = 0x90A0..=0x90FF`, ABI 1.2).
//!
//! Security model (aligned with OpenForm threat model — zero plaintext leaks, RAM-upgradable crypto):
//! - Paired watch (`K1 != 0`):
//!   - Plaintext `CMD_INFO` (`0x90A0`, `len == 0`) returns ONLY `"WP1B"`, ABI `1.2`, and `flags`
//!     (`auth_required | core_present | safe_mode`) — zero battery, HR, accel, or slot telemetry.
//!   - Authenticated `CMD_INFO` (`len > 0`) and ALL commands `0x90A1..=0x90FF` require both
//!     `K1 != 0` and `SESSION_KEY != 0` plus stock ROM AES-128-CBC + PKCS#7 + CRC-32 (`0x1008980D`).
//!   - `W1HK.on_ble` gets first refusal on `0x90A1..=0x90FF` (except `CMD_DELETE(SLOT_SAFE_MODE)`),
//!     allowing `/NOR:/WP1CORE.BIN` in RAM to layer ChaCha20-Poly1305 + monotonic counters + QR keys
//!     without ever flashing firmware again.

use crate::symbols;
use core::ffi::c_void;
use core::mem::transmute;

pub const CMD_INFO: u16 = 0x90A0;
pub const CMD_PUSH: u16 = 0x90A1;
pub const CMD_DELETE: u16 = 0x90A2;
pub const CMD_MOTOR: u16 = 0x90A3;
pub const CMD_OPEN: u16 = 0x90A4;
pub const CMD_MSG: u16 = 0x90A5;
pub const CMD_MAX: u16 = 0x90FF;

const SLOT_LOADER: u8 = 0xFF;
const SLOT_CLEAR_GUARDS: u8 = 0xFE;
const SLOT_SAFE_MODE: u8 = 0xFD;
const SLOT_CORE: u8 = 0xFC;
const MAX_CHUNK: usize = 240;
const MAX_SLOT_BYTES: u32 = 0x20000;

macro_rules! stock {
    ($addr:expr, fn($($t:ty),*) -> $r:ty) => {
        unsafe { transmute::<usize, extern "C" fn($($t),*) -> $r>($addr as usize) }
    };
}

#[inline(never)]
pub(crate) fn keyed(addr: u32) -> bool {
    let p = addr as *const u8;
    let mut acc = 0u8;
    for i in 0..16 {
        acc |= unsafe { core::ptr::read_volatile(p.add(i)) };
    }
    acc != 0
}

#[inline(always)]
fn memcpy(dst: *mut u8, src: *const u8, len: usize) {
    unsafe { crate::wp1_memcpy(dst, src, len) };
}

#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wp1_ble_default() {
    core::arch::naked_asm!("mov r2, r5", "b.w {c}", c = sym wp1_ble_c)
}

extern "C" fn wp1_ble_c(buf: *mut u8, len: u32, frame: *const u8) -> i32 {
    let rc = stock!(symbols::BLE_READ_PAYLOAD, fn(*mut u8, u32) -> i32)(buf, len);
    if rc != 0 {
        return rc;
    }
    let cmd_id = unsafe { core::ptr::read_unaligned(frame.add(9) as *const u16) };
    if cmd_id < CMD_INFO || cmd_id > CMD_MAX {
        return 0;
    }
    let mut pkt = core::mem::MaybeUninit::<[u8; 11 + 80]>::uninit();
    let pp = pkt.as_mut_ptr() as *mut u8;
    let n = wp1_ble_handle(cmd_id, buf as *const u8, len, unsafe { pp.add(11) }, 80);
    if n > 0 {
        let blen = n as usize;
        unsafe {
            *pp = 0xF5;
            core::ptr::write_unaligned(pp.add(1) as *mut u16, (blen as u16).to_be());
            core::ptr::write_unaligned(pp.add(3) as *mut u16, 0xFFFF);
            let mut w57 = core::ptr::read_unaligned(frame.add(5) as *const u32);
            core::arch::asm!("rev16 {0}, {0}", inout(reg) w57, options(pure, nomem, nostack));
            core::ptr::write_unaligned(pp.add(5) as *mut u32, w57);
            core::ptr::write_unaligned(pp.add(9) as *mut u16, cmd_id.to_be());
        }
        let _ = stock!(symbols::BLE_SEND_DATA, fn(*const u8, u32) -> i32)(pp, (11 + blen) as u32);
    }
    0
}

/// Unified BLE command processor (live `wp1_ble_c` + QEMU GDB testable).
#[unsafe(no_mangle)]
pub extern "C" fn wp1_ble_handle(
    cmd_id: u16,
    payload: *const u8,
    len: u32,
    out: *mut u8,
    out_cap: u32,
) -> i32 {
    let cap = (out_cap as usize).min(80);
    let paired = keyed(symbols::WEWEAR_AUTHKEY_K1);
    let (mut p_in, mut p_len) = (payload, (len as usize).min(496));
    let enc = paired && (cmd_id != CMD_INFO || p_len > 0);

    if enc {
        let mut pt_len: u16 = 0;
        let pt = if keyed(symbols::WEWEAR_SESSION_KEY) && p_len >= 16 && (p_len & 15) == 0 {
            stock!(
                symbols::WEWEAR_DECRYPT,
                fn(*mut u16, *const u8, u16, *const u8) -> *mut u8
            )(
                &mut pt_len,
                p_in,
                p_len as u16,
                symbols::WEWEAR_SESSION_KEY as *const u8,
            )
        } else {
            core::ptr::null_mut()
        };
        if pt.is_null() || pt_len == 0 {
            return write_status(out, -13) as i32;
        }
        p_in = pt as *const u8;
        p_len = (pt_len as usize).min(496);
    }

    let n = handle_command(cmd_id, p_in, p_len, out, cap.min(64), paired, enc);
    if n == 0 || !enc {
        return n as i32;
    }

    let mut ct_len: u16 = 0;
    let ct = stock!(
        symbols::WEWEAR_ENCRYPT,
        fn(*mut u16, *const u8, u16, *const u8) -> *mut u8
    )(
        &mut ct_len,
        out,
        n as u16,
        symbols::WEWEAR_SESSION_KEY as *const u8,
    );
    if ct.is_null() {
        return 0;
    }
    let out_n = (ct_len as usize).min(cap);
    memcpy(out, ct as *const u8, out_n);
    out_n as i32
}

#[inline(never)]
fn handle_command(
    cmd_id: u16,
    p: *const u8,
    len: usize,
    out: *mut u8,
    out_cap: usize,
    paired: bool,
    enc: bool,
) -> usize {
    if cmd_id == CMD_INFO {
        return cmd_info(out, paired, paired && !enc);
    }
    let is_safe_escape = cmd_id == CMD_DELETE && len > 0 && unsafe { *p } == SLOT_SAFE_MODE;
    let hk = crate::hooks();
    if !is_safe_escape && hk.safe_mode == 0 {
        if let Some(cb) = hk.on_ble {
            let r = cb(cmd_id, p, len as u32, out, out_cap as u32);
            if r > 0 {
                return (r as usize).min(out_cap);
            }
            if r < 0 {
                return write_status(out, r as i8);
            }
        }
    }

    let status = match cmd_id {
        CMD_PUSH => cmd_push(p, len),
        CMD_DELETE => cmd_delete(p, len),
        CMD_MOTOR => {
            if len < 2 {
                -22
            } else if stock!(symbols::MOTOR_VIBRATE, fn(*const c_void, u32, u32) -> i32)(
                symbols::DEV_MOTOR as *const c_void,
                unsafe { *p } as u32,
                unsafe { *p.add(1) } as u32,
            ) == 0
            {
                0
            } else {
                -5
            }
        }
        CMD_OPEN => {
            let vid = if len >= 2 {
                unsafe { core::ptr::read_unaligned(p as *const u16) }
            } else {
                symbols::CUSTOM_VIEW_ID
            };
            let _ = stock!(symbols::VIEW_STACK_PUSH_VIEW, fn(u16, *const c_void) -> i32)(
                vid,
                core::ptr::null(),
            );
            0
        }
        CMD_MSG => return cmd_msg(p, len, out, out_cap),
        _ => return 0,
    };
    write_status(out, status)
}

#[inline(never)]
fn write_status(out: *mut u8, status: i8) -> usize {
    unsafe { core::ptr::write_unaligned(out as *mut u32, 0x0031_5057u32 | ((status as u8 as u32) << 24)) };
    4
}

fn cmd_info(out: *mut u8, paired: bool, scrub: bool) -> usize {
    let hk = crate::hooks();
    let flags: u8 = (paired as u8)
        | ((crate::fs_exists(crate::CORE_PATH) as u8) << 1)
        | (hk.safe_mode << 2);

    unsafe { crate::wp1_memset(out, 0, 32) };
    let mut w1 = 1u32 | (2 << 8);
    let mut w3 = (flags as u32) << 16;

    if !scrub {
        let pct = stock!(symbols::POWER_GET_BAT_CAPACITY, fn() -> i32)() as u8;
        let mv = (stock!(symbols::POWER_GET_BAT_VOL_UV, fn() -> i32)() as u32 / 1000) as u16;
        let chg = (stock!(symbols::POWER_GET_CHARGE_STATUS, fn() -> i32)() == 3) as u8;
        let hr_on = unsafe { core::ptr::read_volatile(symbols::HR_FLAG_SRAM as *const u8) & 1 };
        let loader_ok = crate::fs_exists(crate::LOADER_PATH) as u8;

        let mut mask = 0u16;
        let mut pbuf = core::mem::MaybeUninit::<[u8; 20]>::uninit();
        for slot in 0u8..16 {
            if crate::fs_exists(target_path(slot, pbuf.as_mut_ptr() as *mut u8)) {
                mask |= 1u16 << slot;
            }
        }

        let mut xyz = [0.0f32; 3];
        let _ = crate::wp1_read_accel_xyz(&mut xyz);

        let mut rec_ptr: *const u8 = core::ptr::null();
        let (bpm, valid) = if stock!(symbols::PROP_HR_GET, fn(*mut *const u8) -> i32)(&mut rec_ptr) >= 0 && !rec_ptr.is_null() {
            unsafe { (*rec_ptr.add(0x123), core::ptr::read_unaligned(rec_ptr.add(0x124) as *const u16)) }
        } else {
            (0, 0)
        };

        w1 |= ((pct as u32) << 16) | ((chg as u32) << 24);
        w3 |= mask as u32;
        unsafe {
            let w = out as *mut u32;
            core::ptr::write_unaligned(w.add(2), (mv as u32) | ((hr_on as u32) << 16) | ((loader_ok as u32) << 24));
            core::ptr::write_unaligned(w.add(4), xyz[0].to_bits());
            core::ptr::write_unaligned(w.add(5), xyz[1].to_bits());
            core::ptr::write_unaligned(w.add(6), xyz[2].to_bits());
            core::ptr::write_unaligned(w.add(7), (bpm as u32) | ((valid as u32) << 16));
        }
    }

    unsafe {
        let w = out as *mut u32;
        core::ptr::write_unaligned(w, 0x4231_5057);
        core::ptr::write_unaligned(w.add(1), w1);
        core::ptr::write_unaligned(w.add(3), w3);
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
    if dlen > MAX_CHUNK || offset > MAX_SLOT_BYTES - dlen as u32 {
        return -22;
    }
    let mut pbuf = core::mem::MaybeUninit::<[u8; 20]>::uninit();
    let path = target_path(slot, pbuf.as_mut_ptr() as *mut u8);
    if path.is_null() {
        return -22;
    }
    crate::fs_write_file(path, offset, unsafe { core::slice::from_raw_parts(p.add(6), dlen) }, flags)
}

fn cmd_delete(p: *const u8, len: usize) -> i8 {
    if len == 0 {
        return -22;
    }
    let slot = unsafe { *p };
    let hk = crate::hooks();
    if slot == SLOT_CLEAR_GUARDS {
        crate::fs_unlink(crate::GUARD_PATH);
        crate::fs_unlink(crate::CORE_GUARD_PATH);
        crate::fs_unlink(b"/NOR:/WP1APP.FLG\0".as_ptr());
        hk.safe_mode = 0;
        return 0;
    }
    if slot == SLOT_SAFE_MODE {
        hk.safe_mode = 1;
        return 0;
    }
    let mut pbuf = core::mem::MaybeUninit::<[u8; 20]>::uninit();
    let path = target_path(slot, pbuf.as_mut_ptr() as *mut u8);
    if path.is_null() {
        return -22;
    }
    crate::fs_unlink(path);
    0
}

fn cmd_msg(p: *const u8, len: usize, out: *mut u8, out_cap: usize) -> usize {
    if len == 0 {
        return write_status(out, -22);
    }
    let hk = crate::hooks();
    match unsafe { *p } {
        0x01 => {
            let mlen = len - 1;
            if mlen > MAX_CHUNK {
                return write_status(out, -22);
            }
            memcpy(hk.inbox.as_mut_ptr(), unsafe { p.add(1) }, mlen);
            hk.inbox_len = mlen as u16;
            write_status(out, 0)
        }
        0x02 => {
            unsafe { core::ptr::write_unaligned(out as *mut u32, 0x4D31_5057) };
            let avail = (hk.outbox_len as usize).min(out_cap - 4).min(60);
            memcpy(unsafe { out.add(4) }, hk.outbox.as_ptr(), avail);
            4 + avail
        }
        0x03 => {
            hk.inbox_len = 0;
            hk.outbox_len = 0;
            write_status(out, 0)
        }
        _ => write_status(out, -22),
    }
}

#[inline(never)]
fn target_path(slot: u8, buf: *mut u8) -> *const u8 {
    if slot == SLOT_LOADER {
        crate::LOADER_PATH
    } else if slot == SLOT_CORE {
        crate::CORE_PATH
    } else if slot < 16 {
        memcpy(buf, b"/NOR:/WP1A00.BIN\0".as_ptr(), 17);
        let d10 = (slot >= 10) as u8;
        unsafe {
            *buf.add(10) = b'0' + d10;
            *buf.add(11) = b'0' + slot - d10 * 10;
        }
        buf
    } else {
        core::ptr::null()
    }
}
