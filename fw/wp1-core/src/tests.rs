use super::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::CStr;
use std::sync::{Mutex, MutexGuard};
use wp2_core::pkg;

#[derive(Default)]
struct World {
    files: BTreeMap<String, Vec<u8>>,
    open: BTreeMap<u32, (String, usize)>,
    next: u32,
    now: u32,
    top: u16,
    pushed: Vec<u16>,
    timers: Vec<(usize, u32, extern "C" fn(Obj))>,
    flash: u32,
    blocks: BTreeMap<usize, u32>,
    no_memory: bool,
    full: bool,
    loader: Vec<u8>,
    loader_rc: i32,
}

thread_local!(static WORLD: RefCell<World> = RefCell::default());
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
static mut SHARED: core::mem::MaybeUninit<Shared> = core::mem::MaybeUninit::zeroed();
static STACK: [u32; UI_STACK_WORDS] = {
    let mut words = [STACK_FILL; UI_STACK_WORDS];
    words[0] = 0xF0F0_F0F0;
    words[301] = 7;
    words
};

pub fn shared() -> &'static mut Shared {
    unsafe { (*(&raw mut SHARED)).assume_init_mut() }
}

fn world<T>(f: impl FnOnce(&mut World) -> T) -> T {
    WORLD.with(|w| f(&mut w.borrow_mut()))
}

fn name(path: *const u8) -> String {
    unsafe { CStr::from_ptr(path as *const _) }.to_str().unwrap().strip_prefix("/NOR:/").unwrap().to_string()
}

fn handle(file: *mut FsFile) -> u32 {
    rd_u32(unsafe { &*file }, 0)
}

extern "C" fn open(file: *mut FsFile, path: *const u8, flags: u8) -> i32 {
    let path = name(path);
    world(|w| {
        if !w.files.contains_key(&path) {
            if flags & api::FS_O_CREATE == 0 {
                return -2;
            }
            w.flash += 1;
            w.files.insert(path.clone(), Vec::new());
        }
        w.next += 1;
        w.open.insert(w.next, (path, 0));
        unsafe { (&mut *file)[..4].copy_from_slice(&w.next.to_le_bytes()) };
        0
    })
}

extern "C" fn close(file: *mut FsFile) -> i32 {
    world(|w| w.open.remove(&handle(file)).map_or(-9, |_| 0))
}

extern "C" fn read(file: *mut FsFile, out: *mut u8, len: usize) -> i32 {
    world(|w| {
        let (path, at) = w.open.get_mut(&handle(file)).unwrap();
        let data = &w.files[path];
        let n = len.min(data.len() - *at).min(512);
        unsafe { core::ptr::copy_nonoverlapping(data[*at..].as_ptr(), out, n) };
        *at += n;
        n as i32
    })
}

extern "C" fn write(file: *mut FsFile, data: *const u8, len: usize) -> i32 {
    world(|w| {
        w.flash += 1;
        if w.full {
            return -28;
        }
        let path = w.open[&handle(file)].0.clone();
        w.files.insert(path, unsafe { core::slice::from_raw_parts(data, len) }.to_vec());
        len as i32
    })
}

extern "C" fn unlink(path: *const u8) -> i32 {
    let path = name(path);
    world(|w| {
        let there = w.files.remove(&path).is_some();
        w.flash += there as u32;
        there as i32 - 1
    })
}

extern "C" fn alloc(size: u32) -> *mut u8 {
    if world(|w| w.no_memory) {
        return null_mut();
    }
    let block = Box::leak(vec![0u64; size as usize / 8 + 1].into_boxed_slice()).as_mut_ptr() as *mut u8;
    world(|w| w.blocks.insert(block as usize, size));
    block
}

extern "C" fn free(block: *mut u8) {
    assert!(world(|w| w.blocks.remove(&(block as usize))).is_some(), "freed twice or never allocated");
}

extern "C" fn top() -> u16 {
    world(|w| w.top)
}

extern "C" fn push_view(view: u16, _param: *const c_void) -> i32 {
    world(|w| w.pushed.push(view));
    0
}

extern "C" fn timer_create(callback: extern "C" fn(Obj), period: u32, _user: Obj) -> Obj {
    let t = Box::leak(vec![0u64; 8].into_boxed_slice()).as_mut_ptr() as *mut u32;
    world(|w| {
        unsafe { *t.add(1) = w.now };
        w.timers.push((t as usize, w.now.saturating_add(period), callback));
    });
    t as Obj
}

extern "C" fn tick() -> u32 {
    world(|w| w.now)
}

pub fn marked_since_boot() -> bool {
    let mark = on_boot_mark as *const () as usize;
    world(|w| w.timers.iter().any(|(_, _, f)| *f as *const () as usize == mark))
}

extern "C" fn timer_del(t: Obj) {
    world(|w| w.timers.retain(|(at, ..)| *at != t as usize));
}

extern "C" fn checksum(init: u32, data: *const u8, len: usize) -> u32 {
    pkg::crc32(init, unsafe { core::slice::from_raw_parts(data, len) })
}

extern "C" fn view_data(_view: u16) -> *mut u8 {
    8 as *mut u8
}

extern "C" fn nothing() -> i32 {
    0
}

pub fn stock_address(addr: u32) -> usize {
    match addr {
        api::FS_OPEN => open as *const () as usize,
        api::FS_CLOSE => close as *const () as usize,
        api::FS_READ => read as *const () as usize,
        api::FS_WRITE => write as *const () as usize,
        api::FS_UNLINK => unlink as *const () as usize,
        api::UI_MEM_RES_ALLOC => alloc as *const () as usize,
        api::UI_MEM_RES_FREE => free as *const () as usize,
        api::VIEW_STACK_GET_TOP => top as *const () as usize,
        api::VIEW_STACK_PUSH_VIEW => push_view as *const () as usize,
        api::VIEW_GET_DATA => view_data as *const () as usize,
        api::LV_TIMER_CREATE => timer_create as *const () as usize,
        api::LV_TICK_GET => tick as *const () as usize,
        api::LV_TIMER_DEL => timer_del as *const () as usize,
        api::STOCK_CRC32 => checksum as *const () as usize,
        api::FS_SYNC | api::UI_VIEW_LAYOUT | api::VIEW_STACK_POP => nothing as *const () as usize,
        UI_STACK_BASE => STACK.as_ptr() as usize,
        _ => unreachable!("unexpected stock address {addr:#x}"),
    }
}

extern "C" fn drawer_code(_view: u16, msg: u8, _data: *mut u8, _ctx: *mut *mut c_void) -> i32 {
    world(|w| {
        w.loader.push(msg);
        w.loader_rc
    })
}

pub fn loader_main(_block: *mut u8, _entry: u32) -> LoaderMain {
    drawer_code
}

fn package(name: &str, kind: u8, image: &[u8]) -> Vec<u8> {
    let mut h = vec![0u8; HEADER_SIZE];
    h[..4].copy_from_slice(b"WP2A");
    h[4] = 1;
    h[6] = kind;
    h[8..8 + name.len()].copy_from_slice(name.as_bytes());
    h[0x24..0x28].copy_from_slice(&(image.len() as u32).to_le_bytes());
    h[0x30..0x34].copy_from_slice(&pkg::crc32(0, image).to_le_bytes());
    let crc = pkg::crc32(0, &h[..0x34]);
    h[0x34..0x38].copy_from_slice(&crc.to_le_bytes());
    if kind == pkg::KIND_LOADER {
        h[0x38] = MODEL_WP1;
    }
    h.extend(image);
    h
}

struct Watch {
    hk: Box<Wp1Hooks>,
    _turn: MutexGuard<'static, ()>,
}

impl Watch {
    fn boot() -> Watch {
        let turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let loader = package("wp1-loader", pkg::KIND_LOADER, &[1; 1000]);
        world(|w| {
            *w = World { top: CLOCK_VIEW_ID, now: 5_000, ..World::default() };
            w.files.insert("WP1OK.DAT".into(), [&loader[0x30..0x34], &[0; 64]].concat());
            w.files.insert("WP1LOAD.BIN".into(), loader);
            w.files.insert("WP1A00.BIN".into(), package("OpenForm", pkg::KIND_APP, &[2; 64]));
        });
        let hk = Box::new(Wp1Hooks {
            magic: W1HK_MAGIC,
            version: 4,
            on_view: None,
            on_key: None,
            on_ble: None,
            on_msg: None,
            core_block: 1 as *mut u8,
            safe_mode: 0,
            applist_ram: 0,
            inbox_len: 0,
            outbox_len: 0,
            _pad: 0,
            inbox: [0; 256],
            outbox: [0; 256],
        });
        let mut watch = Watch { hk, _turn: turn };
        assert_eq!(core_main(&mut *watch.hk), 0);
        watch
    }

    fn view(&self, view: u16, msg: u8) -> i32 {
        self.hk.on_view.unwrap()(view, msg, null_mut())
    }

    fn open(&self) -> i32 {
        let rc = self.view(APPLIST_VIEW_ID, api::MSG_VIEW_PRELOAD);
        self.view(APPLIST_VIEW_ID, api::MSG_VIEW_LAYOUT);
        rc
    }

    fn close(&self) {
        self.view(APPLIST_VIEW_ID, api::MSG_VIEW_DELETE);
    }

    fn ble(&self, cmd: u16, payload: &[u8]) -> Option<Vec<u8>> {
        let mut out = [0u8; 64];
        let n = self.hk.on_ble.unwrap()(cmd, payload.as_ptr(), payload.len() as u32, out.as_mut_ptr(), 64);
        (n > 0).then(|| out[..n as usize].to_vec())
    }

    fn upload(&self, slot: u8, data: &[u8], chunk: usize) -> Vec<Option<Vec<u8>>> {
        let count = data.len().div_ceil(chunk);
        (0..count)
            .map(|i| {
                let flags = (i == 0) as u8 | ((i + 1 == count) as u8) << 1;
                let at = (i * chunk) as u32;
                let part = &data[i * chunk..data.len().min((i + 1) * chunk)];
                self.ble(CMD_PUSH, &[&[slot, flags], &at.to_le_bytes()[..], part].concat())
            })
            .collect()
    }
}

fn pass(ms: u32) {
    let due = world(|w| {
        w.now += ms;
        w.timers.iter().filter(|(_, at, _)| *at <= w.now).map(|(t, _, f)| (*t, *f)).collect::<Vec<_>>()
    });
    due.into_iter().for_each(|(t, f)| f(t as Obj));
}

fn flash() -> u32 {
    world(|w| core::mem::take(&mut w.flash))
}

fn file(name: &str) -> Option<Vec<u8>> {
    world(|w| w.files.get(name).cloned())
}

const OK: &[u8] = b"WP1\0";

#[test]
fn the_hook_table_is_the_stub_s() {
    let p = size_of::<usize>();
    assert_eq!(core::mem::offset_of!(Wp1Hooks, on_view), 8);
    assert_eq!(core::mem::offset_of!(Wp1Hooks, core_block), 8 + 4 * p);
    assert_eq!(core::mem::offset_of!(Wp1Hooks, inbox_len), 10 + 5 * p);
    assert_eq!(core::mem::offset_of!(Wp1Hooks, inbox), 16 + 5 * p);
    assert_eq!(core::mem::offset_of!(Wp1Hooks, outbox), 272 + 5 * p);
}

#[test]
fn the_stub_loads_the_core_again_only_after_a_boot_that_went_well() {
    let watch = Watch::boot();
    world(|w| w.files.insert("WP1CORE.FLG".into(), vec![1]));
    watch.view(CLOCK_VIEW_ID, api::MSG_VIEW_LAYOUT);
    pass(CORE_SETTLED_MS - 1);
    assert!(!watch.hk.core_block.is_null() && file("WP1CORE.FLG").is_some());
    pass(1);
    assert!(watch.hk.core_block.is_null() && file("WP1CORE.FLG").is_none());
}

#[test]
fn a_restart_before_that_starts_over_with_the_core_still_in_memory() {
    let watch = Watch::boot();
    world(|w| w.files.insert("WP1CORE.FLG".into(), vec![1]));
    watch.view(CLOCK_VIEW_ID, api::MSG_VIEW_LAYOUT);
    watch.open();
    world(|w| {
        w.timers.clear();
        w.blocks.clear();
        w.now = 9_000;
    });
    watch.view(CLOCK_VIEW_ID, api::MSG_VIEW_LAYOUT);
    assert!(shared().loader_block.is_null(), "that memory belongs to the last boot");
    assert!(watch.open() >= 0);
    pass(CORE_SETTLED_MS);
    assert!(watch.hk.core_block.is_null() && file("WP1CORE.FLG").is_none());
}

#[test]
fn a_proven_drawer_opens_without_touching_flash_and_stays_in_memory() {
    let watch = Watch::boot();
    for _ in 0..5 {
        assert!(watch.open() >= 0);
        assert!(watch.view(APPLIST_VIEW_ID, api::MSG_VIEW_KEY) >= 0);
        watch.close();
    }
    assert_eq!(flash(), 0);
    assert_eq!(world(|w| w.blocks.len()), 1);
    assert_eq!(world(|w| w.loader.len()), 15);
}

#[test]
fn an_unproven_or_crashed_drawer_goes_through_the_stub_and_its_guard() {
    let watch = Watch::boot();
    let proof = file("WP1OK.DAT").unwrap();
    world(|w| w.files.remove("WP1OK.DAT"));
    assert_eq!(watch.open(), -1);
    world(|w| w.files.insert("WP1OK.DAT".into(), vec![9; 68]));
    assert_eq!(watch.open(), -1);
    world(|w| w.files.insert("WP1OK.DAT".into(), proof));
    world(|w| w.files.insert("WP1BOOT.FLG".into(), vec![1]));
    assert_eq!(watch.open(), -1);
    world(|w| w.files.remove("WP1BOOT.FLG"));
    world(|w| w.files.get_mut("WP1LOAD.BIN").unwrap()[500] ^= 1);
    assert_eq!(watch.open(), -1, "a damaged file never runs");
    assert!(world(|w| w.loader.is_empty() && w.blocks.is_empty()));
    world(|w| w.files.get_mut("WP1LOAD.BIN").unwrap()[500] ^= 1);
    assert!(watch.open() >= 0);
}

#[test]
fn a_message_the_drawer_refuses_is_never_handed_to_the_stock_list() {
    let watch = Watch::boot();
    watch.open();
    world(|w| w.loader_rc = -5);
    assert_eq!(watch.view(APPLIST_VIEW_ID, api::MSG_VIEW_KEY), 0);
}

#[test]
fn a_new_drawer_replaces_the_one_in_memory_once_it_is_closed() {
    let watch = Watch::boot();
    watch.open();
    let new = package("wp1-loader", pkg::KIND_LOADER, &[7; 2000]);
    assert_eq!(watch.upload(SLOT_LOADER, &new, 200).last().unwrap().as_deref(), Some(OK));
    assert!(watch.view(APPLIST_VIEW_ID, api::MSG_VIEW_KEY) >= 0, "the open one keeps running");
    watch.close();
    assert_eq!(watch.open(), -1, "the new one has to prove itself");
    assert_eq!(world(|w| w.loader.last().copied()), Some(api::MSG_RELEASE));
    assert!(world(|w| w.blocks.is_empty()));
    world(|w| w.files.insert("WP1OK.DAT".into(), [&new[0x30..0x34], &[0; 64]].concat()));
    assert!(watch.open() >= 0);
}

#[test]
fn boot_opens_openform_only_when_it_is_paired() {
    for (paired, crashed, expected) in [(true, false, vec![APPLIST_VIEW_ID]), (false, false, vec![]), (true, true, vec![])] {
        let watch = Watch::boot();
        world(|w| {
            w.files.insert("WP1CORE.FLG".into(), vec![1]);
            if paired {
                w.files.insert("WP1D00.DAT".into(), vec![1; 84]);
            }
            if crashed {
                w.files.insert("WP1APP.FLG".into(), vec![1]);
            }
        });
        assert_eq!(watch.view(CLOCK_VIEW_ID, api::MSG_VIEW_LAYOUT), -1);
        assert_eq!(watch.view(CLOCK_VIEW_ID, api::MSG_VIEW_LAYOUT), -1);
        pass(BOOT_PUSH_DELAY_MS);
        assert_eq!(world(|w| w.pushed.clone()), expected);
        assert!(file("WP1CORE.FLG").is_some());
        pass(CORE_SETTLED_MS);
        assert!(file("WP1CORE.FLG").is_none());
        assert_eq!(world(|w| w.timers.len()), 1);
    }
}

#[test]
fn sleep_keeps_the_drawer_open_and_leaves_everything_else_alone() {
    let watch = Watch::boot();
    let on_msg = watch.hk.on_msg.unwrap();
    let msg = |kind: u8| on_msg([0, 0, kind, 0, 0, 0, 0, 0].as_mut_ptr());
    for (view, kept) in [(CUSTOM_VIEW_ID, 1), (APPLIST_VIEW_ID, 1), (0x31, 0), (CLOCK_VIEW_ID, 0)] {
        world(|w| w.top = view);
        assert_eq!(msg(MSG_APP_ENTER_CLOCK_VIEW), kept);
        assert_eq!(msg(23), 0);
    }
    assert_eq!(on_msg(null_mut()), 0);
}

#[test]
fn an_upload_is_checked_in_memory_and_written_once() {
    let watch = Watch::boot();
    let app = package("Tetris", pkg::KIND_APP, &[3; 10_000]);
    let replies = watch.upload(4, &app, 200);
    assert!(replies.iter().all(|r| r.as_deref() == Some(OK)));
    assert_eq!(file("WP1A04.BIN"), Some(app.clone()));
    assert_eq!(flash(), 2);
    assert_eq!(shared().generation, 1);
    assert!(world(|w| w.blocks.is_empty()));
    let last = app.len() / 200 * 200;
    let again = [&[4, PUSH_LAST], &(last as u32).to_le_bytes()[..], &app[last..]].concat();
    assert_eq!(watch.ble(CMD_PUSH, &again).as_deref(), Some(OK), "the host asks again when the answer was late");
    assert_eq!((file("WP1A04.BIN"), flash()), (Some(app), 0));
}

#[test]
fn a_damaged_upload_leaves_the_old_app_in_place() {
    let watch = Watch::boot();
    let before = file("WP1A00.BIN");
    let mut app = package("OpenForm", pkg::KIND_APP, &[3; 1000]);
    app[700] ^= 1;
    assert_eq!(watch.upload(0, &app, 200).last().unwrap().as_deref(), Some(&[b'W', b'P', b'1', -74i8 as u8][..]));
    let app = package("OpenForm", pkg::KIND_APP, &[3; 1000]);
    assert!(watch.ble(CMD_PUSH, &[&[0, 1, 0, 0, 0, 0], &app[..200]].concat()).is_some());
    let gap = watch.ble(CMD_PUSH, &[&[0, 0, 0x90, 1, 0, 0], &app[400..600]].concat());
    assert_eq!(gap.unwrap()[3], -22i8 as u8, "a missing part is noticed");
    assert_eq!((file("WP1A00.BIN"), flash()), (before, 0));
}

#[test]
fn without_memory_the_stub_takes_the_upload() {
    let watch = Watch::boot();
    world(|w| w.no_memory = true);
    let replies = watch.upload(4, &package("Tetris", pkg::KIND_APP, &[3; 1000]), 200);
    assert!(replies.iter().all(Option::is_none));
    assert_eq!(shared().generation, 1);
}

#[test]
fn deleting_an_app_updates_the_drawer_and_the_escape_commands_reach_the_stub() {
    let watch = Watch::boot();
    assert_eq!(watch.ble(CMD_DELETE, &[0]).as_deref(), Some(OK));
    assert_eq!((file("WP1A00.BIN"), shared().generation), (None, 1));
    for (cmd, payload) in [
        (CMD_DELETE, &[0xFD][..]),
        (CMD_DELETE, &[0xFE]),
        (0x90A3, &[200, 0]),
        (CMD_OPEN, &[0xF0, 0]),
        (CMD_MSG, &[1, 2, 3]),
        (CMD_MSG, &[2]),
        (CMD_MSG, &[3]),
    ] {
        assert_eq!(watch.ble(cmd, payload), None);
    }
}

#[test]
fn a_second_drawer_is_never_put_on_top_of_the_first() {
    let watch = Watch::boot();
    for view in [APPLIST_VIEW_ID, CUSTOM_VIEW_ID] {
        world(|w| w.top = view);
        assert_eq!(watch.ble(CMD_OPEN, &[0xF0, 0]).unwrap()[3], -16i8 as u8);
    }
}

#[test]
fn the_host_can_list_apps_and_read_the_watch_s_health() {
    let watch = Watch::boot();
    let info = watch.ble(CMD_MSG, &[MSG_SUB_SLOT_INFO, 0]).unwrap();
    assert_eq!((info[1], rd_u32(&info, 4), &info[8..16]), (1, 64, &b"OpenForm"[..]));
    assert_eq!(watch.ble(CMD_MSG, &[MSG_SUB_SLOT_INFO, 1]).unwrap()[1], 0);
    watch.open();
    let health = watch.ble(CMD_MSG, &[MSG_SUB_HEALTH]).unwrap();
    assert_eq!(health[..4], [MSG_SUB_HEALTH, CORE_VERSION, 1, 1]);
    assert_eq!(rd_u32(&health, 12), 1200);
}

#[test]
fn an_upload_that_could_not_be_written_stays_failed_when_its_end_is_repeated() {
    let watch = Watch::boot();
    let app = package("Pong", pkg::KIND_APP, &[3; 900]);
    let failed = Some([b"WP1".as_slice(), &[EIO as u8]].concat());
    world(|w| w.full = true);
    assert_eq!(*watch.upload(3, &app, 200).last().unwrap(), failed);
    world(|w| w.full = false);
    let end = &app[800..];
    assert_eq!(watch.ble(CMD_PUSH, &[&[3, 2], &800u32.to_le_bytes()[..], end].concat()), failed);
    assert_eq!(watch.upload(3, &app, 200).last().unwrap().as_deref(), Some(OK));
    assert_eq!(file("WP1A03.BIN").as_deref(), Some(&app[..]));
}
