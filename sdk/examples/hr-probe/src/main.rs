//! Heart-rate test app for tests/test_hr_e2e.py (docs/abi-1.4.md, "Heart rate", "Steps"); a canvas app, no LVGL. Asks for
//! the heart rate at start and shows the latest HEART event. A tap toggles the request, a crown detent panics
//! (the crash path), BUTTON returns.
#![no_std]
#![no_main]

use cmf_wp2_app::{Api, BUTTON, CROWN, HEART, TOUCH_DOWN};

cmf_wp2_app::entry!(main);
cmf_wp2_app::app_features!(cmf_wp2_app::WIDGET);

// [heart_rate() result, HEART events, last delta, last x, today's steps, their goal (at start and at a tap)]; non-zero initialiser: in .data, fresh at every launch
#[unsafe(no_mangle)]
static mut PROBE: [i32; 6] = [-1; 6];

fn put(i: usize, v: i32) {
    unsafe { (&raw mut PROBE[i]).write_volatile(v) }
}

fn get(i: usize) -> i32 {
    unsafe { (&raw const PROBE[i]).read_volatile() }
}

fn steps(api: &Api) {
    let (today, goal) = api.steps().map_or((-1, -1), |s| (s.today as i32, s.goal as i32));
    put(4, today);
    put(5, goal);
}

fn draw(api: &Api, bpm: i16) {
    let mut text = *b"HR --  ";
    if bpm > 0 {
        let b = bpm as u16;
        text[3..6].copy_from_slice(&[b'0' + (b / 100 % 10) as u8, b'0' + (b / 10 % 10) as u8, b'0' + (b % 10) as u8]);
    }
    api.rect(150, 210, 180, 40, 0);
    api.text(170, 220, core::str::from_utf8(&text).unwrap_or("HR"), 0xFFFF);
    api.show();
}

// the card widget (docs/app-guide.md, "Widget"): the last reading, written once on exit
fn widget(api: &Api, bpm: i32) {
    let mut text = *b"--- bpm";
    if bpm > 0 {
        let b = bpm as u16;
        text[..3].copy_from_slice(&[b'0' + (b / 100 % 10) as u8, b'0' + (b / 10 % 10) as u8, b'0' + (b % 10) as u8]);
    }
    let value = if bpm > 0 { core::str::from_utf8(&text).unwrap_or("") } else { "No reading" };
    api.widget("Last heart rate", value);
}

fn main(api: &'static Api) -> i32 {
    let mut on = true;
    put(0, api.heart_rate(on));
    put(1, 0);
    steps(api);
    draw(api, 0);
    loop {
        match api.event(u32::MAX) {
            Some(e) if e.kind == HEART => {
                put(1, get(1) + 1);
                put(2, e.delta.into());
                put(3, e.x.into());
                draw(api, e.delta);
            }
            Some(e) if e.kind == TOUCH_DOWN => {
                on = !on;
                put(0, api.heart_rate(on));
                steps(api);
            }
            Some(e) if e.kind == CROWN => panic!("crash test"),
            Some(e) if e.kind == BUTTON => {
                widget(api, get(2));
                return 0;
            }
            _ => {}
        }
    }
}
