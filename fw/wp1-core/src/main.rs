#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]

#[path = "../../wp1-loader/src/api.rs"]
mod api;

use api::{Obj, Shared, WP1_APP_SLOTS};
#[cfg(not(test))]
use core::arch::asm;
use core::ffi::c_void;
use core::mem::transmute;
#[cfg(not(test))]
use core::panic::PanicInfo;
use core::ptr::{null, null_mut};

type FsFile = [u8; 0x2C];
type ViewProc = extern "C" fn(u16, u8, *mut u8) -> i32;
type LoaderMain = extern "C" fn(u16, u8, *mut u8, *mut *mut c_void) -> i32;

const CORE_VERSION: u8 = 2;
const W1HK_MAGIC: u32 = 0x4B48_3157;
#[cfg(not(test))]
const CORE_RESIDENT_BASE: u32 = 0x187F_F000;
#[cfg(not(test))]
const CORE_RESIDENT_MAX: usize = 0x0E00;
const UI_STACK_BASE: u32 = 0x0100_2E58;
const UI_STACK_WORDS: usize = 0x1EE8 / 4;
const STACK_FILL: u32 = 0xAAAA_AAAA;

const CLOCK_VIEW_ID: u16 = 0x0010;
const APPLIST_VIEW_ID: u16 = 0x0012;
const CUSTOM_VIEW_ID: u16 = 0x00F0;
const MSG_APP_ENTER_CLOCK_VIEW: u8 = 63;

const BOOT_PUSH_DELAY_MS: u32 = 150;
const CORE_SETTLED_MS: u32 = 10_000;
const HEADER_SIZE: usize = 0x40;
const PACKAGE_MAGIC: u32 = 0x4132_5057;
const KIND_APP: u8 = 0;
const KIND_LOADER: u8 = 1;
const MODEL_WP1: u8 = 3;
const FILE_MAX: u32 = 0x2_0000;

const CMD_PUSH: u16 = 0x90A1;
const CMD_DELETE: u16 = 0x90A2;
const CMD_OPEN: u16 = 0x90A4;
const CMD_MSG: u16 = 0x90A5;
const MSG_SUB_SLOT_INFO: u8 = 0x04;
const MSG_SUB_HEALTH: u8 = 0x05;
const SLOT_LOADER: u8 = 0xFF;
const SLOT_CORE: u8 = 0xFC;
const PUSH_FIRST: u8 = 1;
const PUSH_LAST: u8 = 2;
const PUSH_HEAD: usize = 6;

const EBUSY: i32 = -16;
const EINVAL: i32 = -22;
const EIO: i32 = -5;
const PUSH_FAILED: u32 = 1 << 30;
const EBADMSG: i32 = -74;

static LOADER_PATH: &[u8] = b"/NOR:/WP1LOAD.BIN\0";
static CORE_PATH: &[u8] = b"/NOR:/WP1CORE.BIN\0";
static CORE_GUARD_PATH: &[u8] = b"/NOR:/WP1CORE.FLG\0";
static BOOT_GUARD_PATH: &[u8] = b"/NOR:/WP1BOOT.FLG\0";
static APP_GUARD_PATH: &[u8] = b"/NOR:/WP1APP.FLG\0";
static OPENFORM: [u8; 9] = *b"OpenForm\0";

#[repr(C)]
pub struct Wp1Hooks {
    pub magic: u32,
    pub version: u32,
    pub on_view: Option<ViewProc>,
    pub on_key: Option<extern "C" fn(u16, u32) -> i32>,
    pub on_ble: Option<extern "C" fn(u16, *const u8, u32, *mut u8, u32) -> i32>,
    pub on_msg: Option<extern "C" fn(*mut u8) -> i32>,
    pub core_block: *mut u8,
    pub safe_mode: u8,
    pub applist_ram: u8,
    pub inbox_len: u16,
    pub outbox_len: u16,
    pub _pad: u16,
    pub inbox: [u8; 256],
    pub outbox: [u8; 256],
}

macro_rules! stock {
    ($addr:expr, fn($($t:ty),*) -> $r:ty) => {
        unsafe { transmute::<usize, extern "C" fn($($t),*) -> $r>(stock_address($addr)) }
    };
}

#[cfg(not(test))]
#[unsafe(no_mangle)]
#[unsafe(naked)]
pub unsafe extern "C" fn __aeabi_memcpy(_to: *mut c_void, _from: *const c_void, _n: usize) {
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
        "ldr r3, ={f}",
        "bx r3",
        f = const api::STOCK_MEMCPY,
    )
}

#[cfg(not(test))]
#[unsafe(no_mangle)]
#[unsafe(naked)]
pub unsafe extern "C" fn __aeabi_memclr(_to: *mut c_void, _n: usize) {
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
        "ldr r3, ={f}",
        "bx r3",
        f = const api::STOCK_MEMSET,
    )
}

#[cfg(not(test))]
fn stock_address(addr: u32) -> usize {
    addr as usize
}

#[cfg(not(test))]
fn shared() -> &'static mut Shared {
    unsafe { &mut *(api::SHARED_ADDR as *mut Shared) }
}

#[cfg(not(test))]
fn loader_main(block: *mut u8, entry: u32) -> LoaderMain {
    unsafe { transmute(((block as u32 + entry) | 1) as usize) }
}

#[cfg(not(test))]
fn marked_since_boot() -> bool {
    unsafe {
        let list = api::LV_TIMER_LIST as *const u32;
        let next = *list + 4;
        let mut node = *list.add(1);
        while node != 0 {
            if *((node + 8) as *const u32) == on_boot_mark as *const () as usize as u32 {
                return true;
            }
            node = *((node + next) as *const u32);
        }
    }
    false
}

#[cfg(test)]
use tests::{loader_main, marked_since_boot, shared, stock_address};

#[unsafe(no_mangle)]
#[unsafe(link_section = ".entry")]
pub extern "C" fn core_main(hk: *mut Wp1Hooks) -> i32 {
    if hk.is_null() {
        return EINVAL;
    }
    let h = unsafe { &mut *hk };
    if h.magic != W1HK_MAGIC || h.version < 4 {
        return -95;
    }

    #[cfg(not(test))]
    let src = {
        let src = h.core_block;
        if src.is_null() {
            return EINVAL;
        }
        let dst = CORE_RESIDENT_BASE as *mut u8;
        let mut i = 0usize;
        while i < CORE_RESIDENT_MAX {
            unsafe { core::ptr::write_volatile(dst.add(i), core::ptr::read_volatile(src.add(i))) };
            i += 1;
        }
        stock!(api::MEM_DCACHE_CLEAN, fn(*const u8, u32) -> ())(dst as *const u8, CORE_RESIDENT_MAX as u32);
        stock!(api::MEM_DCACHE_SYNC, fn() -> ())();
        unsafe { asm!("dsb sy", "isb sy", options(nostack)) };
        src
    };

    let sh = shared();
    unsafe { core::ptr::write_bytes(sh as *mut Shared, 0, 1) };
    sh.magic = api::SHARED_MAGIC;
    sh.hooks = hk as *mut c_void;
    h.on_view = Some(core_on_view);
    h.on_ble = Some(core_on_ble);
    h.on_msg = Some(core_on_msg);
    #[cfg(not(test))]
    stock!(api::UI_MEM_RES_FREE, fn(*mut u8) -> ())(src);
    0
}

extern "C" fn on_boot_mark(_timer: Obj) {}

fn timer(callback: extern "C" fn(Obj), period_ms: u32) -> Obj {
    stock!(api::LV_TIMER_CREATE, fn(extern "C" fn(Obj), u32, Obj) -> Obj)(callback, period_ms, null_mut())
}

fn drop_timer(timer: Obj) {
    if !timer.is_null() {
        stock!(api::LV_TIMER_DEL, fn(Obj) -> ())(timer);
    }
}

fn now_ms() -> u32 {
    stock!(api::LV_TICK_GET, fn() -> u32)()
}

fn top_view() -> u16 {
    stock!(api::VIEW_STACK_GET_TOP, fn() -> u16)()
}

extern "C" fn core_on_view(view_id: u16, msg_id: u8, msg_data: *mut u8) -> i32 {
    if view_id == APPLIST_VIEW_ID {
        return drawer(shared(), msg_id, msg_data);
    }
    if view_id == CLOCK_VIEW_ID && msg_id == api::MSG_VIEW_LAYOUT {
        if !marked_since_boot() {
            first_clock(shared());
        }
    }
    -1
}

fn first_clock(sh: &mut Shared) {
    sh.owned = 0;
    sh.loader_block = null_mut();
    sh.loader_ctx = null_mut();
    sh.push_buf = null_mut();
    sh.push_len = 0;
    timer(on_boot_mark, u32::MAX);
    timer(on_settle_timer, CORE_SETTLED_MS);
    if core::mem::take(&mut sh.quiet) == 0 {
        timer(on_boot_timer, BOOT_PUSH_DELAY_MS);
    }
}

fn drawer(sh: &mut Shared, msg_id: u8, msg_data: *mut u8) -> i32 {
    if msg_id == api::MSG_VIEW_PRELOAD {
        if sh.owned == 0 {
            sh.owned = loader_ready(sh) as u32;
        }
        if sh.owned == 0 {
            return -1;
        }
        return stock!(api::UI_VIEW_LAYOUT, fn(u16) -> i32)(APPLIST_VIEW_ID).max(0);
    }
    if sh.owned == 0 {
        return -1;
    }
    let run = loader_main(sh.loader_block, sh.loader_entry);
    let ctx = &raw mut sh.loader_ctx;
    if msg_id == api::MSG_VIEW_LAYOUT {
        let view_data = stock!(api::VIEW_GET_DATA, fn(u16) -> *mut u8)(APPLIST_VIEW_ID);
        let started = now_ms();
        if view_data.is_null() || run(APPLIST_VIEW_ID, msg_id, view_data, ctx) != 0 {
            stock!(api::VIEW_STACK_POP, fn() -> i32)();
        }
        sh.open_ms = now_ms().wrapping_sub(started);
        return 0;
    }
    let rc = run(APPLIST_VIEW_ID, msg_id, msg_data, ctx);
    if msg_id == api::MSG_VIEW_DELETE {
        sh.owned = 0;
    }
    rc.max(0)
}

fn loader_ready(sh: &mut Shared) -> bool {
    if sh.loader_stale != 0 {
        sh.loader_stale = 0;
        release_loader(sh);
    }
    if sh.core_stale != 0 || fs_exists(BOOT_GUARD_PATH) {
        return false;
    }
    !sh.loader_block.is_null() || load_loader(sh)
}

fn release_loader(sh: &mut Shared) {
    let block = sh.loader_block;
    if block.is_null() {
        return;
    }
    loader_main(block, sh.loader_entry)(APPLIST_VIEW_ID, api::MSG_RELEASE, null_mut(), &raw mut sh.loader_ctx);
    sh.loader_block = null_mut();
    sh.loader_ctx = null_mut();
    res_free(block);
}

fn load_loader(sh: &mut Shared) -> bool {
    let mut proof = [0u8; 4];
    let mut raw = [0u8; HEADER_SIZE];
    if !read_head(api::PROOF_PATH, &mut proof) || !read_head(LOADER_PATH, &mut raw) {
        return false;
    }
    let (size, entry, relocs) = (rd_u32(&raw, 0x24), rd_u32(&raw, 0x28), rd_u32(&raw, 0x2C));
    if !header_ok(&raw, KIND_LOADER)
        || raw[0x38] != MODEL_WP1
        || rd_u32(&raw, 0x30) != rd_u32(&proof, 0)
        || size > FILE_MAX
        || entry >= size
        || relocs > size / 4
    {
        return false;
    }
    let all = HEADER_SIZE + (size + 4 * relocs) as usize;
    let block = res_alloc(all as u32);
    if block.is_null() {
        return false;
    }
    let file = unsafe { core::slice::from_raw_parts_mut(block, all) };
    if !read_head(LOADER_PATH, file) || !package_ok(file) || !relocate(file, size, relocs) {
        res_free(block);
        return false;
    }
    #[cfg(not(test))]
    {
        stock!(api::MEM_DCACHE_CLEAN, fn(*const u8, u32) -> ())(block, all as u32);
        stock!(api::MEM_DCACHE_SYNC, fn() -> ())();
        unsafe { asm!("dsb sy", "isb sy", options(nostack)) };
    }
    sh.loader_block = block;
    sh.loader_entry = HEADER_SIZE as u32 + entry;
    sh.loader_ctx = null_mut();
    true
}

fn relocate(file: &mut [u8], size: u32, relocs: u32) -> bool {
    let base = (file.as_ptr() as usize as u32).wrapping_add(HEADER_SIZE as u32);
    let table = HEADER_SIZE + size as usize;
    for i in 0..relocs as usize {
        let at = rd_u32(file, table + 4 * i);
        if at > size - 4 {
            return false;
        }
        let at = HEADER_SIZE + at as usize;
        let word = rd_u32(file, at).wrapping_add(base);
        file[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
    true
}

extern "C" fn on_boot_timer(timer: Obj) {
    drop_timer(timer);
    if top_view() == CLOCK_VIEW_ID && !fs_exists(APP_GUARD_PATH) && has_paired_openform_slot() {
        stock!(api::VIEW_STACK_PUSH_VIEW, fn(u16, *const c_void) -> i32)(APPLIST_VIEW_ID, null());
    }
}

extern "C" fn on_settle_timer(timer: Obj) {
    drop_timer(timer);
    if fs_exists(CORE_GUARD_PATH) {
        fs_unlink(CORE_GUARD_PATH);
    }
    unsafe { (*(shared().hooks as *mut Wp1Hooks)).core_block = null_mut() };
}

extern "C" fn core_on_ble(cmd_id: u16, payload: *const u8, len: u32, out: *mut u8, out_cap: u32) -> i32 {
    if payload.is_null() || len == 0 || out.is_null() || out_cap < 32 {
        return 0;
    }
    let p = unsafe { core::slice::from_raw_parts(payload, len as usize) };
    let reply = unsafe { core::slice::from_raw_parts_mut(out, 32) };
    let sh = shared();
    match cmd_id {
        CMD_PUSH if p.len() >= PUSH_HEAD && package_slot(p[0]) => push(sh, p, reply),
        CMD_DELETE if package_slot(p[0]) => {
            fs_unlink(&slot_path(p[0], b'A'));
            changed(sh, p[0]);
            status(reply, 0)
        }
        CMD_OPEN if matches!(top_view(), APPLIST_VIEW_ID | CUSTOM_VIEW_ID) => status(reply, EBUSY),
        CMD_MSG if p.len() == 2 && p[0] == MSG_SUB_SLOT_INFO => slot_info(p[1], reply),
        CMD_MSG if p[0] == MSG_SUB_HEALTH => health(sh, reply),
        _ => 0,
    }
}

fn package_slot(slot: u8) -> bool {
    slot < WP1_APP_SLOTS as u8 || slot == SLOT_LOADER || slot == SLOT_CORE
}

fn changed(sh: &mut Shared, slot: u8) {
    match slot {
        SLOT_LOADER => sh.loader_stale = 1,
        SLOT_CORE => sh.core_stale = 1,
        _ => sh.generation = sh.generation.wrapping_add(1),
    }
}

fn status(reply: &mut [u8], code: i32) -> i32 {
    reply[..4].copy_from_slice(&[b'W', b'P', b'1', code as u8]);
    4
}

fn push(sh: &mut Shared, p: &[u8], reply: &mut [u8]) -> i32 {
    let (slot, flags, at, data) = (p[0], p[1], rd_u32(p, 2) as usize, &p[PUSH_HEAD..]);
    let end = at.saturating_add(data.len());
    let done = 1 << 31 | (slot as u32) << 20 | end as u32 & 0xF_FFFF;
    if flags & PUSH_FIRST != 0 && at == 0 {
        drop_push(sh);
        sh.push_done = 0;
        if data.len() >= 4 && rd_u32(data, 0) == PACKAGE_MAGIC {
            sh.push_buf = res_alloc(FILE_MAX);
            sh.push_slot = slot as u32;
        }
    }
    if sh.push_buf.is_null() {
        if flags & PUSH_LAST != 0 {
            if sh.push_done & !PUSH_FAILED == done {
                return status(reply, if sh.push_done == done { 0 } else { EIO });
            }
            changed(sh, slot);
        }
        return 0;
    }
    if slot as u32 != sh.push_slot || at > sh.push_len as usize || end > FILE_MAX as usize {
        return status(reply, EINVAL);
    }
    unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), sh.push_buf.add(at), data.len()) };
    sh.push_len = sh.push_len.max(end as u32);
    if flags & PUSH_LAST == 0 {
        return status(reply, 0);
    }
    let file = unsafe { core::slice::from_raw_parts(sh.push_buf, end) };
    let rc = if !package_ok(file) {
        EBADMSG
    } else if !fs_replace(&slot_path(slot, b'A'), file) {
        EIO
    } else {
        0
    };
    drop_push(sh);
    sh.push_done = if rc == 0 { done } else { done | PUSH_FAILED };
    changed(sh, slot);
    status(reply, rc)
}

fn drop_push(sh: &mut Shared) {
    let buf = sh.push_buf;
    sh.push_buf = null_mut();
    sh.push_len = 0;
    if !buf.is_null() {
        res_free(buf);
    }
}

fn slot_info(slot: u8, reply: &mut [u8]) -> i32 {
    if slot as usize >= WP1_APP_SLOTS {
        return EINVAL;
    }
    reply.fill(0);
    reply[0] = slot;
    let mut raw = [0u8; HEADER_SIZE];
    if read_head(&slot_path(slot, b'A'), &mut raw) && rd_u32(&raw, 0) == PACKAGE_MAGIC {
        reply[1] = 1;
        reply[2..4].copy_from_slice(&raw[6..8]);
        reply[4..8].copy_from_slice(&raw[0x24..0x28]);
        reply[8..32].copy_from_slice(&raw[8..32]);
    }
    32
}

fn health(sh: &Shared, reply: &mut [u8]) -> i32 {
    reply.fill(0);
    reply[0] = MSG_SUB_HEALTH;
    reply[1] = CORE_VERSION;
    reply[2] = sh.owned as u8;
    reply[3] = !sh.loader_block.is_null() as u8;
    reply[4..8].copy_from_slice(&sh.open_ms.to_le_bytes());
    reply[8..12].copy_from_slice(&sh.generation.to_le_bytes());
    reply[12..16].copy_from_slice(&ui_stack_left().to_le_bytes());
    reply[16] = sh.loader_stale as u8 | (sh.core_stale as u8) << 1;
    32
}

fn ui_stack_left() -> u32 {
    let base = stock_address(UI_STACK_BASE) as *const u32;
    let mut words = 1;
    while words < UI_STACK_WORDS && unsafe { core::ptr::read_volatile(base.add(words)) } == STACK_FILL {
        words += 1;
    }
    4 * (words as u32 - 1)
}

extern "C" fn core_on_msg(msg: *mut u8) -> i32 {
    (!msg.is_null()
        && unsafe { *msg.add(2) } == MSG_APP_ENTER_CLOCK_VIEW
        && matches!(top_view(), CUSTOM_VIEW_ID | APPLIST_VIEW_ID)) as i32
}

fn slot_path(slot: u8, kind: u8) -> [u8; 18] {
    let mut path = [0u8; 18];
    match slot {
        SLOT_LOADER => path.copy_from_slice(LOADER_PATH),
        SLOT_CORE => path.copy_from_slice(CORE_PATH),
        _ => {
            path[..17].copy_from_slice(if kind == b'D' { b"/NOR:/WP1D00.DAT\0" } else { b"/NOR:/WP1A00.BIN\0" });
            path[10] += slot / 10;
            path[11] += slot % 10;
        }
    }
    path
}

fn res_alloc(size: u32) -> *mut u8 {
    stock!(api::UI_MEM_RES_ALLOC, fn(u32) -> *mut u8)(size)
}

fn res_free(block: *mut u8) {
    stock!(api::UI_MEM_RES_FREE, fn(*mut u8) -> ())(block);
}

fn crc32(data: &[u8]) -> u32 {
    stock!(api::STOCK_CRC32, fn(u32, *const u8, usize) -> u32)(0, data.as_ptr(), data.len())
}

fn fs_open(file: &mut FsFile, path: &[u8], flags: u8) -> bool {
    *file = [0; 0x2C];
    stock!(api::FS_OPEN, fn(*mut FsFile, *const u8, u8) -> i32)(file, path.as_ptr(), flags) >= 0
}

fn fs_close(file: &mut FsFile) {
    stock!(api::FS_CLOSE, fn(*mut FsFile) -> i32)(file);
}

fn fs_unlink(path: &[u8]) {
    stock!(api::FS_UNLINK, fn(*const u8) -> i32)(path.as_ptr());
}

fn fs_exists(path: &[u8]) -> bool {
    read_head(path, &mut [])
}

fn read_head(path: &[u8], buf: &mut [u8]) -> bool {
    let mut file: FsFile = [0; 0x2C];
    if !fs_open(&mut file, path, api::FS_O_READ) {
        return false;
    }
    let mut at = 0;
    while at < buf.len() {
        let n = stock!(api::FS_READ, fn(*mut FsFile, *mut u8, usize) -> i32)(
            &mut file,
            unsafe { buf.as_mut_ptr().add(at) },
            buf.len() - at,
        );
        if n <= 0 {
            break;
        }
        at += n as usize;
    }
    fs_close(&mut file);
    at == buf.len()
}

fn fs_replace(path: &[u8], data: &[u8]) -> bool {
    let mut file: FsFile = [0; 0x2C];
    fs_unlink(path);
    if !fs_open(&mut file, path, api::FS_O_WRITE | api::FS_O_CREATE) {
        return false;
    }
    let n = stock!(api::FS_WRITE, fn(*mut FsFile, *const u8, usize) -> i32)(&mut file, data.as_ptr(), data.len());
    let synced = stock!(api::FS_SYNC, fn(*mut FsFile) -> i32)(&mut file);
    fs_close(&mut file);
    n == data.len() as i32 && synced >= 0
}

fn rd_u32(buf: &[u8], at: usize) -> u32 {
    debug_assert!(at + 4 <= buf.len());
    unsafe { core::ptr::read_unaligned(buf.as_ptr().add(at) as *const u32) }
}

fn header_ok(raw: &[u8], kind: u8) -> bool {
    rd_u32(raw, 0) == PACKAGE_MAGIC
        && rd_u32(raw, 4) & 0x00FF_FFFF == 1 | (kind as u32) << 16
        && rd_u32(raw, 0x24) != 0
        && crc32(&raw[..0x34]) == rd_u32(raw, 0x34)
}

fn package_ok(file: &[u8]) -> bool {
    file.len() > HEADER_SIZE
        && crc32(&file[..0x34]) == rd_u32(file, 0x34)
        && (file.len() - HEADER_SIZE) as u64 == rd_u32(file, 0x24) as u64 + 4 * rd_u32(file, 0x2C) as u64
        && crc32(&file[HEADER_SIZE..]) == rd_u32(file, 0x30)
}

fn has_paired_openform_slot() -> bool {
    let mut raw = [0u8; HEADER_SIZE];
    (0..WP1_APP_SLOTS as u8).any(|slot| {
        read_head(&slot_path(slot, b'A'), &mut raw)
            && raw[8..].iter().zip(&OPENFORM).all(|(a, b)| a == b)
            && header_ok(&raw, KIND_APP)
            && fs_exists(&slot_path(slot, b'D'))
    })
}

#[cfg(not(test))]
#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

#[cfg(test)]
mod tests;
