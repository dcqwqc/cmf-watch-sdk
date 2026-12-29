#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]

//! Relocatable, warm-reboot-safe boot core (`/NOR:/WP1CORE.BIN`, `slot C`) for CMF Watch Pro 1 (`D395` / `11.0.0.57`).
//!
//! Loaded into `ui_mem` `RES` RAM at boot by `wp1-stub` v4 (`wp1_boot_hook`) under `/NOR:/WP1CORE.FLG`
//! Crash Guard. On entry, copies its own position-independent code into high PSRAM (`0x183F1000`,
//! right above `W1HK` at `0x183F0C40`, outside `ui_mem` `RES` and Zephyr `.bss`) and frees the
//! temporary `RES` allocation so even a warm soft-reboot (`ui_mem_init()`) can never overwrite
//! `W1HK.on_view` or `W1HK.on_msg`.
//!
//! Behavior:
//! 1. Lets stock `clock` (`0x0010`) finish initial boot layout cleanly, then pushes `0x00F0`
//!    (`wp1-loader` -> autostart `"OpenForm"` Blank Canvas) once per boot whenever `WP1LOAD.BIN`
//!    + `"OpenForm"` exist and neither `WP1APP.FLG` nor `WP1LEFT.FLG` is present.
//! 2. Suppresses `MSG_APP_ENTER_CLOCK_VIEW` (`63`) only while `0x00F0` or `0x0012` is active so
//!    screen sleep/wake never kicks the user back to the OEM watchface.
//! 3. Leaves `/NOR:/WP1CORE.FLG` armed for `10 s` (`CORE_SETTLED_MS`) after boot layout, then
//!    unlinks it cleanly.

#[path = "../../wp1-loader/src/api.rs"]
mod api;

#[cfg(not(test))]
use core::arch::asm;
use core::ffi::c_void;
use core::mem::transmute;
#[cfg(not(test))]
use core::panic::PanicInfo;
use core::ptr::null;

type Obj = api::Obj;
type FsFile = [u8; 0x2C];
type ViewProc = extern "C" fn(u16, u8, *mut u8) -> i32;

const W1HK_MAGIC: u32 = 0x4B48_3157; // "W1HK"
#[cfg(test)]
const CORE_CACHE_MAGIC: u32 = 0x434F_5245; // "CORE"
#[cfg(not(test))]
const CORE_RESIDENT_BASE: u32 = 0x187F_F000;
#[cfg(not(test))]
const CORE_RESIDENT_MAX: usize = 0x0E00;
#[cfg(not(test))]
const CORE_STATE_ADDR: u32 = 0x187F_FE00;
#[cfg(not(test))]
const CORE_CACHE_ADDR: u32 = 0x187F_FE20;

const CLOCK_VIEW_ID: u16 = 0x0010;
const APPLIST_VIEW_ID: u16 = 0x0012;
const CUSTOM_VIEW_ID: u16 = 0x00F0;
const MSG_VIEW_LAYOUT: u8 = api::MSG_VIEW_LAYOUT;
const MSG_APP_ENTER_CLOCK_VIEW: u8 = 63;

const BOOT_PUSH_DELAY_MS: u32 = 150;
const CORE_SETTLED_MS: u32 = 10_000;
const WP1_APP_SLOTS: usize = api::WP1_APP_SLOTS;
const WP1_APP_MAX_BYTES: u32 = api::WP1_APP_MAX_BYTES;
const HEADER_SIZE: usize = 0x40;
const KIND_APP: u8 = 2;

const FS_O_READ: u8 = api::FS_O_READ;

// Verified stock `11.0.0.57` Thumb entry addresses (`fw/wp1-loader/src/api.rs` + `docs/recon-wp1.md`).
const VIEW_STACK_GET_TOP: u32 = 0x1011_09A9;
const VIEW_STACK_PUSH_VIEW: u32 = api::VIEW_STACK_PUSH_VIEW;
const LV_TIMER_CREATE: u32 = api::LV_TIMER_CREATE;
const LV_TIMER_DEL: u32 = api::LV_TIMER_DEL;
const FS_OPEN: u32 = api::FS_OPEN;
const FS_CLOSE: u32 = api::FS_CLOSE;
const FS_READ: u32 = api::FS_READ;
const FS_UNLINK: u32 = api::FS_UNLINK;
#[cfg(not(test))]
const UI_MEM_RES_FREE: u32 = api::UI_MEM_RES_FREE;
#[cfg(not(test))]
const MEM_DCACHE_CLEAN: u32 = api::MEM_DCACHE_CLEAN;
#[cfg(not(test))]
const MEM_DCACHE_SYNC: u32 = api::MEM_DCACHE_SYNC;
const STOCK_CRC32: u32 = 0x100A_4C11;
const CMD_PUSH: u16 = 0x90A1;
const CMD_DELETE: u16 = 0x90A2;
const CMD_MSG: u16 = 0x90A5;
const MSG_SUB_SLOT_INFO: u8 = 0x04;

/// Exact binary layout of `wp1-stub` v4's `Wp1Hooks` at `0x183F0C40`.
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

#[repr(C)]
struct CoreState {
    boot_armed: u32,
    last_boot_ms: u32,
    boot_timer_fn: u32,
    settle_timer_fn: u32,
}

/// Persistent PSRAM cache header at `0x187F_FE20` (`CORE_CACHE_ADDR`, 12 bytes).
/// Invalidated automatically by `wp1-core` on `CMD_PUSH` (`0x90A1`) or `CMD_DELETE` (`0x90A2`).
#[repr(C)]
pub struct CoreCache {
    pub magic: u32,      // CORE_CACHE_MAGIC ("CORE") when valid
    pub icon_buf: *mut u8,
    pub total_rows: u16,
    pub custom_count: u16,
}

macro_rules! stock {
    ($addr:expr, fn($($t:ty),*) -> $r:ty) => {
        unsafe { transmute::<usize, extern "C" fn($($t),*) -> $r>(stock_address($addr)) }
    };
}

#[cfg(not(test))]
fn stock_address(addr: u32) -> usize {
    addr as usize
}

#[cfg(not(test))]
fn core_state() -> &'static mut CoreState {
    unsafe { &mut *(CORE_STATE_ADDR as *mut CoreState) }
}

#[cfg(not(test))]
fn core_cache() -> &'static mut CoreCache {
    unsafe { &mut *(CORE_CACHE_ADDR as *mut CoreCache) }
}

#[cfg(test)]
use tests::{core_cache, core_state, stock_address};

#[unsafe(no_mangle)]
#[unsafe(link_section = ".entry")]
pub extern "C" fn core_main(hk: *mut Wp1Hooks) -> i32 {
    if hk.is_null() {
        return -22;
    }
    let h = unsafe { &mut *hk };
    if h.magic != W1HK_MAGIC || h.version < 4 {
        return -95;
    }

    let st = core_state();
    st.boot_armed = 0;
    st.last_boot_ms = 0;

    // Reset persistent drawer cache header on boot (RES heap was reset).
    let cc = core_cache();
    cc.magic = 0;
    cc.icon_buf = core::ptr::null_mut();
    cc.total_rows = 0;
    cc.custom_count = 0;

    #[cfg(not(test))]
    {
        let src = h.core_block;
        if src.is_null() {
            return -22;
        }
        // Linked directly at CORE_RESIDENT_BASE (0x183F1000) with zero relocations.
        // Copy byte-by-byte inline (no external memcpy call) so core_main is 100% PIC while running from RES RAM.
        let dst = CORE_RESIDENT_BASE as *mut u8;
        let mut i = 0usize;
        while i < CORE_RESIDENT_MAX {
            unsafe {
                core::ptr::write_volatile(dst.add(i), core::ptr::read_volatile(src.add(i)));
            }
            i += 1;
        }
        stock!(MEM_DCACHE_CLEAN, fn(*const u8, u32) -> ())(dst as *const u8, CORE_RESIDENT_MAX as u32);
        stock!(MEM_DCACHE_SYNC, fn() -> ())();
        unsafe { asm!("dsb sy", "isb sy", options(nostack)) };

        st.boot_timer_fn = on_boot_timer as *const () as usize as u32;
        st.settle_timer_fn = on_settle_timer as *const () as usize as u32;
        h.on_view = Some(core_on_view);
        h.on_ble = Some(core_on_ble);
        h.on_msg = Some(core_on_msg);
        h.core_block = dst;
        stock!(UI_MEM_RES_FREE, fn(*mut u8) -> ())(src);
    }

    #[cfg(test)]
    {
        st.boot_timer_fn = on_boot_timer as *const () as usize as u32;
        st.settle_timer_fn = on_settle_timer as *const () as usize as u32;
        h.on_view = Some(core_on_view);
        h.on_ble = Some(core_on_ble);
        h.on_msg = Some(core_on_msg);
    }

    0
}

#[cfg(not(test))]
extern "C" fn on_nothing(_timer: Obj) {}

fn now_ms() -> u32 {
    #[cfg(not(test))]
    {
        let timer = stock!(LV_TIMER_CREATE, fn(extern "C" fn(Obj), u32, Obj) -> Obj)(
            on_nothing,
            u32::MAX,
            core::ptr::null_mut(),
        );
        if timer.is_null() {
            return 0;
        }
        let now = unsafe { *(timer as *const u32).add(1) };
        stock!(LV_TIMER_DEL, fn(Obj) -> ())(timer);
        now
    }
    #[cfg(test)]
    {
        50_000
    }
}

extern "C" fn core_on_view(view_id: u16, msg_id: u8, _msg_data: *mut u8) -> i32 {
    if view_id == CLOCK_VIEW_ID && msg_id == MSG_VIEW_LAYOUT {
        let st = core_state();
        let now = now_ms();
        // Reset boot_armed if uptime went backwards (warm soft-reboot with PSRAM retained).
        if st.boot_armed != 0 && now < st.last_boot_ms {
            st.boot_armed = 0;
        }
        if st.boot_armed == 0 {
            st.boot_armed = 1;
            st.last_boot_ms = now;
            #[cfg(not(test))]
            let (boot_cb, settle_cb): (extern "C" fn(Obj), extern "C" fn(Obj)) = unsafe {
                (
                    transmute(st.boot_timer_fn as usize),
                    transmute(st.settle_timer_fn as usize),
                )
            };
            #[cfg(test)]
            let (boot_cb, settle_cb): (extern "C" fn(Obj), extern "C" fn(Obj)) = (on_boot_timer, on_settle_timer);
            let _ = stock!(LV_TIMER_CREATE, fn(extern "C" fn(Obj), u32, Obj) -> Obj)(
                boot_cb,
                BOOT_PUSH_DELAY_MS,
                core::ptr::null_mut(),
            );
            let _ = stock!(LV_TIMER_CREATE, fn(extern "C" fn(Obj), u32, Obj) -> Obj)(
                settle_cb,
                CORE_SETTLED_MS,
                core::ptr::null_mut(),
            );
        }
    }
    -1
}

extern "C" fn on_boot_timer(timer: Obj) {
    if !timer.is_null() {
        stock!(LV_TIMER_DEL, fn(Obj) -> ())(timer);
    }
    core_state().last_boot_ms = now_ms().saturating_add(1500);
    let top = stock!(VIEW_STACK_GET_TOP, fn() -> u16)();
    if top != CLOCK_VIEW_ID {
        return;
    }
    let loader = *b"/NOR:/WP1LOAD.BIN\0";
    let app_guard = *b"/NOR:/WP1APP.FLG\0";
    let left_flag = *b"/NOR:/WP1LEFT.FLG\0";
    if fs_exists(&loader) && !fs_exists(&app_guard) && !fs_exists(&left_flag) && has_paired_openform_slot() {
        let _ = stock!(VIEW_STACK_PUSH_VIEW, fn(u16, *const c_void) -> i32)(CUSTOM_VIEW_ID, null());
    }
}

/// Optional BLE hook (`W1HK.on_ble`).
/// CRITICAL: `wp1-stub` treats `0` as "pass through to default handler", `> 0` as reply byte count,
/// and `< 0` as an error rejection. Always return `0` for any unhandled command.
extern "C" fn core_on_ble(
    cmd_id: u16,
    payload: *const u8,
    len: u32,
    out: *mut u8,
    out_cap: u32,
) -> i32 {
    if cmd_id == CMD_PUSH || cmd_id == CMD_DELETE {
        // Invalidate drawer icon/slot cache on any slot install or delete, then pass through.
        core_cache().magic = 0;
        return 0;
    }
    if cmd_id != CMD_MSG || payload.is_null() || len != 2 || out.is_null() || out_cap < 32 {
        return 0;
    }
    let sub = unsafe { *payload };
    if sub != MSG_SUB_SLOT_INFO {
        return 0;
    }
    let slot = unsafe { *payload.add(1) };
    if slot as usize >= WP1_APP_SLOTS {
        return -22;
    }
    let mut rep = [0u8; 32];
    rep[0] = slot;
    let mut path = *b"/NOR:/WP1A00.BIN\0";
    path[10] = b'0' + (slot / 10);
    path[11] = b'0' + (slot % 10);
    let mut file: FsFile = [0; 0x2C];
    let mut raw = [0u8; HEADER_SIZE];
    if fs_open(&mut file, &path, FS_O_READ) >= 0 {
        let ok = fs_read_exact(&mut file, &mut raw);
        fs_close(&mut file);
        if ok && rd_u32(&raw, 0) == 0x4132_5057 {
            rep[1] = 1;
            rep[2] = raw[6];
            rep[3] = raw[7];
            let mut i = 0;
            while i < 4 {
                rep[4 + i] = raw[0x24 + i];
                i += 1;
            }
            let mut j = 0;
            while j < 24 {
                rep[8 + j] = raw[8 + j];
                j += 1;
            }
        }
    }
    let mut k = 0;
    while k < 32 {
        unsafe { core::ptr::write_volatile(out.add(k), rep[k]) };
        k += 1;
    }
    32
}

extern "C" fn on_settle_timer(timer: Obj) {
    if !timer.is_null() {
        stock!(LV_TIMER_DEL, fn(Obj) -> ())(timer);
    }
    let core_guard = *b"/NOR:/WP1CORE.FLG\0";
    let _ = stock!(FS_UNLINK, fn(*const u8) -> i32)(core_guard.as_ptr());
}

extern "C" fn core_on_msg(msg: *mut u8) -> i32 {
    if msg.is_null() {
        return 0;
    }
    let mtype = unsafe { *msg.add(2) };
    if mtype == MSG_APP_ENTER_CLOCK_VIEW {
        let top = stock!(VIEW_STACK_GET_TOP, fn() -> u16)();
        if top == CUSTOM_VIEW_ID || top == APPLIST_VIEW_ID {
            return 1;
        }
    }
    0
}

fn fs_open(file: &mut FsFile, path: &[u8], flags: u8) -> i32 {
    *file = [0; 0x2C];
    stock!(FS_OPEN, fn(*mut FsFile, *const u8, u8) -> i32)(file, path.as_ptr(), flags)
}

fn fs_close(file: &mut FsFile) {
    let _ = stock!(FS_CLOSE, fn(*mut FsFile) -> i32)(file);
}

fn fs_exists(path: &[u8]) -> bool {
    let mut file: FsFile = [0; 0x2C];
    if fs_open(&mut file, path, FS_O_READ) >= 0 {
        fs_close(&mut file);
        true
    } else {
        false
    }
}

fn fs_read_exact(file: &mut FsFile, mut buf: &mut [u8]) -> bool {
    let read = stock!(FS_READ, fn(*mut FsFile, *mut u8, usize) -> i32);
    while !buf.is_empty() {
        let n = read(file, buf.as_mut_ptr(), buf.len());
        if n <= 0 {
            return false;
        }
        buf = &mut buf[n as usize..];
    }
    true
}

#[inline(always)]
fn rd_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn is_valid_openform_header(raw: &[u8; HEADER_SIZE]) -> bool {
    let magic = rd_u32(raw, 0);
    let abi_kind = rd_u32(raw, 4);
    let image_size = rd_u32(raw, 0x24);
    let hdr_crc = rd_u32(raw, 0x34);
    if magic != 0x4132_5057
        || (abi_kind & 0x00FF_FFFF) != (1 | ((KIND_APP as u32) << 16))
        || image_size == 0
        || image_size > WP1_APP_MAX_BYTES
    {
        return false;
    }
    let want = *b"OpenForm\0";
    let mut i = 0;
    while i < want.len() {
        if raw[8 + i] != want[i] {
            return false;
        }
        i += 1;
    }
    let crc = stock!(STOCK_CRC32, fn(u32, *const u8, usize) -> u32)(0, raw.as_ptr(), 0x34);
    crc == hdr_crc
}

fn has_paired_openform_slot() -> bool {
    let mut file: FsFile = [0; 0x2C];
    let mut raw = [0u8; HEADER_SIZE];
    for slot in 0..WP1_APP_SLOTS {
        let mut path = *b"/NOR:/WP1A00.BIN\0";
        path[10] = b'0' + (slot as u8 / 10);
        path[11] = b'0' + (slot as u8 % 10);
        if fs_open(&mut file, &path, FS_O_READ) < 0 {
            continue;
        }
        let ok = fs_read_exact(&mut file, &mut raw);
        fs_close(&mut file);
        if ok && is_valid_openform_header(&raw) {
            let mut store = *b"/NOR:/WP1D00.DAT\0";
            store[10] = b'0' + (slot as u8 / 10);
            store[11] = b'0' + (slot as u8 % 10);
            if fs_exists(&store) {
                return true;
            }
        }
    }
    false
}

#[cfg(not(test))]
#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::offset_of;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::ffi::CStr;
    use std::sync::Mutex;
    use wp2_core::pkg;

    #[derive(Default)]
    struct World {
        files: BTreeMap<String, Vec<u8>>,
        open: BTreeMap<u32, (String, usize)>,
        next: u32,
        top_view: u16,
        pushed: Vec<u16>,
        timers: Vec<(usize, u32, extern "C" fn(Obj))>,
        deleted_timers: usize,
    }

    thread_local!(static WORLD: RefCell<World> = RefCell::default());
    static LOCK: Mutex<()> = Mutex::new(());
    static mut TEST_STATE: CoreState = CoreState {
        boot_armed: 0,
        last_boot_ms: 0,
        boot_timer_fn: 0,
        settle_timer_fn: 0,
    };
    static mut TEST_CACHE: CoreCache = CoreCache {
        magic: 0,
        icon_buf: core::ptr::null_mut(),
        total_rows: 0,
        custom_count: 0,
    };

    pub fn core_state() -> &'static mut CoreState {
        unsafe { &mut *core::ptr::addr_of_mut!(TEST_STATE) }
    }

    pub fn core_cache() -> &'static mut CoreCache {
        unsafe { &mut *core::ptr::addr_of_mut!(TEST_CACHE) }
    }

    fn world<T>(f: impl FnOnce(&mut World) -> T) -> T {
        WORLD.with(|w| f(&mut w.borrow_mut()))
    }

    fn path_name(p: *const u8) -> String {
        unsafe { CStr::from_ptr(p as *const _) }
            .to_str()
            .unwrap()
            .strip_prefix("/NOR:/")
            .unwrap()
            .to_string()
    }

    extern "C" fn open(file: *mut FsFile, path: *const u8, _flags: u8) -> i32 {
        let name = path_name(path);
        world(|w| {
            if !w.files.contains_key(&name) {
                return -2;
            }
            w.next += 1;
            w.open.insert(w.next, (name, 0));
            unsafe { (&mut *file)[..4].copy_from_slice(&w.next.to_le_bytes()) };
            0
        })
    }

    extern "C" fn close(file: *mut FsFile) -> i32 {
        let h = u32::from_le_bytes(unsafe { [(*file)[0], (*file)[1], (*file)[2], (*file)[3]] });
        world(|w| w.open.remove(&h).map_or(-9, |_| 0))
    }

    extern "C" fn read(file: *mut FsFile, out: *mut u8, len: usize) -> i32 {
        let h = u32::from_le_bytes(unsafe { [(*file)[0], (*file)[1], (*file)[2], (*file)[3]] });
        world(|w| {
            let (name, at) = w.open.get_mut(&h).unwrap();
            let data = &w.files[name];
            let n = len.min(data.len() - *at);
            unsafe { core::ptr::copy_nonoverlapping(data[*at..].as_ptr(), out, n) };
            *at += n;
            n as i32
        })
    }

    extern "C" fn unlink(path: *const u8) -> i32 {
        let name = path_name(path);
        world(|w| w.files.remove(&name).map_or(-2, |_| 0))
    }

    extern "C" fn get_top() -> u16 {
        world(|w| w.top_view)
    }

    extern "C" fn push_view(vid: u16, _param: *const c_void) -> i32 {
        world(|w| {
            w.pushed.push(vid);
            w.top_view = vid;
        });
        0
    }

    extern "C" fn timer_create(cb: extern "C" fn(Obj), period: u32, _user: Obj) -> Obj {
        world(|w| {
            let id = w.timers.len() + 1;
            w.timers.push((id, period, cb));
            id as Obj
        })
    }

    extern "C" fn timer_del(_t: Obj) {
        world(|w| w.deleted_timers += 1);
    }

    extern "C" fn crc32_fn(init: u32, ptr: *const u8, len: usize) -> u32 {
        let slice = unsafe { core::slice::from_raw_parts(ptr, len) };
        pkg::crc32(init, slice)
    }

    pub fn stock_address(addr: u32) -> usize {
        match addr {
            FS_OPEN => open as *const () as usize,
            FS_CLOSE => close as *const () as usize,
            FS_READ => read as *const () as usize,
            FS_UNLINK => unlink as *const () as usize,
            VIEW_STACK_GET_TOP => get_top as *const () as usize,
            VIEW_STACK_PUSH_VIEW => push_view as *const () as usize,
            LV_TIMER_CREATE => timer_create as *const () as usize,
            LV_TIMER_DEL => timer_del as *const () as usize,
            STOCK_CRC32 => crc32_fn as *const () as usize,
            _ => unreachable!("unexpected stock address {addr:#x}"),
        }
    }

    fn make_pkg(name: &str) -> Vec<u8> {
        let image = [0u8; 16];
        let mut h = vec![0u8; HEADER_SIZE];
        h[..4].copy_from_slice(b"WP2A");
        h[4..6].copy_from_slice(&1u16.to_le_bytes());
        h[6] = KIND_APP;
        h[8..8 + name.len()].copy_from_slice(name.as_bytes());
        h[0x20..0x24].copy_from_slice(&1u32.to_le_bytes());
        h[0x24..0x28].copy_from_slice(&(image.len() as u32).to_le_bytes());
        h[0x30..0x34].copy_from_slice(&pkg::crc32(0, &image).to_le_bytes());
        let crc = pkg::crc32(0, &h[..0x34]);
        h[0x34..0x38].copy_from_slice(&crc.to_le_bytes());
        h.extend(image);
        h
    }

    fn fresh_hooks() -> Wp1Hooks {
        Wp1Hooks {
            magic: W1HK_MAGIC,
            version: 4,
            on_view: None,
            on_key: None,
            on_ble: None,
            on_msg: None,
            core_block: core::ptr::null_mut(),
            safe_mode: 0,
            applist_ram: 0,
            inbox_len: 0,
            outbox_len: 0,
            _pad: 0,
            inbox: [0; 256],
            outbox: [0; 256],
        }
    }

    #[test]
    fn hooks_abi_matches_wp1_stub_v4() {
        let p = core::mem::size_of::<usize>();
        assert_eq!(offset_of!(Wp1Hooks, magic), 0);
        assert_eq!(offset_of!(Wp1Hooks, version), 4);
        assert_eq!(offset_of!(Wp1Hooks, on_view), 8);
        assert_eq!(offset_of!(Wp1Hooks, on_key), 8 + p);
        assert_eq!(offset_of!(Wp1Hooks, on_ble), 8 + 2 * p);
        assert_eq!(offset_of!(Wp1Hooks, on_msg), 8 + 3 * p);
        assert_eq!(offset_of!(Wp1Hooks, core_block), 8 + 4 * p);
        assert_eq!(offset_of!(Wp1Hooks, safe_mode), 8 + 5 * p);
        assert_eq!(offset_of!(Wp1Hooks, inbox_len), 8 + 5 * p + 2);
        assert_eq!(offset_of!(Wp1Hooks, inbox), 8 + 5 * p + 8);
        assert_eq!(offset_of!(Wp1Hooks, outbox), 8 + 5 * p + 8 + 256);
    }

    #[test]
    fn boot_pushes_openform_once_and_disarms_core_guard_on_settle() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        world(|w| {
            *w = World { top_view: CLOCK_VIEW_ID, ..World::default() };
            w.files.insert("WP1CORE.FLG".into(), b"wp1_".to_vec());
            w.files.insert("WP1LOAD.BIN".into(), b"loader".to_vec());
            w.files.insert("WP1A00.BIN".into(), make_pkg("OpenForm"));
            w.files.insert("WP1D00.DAT".into(), vec![1; 84]);
        });
        let mut hk = fresh_hooks();
        assert_eq!(core_main(&mut hk), 0);
        assert!(hk.on_view.is_some());
        assert!(hk.on_ble.is_some());
        assert!(hk.on_msg.is_some());

        // Test CMD_MSG sub-op 0x04 (slot info) returns metadata for slot 0 and passes through all other commands.
        let mut out = [0u8; 32];
        let req = [MSG_SUB_SLOT_INFO, 0u8];
        let on_ble = hk.on_ble.unwrap();
        assert_eq!(on_ble(CMD_MSG, req.as_ptr(), 2, out.as_mut_ptr(), 32), 32);
        assert_eq!(out[0], 0);
        assert_eq!(out[1], 1);
        assert_eq!(&out[8..16], b"OpenForm");
        // All normal commands MUST return 0 (pass through to wp1-stub default handler),
        // and CMD_PUSH / CMD_DELETE invalidate CoreCache.
        for (cmd, p) in [
            (0x90A1u16, [0u8, 0].as_slice()),
            (0x90A2u16, [0u8].as_slice()),
            (0x90A3u16, [200u8, 0].as_slice()),
            (0x90A4u16, [0xF0u8, 0].as_slice()),
            (0x90A5u16, [0x01u8, 0xE0].as_slice()),
            (0x90A5u16, [0x02u8].as_slice()),
            (0x90A5u16, [0x03u8].as_slice()),
        ] {
            if cmd == CMD_PUSH || cmd == CMD_DELETE {
                core_cache().magic = CORE_CACHE_MAGIC;
            }
            assert_eq!(on_ble(cmd, p.as_ptr(), p.len() as u32, out.as_mut_ptr(), 32), 0);
            if cmd == CMD_PUSH || cmd == CMD_DELETE {
                assert_eq!(core_cache().magic, 0);
            }
        }

        assert_eq!(hk.on_view.unwrap()(CLOCK_VIEW_ID, MSG_VIEW_LAYOUT, core::ptr::null_mut()), -1);
        assert_eq!(hk.on_view.unwrap()(CLOCK_VIEW_ID, MSG_VIEW_LAYOUT, core::ptr::null_mut()), -1);
        let timers = world(|w| w.timers.clone());
        assert_eq!(timers.len(), 2);
        assert_eq!(timers[0].1, BOOT_PUSH_DELAY_MS);
        assert_eq!(timers[1].1, CORE_SETTLED_MS);

        timers[0].2(timers[0].0 as Obj);
        assert_eq!(world(|w| w.pushed.clone()), vec![CUSTOM_VIEW_ID]);
        assert!(world(|w| w.files.contains_key("WP1CORE.FLG")));

        timers[1].2(timers[1].0 as Obj);
        assert!(!world(|w| w.files.contains_key("WP1CORE.FLG")));
    }

    #[test]
    fn msg_hook_blocks_clock_kickback_only_while_openform_active() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut hk = fresh_hooks();
        assert_eq!(core_main(&mut hk), 0);
        let on_msg = hk.on_msg.unwrap();

        let mut msg_clock = [0u8; 16];
        msg_clock[2] = MSG_APP_ENTER_CLOCK_VIEW;
        let mut msg_other = [0u8; 16];
        msg_other[2] = 23;

        world(|w| w.top_view = CUSTOM_VIEW_ID);
        assert_eq!(on_msg(msg_clock.as_mut_ptr()), 1);
        assert_eq!(on_msg(msg_other.as_mut_ptr()), 0);

        world(|w| w.top_view = APPLIST_VIEW_ID);
        assert_eq!(on_msg(msg_clock.as_mut_ptr()), 1);

        world(|w| w.top_view = 0x0031);
        assert_eq!(on_msg(msg_clock.as_mut_ptr()), 0);
    }

    #[test]
    fn skips_boot_push_when_app_guard_present() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        world(|w| {
            *w = World { top_view: CLOCK_VIEW_ID, ..World::default() };
            w.files.insert("WP1CORE.FLG".into(), b"wp1_".to_vec());
            w.files.insert("WP1LOAD.BIN".into(), b"loader".to_vec());
            w.files.insert("WP1APP.FLG".into(), b"WP1A".to_vec());
            w.files.insert("WP1A00.BIN".into(), make_pkg("OpenForm"));
        });
        let mut hk = fresh_hooks();
        assert_eq!(core_main(&mut hk), 0);
        hk.on_view.unwrap()(CLOCK_VIEW_ID, MSG_VIEW_LAYOUT, core::ptr::null_mut());
        let timers = world(|w| w.timers.clone());
        timers[0].2(timers[0].0 as Obj);
        assert!(world(|w| w.pushed.is_empty()));
    }
}
