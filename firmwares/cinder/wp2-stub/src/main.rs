#![no_std]
#![no_main]

use wp2_stub::{applist, card, dots, open, swipe, view, StubHeader};

// Stock apps that stay, by their index in the stock table (docs/firmwares.md, "Stock app list"):
// 2 Heart Rate, 12 Music, 23 Find My Phone, 24 Settings
const KEEP: [u8; 4] = [2, 12, 23, 24];

#[unsafe(link_section = ".header")]
#[used]
static HEADER: StubHeader = StubHeader {
    applist_layout: layout,
    applist_grid_layout: grid,
    // the cards drop the widgets and views of the deleted stock apps (firmware.toml drop_views, keep_widgets)
    cards_read: Some(card::wp2_cards_read),
    gone_view: Some(view::wp2_gone_view),
    // a right drag from the left edge moves the stock view with the finger (docs/recon.md "Cinder: interactive back
    // swipe")
    gesture: Some(&swipe::GESTURE),
    // a new screen opened by a tap slides in over the old one (docs/recon.md "Open animation")
    push: Some(open::wp2_push),
    // page dots while the face's pages move (docs/recon.md "Page dots")
    post: Some(dots::wp2_post),
    ..wp2_stub::HEADER
};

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
