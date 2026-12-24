//! Clean-room WP1 BLE custom channel hook (`c1 = 0xFFFF`, `c2 = 0x90A0..=0x90A4`).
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
/// Hard per-slot write ceiling (128 KiB) so custom OS shells/apps fit while malformed BLE writes cannot exhaust /NOR:/.
const MAX_SLOT_BYTES: u32 = 0x20000;
const MSG_MAILBOX_MAX: usize = 240;

static MSG_INBOX_PATH: &[u8] = b"/NOR:/WP1MSG.IN\0";
static MSG_OUTBOX_PATH: &[u8] = b"/NOR:/WP1MSG.OUT\0";

macro_rules! stock {
    ($addr:expr, fn($($t:ty),*) -> $r:ty) => {
        unsafe { transmute::<usize, extern "C" fn($($t),*) -> $r>($addr as usize) }
    };
}

/// Naked trampoline replacing `bl 0x10088ED8` at `0x1008D268`.
/// On entry: `r0 = payload_buf (0x180D9864)`, `r1 = payload_len`, `r5 = 11-byte frame header`.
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
    if !(CMD_INFO..=CMD_MSG).contains(&cmd_id) {
        return 0;
    }
    let payload = unsafe { core::slice::from_raw_parts(buf, (len as usize).min(512)) };
    let mut reply = [0u8; 64];
    let n = handle_command(cmd_id, payload, &mut reply);
    if n > 0 {
        send_reply(frame, cmd_id, &reply[..n]);
    }
    0
}

/// Direct testable command handler (returns reply length in `out`, 0 on unsupported).
#[unsafe(no_mangle)]
pub extern "C" fn wp1_ble_handle(cmd_id: u16, payload: *const u8, len: u32, out: *mut u8, out_cap: u32) -> i32 {
    if out.is_null() || out_cap < 4 {
        return -22;
    }
    let inp = if payload.is_null() || len == 0 {
        &[][..]
    } else {
        unsafe { core::slice::from_raw_parts(payload, (len as usize).min(512)) }
    };
    let out_slice = unsafe { core::slice::from_raw_parts_mut(out, (out_cap as usize).min(64)) };
    handle_command(cmd_id, inp, out_slice) as i32
}

fn handle_command(cmd_id: u16, payload: &[u8], out: &mut [u8]) -> usize {
    match cmd_id {
        CMD_INFO => cmd_info(out),
        CMD_PUSH => {
            let status = cmd_push(payload);
            write_status(out, status)
        }
        CMD_DELETE => {
            let status = cmd_delete(payload);
            write_status(out, status)
        }
        CMD_MOTOR => {
            let status = cmd_motor(payload);
            write_status(out, status)
        }
        CMD_OPEN => {
            let _ = stock!(symbols::VIEW_STACK_PUSH_VIEW, fn(u16, *const c_void) -> i32)(
                symbols::CUSTOM_VIEW_ID,
                core::ptr::null(),
            );
            write_status(out, 0)
        }
        CMD_MSG => cmd_msg(payload, out),
        _ => 0,
    }
}

fn write_status(out: &mut [u8], status: i8) -> usize {
    if out.len() < 4 {
        return 0;
    }
    out[0..3].copy_from_slice(b"WP1");
    out[3] = status as u8;
    4
}

/// `CMD_INFO` reply (32 bytes):
/// `[0..4]="WP1B", [4]=abi_maj(1), [5]=abi_min(1), [6]=bat_pct, [7]=charging,`
/// `[8..10]=bat_mv, [10]=hr_on, [11]=loader_present, [12..14]=slot_mask,`
/// `[14..16]=0, [16..28]=accel_xyz (3 x f32 LE), [28..32]=hr_bpm/valid`.
fn cmd_info(out: &mut [u8]) -> usize {
    if out.len() < 32 {
        return 0;
    }
    let pct = stock!(symbols::POWER_GET_BAT_CAPACITY, fn() -> i32)().clamp(0, 100) as u8;
    let uv = stock!(symbols::POWER_GET_BAT_VOL_UV, fn() -> i32)().max(0) as u32;
    let mv = (uv / 1000).min(65535) as u16;
    let chg = (stock!(symbols::POWER_GET_CHARGE_STATUS, fn() -> i32)() == 3) as u8;
    let hr_on = unsafe { core::ptr::read_volatile(symbols::HR_FLAG_SRAM as *const u8) & 1 };
    let loader_ok = crate::fs_exists(crate::LOADER_PATH) as u8;

    let mut mask = 0u16;
    for slot in 0u8..16 {
        let p = slot_path(slot);
        if crate::fs_exists(&p) {
            mask |= 1u16 << slot;
        }
    }

    let mut xyz = [0.0f32; 3];
    let _ = crate::wp1_read_accel_xyz(&mut xyz);

    let mut rec_ptr: *const u8 = core::ptr::null();
    let hr_rc = stock!(symbols::PROP_HR_GET, fn(*mut *const u8) -> i32)(&mut rec_ptr);
    let (bpm, valid) = if hr_rc >= 0 && !rec_ptr.is_null() {
        unsafe {
            (
                *rec_ptr.add(0x123),
                core::ptr::read_unaligned(rec_ptr.add(0x124) as *const u16),
            )
        }
    } else {
        (0, 0)
    };

    out[0..4].copy_from_slice(b"WP1B");
    out[4] = 1;
    out[5] = 1;
    out[6] = pct;
    out[7] = chg;
    out[8..10].copy_from_slice(&mv.to_le_bytes());
    out[10] = hr_on;
    out[11] = loader_ok;
    out[12..14].copy_from_slice(&mask.to_le_bytes());
    out[14] = 0;
    out[15] = 0;
    out[16..20].copy_from_slice(&xyz[0].to_le_bytes());
    out[20..24].copy_from_slice(&xyz[1].to_le_bytes());
    out[24..28].copy_from_slice(&xyz[2].to_le_bytes());
    out[28] = bpm;
    out[29] = 0;
    out[30..32].copy_from_slice(&valid.to_le_bytes());
    32
}

/// `CMD_PUSH` payload: `[0]=slot (0..15 or 0xFF=loader), [1]=flags (bit0=truncate/start, bit1=sync),`
/// `[2..6]=u32 offset, [6..]=data chunk (<= 240 B)`.
fn cmd_push(payload: &[u8]) -> i8 {
    if payload.len() < 6 {
        return -22;
    }
    let slot = payload[0];
    let flags = payload[1];
    let offset = u32::from_le_bytes([payload[2], payload[3], payload[4], payload[5]]);
    let data = &payload[6..];
    if data.len() > MAX_CHUNK {
        return -22;
    }
    match offset.checked_add(data.len() as u32) {
        Some(end) if end <= MAX_SLOT_BYTES => {}
        _ => return -22,
    }

    let mut path_buf = [0u8; 20];
    let path = match target_path(slot, &mut path_buf) {
        Some(p) => p,
        None => return -22,
    };

    if (flags & 1) != 0 && offset == 0 {
        crate::fs_unlink(path);
    }
    let mut file: FsFile = [0; 0x2C];
    if crate::fs_open(&mut file, path, symbols::FS_O_WRITE | symbols::FS_O_CREATE) < 0 {
        return -5;
    }
    let mut status = 0i8;
    if offset > 0 {
        let seek_rc = stock!(symbols::FS_SEEK, fn(*mut FsFile, i32, i32) -> i32)(
            &mut file,
            offset as i32,
            0,
        );
        if seek_rc < 0 {
            status = -5;
        }
    }
    if status == 0 && !data.is_empty() {
        let written = crate::fs_write(&mut file, data);
        if written != data.len() as i32 {
            status = -5;
        }
    }
    if status == 0 && (flags & 2) != 0 {
        let _ = crate::fs_sync(&mut file);
    }
    crate::fs_close(&mut file);
    status
}

/// `CMD_DELETE` payload: `[0]=slot (0..15, 0xFF=loader, 0xFE=clear Crash Guard flags)`.
fn cmd_delete(payload: &[u8]) -> i8 {
    if payload.is_empty() {
        return -22;
    }
    let slot = payload[0];
    if slot == SLOT_CLEAR_GUARDS {
        crate::fs_unlink(crate::GUARD_PATH);
        crate::fs_unlink(b"/NOR:/WP1APP.FLG\0");
        return 0;
    }
    let mut path_buf = [0u8; 20];
    let Some(path) = target_path(slot, &mut path_buf) else {
        return -22;
    };
    crate::fs_unlink(path);
    0
}

fn cmd_msg(payload: &[u8], out: &mut [u8]) -> usize {
    if payload.is_empty() {
        return write_status(out, -22);
    }
    match payload[0] {
        // 0x01: host -> watch message (writes /NOR:/WP1MSG.IN)
        0x01 => {
            let msg = &payload[1..];
            if msg.len() > MSG_MAILBOX_MAX {
                return write_status(out, -22);
            }
            crate::fs_unlink(MSG_INBOX_PATH);
            let mut file: FsFile = [0; 0x2C];
            if crate::fs_open(&mut file, MSG_INBOX_PATH, symbols::FS_O_WRITE | symbols::FS_O_CREATE) < 0 {
                return write_status(out, -5);
            }
            let written = if msg.is_empty() { 0 } else { crate::fs_write(&mut file, msg) };
            let _ = crate::fs_sync(&mut file);
            crate::fs_close(&mut file);
            write_status(out, if written == msg.len() as i32 { 0 } else { -5 })
        }
        // 0x02: host polls watch outbox (/NOR:/WP1MSG.OUT) -> "WP1M" + bytes (max 60 B)
        0x02 => {
            if out.len() < 4 {
                return 0;
            }
            out[0..4].copy_from_slice(b"WP1M");
            let mut file: FsFile = [0; 0x2C];
            if crate::fs_open(&mut file, MSG_OUTBOX_PATH, symbols::FS_O_READ) < 0 {
                return 4;
            }
            let cap = (out.len() - 4).min(60);
            let n = stock!(symbols::FS_READ, fn(*mut FsFile, *mut u8, usize) -> i32)(
                &mut file,
                out[4..].as_mut_ptr(),
                cap,
            );
            crate::fs_close(&mut file);
            4 + (n.max(0) as usize)
        }
        // 0x03: clear both mailboxes
        0x03 => {
            crate::fs_unlink(MSG_INBOX_PATH);
            crate::fs_unlink(MSG_OUTBOX_PATH);
            write_status(out, 0)
        }
        _ => write_status(out, -22),
    }
}

/// `CMD_MOTOR` payload: `[0]=strength (0..255), [1]=pattern`.
fn cmd_motor(payload: &[u8]) -> i8 {
    if payload.len() < 2 {
        return -22;
    }
    let rc = stock!(symbols::MOTOR_VIBRATE, fn(*const c_void, u32, u32) -> i32)(
        symbols::DEV_MOTOR as *const c_void,
        payload[0] as u32,
        payload[1] as u32,
    );
    if rc == 0 { 0 } else { -5 }
}

fn slot_path(slot: u8) -> [u8; 18] {
    let mut p = *b"/NOR:/WP1A00.BIN\0\0";
    p[10] = b'0' + (slot / 10);
    p[11] = b'0' + (slot % 10);
    p
}

fn target_path<'a>(slot: u8, buf: &'a mut [u8; 20]) -> Option<&'a [u8]> {
    if slot == SLOT_LOADER {
        let n = crate::LOADER_PATH.len();
        buf[..n].copy_from_slice(crate::LOADER_PATH);
        Some(&buf[..n])
    } else if slot < 16 {
        let p = slot_path(slot);
        buf[..p.len()].copy_from_slice(&p);
        Some(&buf[..p.len()])
    } else {
        None
    }
}

fn send_reply(req_frame: *const u8, cmd_id: u16, body: &[u8]) {
    let mut pkt = [0u8; 11 + 64];
    let body_len = body.len().min(64);
    pkt[0] = 0xF5;
    pkt[1..3].copy_from_slice(&(body_len as u16).to_be_bytes());
    pkt[3] = 0xFF;
    pkt[4] = 0xFF;
    // Copy sequence/ability fields from request frame bytes 5..9 in network order.
    unsafe {
        let w5 = core::ptr::read_unaligned(req_frame.add(5) as *const u16);
        let w7 = core::ptr::read_unaligned(req_frame.add(7) as *const u16);
        pkt[5..7].copy_from_slice(&w5.to_be_bytes());
        pkt[7..9].copy_from_slice(&w7.to_be_bytes());
    }
    pkt[9..11].copy_from_slice(&cmd_id.to_be_bytes());
    pkt[11..11 + body_len].copy_from_slice(&body[..body_len]);
    let _ = stock!(symbols::BLE_SEND_DATA, fn(*const u8, u32) -> i32)(
        pkt.as_ptr(),
        (11 + body_len) as u32,
    );
}
