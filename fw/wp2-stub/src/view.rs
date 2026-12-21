use core::ffi::c_void;
use wp2_core::heap::{self, RES};
use wp2_core::fs;
use wp2_core::layout::{slot_path, stub_ram, StubRam, E_NOMEM, FACE_PATH, LOADER_SLOT, NO_FACE};
use wp2_core::load::load;

const PRELOAD: u32 = 2;
const DELETE: u32 = 4;
const FOCUS: u32 = 7;
const DEFOCUS: u32 = 8;
const REFUSE: i32 = -2;

type Proc = extern "C" fn(u32, u32, *mut c_void) -> i32;

/// the stock view-stack pop (docs/recon.md "Watch 3 Pro: a row per app")
const VIEW_POP: u32 = wp2_core::model::WP2.view_pop;
/// lv_timer_t repeat_count (docs/recon-lvgl.md)
const REPEAT_COUNT: usize = 0x10;

/// `gone_view` (header version 7): the proc of every stock view a firmware deleted (firmware.toml drop_views). A
/// stock path that still opens one (a launch function's jump, a popup's button) gets a view that is never laid out
/// and pops itself on the next LVGL tick, back to where it came from (docs/recon.md "Cinder: deleted stock apps").
pub extern "C" fn wp2_gone_view(_view_id: u32, msg: u32, _data: *mut c_void) -> i32 {
    if msg == PRELOAD {
        let create: extern "C" fn(u32, u32, *mut c_void) -> *mut u8 =
            unsafe { core::mem::transmute(wp2_core::stock::LV_TIMER_CREATE as usize) };
        let t = create(VIEW_POP, 0, core::ptr::null_mut());
        if !t.is_null() {
            unsafe { (t.add(REPEAT_COUNT) as *mut i32).write(1) };
        }
    }
    0
}

#[inline(never)]
pub extern "C" fn wp2_view_proc(view_id: u32, msg: u32, data: *mut c_void) -> i32 {
    let ram = stub_ram();
    ram.trace[ram.trace_head as usize % ram.trace.len()] = (msg << 16) | view_id;
    ram.trace_head = ram.trace_head.wrapping_add(1);
    if msg != PRELOAD && ram.loader_state == 1 && u32::from(ram.loader_view) != view_id {
        return 0; // a view whose instance another view took over
    }
    if msg == FOCUS || msg == DEFOCUS {
        ram.loader_focus = (msg == FOCUS) as u8;
    }
    if msg == FOCUS && ram.reload != 0 && ram.loader_state == 1 {
        // a new loader or page app arrived while this page was behind the face (ble.rs `end`): drop the old instance
        // and load the new one as a PRELOAD would; its preload asks the stock for a fresh LAYOUT, which starts the app
        if wp2_view_proc(view_id, PRELOAD, core::ptr::null_mut()) < 0 {
            return REFUSE;
        }
    }
    if msg == PRELOAD {
        ram.reload = 0;
        ram.loader_view = view_id as u16;
        if ram.loader_state == 1 {
            // a second PRELOAD without DELETE: let the old instance free its framebuffer first
            loader(ram)(view_id, DELETE, core::ptr::null_mut());
        }
        release(ram);
        match load(LOADER_SLOT, &mut ram.load_file, &mut ram.load_scratch) {
            Ok((block, h)) => {
                ram.loader_block = block as u32;
                ram.loader_size = h.image_size;
                ram.loader_entry = h.entry;
                ram.loader_state = 1;
            }
            Err(e) => ram.loader_state = if e == E_NOMEM { 3 } else { 2 },
        }
    }
    if ram.loader_state != 1 {
        ram.launch = 0; // a widget tap must not start its app on a later, unrelated menu open
        return REFUSE;
    }
    ram.loader_active = 1;
    let rc = loader(ram)(view_id, msg, data);
    if msg == PRELOAD && rc < 0 {
        release(ram);
        ram.loader_state = 3;
        return REFUSE;
    }
    if msg == DELETE {
        ram.loader_focus = 0;
        release(ram);
        ram.loader_state = 0;
    }
    rc
}

const SUSPEND: u32 = 0x82;
// JX402 1.0.0.73 (docs/recon.md, "figOS firmware, AOD"): the ux2sys getter and the AOD-on property early-suspend reads
// right after SUSPEND; the view stack's top id; the panel's mode (1 lit, AOD); the launcher's state, whose +0x1D bit 0
// makes late-resume run AOD exit; the stock AOD enter (opens the overlay, msgbox 0x113)
const PROP_GET: u32 = 0x101A_D0E9;
const PROP_AOD: u32 = 0x6E;
const TOP_VIEW: u32 = 0x1018_94A9;
const PANEL_AOD: u32 = 0x100F_0A81;
const LAUNCHER_AOD: usize = 0x3801_92C0 + 0x1D;
const STOCK_AOD_ENTER: u32 = 0x1006_77C1;
const CLOCK_VIEW: u32 = 0x10;

/// Header version 11 `aod`, in place of early-suspend's `bl` of the stock AOD enter (the AOD setting is on): the face
/// app on top (its SUSPEND set `aod`) keeps the panel lit with no stock overlay and draws its own always-on face (the
/// loader sends it AOD); anything else gets the stock AOD. Late-resume's AOD exit (the launcher bit) blanks the panel
/// mode again and `wp2_wake` clears `aod`.
pub extern "C" fn wp2_aod() {
    let ram = stub_ram();
    let top: extern "C" fn() -> u32 = unsafe { core::mem::transmute(TOP_VIEW as usize) };
    if ram.aod != 0 && ram.face_app != NO_FACE && top() == CLOCK_VIEW {
        let panel: extern "C" fn(u32) = unsafe { core::mem::transmute(PANEL_AOD as usize) };
        unsafe {
            let bits = LAUNCHER_AOD as *mut u8;
            bits.write_volatile(bits.read_volatile() | 1);
        }
        panel(1);
    } else {
        ram.aod = 0;
        let stock: extern "C" fn() = unsafe { core::mem::transmute(STOCK_AOD_ENTER as usize) };
        stock();
    }
}

/// The stock clock view's presenter (view table record of id 16, `+8`), 1.0.0.73.
const CLOCK_PRESENTER: u32 = 0x1006_E3F5;
type Presenter = extern "C" fn(u32, *mut c_void, u32, *mut c_void) -> i32;

/// Header version 12: the clock view's presenter. At PRELOAD it reads FACE_PATH: an app that is there runs as the
/// face through the loader, as a page does (`wp2_view_proc`); none, its package gone or a loader that does not load
/// gives the stock face, and so does every later message of that view. A presenter gets (id, view data, msg, param),
/// a proc (id, msg, param, or the view data for none, docs/recon.md "View table").
pub extern "C" fn wp2_face_presenter(view_id: u32, data: *mut c_void, msg: u32, param: *mut c_void) -> i32 {
    let ram = stub_ram();
    if msg == PRELOAD {
        ram.face_app = face_slot(true);
    }
    if ram.face_app != NO_FACE {
        if msg == SUSPEND {
            // the screen sleeps: into the AOD when its setting is on (the loader keeps drawing, wp2_aod)
            let get: extern "C" fn(u32) -> u32 = unsafe { core::mem::transmute(PROP_GET as usize) };
            ram.aod = (get(PROP_AOD) as u8 != 0) as u8;
        }
        let rc = wp2_view_proc(view_id, msg, if msg == PRELOAD || param.is_null() { data } else { param });
        if msg != PRELOAD || rc >= 0 {
            return rc;
        }
        ram.face_app = NO_FACE;
    }
    let stock: Presenter = unsafe { core::mem::transmute(CLOCK_PRESENTER as usize) };
    stock(view_id, data, msg, param)
}

/// The face app's slot in FACE_PATH (one byte), NO_FACE without the file. `installed`: only while its package is
/// there too.
#[inline(never)]
pub fn face_slot(installed: bool) -> u8 {
    let mut f: fs::File = [0; 0x2C];
    let mut b = [NO_FACE; 1];
    if fs::open(&mut f, FACE_PATH, fs::READ) >= 0 {
        fs::read(&mut f, &mut b);
        fs::close(&mut f);
    }
    if installed && b[0] != NO_FACE {
        if fs::open(&mut f, &slot_path(b[0], false), fs::READ) < 0 {
            return NO_FACE;
        }
        fs::close(&mut f);
    }
    b[0]
}

fn loader(ram: &StubRam) -> Proc {
    unsafe { core::mem::transmute(((ram.loader_block + ram.loader_entry) | 1) as usize) }
}

fn release(ram: &mut StubRam) {
    unsafe { heap::free(RES, ram.loader_block as *mut u8) };
    ram.loader_block = 0;
    ram.loader_active = 0;
}

// a view the firmware does without (StubHeader.refused): the view cache skips it, so it costs no memory
pub extern "C" fn wp2_refuse(_view_id: u32, msg: u32, _data: *mut c_void) -> i32 {
    if msg == PRELOAD { REFUSE } else { 0 }
}
