#![no_std]
#![no_main]

use wp2_stub::{applist, StubHeader};

// Stock app list rows that stay, by their index in the stock table (docs/firmwares.md, "Stock app list"):
// 17 Stopwatch, 18 Timers, 19 Alarms, 22 Flashlight, 24 Settings
const KEEP: [u8; 5] = [17, 18, 19, 22, 24];

#[unsafe(link_section = ".header")]
#[used]
static HEADER: StubHeader = StubHeader { applist_layout: layout, ..wp2_stub::HEADER };

extern "C" fn layout(view: *mut u8) -> i32 {
    let rc = applist::stock_layout(view);
    if rc == 0 {
        applist::app_rows(unsafe { *(view.add(0x14) as *const *mut u8) }, &KEEP);
    }
    rc
}
