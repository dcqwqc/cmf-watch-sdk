//! face-clock: an app as the watch face (`app_features!(FACE)`, docs/app-guide.md "Watch face"), built of native
//! LVGL objects in the stock look: the date over the time, the battery under it, an accent ring for the minute. With
//! the AOD setting on it draws its own always-on face on `AOD` (the time in grey, nothing else) and wakes back.
#![no_std]
#![no_main]

use cmf_wp2_app::lv::{Align, Batch, Class, Flag, Obj, Prop, StockFont};
use cmf_wp2_app::{stock, Api, AOD, BUTTON};

cmf_wp2_app::entry!(main);
cmf_wp2_app::app_features!(cmf_wp2_app::FACE);

const SMALL: u8 = 1; // font24M: date and battery
const BIG: u8 = 2; // font48M: the time
const RING: i32 = 446;
const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

struct Face {
    ring: Obj,
    date: Obj,
    time: Obj,
    battery: Obj,
}

fn label(b: &mut Batch, font: u8, color: i32, y: i16) -> Result<Obj, cmf_wp2_app::lv::LvError> {
    let l = b.create(Class::Label, cmf_wp2_app::lv::ROOT)?;
    b.style(l, Prop::TextFont, 0, i32::from(font))?;
    b.style(l, Prop::TextColor, 0, color)?;
    b.align(l, Align::Center, 0, y)?;
    Ok(l)
}

fn build(b: &mut Batch) -> Result<Face, cmf_wp2_app::lv::LvError> {
    stock::theme(b)?;
    let ring = b.create(Class::Arc, cmf_wp2_app::lv::ROOT)?;
    b.size(ring, RING, RING)?;
    b.align(ring, Align::Center, 0, 0)?;
    b.angles(ring, 0, 360, 270)?; // a full circle, 0 at 12 o'clock
    stock::arc(b, ring, 8)?;
    b.style(ring, Prop::BgOpa, stock::KNOB, 0)?; // no knob: a read-out
    b.flags(ring, &[], &[Flag::Clickable])?;
    Ok(Face {
        ring,
        date: label(b, SMALL, stock::GREY, -72)?,
        time: label(b, BIG, stock::WHITE, 0)?,
        battery: label(b, SMALL, stock::GREY, 64)?,
    })
}

/// "12:05", "Mon 21", "69%" into `buf`; returns the text.
fn fmt<'a>(buf: &'a mut [u8; 16], parts: &[&[u8]]) -> &'a str {
    let mut n = 0;
    for p in parts {
        buf[n..n + p.len()].copy_from_slice(p);
        n += p.len();
    }
    core::str::from_utf8(&buf[..n]).unwrap_or("")
}

fn two(v: u8) -> [u8; 2] {
    [b'0' + v / 10 % 10, b'0' + v % 10]
}

fn show(b: &mut Batch, api: &Api, f: &Face, ambient: bool) -> Result<(), cmf_wp2_app::lv::LvError> {
    let Some(t) = api.time() else { return Ok(()) };
    let mut buf = [0u8; 16];
    b.text(f.time, fmt(&mut buf, &[&two(t.hour), b":", &two(t.minute)]))?;
    // the always-on face: the time alone, dimmed; the rest hidden (fewer lit pixels)
    b.style(f.time, Prop::TextColor, 0, if ambient { stock::GREY } else { stock::WHITE })?;
    for o in [f.ring, f.date, f.battery] {
        if ambient { b.flags(o, &[Flag::Hidden], &[])? } else { b.flags(o, &[], &[Flag::Hidden])? }
    }
    if !ambient {
        let day = DAYS[usize::from(t.weekday) % 7].as_bytes();
        let d = two(t.day);
        b.text(f.date, fmt(&mut buf, &[day, b" ", if t.day < 10 { &d[1..] } else { &d }]))?;
        b.value(f.ring, i32::from(t.minute) * 100 / 60, false)?;
        if let Some(bat) = api.battery() {
            let p = bat.percent.min(100);
            let digits = [b'0' + p / 100, b'0' + p / 10 % 10, b'0' + p % 10];
            let start = if p >= 100 { 0 } else if p >= 10 { 1 } else { 2 };
            b.text(f.battery, fmt(&mut buf, &[&digits[start..], b"%"]))?;
        }
    }
    Ok(())
}

// until the next minute starts
fn next_minute(api: &Api) -> u32 {
    api.time().map_or(60_000, |t| (60 - u32::from(t.second)) * 1000 - u32::from(t.millis).min(999))
}

fn main(api: &'static Api) -> i32 {
    let Some(lv) = api.lv() else { return -95 };
    api.status_bar(false); // the face is the time: no loader time over it
    let Some(mut b) = Batch::new() else { return -1 };
    if stock::font(&mut b).and_then(|_| b.font(SMALL, StockFont::F24M)).and_then(|_| b.font(BIG, StockFont::F48M))
        .and_then(|_| b.submit(&lv)).is_err()
    {
        return -2;
    }
    let Ok(face) = build(&mut b).and_then(|f| b.submit(&lv).map(|_| f)) else { return -3 };
    let mut ambient = false;
    loop {
        let _ = show(&mut b, api, &face, ambient).and_then(|_| b.submit(&lv));
        let Some(e) = api.event(next_minute(api)) else { continue };
        match e.kind {
            BUTTON => return 0, // from the Apps menu; as the face the button stays with the watch
            AOD => ambient = e.delta != 0,
            _ => {}
        }
    }
}
