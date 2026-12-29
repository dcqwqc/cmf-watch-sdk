use super::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::CStr;
use std::sync::{Mutex, MutexGuard};

#[derive(Default)]
struct World {
    files: BTreeMap<String, Vec<u8>>,
    open: BTreeMap<u32, (String, usize)>,
    next: u32,
    now: u32,
    timers: Vec<(usize, u32, extern "C" fn(Obj))>,
    labels: Vec<String>,
    log: Vec<String>,
    flash_full: bool,
    app_rc: i32,
    app_takes_key: bool,
    guard_during_layout: (bool, bool),
    flash: u32,
    event_user: usize,
}

thread_local!(static WORLD: RefCell<World> = RefCell::default());
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
static mut SHARED: core::mem::MaybeUninit<Shared> = core::mem::MaybeUninit::zeroed();

pub fn shared() -> Option<&'static mut Shared> {
    let sh = unsafe { (*(&raw mut SHARED)).assume_init_mut() };
    (sh.magic == api::SHARED_MAGIC).then_some(sh)
}

fn world<T>(f: impl FnOnce(&mut World) -> T) -> T {
    WORLD.with(|w| f(&mut w.borrow_mut()))
}

fn name(path: *const u8) -> String {
    let path = unsafe { CStr::from_ptr(path as *const _) }.to_str().unwrap();
    path.strip_prefix("/NOR:/").unwrap().to_string()
}

extern "C" fn open(file: *mut FsFile, path: *const u8, flags: u8) -> i32 {
    let path = name(path);
    world(|w| {
        if !w.files.contains_key(&path) {
            if flags & api::FS_O_CREATE == 0 || w.flash_full {
                return -2;
            }
            w.files.insert(path.clone(), Vec::new());
            w.flash += 1;
        }
        w.next += 1;
        w.open.insert(w.next, (path, 0));
        unsafe { (&mut *file)[..4].copy_from_slice(&w.next.to_le_bytes()) };
        0
    })
}

fn handle(file: *mut FsFile) -> u32 {
    let raw = unsafe { *file };
    u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]])
}

extern "C" fn close(file: *mut FsFile) -> i32 {
    world(|w| w.open.remove(&handle(file)).map_or(-9, |_| 0))
}

extern "C" fn read(file: *mut FsFile, out: *mut u8, len: usize) -> i32 {
    world(|w| {
        let (path, at) = w.open.get_mut(&handle(file)).unwrap();
        let data = &w.files[path];
        let n = len.min(data.len() - *at);
        unsafe { core::ptr::copy_nonoverlapping(data[*at..].as_ptr(), out, n) };
        *at += n;
        n as i32
    })
}

extern "C" fn write(file: *mut FsFile, data: *const u8, len: usize) -> i32 {
    world(|w| {
        w.flash += 1;
        let (path, at) = w.open.get_mut(&handle(file)).unwrap();
        let old = w.files.get_mut(path).unwrap();
        old.resize(old.len().max(*at + len), 0);
        old[*at..*at + len].copy_from_slice(unsafe { core::slice::from_raw_parts(data, len) });
        *at += len;
        len as i32
    })
}

extern "C" fn unlink(path: *const u8) -> i32 {
    let path = name(path);
    world(|w| {
        if w.files.remove(&path).is_none() {
            return -2;
        }
        w.log.push(format!("unlink {path}"));
        w.flash += 1;
        0
    })
}

fn block(size: usize) -> *mut u8 {
    Box::leak(vec![0u64; size / 8 + 1].into_boxed_slice()).as_mut_ptr() as *mut u8
}

extern "C" fn malloc(size: u32, _tag: *const u8) -> *mut u8 {
    block(size as usize)
}

extern "C" fn res(size: u32) -> *mut u8 {
    block(size as usize)
}

extern "C" fn object(_parent: Obj) -> Obj {
    block(64) as Obj
}

extern "C" fn set_text(_label: Obj, text: *const u8) {
    let text = unsafe { CStr::from_ptr(text as *const _) }.to_string_lossy().into_owned();
    world(|w| w.labels.push(text));
}

extern "C" fn delete_object(_obj: Obj) {
    world(|w| w.labels.clear());
}

extern "C" fn timer(cb: extern "C" fn(Obj), period: u32, user: Obj) -> Obj {
    let t = block(64);
    world(|w| {
        unsafe {
            *(t as *mut u32).add(1) = w.now;
            *(t as *mut Obj).add(3) = user;
        }
        w.timers.push((t as usize, w.now.saturating_add(period), cb));
    });
    t as Obj
}

extern "C" fn tick() -> u32 {
    world(|w| w.now)
}

extern "C" fn timer_del(t: Obj) {
    world(|w| w.timers.retain(|(at, ..)| *at != t as usize));
}

extern "C" fn pop() -> i32 {
    world(|w| w.log.push("pop".into()));
    0
}

extern "C" fn event_user(_event: Obj) -> Obj {
    world(|w| w.event_user as Obj)
}

extern "C" fn nothing() -> i32 {
    0
}

extern "C" fn no_font(_font: *mut u32, _path: u32) -> i32 {
    -1
}

pub fn stock_address(addr: u32) -> usize {
    match addr {
        api::FS_OPEN => open as *const () as usize,
        api::FS_CLOSE => close as *const () as usize,
        api::FS_READ => read as *const () as usize,
        api::FS_WRITE => write as *const () as usize,
        api::FS_UNLINK => unlink as *const () as usize,
        api::APP_MEM_MALLOC => malloc as *const () as usize,
        api::UI_MEM_RES_ALLOC => res as *const () as usize,
        api::LV_OBJ_CREATE | api::LV_LABEL_CREATE | api::LV_DISP_GET_SCR_ACT => object as *const () as usize,
        api::LV_OBJ_DEL => delete_object as *const () as usize,
        api::LV_LABEL_SET_TEXT => set_text as *const () as usize,
        api::LV_TIMER_CREATE => timer as *const () as usize,
        api::LV_TICK_GET => tick as *const () as usize,
        api::LV_TIMER_DEL => timer_del as *const () as usize,
        api::LV_EVENT_GET_USER_DATA => event_user as *const () as usize,
        api::VIEW_STACK_POP => pop as *const () as usize,
        api::LVGL_BITMAP_FONT_OPEN => no_font as *const () as usize,
        _ => nothing as *const () as usize,
    }
}

extern "C" fn app(_api: *const Wp1Api, _root: Obj, msg: u8, _data: *mut u8, _ctx: *mut *mut c_void) -> i32 {
    world(|w| match msg {
        api::MSG_VIEW_LAYOUT => {
            w.log.push("start".into());
            w.guard_during_layout = (w.files.contains_key("WP1APP.FLG"), w.files.contains_key("WP1BOOT.FLG"));
            w.app_rc
        }
        api::MSG_VIEW_KEY => w.app_takes_key as i32,
        _ => {
            w.log.push("stop".into());
            0
        }
    })
}

pub fn app_main(_block: *mut u8, _entry: u32) -> AppMain {
    app
}

fn package(name: &str) -> Vec<u8> {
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
    assert!(pkg::parse_header(h[..].try_into().unwrap()).is_ok());
    h.extend(image);
    h
}

struct Watch {
    ctx: *mut c_void,
    _turn: MutexGuard<'static, ()>,
}

impl Watch {
    fn new() -> Watch {
        let turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        world(|w| {
            *w = World { now: 50_000, ..World::default() };
            w.files.insert("WP1A00.BIN".into(), package("OpenForm Canvas"));
            w.files.insert("WP1D00.DAT".into(), b"drawing".to_vec());
            w.files.insert("WP1A03.BIN".into(), package("OpenForm"));
        });
        *kept() = NOTHING_KEPT;
        unsafe { ACTIVE_LOADER = null_mut() };
        let sh = unsafe { (*(&raw mut SHARED)).write(core::mem::zeroed()) };
        sh.magic = api::SHARED_MAGIC;
        Watch { ctx: null_mut(), _turn: turn }
    }

    fn resident() -> Watch {
        let watch = Watch::new();
        shared().unwrap().owned = 1;
        watch
    }

    fn show(&mut self) {
        let mut display: *mut c_void = block(8) as *mut c_void;
        assert_eq!(loader_main(0x12, api::MSG_VIEW_LAYOUT, &mut display as *mut _ as *mut u8, &mut self.ctx), 0);
    }

    fn hide(&mut self) {
        loader_main(0x12, api::MSG_VIEW_DELETE, null_mut(), &mut self.ctx);
    }

    fn open(&mut self) {
        world(|w| w.files.insert("WP1BOOT.FLG".into(), b"WP1G".to_vec()));
        let mut display: *mut c_void = block(8) as *mut c_void;
        let rc = loader_main(0xF0, api::MSG_VIEW_LAYOUT, &mut display as *mut _ as *mut u8, &mut self.ctx);
        assert_eq!(rc, 0);
        assert!(!has("WP1BOOT.FLG"));
    }

    fn key(&mut self, code: u32) {
        loader_main(0xF0, api::MSG_VIEW_KEY, code as usize as *mut u8, &mut self.ctx);
    }

    fn close(&mut self) {
        loader_main(0xF0, api::MSG_VIEW_DELETE, null_mut(), &mut self.ctx);
        assert!(world(|w| w.timers.is_empty()), "a timer outlived the loader's memory");
    }

    fn crash(&mut self) {
        self.ctx = null_mut();
        *kept() = NOTHING_KEPT;
        world(|w| {
            w.timers.clear();
            w.open.clear();
            w.now = 1_000;
        });
    }

    fn state(&self) -> &mut LoaderState {
        unsafe { &mut *(self.ctx as *mut LoaderState) }
    }

    fn tap(&mut self, slot: u8) {
        unsafe { launch_app_slot(self.state(), slot, false) };
    }

    fn running(&self) -> Option<u8> {
        Some(self.state().running_slot).filter(|&slot| slot != 0xFF)
    }

    fn shows_list(&self) -> bool {
        self.running().is_none() && world(|w| w.labels.iter().any(|l| l == "OpenForm") && w.labels.len() > 3)
    }
}

fn has(file: &str) -> bool {
    world(|w| w.files.contains_key(file))
}

fn pass(ms: u32) {
    let due = world(|w| {
        w.now += ms;
        w.timers.iter().filter(|(_, at, _)| *at <= w.now).map(|(t, _, cb)| (*t, *cb)).collect::<Vec<_>>()
    });
    for (t, cb) in due {
        cb(t as Obj);
    }
}

#[test]
fn openform_starts_by_itself_and_the_guards_hand_over() {
    let mut w = Watch::new();
    w.open();
    assert_eq!(w.running(), Some(3));
    assert_eq!(world(|w| w.guard_during_layout), (true, false));
    assert!(has("WP1APP.FLG"));
    pass(10_000);
    assert!(!has("WP1APP.FLG"));
    w.close();
}

#[test]
fn a_press_the_app_does_not_take_shows_the_list_and_the_next_one_leaves() {
    let mut w = Watch::new();
    w.open();
    world(|w| w.app_takes_key = true);
    w.key(api::KEY_POWER_SHORT_UP);
    assert_eq!(w.running(), Some(3));
    world(|w| w.app_takes_key = false);
    w.key(0x0800_0001);
    assert_eq!(w.running(), Some(3));
    w.key(api::KEY_POWER_SHORT_UP);
    assert!(w.shows_list());
    assert!(!has("WP1APP.FLG"));
    w.key(api::KEY_POWER_SHORT_UP);
    assert_eq!(world(|w| w.log.last().cloned()).as_deref(), Some("pop"));
    w.close();
    assert_eq!(shared().unwrap().left, 0);
}

#[test]
fn when_the_firmware_closes_the_view_the_next_open_soon_after_shows_the_list() {
    let mut w = Watch::new();
    w.open();
    pass(60_000);
    w.close();
    pass(9_000);
    w.open();
    assert!(w.shows_list());
    w.close();
    w.open();
    assert_eq!(w.running(), Some(3), "the list is shown once, then OpenForm opens again");
    w.close();
    pass(10_001);
    w.open();
    assert_eq!(w.running(), Some(3));
    w.close();
}

#[test]
fn a_crash_while_starting_or_soon_after_shows_the_list() {
    for alive_for in [0, 9_999] {
        let mut w = Watch::new();
        w.open();
        pass(alive_for);
        w.crash();
        w.open();
        assert!(w.shows_list(), "after {alive_for} ms");
        w.tap(0);
        assert_eq!(w.running(), Some(0), "another app can be opened");
        w.close();
        w.open();
        assert_eq!(w.running(), Some(3));
        w.close();
    }
}

#[test]
fn a_start_that_fails_shows_the_list_every_time() {
    let mut w = Watch::new();
    world(|w| w.app_rc = -95);
    for _ in 0..3 {
        w.open();
        assert!(w.shows_list());
        assert!(!has("WP1APP.FLG"));
        w.close();
    }
    let mut broken = package("OpenForm");
    *broken.last_mut().unwrap() ^= 1;
    world(|w| {
        w.app_rc = 0;
        w.files.insert("WP1A03.BIN".into(), broken);
    });
    w.open();
    assert!(w.shows_list());
    assert!(!has("WP1APP.FLG"));
    w.close();
}

#[test]
fn without_a_guard_file_nothing_starts_by_itself() {
    let mut w = Watch::new();
    world(|w| w.flash_full = true);
    w.open();
    assert!(w.shows_list());
    w.close();
}

#[test]
fn other_apps_and_their_files_are_left_alone() {
    let mut w = Watch::new();
    let before = world(|w| w.files.clone());
    let apps = || world(|w| w.files.iter().filter(|(name, _)| *name != "WP1OK.DAT").map(|(n, d)| (n.clone(), d.clone())).collect::<BTreeMap<_, _>>());
    w.open();
    w.key(api::KEY_POWER_SHORT_UP);
    w.tap(0);
    w.close();
    assert_eq!(apps(), before);
    world(|w| w.files.remove("WP1A03.BIN"));
    w.open();
    assert_eq!(w.running(), None, "only OpenForm starts by itself");
    w.close();
}

#[test]
fn saving_the_same_size_again_never_removes_the_file() {
    let mut w = Watch::new();
    w.open();
    let save = |data: &[u8]| api_store_save(data.as_ptr(), data.len() as u32);
    assert_eq!(save(&[1; 84]), 0);
    world(|w| w.log.clear());
    assert_eq!(save(&[2; 84]), 0);
    assert!(world(|w| w.log.is_empty()));
    assert_eq!(world(|w| w.files["WP1D03.DAT"].clone()), [2; 84]);
    for size in [40, 256, 257, 300, 84] {
        assert_eq!(save(&vec![3; size]), 0);
        assert_eq!(world(|w| w.files["WP1D03.DAT"].clone()), vec![3; size]);
    }
    assert_eq!(save(&[]), 0);
    assert!(!has("WP1D03.DAT"));
    w.close();
}

#[test]
fn the_table_only_grew_at_the_end() {
    assert_eq!((API_TABLE.abi_major, API_TABLE.abi_minor, API_TABLE.firmware), (1, 5, [11, 0, 0, 57]));
    let pointer = size_of::<usize>();
    assert_eq!(core::mem::offset_of!(Wp1Api, read_accel), 16);
    assert_eq!(core::mem::offset_of!(Wp1Api, panel_set_color), 16 + 26 * pointer);
    assert_eq!(core::mem::offset_of!(Wp1Api, firmware), 16 + 27 * pointer);
}

fn flash() -> u32 {
    world(|w| core::mem::take(&mut w.flash))
}

fn proof_of(what: usize) -> u32 {
    world(|w| w.files.get("WP1OK.DAT").map_or(0, |d| rd_u32(d, 4 * what)))
}

#[test]
fn an_app_that_ran_well_once_never_touches_flash_again() {
    let mut w = Watch::resident();
    world(|w| w.files.remove("WP1D03.DAT"));
    w.show();
    assert!(w.shows_list());
    flash();
    w.tap(3);
    assert!(has("WP1APP.FLG"), "a new app runs behind the guard");
    pass(9_999);
    w.key(api::KEY_POWER_SHORT_UP);
    assert_eq!((has("WP1APP.FLG"), proof_of(4)), (false, 0), "too short to tell");
    w.tap(3);
    pass(10_000);
    assert!(has("WP1APP.FLG"), "no flash write in the middle of an app");
    w.key(api::KEY_POWER_SHORT_UP);
    assert_eq!((has("WP1APP.FLG"), proof_of(4)), (false, w.state().slots[3].crc));
    w.hide();
    flash();
    for _ in 0..5 {
        w.show();
        w.tap(3);
        pass(60_000);
        w.key(api::KEY_POWER_SHORT_UP);
        assert!(w.shows_list());
        w.hide();
        pass(60_000);
    }
    assert_eq!(flash(), 0);
    world(|w| {
        let mut new = package("OpenForm");
        *new.last_mut().unwrap() = 1;
        let crc = pkg::crc32(0, &new[HEADER_SIZE..]);
        new[0x30..0x34].copy_from_slice(&crc.to_le_bytes());
        let crc = pkg::crc32(0, &new[..0x34]);
        new[0x34..0x38].copy_from_slice(&crc.to_le_bytes());
        w.files.insert("WP1A03.BIN".into(), new);
    });
    w.show();
    w.tap(3);
    assert!(has("WP1APP.FLG"), "another build starts over");
    w.hide();
}

#[test]
fn the_proof_survives_a_restart() {
    let mut w = Watch::new();
    w.open();
    assert_ne!(proof_of(0), 0xFFFF_FFFF);
    pass(10_000);
    let crc = w.state().slots[3].crc;
    w.close();
    assert_eq!(proof_of(4), crc);
    w.crash();
    flash();
    w.open();
    assert_eq!(w.running(), Some(3));
    assert!(!has("WP1APP.FLG"));
    w.close();
}

#[test]
fn the_drawer_proves_itself_through_the_stub_and_then_opens_from_memory() {
    let mut w = Watch::new();
    world(|w| {
        w.files.remove("WP1A03.BIN");
        w.files.insert("WP1LOAD.BIN".into(), package("wp1-loader"));
    });
    w.open();
    let expected = world(|w| rd_u32(&w.files["WP1LOAD.BIN"], 0x30));
    assert_eq!(proof_of(api::PROOF_LOADER), expected);
    w.close();
}

#[test]
fn icons_are_drawn_in_steps_kept_for_a_while_and_drawn_again_after_a_change() {
    let mut w = Watch::resident();
    world(|w| w.files.remove("WP1A03.BIN"));
    w.show();
    assert_eq!(w.state().icon_done as usize, ICONS_FIRST);
    while w.state().icon_done < w.state().icon_total {
        pass(ICON_BATCH_MS);
    }
    pass(ICON_BATCH_MS);
    let first = kept().icons;
    assert!(!first.is_null() && w.state().icon_timer.is_null());
    w.hide();
    pass(ICONS_KEPT_MS - 1);
    w.show();
    assert_eq!((w.state().icon_buf, w.state().icon_done), (first, w.state().icon_total));
    pass(ICONS_KEPT_MS);
    assert_eq!(kept().icons, first, "never dropped while the drawer shows them");
    w.hide();
    shared().unwrap().generation += 1;
    w.show();
    assert_eq!(w.state().icon_done as usize, ICONS_FIRST);
    w.hide();
    pass(ICONS_KEPT_MS);
    assert!(kept().icons.is_null() && world(|w| w.timers.is_empty()));
}

#[test]
fn the_list_is_read_again_only_after_a_change() {
    let mut w = Watch::resident();
    w.show();
    w.key(api::KEY_POWER_SHORT_UP);
    world(|w| w.files.remove("WP1A00.BIN"));
    w.hide();
    w.show();
    assert!(w.state().slots[0].present);
    w.hide();
    shared().unwrap().generation += 1;
    w.show();
    assert!(!w.state().slots[0].present);
    w.hide();
}

#[test]
fn a_tap_starts_the_app_after_the_touch_is_over() {
    let mut w = Watch::resident();
    world(|w| w.files.remove("WP1D03.DAT"));
    w.show();
    let row = w.state().row_clicks.iter().position(|r| r.slot == 3 && r.stock_view == 0).unwrap();
    let click = &mut w.state().row_clicks[row] as *mut RowClick;
    world(|w| w.event_user = click as usize);
    on_app_row_click(1 as Obj);
    on_app_row_click(1 as Obj);
    assert_eq!(w.running(), None);
    pass(1);
    assert_eq!(w.running(), Some(3));
    w.hide();
    w.show();
    on_app_row_click(1 as Obj);
    w.hide();
    pass(1);
    assert!(w.ctx.is_null(), "closing the drawer cancels the tap");
}
