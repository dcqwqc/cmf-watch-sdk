#![no_std]
#![no_main]

//! Clean-room exact-size firmware stub (`wp1-stub-min`) for CMF Watch Pro 1 (D395 / `11.0.0.57`).
//!
//! Fits inside the verified 3,264-byte (`0xCC0`) `0xFF` alignment cave at `0x10000340..0x10001000`
//! between the Cortex-M4 vector table and `0x10001000`, keeping `app.bin` at exact stock size
//! (`0x19B880`) and `TEMP.bin` at exact stock size (`0x1A4200`).

mod ble;
mod symbols;

use core::arch::asm;
use core::ffi::c_void;
use core::mem::{size_of, transmute};
use core::panic::PanicInfo;
use core::ptr::null_mut;

type Obj = *mut c_void;
type FsFile = [u8; 0x2C];
type LoaderMain = extern "C" fn(u16, u8, *mut u8, *mut *mut c_void) -> i32;

const HEADER_SIZE: usize = 0x40;
const KIND_LOADER: u8 = 1;

pub const VIEW_NAME: [u8; 13] = *b"wp1_app_view\0";
static ALLOC_TAG: [u8; 10] = *b"wp1_state\0";
pub(crate) const LOADER_PATH: *const u8 = b"/NOR:/WP1LOAD.BIN\0".as_ptr();
pub(crate) const GUARD_PATH: *const u8 = b"/NOR:/WP1BOOT.FLG\0".as_ptr();

// Strict monochrome RGB565 palette matching stock CMF Watch Pro 1 app list (zero colour).
const BG_BLACK: u16 = 0x0000;
const ROW_BG: u16 = 0x2104;      // #202020 pure neutral dark grey
const ACCENT: u16 = 0xFFFF;      // #FFFFFF pure white
const TEXT_MUTED: u16 = 0x738E;  // #737373 pure neutral mid-grey

const LV_ALIGN_CENTER: u8 = 9;
const LV_TEXT_ALIGN_CENTER: u8 = 2;
const LV_EVENT_CLICKED: u32 = 7;
const LV_OBJ_FLAG_CLICKABLE: u32 = 0x2;
const LV_STYLE_BG_COLOR: u32 = 0x20;
const LV_STYLE_BG_OPA: u32 = 0x21;
const LV_STYLE_RADIUS: u32 = 0x60;
const LV_STYLE_TEXT_COLOR: u32 = 0x457;

const MODE_FALLBACK_MISSING: u8 = 0;
const MODE_FALLBACK_BAD: u8 = 1;
const MODE_CRASH_GUARD: u8 = 2;
const MODE_LOADER_RAM: u8 = 3;

#[repr(C)]
pub struct StubHeader {
    pub magic: [u8; 4],
    pub version: u32,
    pub screen_w: u16,
    pub screen_h: u16,
    pub custom_view_id: u16,
    pub reserved: u16,
    pub view_proc: extern "C" fn(u16, u8, *mut u8) -> i32,
    pub view_name: &'static [u8; 13],
    pub read_accel_xyz: extern "C" fn(*mut [f32; 3]) -> i32,
    pub set_hr_enabled: extern "C" fn(u32),
    pub applist_proc: extern "C" fn(u16, u8, *mut u8) -> i32,
    pub ble_default: unsafe extern "C" fn(),
    pub ble_handle: extern "C" fn(u16, *const u8, u32, *mut u8, u32) -> i32,
}

unsafe impl Sync for StubHeader {}

#[used]
#[unsafe(link_section = ".header")]
pub static HEADER: StubHeader = StubHeader {
    magic: *b"WP1S",
    version: 3,
    screen_w: symbols::SCREEN_WIDTH,
    screen_h: symbols::SCREEN_HEIGHT,
    custom_view_id: symbols::CUSTOM_VIEW_ID,
    reserved: 0,
    view_proc: wp1_view_proc,
    view_name: &VIEW_NAME,
    read_accel_xyz: wp1_read_accel_xyz,
    set_hr_enabled: wp1_set_hr_enabled,
    applist_proc: wp1_applist_proc,
    ble_default: ble::wp1_ble_default,
    ble_handle: ble::wp1_ble_handle,
};

#[repr(C)]
struct StubSession {
    mode: u8,
    _pad: [u8; 3],
    loader_block: *mut u8,
    loader_entry: u32,
    loader_ctx: *mut c_void,
    root: Obj,
    font_open: u32,
    font: [u32; 16],
    style_text: [u32; 4],
}

macro_rules! stock {
    ($addr:expr, fn($($t:ty),*) -> $r:ty) => {
        unsafe { transmute::<usize, extern "C" fn($($t),*) -> $r>($addr as usize) }
    };
}

// Minimal tail-call shims to stock app.bin memcpy/memset (avoids compiler_builtins mem bloat).
#[unsafe(no_mangle)]
#[unsafe(naked)]
pub unsafe extern "C" fn memcpy(_dst: *mut c_void, _src: *const c_void, _n: usize) -> *mut c_void {
    core::arch::naked_asm!(
        ".global __aeabi_memcpy",
        ".global __aeabi_memcpy4",
        ".thumb_func",
        "__aeabi_memcpy:",
        ".thumb_func",
        "__aeabi_memcpy4:",
        "ldr r3, ={f}",
        "bx r3",
        f = const symbols::STOCK_MEMCPY,
    )
}

#[unsafe(no_mangle)]
#[unsafe(naked)]
pub unsafe extern "C" fn __aeabi_memclr(_dst: *mut c_void, _n: usize) {
    core::arch::naked_asm!(
        ".global __aeabi_memclr4",
        ".thumb_func",
        "__aeabi_memclr4:",
        "mov r2, r1",
        "movs r1, #0",
        ".global memset",
        ".thumb_func",
        "memset:",
        "ldr r3, ={f}",
        "bx r3",
        f = const symbols::STOCK_MEMSET,
    )
}

#[inline(always)]
fn crc32(init: u32, ptr: *const u8, len: usize) -> u32 {
    stock!(symbols::STOCK_CRC32, fn(u32, *const u8, usize) -> u32)(init, ptr, len)
}

/// Hooks stock `applist_view` (`0x0012`) to add a one-tap "WP1 APPS" pill on `root` (`[data+0]`).
#[unsafe(no_mangle)]
pub extern "C" fn wp1_applist_proc(view_id: u16, msg_id: u8, msg_data: *mut u8) -> i32 {
    let rc = stock!(symbols::APPLIST_VIEW_PROC, fn(u16, u8, *mut u8) -> i32)(
        view_id, msg_id, msg_data,
    );
    if msg_id == symbols::MSG_VIEW_LAYOUT && rc == 0 {
        unsafe { attach_applist_pill(view_id) };
    }
    rc
}

unsafe fn attach_applist_pill(view_id: u16) {
    let view_data = stock!(symbols::VIEW_GET_DATA, fn(u16) -> *mut *mut c_void)(view_id);
    if view_data.is_null() {
        return;
    }
    let applist_data = unsafe { *view_data.add(3) } as *mut u8;
    if applist_data.is_null() {
        return;
    }
    let root = unsafe { *(applist_data as *const Obj) };
    if root.is_null() {
        return;
    }
    let btn = stock!(symbols::LV_OBJ_CREATE, fn(Obj) -> Obj)(root);
    if btn.is_null() {
        return;
    }
    stock!(symbols::LV_OBJ_SET_POS, fn(Obj, i32, i32) -> ())(btn, 105, 424);
    stock!(symbols::LV_OBJ_SET_SIZE, fn(Obj, i32, i32) -> ())(btn, 200, 52);
    local_style(btn, LV_STYLE_BG_COLOR, ROW_BG as u32);
    local_style(btn, LV_STYLE_BG_OPA, 0xFF);
    local_style(btn, LV_STYLE_RADIUS, 26);
    stock!(symbols::LV_OBJ_ADD_FLAG, fn(Obj, u32) -> ())(btn, LV_OBJ_FLAG_CLICKABLE);
    stock!(symbols::LV_OBJ_ADD_EVENT_CB, fn(Obj, extern "C" fn(Obj), u32, Obj) -> ())(
        btn,
        on_applist_wp1_click,
        LV_EVENT_CLICKED,
        null_mut(),
    );

    let lbl = stock!(symbols::LV_LABEL_CREATE, fn(Obj) -> Obj)(btn);
    if !lbl.is_null() {
        let stock_text_style = unsafe { applist_data.add(0x4F4) } as *const u32;
        stock!(symbols::LV_OBJ_ADD_STYLE, fn(Obj, *const u32, u32) -> ())(lbl, stock_text_style, 0);
        local_style(lbl, LV_STYLE_TEXT_COLOR, ACCENT as u32);
        stock!(symbols::LV_LABEL_SET_TEXT, fn(Obj, *const u8) -> ())(lbl, b"Apps\0".as_ptr());
        stock!(symbols::LV_OBJ_ALIGN, fn(Obj, u8, i32, i32) -> ())(lbl, LV_ALIGN_CENTER, 0, 0);
    }
}

extern "C" fn on_applist_wp1_click(_event: Obj) {
    stock!(symbols::VIEW_STACK_PUSH_VIEW, fn(u16, *const c_void) -> i32)(
        symbols::CUSTOM_VIEW_ID,
        core::ptr::null(),
    );
}

/// Lazy-entry view callback for view `0x00F0` (`wp1_app_view`).
#[unsafe(no_mangle)]
pub extern "C" fn wp1_view_proc(view_id: u16, msg_id: u8, msg_data: *mut u8) -> i32 {
    let view_data = stock!(symbols::VIEW_GET_DATA, fn(u16) -> *mut *mut c_void)(view_id);
    match msg_id {
        symbols::MSG_VIEW_PRELOAD => {
            stock!(symbols::UI_VIEW_LAYOUT, fn(u16) -> i32)(view_id)
        }
        symbols::MSG_VIEW_LAYOUT => unsafe { layout_session(view_id, view_data) },
        symbols::MSG_VIEW_DELETE => {
            unsafe { delete_session(view_id, view_data) };
            0
        }
        _ => unsafe { forward_or_handle(view_id, msg_id, msg_data, view_data) },
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wp1_read_accel_xyz(out: *mut [f32; 3]) -> i32 {
    if out.is_null() {
        return -22;
    }
    stock!(symbols::PROP_ACCEL_GET, fn(*mut [f32; 3]) -> i32)(out)
}

#[unsafe(no_mangle)]
pub extern "C" fn wp1_set_hr_enabled(enable: u32) {
    stock!(symbols::SET_HR_FLAG, fn(u32) -> ())(if enable != 0 { 1 } else { 0 });
}

unsafe fn forward_or_handle(
    view_id: u16,
    msg_id: u8,
    msg_data: *mut u8,
    view_data: *mut *mut c_void,
) -> i32 {
    if !view_data.is_null() {
        let sess = unsafe { *view_data.add(3) } as *mut StubSession;
        if !sess.is_null() {
            let s = unsafe { &mut *sess };
            if s.mode == MODE_LOADER_RAM && !s.loader_block.is_null() {
                let entry: LoaderMain = unsafe {
                    transmute(((s.loader_block as u32 + s.loader_entry) | 1) as usize)
                };
                return entry(view_id, msg_id, msg_data, &mut s.loader_ctx);
            }
        }
    }
    if msg_id == symbols::MSG_VIEW_KEY
        && (msg_data as usize as u32) == symbols::KEY_POWER_SHORT_UP
    {
        stock!(symbols::VIEW_STACK_POP, fn() -> i32)();
    }
    0
}

unsafe fn layout_session(view_id: u16, view_data: *mut *mut c_void) -> i32 {
    if view_data.is_null() {
        return -22;
    }
    unsafe { delete_session(view_id, view_data) };

    let raw = stock!(symbols::APP_MEM_MALLOC, fn(u32, *const u8) -> *mut u8)(
        size_of::<StubSession>() as u32,
        ALLOC_TAG.as_ptr(),
    );
    if raw.is_null() {
        return -12;
    }
    let _ = stock!(symbols::STOCK_MEMSET, fn(*mut u8, i32, usize) -> *mut u8)(
        raw,
        0,
        size_of::<StubSession>(),
    );
    let sess = raw as *mut StubSession;
    let s = unsafe { &mut *sess };
    unsafe { *view_data.add(3) = sess as *mut c_void };

    if fs_exists(GUARD_PATH) {
        fs_unlink(GUARD_PATH);
        s.mode = MODE_CRASH_GUARD;
        return unsafe { layout_fallback(view_id, view_data, s) };
    }

    match load_wp1_loader_ram() {
        Ok((block, entry_off)) => {
            s.loader_block = block;
            s.loader_entry = entry_off;
            s.mode = MODE_LOADER_RAM;

            let armed = fs_write_file(GUARD_PATH, 0, b"WP1G", 3) == 0;
            let entry: LoaderMain =
                unsafe { transmute(((block as u32 + entry_off) | 1) as usize) };
            let rc = entry(
                view_id,
                symbols::MSG_VIEW_LAYOUT,
                view_data as *mut u8,
                &mut s.loader_ctx,
            );
            if rc == 0 {
                return 0;
            }
            if armed {
                fs_unlink(GUARD_PATH);
            }
            unsafe { res_free(block) };
            s.loader_block = null_mut();
            s.loader_entry = 0;
            s.loader_ctx = null_mut();
            s.mode = MODE_FALLBACK_BAD;
            unsafe { layout_fallback(view_id, view_data, s) }
        }
        Err(mode) => {
            s.mode = mode;
            unsafe { layout_fallback(view_id, view_data, s) }
        }
    }
}

unsafe fn delete_session(view_id: u16, view_data: *mut *mut c_void) {
    if view_data.is_null() {
        return;
    }
    let sess = unsafe { *view_data.add(3) } as *mut StubSession;
    if sess.is_null() {
        return;
    }
    unsafe { *view_data.add(3) = null_mut() };
    let s = unsafe { &mut *sess };

    if s.mode == MODE_LOADER_RAM && !s.loader_block.is_null() {
        let entry: LoaderMain =
            unsafe { transmute(((s.loader_block as u32 + s.loader_entry) | 1) as usize) };
        let _ = entry(view_id, symbols::MSG_VIEW_DELETE, null_mut(), &mut s.loader_ctx);
        unsafe { res_free(s.loader_block) };
    } else {
        wp1_set_hr_enabled(0);
        if !s.root.is_null() {
            stock!(symbols::LV_OBJ_DEL, fn(Obj) -> ())(s.root);
        }
        stock!(symbols::LV_STYLE_RESET, fn(*mut u32) -> ())(s.style_text.as_mut_ptr());
        if s.font_open != 0 {
            stock!(symbols::LVGL_BITMAP_FONT_CLOSE, fn(*mut u32) -> ())(s.font.as_mut_ptr());
        }
    }
    stock!(symbols::APP_MEM_FREE, fn(*mut u8) -> ())(sess as *mut u8);
}

#[inline(always)]
unsafe fn rd_u32(p: *const u8, off: usize) -> u32 {
    unsafe { core::ptr::read_unaligned(p.add(off) as *const u32) }
}

fn load_wp1_loader_ram() -> Result<(*mut u8, u32), u8> {
    let mut file = core::mem::MaybeUninit::<FsFile>::uninit();
    if fs_open(file.as_mut_ptr(), LOADER_PATH, symbols::FS_O_READ) < 0 {
        return Err(MODE_FALLBACK_MISSING);
    }
    let res = unsafe { load_open_loader(file.as_mut_ptr()) };
    fs_close(file.as_mut_ptr());
    res
}

unsafe fn load_open_loader(file: *mut FsFile) -> Result<(*mut u8, u32), u8> {
    let mut raw = core::mem::MaybeUninit::<[u8; HEADER_SIZE]>::uninit();
    let rp = raw.as_mut_ptr() as *mut u8;
    if !fs_read_exact(file, rp, HEADER_SIZE) {
        return Err(MODE_FALLBACK_BAD);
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
        return Err(MODE_FALLBACK_BAD);
    }

    let block = stock!(symbols::UI_MEM_RES_ALLOC, fn(u32) -> *mut u8)(image_size);
    if block.is_null() {
        return Err(MODE_FALLBACK_BAD);
    }
    if !fs_read_exact(file, block, image_size as usize) {
        unsafe { res_free(block) };
        return Err(MODE_FALLBACK_BAD);
    }

    let mut crc = crc32(0, block, image_size as usize);
    let base = block as u32;
    let mut scratch = core::mem::MaybeUninit::<[u32; 32]>::uninit();
    let mut rem = reloc_count as usize;
    let mut prev: u32 = 0;
    while rem > 0 {
        let take = if rem < 32 { rem } else { 32 };
        let sp = scratch.as_mut_ptr() as *mut u8;
        if !fs_read_exact(file, sp, take * 4) {
            unsafe { res_free(block) };
            return Err(MODE_FALLBACK_BAD);
        }
        crc = crc32(crc, sp, take * 4);
        let mut i = 0;
        while i < take {
            let off = unsafe { *(sp as *const u32).add(i) };
            if off < prev || off + 4 > image_size {
                unsafe { res_free(block) };
                return Err(MODE_FALLBACK_BAD);
            }
            prev = off + 1;
            let dst = unsafe { block.add(off as usize) as *mut u32 };
            unsafe { core::ptr::write_unaligned(dst, core::ptr::read_unaligned(dst).wrapping_add(base)) };
            i += 1;
        }
        rem -= take;
    }
    if crc != body_crc {
        unsafe { res_free(block) };
        return Err(MODE_FALLBACK_BAD);
    }

    unsafe { asm!("dsb sy", "isb sy", options(nostack)) };
    Ok((block, entry))
}

unsafe fn res_free(ptr: *mut u8) {
    if !ptr.is_null() {
        stock!(symbols::UI_MEM_RES_FREE, fn(*mut u8) -> ())(ptr);
    }
}

pub(crate) fn fs_open(file: *mut FsFile, path: *const u8, flags: u8) -> i32 {
    let _ = stock!(symbols::STOCK_MEMSET, fn(*mut FsFile, i32, usize) -> *mut c_void)(file, 0, 0x2C);
    stock!(symbols::FS_OPEN, fn(*mut FsFile, *const u8, u8) -> i32)(file, path, flags)
}

pub(crate) fn fs_close(file: *mut FsFile) {
    let _ = stock!(symbols::FS_CLOSE, fn(*mut FsFile) -> i32)(file);
}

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

/// Shared file writer used by Crash Guard, BLE `CMD_PUSH`, and BLE `CMD_MSG`.
/// `flags`: bit0 = unlink on offset==0, bit1 = fs_sync before close.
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

pub(crate) fn fs_unlink(path: *const u8) {
    let _ = stock!(symbols::FS_UNLINK, fn(*const u8) -> i32)(path);
}

pub(crate) fn fs_exists(path: *const u8) -> bool {
    let mut file = core::mem::MaybeUninit::<FsFile>::uninit();
    if fs_open(file.as_mut_ptr(), path, symbols::FS_O_READ) >= 0 {
        fs_close(file.as_mut_ptr());
        true
    } else {
        false
    }
}

fn local_style(obj: Obj, prop: u32, val: u32) {
    stock!(symbols::LV_OBJ_SET_LOCAL_STYLE_PROP, fn(Obj, u32, u32, u32) -> ())(obj, prop, val, 0);
}

unsafe fn layout_fallback(
    view_id: u16,
    view_data: *mut *mut c_void,
    s: &mut StubSession,
) -> i32 {
    let disp = unsafe { *view_data };
    let scr = stock!(symbols::LV_DISP_GET_SCR_ACT, fn(*mut c_void) -> Obj)(disp);
    if scr.is_null() {
        return -12;
    }

    let (header_text, title_color): (*const u8, u16) = match s.mode {
        MODE_CRASH_GUARD => (b"CRASH GUARD SAFE\0".as_ptr(), ACCENT),
        MODE_FALLBACK_BAD => (b"LOADER CRC/ERR\0".as_ptr(), ACCENT),
        _ => (b"WP1 SAFE MODE\0".as_ptr(), ACCENT),
    };

    let font_rc = stock!(symbols::LVGL_BITMAP_FONT_OPEN, fn(*mut u32, u32) -> i32)(
        s.font.as_mut_ptr(),
        symbols::FONT_PATH_32,
    );
    s.font_open = (font_rc == 0) as u32;

    stock!(symbols::LV_STYLE_INIT, fn(*mut u32) -> ())(s.style_text.as_mut_ptr());
    if s.font_open != 0 {
        stock!(symbols::LV_STYLE_SET_TEXT_FONT, fn(*mut u32, *const u32) -> ())(
            s.style_text.as_mut_ptr(),
            s.font.as_ptr(),
        );
    }
    stock!(symbols::LV_STYLE_SET_TEXT_OPA, fn(*mut u32, u8) -> ())(s.style_text.as_mut_ptr(), 0xFF);
    stock!(symbols::LV_STYLE_SET_TEXT_ALIGN, fn(*mut u32, u8) -> ())(
        s.style_text.as_mut_ptr(),
        LV_TEXT_ALIGN_CENTER,
    );

    let root = stock!(symbols::LV_OBJ_CREATE, fn(Obj) -> Obj)(scr);
    if root.is_null() {
        return -12;
    }
    s.root = root;
    stock!(symbols::LV_OBJ_SET_SIZE, fn(Obj, i32, i32) -> ())(
        root,
        symbols::SCREEN_WIDTH as i32,
        symbols::SCREEN_HEIGHT as i32,
    );
    stock!(symbols::LV_OBJ_ALIGN, fn(Obj, u8, i32, i32) -> ())(root, LV_ALIGN_CENTER, 0, 0);
    local_style(root, LV_STYLE_BG_COLOR, BG_BLACK as u32);
    local_style(root, LV_STYLE_BG_OPA, 0xFF);

    let labels: [(i32, u16, *const u8); 2] = [
        (160, title_color, header_text),
        (240, TEXT_MUTED, b"PUSH LOADER\nSIDE: EXIT\0".as_ptr()),
    ];
    for (y, col, txt) in labels {
        let lbl = stock!(symbols::LV_LABEL_CREATE, fn(Obj) -> Obj)(root);
        if !lbl.is_null() {
            stock!(symbols::LV_OBJ_SET_POS, fn(Obj, i32, i32) -> ())(lbl, 12, y);
            stock!(symbols::LV_OBJ_SET_SIZE, fn(Obj, i32, i32) -> ())(lbl, 386, 88);
            stock!(symbols::LV_OBJ_ADD_STYLE, fn(Obj, *const u32, u32) -> ())(
                lbl,
                s.style_text.as_ptr(),
                0,
            );
            local_style(lbl, LV_STYLE_TEXT_COLOR, col as u32);
            stock!(symbols::LV_LABEL_SET_TEXT, fn(Obj, *const u8) -> ())(lbl, txt);
        }
    }

    stock!(symbols::UI_VIEW_PAINT, fn(u16) -> i32)(view_id);
    0
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
