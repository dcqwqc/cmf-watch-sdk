#![no_std]
#![no_main]

//! CMF Watch Pro 1 (`D395` / `11.0.0.57`) Final "Never Flash Again" XIP Bootloader Stub (`WP1S` v4).
//!
//! Zero hardcoded visuals in flash. Fits strictly inside the `0x10000340..0x10001000` (`0xCC0` B) cave:
//! - `W1HK` SRAM hook table + 512 B zero-flash-wear BLE mailbox at `0x183F0C40`.
//! - `wp1_boot_hook` (`0x10049186`): initializes `W1HK` and loads optional `/NOR:/WP1CORE.BIN` under Crash Guard.
//! - `wp1_surface_proc` (10 user views): routes surfaces through `W1HK.on_view` and hands `applist_view` (`0x0012`)
//!   directly to `/NOR:/WP1LOAD.BIN` (falling back cleanly to stock `applist_view` with Safe-Mode side-button exit).
//! - `wp1_key_hook` (`0x100493FA` / `0x10049414`): routes side-button events to `W1HK.on_key` while hardwiring
//!   long-press power (`0x00200001`) and all 9 critical recovery/OTA/power views straight to stock.
//! - `wp1_msg_hook` (`0x10049216`): routes launcher system messages (screen timeout, wake, raise-to-wake,
//!   notifications, AOD, settings, charging) to `W1HK.on_msg` while hardwiring exit/OTA/pairing untouchable.
//! - BLE (`0x90A0..=0x90FF`, ABI 1.2): K1-session AES-128-CBC when paired, SRAM mailbox, `W1HK.on_ble`.

mod ble;
mod symbols;

use core::arch::asm;
use core::ffi::c_void;
use core::mem::{size_of, transmute};
use core::panic::PanicInfo;
use core::ptr::null_mut;

type FsFile = [u8; 0x2C];
type ViewProc = extern "C" fn(u16, u8, *mut u8) -> i32;
type LoaderMain = extern "C" fn(u16, u8, *mut u8, *mut *mut c_void) -> i32;
type CoreMain = extern "C" fn(*mut Wp1Hooks) -> i32;

const HEADER_SIZE: usize = 0x40;
const KIND_LOADER: u8 = 1;
const W1HK_MAGIC: u32 = 0x4B48_3157; // "W1HK"

static VIEW_NAME: [u8; 13] = *b"wp1_app_view\0";
pub(crate) const LOADER_PATH: *const u8 = b"/NOR:/WP1LOAD.BIN\0".as_ptr();
pub(crate) const GUARD_PATH: *const u8 = b"/NOR:/WP1BOOT.FLG\0".as_ptr();
pub(crate) const CORE_PATH: *const u8 = b"/NOR:/WP1CORE.BIN\0".as_ptr();
pub(crate) const CORE_GUARD_PATH: *const u8 = b"/NOR:/WP1CORE.FLG\0".as_ptr();

/// Shared SRAM hook & zero-flash-wear BLE mailbox table at `0x183F0C40`.
#[repr(C)]
pub struct Wp1Hooks {
    pub magic: u32,                                                     // +0x00
    pub version: u32,                                                   // +0x04
    pub on_view: Option<ViewProc>,                                      // +0x08
    pub on_key: Option<extern "C" fn(u16, u32) -> i32>,                 // +0x0C
    pub on_ble: Option<extern "C" fn(u16, *const u8, u32, *mut u8, u32) -> i32>, // +0x10
    pub on_msg: Option<extern "C" fn(*mut u8) -> i32>,                  // +0x14
    pub core_block: *mut u8,                                            // +0x18
    pub safe_mode: u8,                                                  // +0x1C
    pub applist_ram: u8,                                                // +0x1D
    pub inbox_len: u16,                                                 // +0x1E
    pub outbox_len: u16,                                                // +0x20
    pub _pad: u16,                                                      // +0x22
    pub inbox: [u8; 256],                                               // +0x24
    pub outbox: [u8; 256],                                              // +0x124
}

#[repr(C)]
pub struct StubHeaderV4 {
    pub magic: [u8; 4],
    pub version: u32,
    pub width: u16,
    pub height: u16,
    pub view_id: u16,
    pub reserved: u16,
    pub view_proc: ViewProc,
    pub view_name: *const u8,
    pub read_accel: extern "C" fn(*mut [f32; 3]) -> i32,
    pub set_hr: extern "C" fn(u32),
    pub applist_proc: ViewProc,
    pub ble_default: unsafe extern "C" fn(),
    pub ble_handle: extern "C" fn(u16, *const u8, u32, *mut u8, u32) -> i32,
    pub boot_hook: extern "C" fn() -> i32,
    pub key_hook: extern "C" fn(u16, u32),
    pub hooks_addr: u32,
    pub msg_hook: extern "C" fn(*mut u8, i32) -> i32,
}

unsafe impl Sync for StubHeaderV4 {}

#[used]
#[unsafe(link_section = ".header")]
pub static HEADER: StubHeaderV4 = StubHeaderV4 {
    magic: *b"WP1S",
    version: 4,
    width: symbols::SCREEN_WIDTH,
    height: symbols::SCREEN_HEIGHT,
    view_id: symbols::CUSTOM_VIEW_ID,
    reserved: 0,
    view_proc: wp1_view_proc,
    view_name: VIEW_NAME.as_ptr(),
    read_accel: wp1_read_accel_xyz,
    set_hr: wp1_set_hr_enabled,
    applist_proc: wp1_surface_proc,
    ble_default: ble::wp1_ble_default,
    ble_handle: ble::wp1_ble_handle,
    boot_hook: wp1_boot_hook,
    key_hook: wp1_key_hook,
    hooks_addr: symbols::HOOKS_SRAM_ADDR,
    msg_hook: wp1_msg_hook,
};

#[repr(C)]
struct StubSession {
    loader_block: *mut u8,
    loader_entry: u32,
    loader_ctx: *mut c_void,
}

macro_rules! stock {
    ($addr:expr, fn($($t:ty),*) -> $r:ty) => {
        unsafe { transmute::<usize, extern "C" fn($($t),*) -> $r>($addr as usize) }
    };
}

/// Forward compiler-emitted memset/memclr & memcpy directly to stock ROM.
#[unsafe(no_mangle)]
#[unsafe(naked)]
pub unsafe extern "C" fn __aeabi_memclr(_dst: *mut c_void, _n: usize) {
    core::arch::naked_asm!(
        ".global __aeabi_memclr4",
        ".thumb_func",
        "__aeabi_memclr4:",
        ".global __aeabi_memclr8",
        ".thumb_func",
        "__aeabi_memclr8:",
        "mov r2, r1",
        "movs r1, #0",
        ".global memset",
        ".thumb_func",
        "memset:",
        ".global wp1_memset",
        ".thumb_func",
        "wp1_memset:",
        "ldr r3, ={f}",
        "bx r3",
        f = const symbols::STOCK_MEMSET,
    )
}

#[unsafe(no_mangle)]
#[unsafe(naked)]
pub unsafe extern "C" fn __aeabi_memcpy(_dst: *mut c_void, _src: *const c_void, _n: usize) {
    core::arch::naked_asm!(
        ".global __aeabi_memcpy4",
        ".thumb_func",
        "__aeabi_memcpy4:",
        ".global __aeabi_memcpy8",
        ".thumb_func",
        "__aeabi_memcpy8:",
        ".global memcpy",
        ".thumb_func",
        "memcpy:",
        ".global wp1_memcpy",
        ".thumb_func",
        "wp1_memcpy:",
        "ldr r3, ={f}",
        "bx r3",
        f = const symbols::STOCK_MEMCPY,
    )
}

unsafe extern "C" {
    pub(crate) fn wp1_memset(dst: *mut u8, val: i32, n: usize) -> *mut u8;
    pub(crate) fn wp1_memcpy(dst: *mut u8, src: *const u8, n: usize) -> *mut u8;
}

#[inline(always)]
fn crc32(init: u32, ptr: *const u8, len: usize) -> u32 {
    stock!(symbols::STOCK_CRC32, fn(u32, *const u8, usize) -> u32)(init, ptr, len)
}

/// Returns mutable reference to the initialized `W1HK` SRAM control block at `0x183F0C40`.
#[inline(never)]
pub(crate) fn hooks() -> &'static mut Wp1Hooks {
    let ptr = symbols::HOOKS_SRAM_ADDR as *mut Wp1Hooks;
    if unsafe { (*ptr).magic } != W1HK_MAGIC {
        unsafe {
            wp1_memset(ptr as *mut u8, 0, size_of::<Wp1Hooks>());
            (*ptr).magic = W1HK_MAGIC;
            (*ptr).version = 4;
        }
    }
    unsafe { &mut *ptr }
}

/// Boot supervisor hook replacing `bl 0x10110968` (`view_stack_init`) at `0x10049186`.
/// Keeps `CORE_GUARD_PATH` armed on success so `WP1CORE.BIN` itself disarms it only after
/// surviving its first watchface paint — eliminating any `on_view`/`on_msg` bootloop window.
#[unsafe(no_mangle)]
pub extern "C" fn wp1_boot_hook() -> i32 {
    let rc = stock!(symbols::VIEW_STACK_INIT, fn() -> i32)();
    let hk = hooks();
    if !hk.core_block.is_null() {
        return rc;
    }

    if fs_exists(CORE_GUARD_PATH) {
        fs_unlink(CORE_GUARD_PATH);
        hk.safe_mode = 1;
        return rc;
    }

    if let Ok((block, entry_off)) = load_wp2a_ram(CORE_PATH) {
        let armed = fs_write_file(CORE_GUARD_PATH, 0, &VIEW_NAME[..4], 3) == 0;
        hk.core_block = block;
        let entry: CoreMain = unsafe { transmute(((block as u32 + entry_off) | 1) as usize) };
        if entry(hk as *mut Wp1Hooks) != 0 {
            if armed {
                fs_unlink(CORE_GUARD_PATH);
            }
            unsafe { wp1_memset((&mut hk.on_view) as *mut _ as *mut u8, 0, 20) };
            res_free(block);
        }
    }
    rc
}

/// Launcher main-loop message hook replacing `bl receive_msg` at `0x10049216`.
/// Lets `WP1CORE.BIN` intercept screen timeout (5), wake (6), BT (8), charge (23), notifications/view-push (48),
/// AOD (50..57), settings (46/65..67), and clock return (61/63). Hardwires exit/OTA (4), key (7), and pairing (43/44)
/// untouchable, and invokes `msg.callback` on suppression so synchronous callers never deadlock.
#[unsafe(no_mangle)]
pub extern "C" fn wp1_msg_hook(msg: *mut u8, timeout: i32) -> i32 {
    let rc = stock!(symbols::RECEIVE_MSG, fn(*mut u8, i32) -> i32)(msg, timeout);
    if rc != 0 {
        let mtype = unsafe { *msg.add(2) };
        if mtype != 4 && mtype != 7 && mtype != 43 && mtype != 44 {
            let hk = hooks();
            if hk.safe_mode == 0 {
                if let Some(cb) = hk.on_msg {
                    if cb(msg) != 0 {
                        let done = unsafe { rd_u32(msg, 12) };
                        if done != 0 {
                            let f: extern "C" fn(*mut u8, i32, i32) = unsafe { transmute(done as usize) };
                            f(msg, 0, 0);
                        }
                        return 0;
                    }
                }
            }
        }
    }
    rc
}

static CRITICAL_VIDS: [u8; 9] = [0x0F, 0x1C, 0x1D, 0x1E, 0x2F, 0x31, 0x72, 0x73, 0x8A];

/// Global side-button hook replacing `_launcher_key_event_handle` (`0x100493FA` + `0x10049414`).
/// Hardwires long-press power (`0x00200001`), 6 s emergency hold (`0x00400001`), and all 9 critical
/// recovery/OTA/power views straight to stock.
#[unsafe(no_mangle)]
pub extern "C" fn wp1_key_hook(view_id: u16, key_event: u32) {
    let mut crit = (key_event & 0x0060_0000) != 0;
    for &c in &CRITICAL_VIDS {
        if c as u16 == view_id {
            crit = true;
            break;
        }
    }
    if !crit {
        let hk = hooks();
        if hk.safe_mode == 0 {
            if let Some(cb) = hk.on_key {
                if cb(view_id, key_event) != 0 {
                    return;
                }
            }
        }
    }
    stock!(symbols::STOCK_LAUNCHER_KEY_HANDLE, fn(u16, u32) -> ())(view_id, key_event);
}

static STOCK_VIDS: [u8; 10] = [0x10, 0x01, 0x12, 0x4B, 0x44, 0x14, 0x46, 0x15, 0x7F, 0x22];
/// `(addr - 0x1004_0001) >> 2` for each 4-byte-aligned stock Thumb view proc (fits in u16, saves 20 B).
static STOCK_OFFS: [u16; 10] = [
    ((symbols::STOCK_CLOCK_PROC - 0x1004_0001) >> 2) as u16,
    ((symbols::STOCK_MAIN_PROC - 0x1004_0001) >> 2) as u16,
    ((symbols::APPLIST_VIEW_PROC - 0x1004_0001) >> 2) as u16,
    ((symbols::STOCK_ACTIVITY_PROC - 0x1004_0001) >> 2) as u16,
    ((symbols::STOCK_WEATHER_PROC - 0x1004_0001) >> 2) as u16,
    ((symbols::STOCK_HEART_PROC - 0x1004_0001) >> 2) as u16,
    ((symbols::STOCK_SLEEP_PROC - 0x1004_0001) >> 2) as u16,
    ((symbols::STOCK_MSG_PROC - 0x1004_0001) >> 2) as u16,
    ((symbols::STOCK_CALL_PROC - 0x1004_0001) >> 2) as u16,
    ((symbols::STOCK_AOD_PROC - 0x1004_0001) >> 2) as u16,
];

/// Zero-UI unified surface trampoline for all 10 user-facing watch views.
#[unsafe(no_mangle)]
pub extern "C" fn wp1_surface_proc(view_id: u16, msg_id: u8, msg_data: *mut u8) -> i32 {
    let hk = hooks();

    if hk.safe_mode == 0 {
        if let Some(cb) = hk.on_view {
            let rc = cb(view_id, msg_id, msg_data);
            if rc >= 0 {
                return rc;
            }
        }
    }

    if view_id == 0x0012 {
        if msg_id == symbols::MSG_VIEW_PRELOAD {
            hk.applist_ram = 0;
            if hk.safe_mode == 0 && fs_exists(LOADER_PATH) {
                if fs_exists(GUARD_PATH) {
                    fs_unlink(GUARD_PATH);
                    hk.safe_mode = 1;
                } else {
                    hk.applist_ram = 1;
                }
            }
        }
        if hk.applist_ram != 0 {
            let rc = wp1_view_proc(view_id, msg_id, msg_data);
            if msg_id == symbols::MSG_VIEW_DELETE {
                hk.applist_ram = 0;
            }
            return rc;
        }
        if msg_id == symbols::MSG_VIEW_KEY
            && (msg_data as usize as u32) == symbols::KEY_POWER_SHORT_UP
        {
            pop_view();
            return 0;
        }
    }

    for i in 0..STOCK_VIDS.len() {
        if STOCK_VIDS[i] as u16 == view_id {
            let addr = 0x1004_0001u32 + ((STOCK_OFFS[i] as u32) << 2);
            return stock!(addr, fn(u16, u8, *mut u8) -> i32)(view_id, msg_id, msg_data);
        }
    }
    0
}

/// View callback for `0x00F0` (`wp1_app_view`) and RAM-hijacked `0x0012` (`applist_view`).
#[unsafe(no_mangle)]
pub extern "C" fn wp1_view_proc(view_id: u16, msg_id: u8, msg_data: *mut u8) -> i32 {
    let view_data = stock!(symbols::VIEW_GET_DATA, fn(u16) -> *mut *mut c_void)(view_id);
    if msg_id == symbols::MSG_VIEW_PRELOAD {
        return stock!(symbols::UI_VIEW_LAYOUT, fn(u16) -> i32)(view_id);
    }
    if view_data.is_null() {
        return -22;
    }
    if msg_id == symbols::MSG_VIEW_DELETE {
        delete_session(view_id, view_data);
        return 0;
    }
    if msg_id == symbols::MSG_VIEW_LAYOUT {
        return layout_session(view_id, view_data);
    }
    let sess = unsafe { *view_data.add(3) } as *mut StubSession;
    if !sess.is_null() {
        let s = unsafe { &mut *sess };
        if !s.loader_block.is_null() {
            let entry: LoaderMain =
                unsafe { transmute(((s.loader_block as u32 + s.loader_entry) | 1) as usize) };
            return entry(view_id, msg_id, msg_data, &mut s.loader_ctx);
        }
    }
    if msg_id == symbols::MSG_VIEW_KEY
        && (msg_data as usize as u32) == symbols::KEY_POWER_SHORT_UP
    {
        pop_view();
    }
    0
}

#[unsafe(naked)]
extern "C" fn pop_view() {
    core::arch::naked_asm!("ldr r3, ={f}", "bx r3", f = const symbols::VIEW_STACK_POP)
}

#[unsafe(no_mangle)]
#[unsafe(naked)]
pub extern "C" fn wp1_read_accel_xyz(_out: *mut [f32; 3]) -> i32 {
    core::arch::naked_asm!("ldr r3, ={f}", "bx r3", f = const symbols::PROP_ACCEL_GET)
}

#[unsafe(no_mangle)]
#[unsafe(naked)]
pub extern "C" fn wp1_set_hr_enabled(_enable: u32) {
    core::arch::naked_asm!(
        "cmp r0, #0",
        "it ne",
        "movne r0, #1",
        "ldr r3, ={f}",
        "bx r3",
        f = const symbols::SET_HR_FLAG
    )
}

fn layout_session(view_id: u16, view_data: *mut *mut c_void) -> i32 {
    delete_session(view_id, view_data);
    let hk = hooks();
    if fs_exists(GUARD_PATH) || hk.safe_mode != 0 {
        fs_unlink(GUARD_PATH);
        hk.safe_mode = 1;
        pop_view();
        return 0;
    }
    let Ok((block, entry_off)) = load_wp2a_ram(LOADER_PATH) else {
        pop_view();
        return 0;
    };
    let raw = stock!(symbols::APP_MEM_MALLOC, fn(u32, *const u8) -> *mut u8)(
        size_of::<StubSession>() as u32,
        VIEW_NAME.as_ptr(),
    );
    if raw.is_null() {
        res_free(block);
        return -12;
    }
    let s = unsafe { &mut *(raw as *mut StubSession) };
    s.loader_block = block;
    s.loader_entry = entry_off;
    s.loader_ctx = null_mut();
    unsafe { *view_data.add(3) = raw as *mut c_void };

    let armed = fs_write_file(GUARD_PATH, 0, &VIEW_NAME[..4], 3) == 0;
    let entry: LoaderMain = unsafe { transmute(((block as u32 + entry_off) | 1) as usize) };
    let rc = entry(view_id, symbols::MSG_VIEW_LAYOUT, view_data as *mut u8, &mut s.loader_ctx);
    if rc != 0 {
        if armed {
            fs_unlink(GUARD_PATH);
        }
        delete_session(view_id, view_data);
        pop_view();
    }
    0
}

#[inline(never)]
fn delete_session(view_id: u16, view_data: *mut *mut c_void) {
    let sess = unsafe { *view_data.add(3) } as *mut StubSession;
    if sess.is_null() {
        return;
    }
    unsafe { *view_data.add(3) = null_mut() };
    let s = unsafe { &mut *sess };
    if !s.loader_block.is_null() {
        let entry: LoaderMain =
            unsafe { transmute(((s.loader_block as u32 + s.loader_entry) | 1) as usize) };
        let _ = entry(view_id, symbols::MSG_VIEW_DELETE, null_mut(), &mut s.loader_ctx);
        res_free(s.loader_block);
    }
    stock!(symbols::APP_MEM_FREE, fn(*mut u8) -> ())(sess as *mut u8);
}

#[inline(always)]
unsafe fn rd_u32(p: *const u8, off: usize) -> u32 {
    unsafe { core::ptr::read_unaligned(p.add(off) as *const u32) }
}

/// Shared loader for both `/NOR:/WP1CORE.BIN` (boot) and `/NOR:/WP1LOAD.BIN` (drawer).
/// Cleans and syncs SPI1/PSRAM D-cache before returning so relocated Thumb code is coherent on real silicon.
#[inline(never)]
fn load_wp2a_ram(path: *const u8) -> Result<(*mut u8, u32), ()> {
    let mut file = core::mem::MaybeUninit::<FsFile>::uninit();
    if fs_open(file.as_mut_ptr(), path, symbols::FS_O_READ) < 0 {
        return Err(());
    }
    let res = load_open_wp2a(file.as_mut_ptr());
    fs_close(file.as_mut_ptr());
    res
}

fn load_open_wp2a(file: *mut FsFile) -> Result<(*mut u8, u32), ()> {
    let mut raw = core::mem::MaybeUninit::<[u8; HEADER_SIZE]>::uninit();
    let rp = raw.as_mut_ptr() as *mut u8;
    if !fs_read_exact(file, rp, HEADER_SIZE) {
        return Err(());
    }
    let magic = unsafe { rd_u32(rp, 0) };
    let abi_kind = unsafe { rd_u32(rp, 4) };
    let image_size = unsafe { rd_u32(rp, 0x24) };
    let entry = unsafe { rd_u32(rp, 0x28) };
    let reloc_count = unsafe { rd_u32(rp, 0x2C) };
    let body_crc = unsafe { rd_u32(rp, 0x30) };
    let hdr_crc = unsafe { rd_u32(rp, 0x34) };
    if magic != 0x4132_5057
        || (abi_kind & 0x00FF_FFFF) != (1 | ((KIND_LOADER as u32) << 16))
        || unsafe { *rp.add(0x38) } != symbols::WP1_LOADER_MODEL
        || crc32(0, rp, 0x34) != hdr_crc
        || image_size == 0
        || image_size > symbols::WP1_LOADER_MAX_BYTES
        || entry >= image_size
        || reloc_count > image_size / 4
    {
        return Err(());
    }

    let block = stock!(symbols::UI_MEM_RES_ALLOC, fn(u32) -> *mut u8)(image_size);
    if block.is_null() {
        return Err(());
    }
    if !fs_read_exact(file, block, image_size as usize) {
        res_free(block);
        return Err(());
    }

    let mut crc = crc32(0, block, image_size as usize);
    let base = block as u32;
    let mut scratch = core::mem::MaybeUninit::<[u32; 32]>::uninit();
    let mut rem = reloc_count as usize;
    let mut prev: u32 = 0;
    while rem > 0 {
        let take = rem.min(32);
        let sp = scratch.as_mut_ptr() as *mut u8;
        if !fs_read_exact(file, sp, take * 4) {
            res_free(block);
            return Err(());
        }
        crc = crc32(crc, sp, take * 4);
        let mut i = 0;
        while i < take {
            let off = unsafe { *(sp as *const u32).add(i) };
            if off < prev || off + 4 > image_size {
                res_free(block);
                return Err(());
            }
            prev = off + 1;
            let dst = unsafe { block.add(off as usize) as *mut u32 };
            unsafe { core::ptr::write_unaligned(dst, core::ptr::read_unaligned(dst).wrapping_add(base)) };
            i += 1;
        }
        rem -= take;
    }
    if crc != body_crc {
        res_free(block);
        return Err(());
    }

    stock!(symbols::MEM_DCACHE_CLEAN, fn(*const u8, u32) -> ())(block, image_size);
    stock!(symbols::MEM_DCACHE_SYNC, fn() -> ())();
    unsafe { asm!("dsb sy", "isb sy", options(nostack)) };
    Ok((block, entry))
}

#[unsafe(naked)]
extern "C" fn res_free(_ptr: *mut u8) {
    core::arch::naked_asm!("ldr r3, ={f}", "bx r3", f = const symbols::UI_MEM_RES_FREE)
}

#[inline(never)]
pub(crate) fn fs_open(file: *mut FsFile, path: *const u8, flags: u8) -> i32 {
    unsafe { wp1_memset(file as *mut u8, 0, 0x2C) };
    stock!(symbols::FS_OPEN, fn(*mut FsFile, *const u8, u8) -> i32)(file, path, flags)
}

#[unsafe(naked)]
pub(crate) extern "C" fn fs_close(_file: *mut FsFile) {
    core::arch::naked_asm!("ldr r3, ={f}", "bx r3", f = const symbols::FS_CLOSE)
}

#[inline(never)]
fn fs_read_exact(file: *mut FsFile, mut ptr: *mut u8, mut len: usize) -> bool {
    let f = stock!(symbols::FS_READ, fn(*mut FsFile, *mut u8, usize) -> i32);
    while len > 0 {
        let n = f(file, ptr, len);
        if n <= 0 {
            return false;
        }
        ptr = unsafe { ptr.add(n as usize) };
        len -= n as usize;
    }
    true
}

#[inline(never)]
pub(crate) fn fs_write_file(path: *const u8, offset: u32, data: &[u8], flags: u8) -> i8 {
    if (flags & 1) != 0 && offset == 0 {
        fs_unlink(path);
    }
    let mut file = core::mem::MaybeUninit::<FsFile>::uninit();
    if fs_open(file.as_mut_ptr(), path, symbols::FS_O_WRITE | symbols::FS_O_CREATE) < 0 {
        return -5;
    }
    let mut status = 0i8;
    if offset > 0
        && stock!(symbols::FS_SEEK, fn(*mut FsFile, i32, i32) -> i32)(file.as_mut_ptr(), offset as i32, 0)
            < 0
    {
        status = -5;
    }
    if status == 0 && !data.is_empty() {
        let n = stock!(symbols::FS_WRITE, fn(*mut FsFile, *const u8, usize) -> i32)(
            file.as_mut_ptr(),
            data.as_ptr(),
            data.len(),
        );
        if n != data.len() as i32 {
            status = -5;
        }
    }
    if status == 0 && (flags & 2) != 0 {
        let _ = stock!(symbols::FS_SYNC, fn(*mut FsFile) -> i32)(file.as_mut_ptr());
    }
    fs_close(file.as_mut_ptr());
    status
}

#[unsafe(naked)]
pub(crate) extern "C" fn fs_unlink(_path: *const u8) {
    core::arch::naked_asm!("ldr r3, ={f}", "bx r3", f = const symbols::FS_UNLINK)
}

#[inline(never)]
pub(crate) fn fs_exists(path: *const u8) -> bool {
    let mut file = core::mem::MaybeUninit::<FsFile>::uninit();
    if fs_open(file.as_mut_ptr(), path, symbols::FS_O_READ) >= 0 {
        fs_close(file.as_mut_ptr());
        true
    } else {
        false
    }
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
