//! A double press of the crown starts a picked app (stub 25, header version 12). `wp2apps firmware` points the
//! launcher's key callback (literal 0x1005E170, registered with ui_manager_register_callback(3, …)) at `wp2_key`: it
//! gets every key no view handled (docs/recon.md "Launcher key handler"). The first press does what it always did (face
//! → app list, anywhere else → the clock); a second one within DOUBLE_MS opens the loader's view with
//! StubRam.launch = slot + 1, as a tap on an app widget does (card.rs). The slot is DOUBLE_PATH's byte, which the
//! loader's sheet writes; without the file both presses stay the stock's. A press an app took (the loader maps it to
//! BUTTON) never gets here.

use core::mem::transmute;
use wp2_core::fs;
use wp2_core::layout::{stub_ram, DOUBLE_PATH};
use wp2_core::stock::{KEY_CROWN_PRESS, SYS_CLOCK_TICK_GET};

const STOCK_KEY: usize = 0x1005_DB09;
const OPEN_VIEW: usize = 0x1018_98BD;
const LOADER_VIEW: u32 = 0xF0;
pub const DOUBLE_MS: u32 = 400;

pub extern "C" fn wp2_key(view: u32, key: u32) -> u32 {
    if key == KEY_CROWN_PRESS {
        let ram = stub_ram();
        let tick: extern "C" fn() -> u64 = unsafe { transmute(SYS_CLOCK_TICK_GET as usize) };
        let now = tick() as u32 | 1;
        let double = ram.press_at != 0 && now.wrapping_sub(ram.press_at) < DOUBLE_MS;
        ram.press_at = if double { 0 } else { now };
        if let (true, Some(slot)) = (double && view != LOADER_VIEW, picked()) {
            ram.launch = slot + 1;
            let open: extern "C" fn(u32, u32) -> i32 = unsafe { transmute(OPEN_VIEW) };
            open(LOADER_VIEW, 0);
            return 0;
        }
    }
    let stock: extern "C" fn(u32, u32) -> u32 = unsafe { transmute(STOCK_KEY) };
    stock(view, key)
}

fn picked() -> Option<u8> {
    let mut f: fs::File = [0; 0x2C];
    if fs::open(&mut f, DOUBLE_PATH, fs::READ) < 0 {
        return None;
    }
    let mut b = [0xFFu8];
    let n = fs::read(&mut f, &mut b);
    fs::close(&mut f);
    (n == 1 && b[0] < crate::SLOTS).then_some(b[0])
}
