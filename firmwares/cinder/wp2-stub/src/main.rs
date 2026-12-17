#![no_std]
#![no_main]

use wp2_stub::{applist, StubHeader};

// Stock apps that stay, by their index in the stock table (docs/firmwares.md, "Stock app list"):
// 2 Heart Rate, 12 Music, 23 Find My Phone, 24 Settings
const KEEP: [u8; 4] = [2, 12, 23, 24];

#[unsafe(link_section = ".header")]
#[used]
static HEADER: StubHeader = StubHeader { applist_layout: layout, applist_grid_layout: grid, ..wp2_stub::HEADER };

extern "C" fn layout(view: *mut u8) -> i32 {
    let rc = applist::stock_layout(view);
    if rc == 0 {
        applist::app_rows(unsafe { *(view.add(0x14) as *const *mut u8) }, &KEEP);
    }
    rc
}

extern "C" fn grid(view: *mut u8) -> i32 {
    let rc = applist::grid_stock_layout(view);
    if rc == 0 {
        applist::grid_apps(unsafe { *(view.add(0x14) as *const *mut u8) }, &KEEP);
    }
    rc
}
