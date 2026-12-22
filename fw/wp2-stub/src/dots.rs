//! Cinder's page dots (header version 16, `post`; docs/recon.md "Page dots"). `wp2apps firmware` points the view
//! manager's one `bl` of display_composer_post at `wp2_post`. While the face's pages move, and dots::HOLD after, it
//! adds a layer on top of them: the pages' own pixels at 6 o'clock with the dots drawn over (wp2_core::dots). The
//! composer takes 3 layers and two pages are 2, so nothing else on the screen changes. An lv_timer asks for the frames
//! of the fade, when the pages rest and nothing else does. All of it runs on the UI thread (lvglworkq).

use core::ffi::c_void;
use core::mem::transmute;
use wp2_core::dots::{self, Px, MAX, W};
use wp2_core::heap::{self, RES};
use wp2_core::layout::{stub_ram, StubRam};
use wp2_core::load::sync_psram;
use wp2_core::stock::{LV_TIMER_CREATE, LV_TIMER_DEL, SYS_CLOCK_TICK_GET};

/// ui_layer_t of this build; areas are x1, y1, x2, y2, both ends in.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Layer {
    /// graphic_buffer_t, 0 = `color`
    buf: u32,
    color: u32,
    crop: [i16; 4],
    frame: [i16; 4],
    blending: u8,
    _pad: [u8; 2],
    /// 0: the composer holds a reference to `buf` until the frame is out
    resident: u8,
    cleanup: u32,
    data: u32,
}
const _: () = assert!(core::mem::size_of::<Layer>() == 0x24);

const NONE: Layer =
    Layer { buf: 0, color: 0, crop: [0; 4], frame: [0; 4], blending: 0, _pad: [0; 2], resident: 0, cleanup: 0, data: 0 };
const LAYERS: usize = 3;

const POST: usize = 0x1010_184D; // display_composer_post(layers, count, flags)
const BUF_INIT: usize = 0x101D_78FD; // graphic_buffer_init(buf, w, h, format, usage, stride px, pixels)
const LOCK: usize = 0x101B_E219; // os_mutex_lock(mutex, ms)
const UNLOCK: usize = 0x1019_9DF5;
const JOIN: usize = 0x101B_EC29; // ui_region_merge(to, a, b)
/// view_cache: +0 its descriptor (0: none is up), which has u8 pages at +2 and their view ids (u16) at +4
const CACHE: u32 = 0x3804_398C;
/// the view manager: +0 list head (drawn on top), +0x10 the dirty area, +0x44 the focused view, +0x5E bit 0 = post,
/// +0x64 its mutex
const VIEWS: u32 = 0x3804_39B4;
const CLOCK_VIEW: u16 = 0x10;

const RGB565: u32 = 0x20;
const USAGE: u32 = 0x1F; // as the stock's own graphic_buffer_create calls
const BUF_SIZE: usize = 0x20;
const REFS: usize = 0x1C;
/// the block: two graphic buffers, their pixels, the mask
const HEAD: usize = 2 * BUF_SIZE;
const TICK_MS: u32 = 33;

macro_rules! stock {
    ($addr:expr, fn($($t:ty),*) -> $r:ty) => {
        unsafe { transmute::<usize, extern "C" fn($($t),*) -> $r>($addr as usize) }
    };
}

fn rd<T: Copy>(a: u32) -> T {
    unsafe { (a as *const T).read_volatile() }
}

fn now() -> u32 {
    stock!(SYS_CLOCK_TICK_GET, fn() -> u64)() as u32
}

/// How many pages the face has and where they are (dots::draw `pos`), None when another view is on top of them.
fn pages() -> Option<(i32, i32)> {
    let cache: u32 = rd(CACHE);
    if cache == 0 {
        return None;
    }
    let (n, ids) = (i32::from(rd::<u8>(cache + 2)), rd::<u32>(cache + 4));
    if !(2..=MAX).contains(&n) || rd::<u16>(ids) != CLOCK_VIEW {
        return None;
    }
    let mut v: u32 = rd(VIEWS);
    while v != 0 {
        let area: [i16; 4] = rd(v + 8);
        let (x, y) = (i32::from(area[0]), i32::from(area[1]));
        // not hidden, paused or on its way out, and on the screen
        if rd::<u8>(v + 0x10) & 0x85 == 0 && x.abs() < W && y.abs() < W {
            let id: u16 = rd(rd::<u32>(v + 4) + 0x10);
            let i = (0..n).find(|&i| rd::<u16>(ids + 2 * i as u32) == id)?;
            return Some((n, (i * W - x).rem_euclid(n * W)));
        }
        v = rd(v);
    }
    None
}

/// Replaces `bl display_composer_post` at 0x1018D0BE.
pub extern "C" fn wp2_post(layers: *const Layer, count: u32, flags: u32) -> i32 {
    let post = stock!(POST, fn(*const Layer, u32, u32) -> i32);
    let ram = stub_ram();
    let place = pages();
    ram.dots.seen(place.map(|p| p.1), now());
    let n = count as usize;
    if (ram.dots_drawn == 0 && !ram.dots.showing()) || n == 0 || n > LAYERS {
        return post(layers, count, flags);
    }
    let under = unsafe { core::slice::from_raw_parts(layers, n) };
    if let Some((of, pos)) = place {
        if n < LAYERS && ram.dots.alpha != 0 && ready(ram, of) {
            if let Some(top) = draw(ram, under, pos) {
                ram.dots_drawn = 1;
                let mut all = [NONE; LAYERS];
                all[..n].copy_from_slice(under);
                all[n] = top;
                return post(all.as_ptr(), count + 1, flags);
            }
        }
    }
    // without them: they are off the panel once a frame covers their whole area
    let (x, y, w, h) = dots::area(i32::from(ram.dots_n));
    let b = bounds(under);
    if b[0] <= x && b[1] <= y && b[2] >= x + w - 1 && b[3] >= y + h - 1 {
        ram.dots_drawn = 0;
    }
    post(layers, count, flags)
}

/// The area the layers cover together (the stock posts one area, made of them).
fn bounds(layers: &[Layer]) -> [i32; 4] {
    layers.iter().fold([W, W, -1, -1], |b, l| {
        let f = l.frame.map(i32::from);
        [b[0].min(f[0]), b[1].min(f[1]), b[2].max(f[2]), b[3].max(f[3])]
    })
}

/// The buffers, the mask and the timer for `n` pages. False without the memory: no dots, the pages move as before.
fn ready(ram: &mut StubRam, n: i32) -> bool {
    if ram.dots_block != 0 && i32::from(ram.dots_n) != n && !release(ram) {
        return false; // the card list changed while they showed: the composer still has the old ones
    }
    if ram.dots_timer == 0 {
        ram.dots_timer = stock!(LV_TIMER_CREATE, fn(extern "C" fn(*mut u8), u32, *mut c_void) -> *mut u8)(
            tick,
            TICK_MS,
            core::ptr::null_mut(),
        ) as u32;
        if ram.dots_timer == 0 {
            return false; // nothing would take them off again
        }
    }
    if ram.dots_block == 0 {
        let (_, _, w, h) = dots::area(n);
        let len = (w * h) as usize;
        let block = heap::alloc(RES, (HEAD + len * (2 * 2 + 2)) as u32, 0x40);
        if block.is_null() {
            return false;
        }
        for i in 0..2 {
            stock!(BUF_INIT, fn(*mut u8, u32, u32, u32, u32, u32, *mut u8) -> i32)(
                unsafe { block.add(i * BUF_SIZE) },
                w as u32,
                h as u32,
                RGB565,
                USAGE,
                w as u32,
                unsafe { block.add(HEAD + i * 2 * len) },
            );
        }
        dots::mask(n, unsafe { core::slice::from_raw_parts_mut(block.add(HEAD + 4 * len) as *mut Px, len) });
        (ram.dots_block, ram.dots_n) = (block as u32, n as u8);
    }
    true
}

/// Only our own reference is left on buffer `i`: no frame of the composer's queue shows it.
fn idle(ram: &StubRam, i: u32) -> bool {
    rd::<u32>(ram.dots_block + i * BUF_SIZE as u32 + REFS as u32) == 1
}

/// Gives the block back; false while the composer has a buffer of it.
fn release(ram: &mut StubRam) -> bool {
    if ram.dots_block != 0 {
        if !idle(ram, 0) || !idle(ram, 1) {
            return false;
        }
        unsafe { heap::free(RES, ram.dots_block as *mut u8) };
        ram.dots_block = 0;
    }
    true
}

/// The dots over what `under` (bottom first) shows at their place, as a layer.
fn draw(ram: &mut StubRam, under: &[Layer], pos: i32) -> Option<Layer> {
    let n = i32::from(ram.dots_n);
    let (x0, y0, w, h) = dots::area(n);
    let b = bounds(under);
    let clip = [b[0].max(x0), b[1].max(y0), b[2].min(x0 + w - 1), b[3].min(y0 + h - 1)];
    if clip[0] > clip[2] || clip[1] > clip[3] {
        return None; // a frame that does not touch them leaves them on the panel
    }
    let i = if idle(ram, u32::from(ram.dots_turn ^ 1)) { ram.dots_turn ^ 1 } else { ram.dots_turn };
    ram.dots_turn = i;
    let len = (w * h) as usize;
    let block = ram.dots_block as *mut u8;
    let px = unsafe { core::slice::from_raw_parts_mut(block.add(HEAD + usize::from(i) * 2 * len) as *mut u16, len) };
    px.fill(0);
    for l in under {
        if l.buf == 0 {
            continue; // the stock's black behind a view
        }
        if l.blending != 0 || rd::<u8>(l.buf + 6) != 16 {
            return None; // a see-through view (a popup): not over it
        }
        let (stride, src) = (i32::from(rd::<u16>(l.buf + 4)), rd::<u32>(l.buf + 0xC));
        let (f, c) = (l.frame.map(i32::from), l.crop.map(i32::from));
        let (a, z) = (f[0].max(clip[0]), f[2].min(clip[2]));
        if a > z {
            continue;
        }
        for y in f[1].max(clip[1])..=f[3].min(clip[3]) {
            let from = (c[1] + y - f[1]) * stride + c[0] + a - f[0];
            let row = unsafe { core::slice::from_raw_parts((src as *const u16).offset(from as isize), (z - a + 1) as usize) };
            px[((y - y0) * w + a - x0) as usize..][..row.len()].copy_from_slice(row);
        }
    }
    let mask = unsafe { core::slice::from_raw_parts(block.add(HEAD + 4 * len) as *const Px, len) };
    dots::draw(n, mask, pos, ram.dots.alpha, px);
    sync_psram(px.as_mut_ptr() as *mut u8, 2 * len as u32);
    let at = |v: i32| v as i16;
    Some(Layer {
        buf: ram.dots_block + u32::from(i) * BUF_SIZE as u32,
        crop: [at(clip[0] - x0), at(clip[1] - y0), at(clip[2] - x0), at(clip[3] - y0)],
        frame: clip.map(at),
        ..NONE
    })
}

/// Asks the view manager for a frame of the dots' area, as view_set_drag_pos (0x1018BB04) asks for a moved view's.
fn repaint(n: u8) {
    let view: u32 = rd(VIEWS + 0x44);
    // laid out, not hidden or paused
    if view == 0 || rd::<u8>(view + 0x10) & 0xD != 8 {
        return;
    }
    let (x, y, w, h) = dots::area(i32::from(n));
    let area = [x as i16, y as i16, (x + w - 1) as i16, (y + h - 1) as i16];
    let or1 = |a: u32| unsafe { (a as *mut u8).write_volatile(rd::<u8>(a) | 1) };
    stock!(LOCK, fn(u32, i32) -> i32)(VIEWS + 0x64, -1);
    stock!(JOIN, fn(u32, u32, *const i16) -> ())(VIEWS + 0x10, VIEWS + 0x10, area.as_ptr());
    or1(view + 0x11);
    or1(VIEWS + 0x5E);
    stock!(UNLOCK, fn(u32) -> i32)(VIEWS + 0x64);
}

/// The fade's frames, then everything goes.
extern "C" fn tick(_timer: *mut u8) {
    let ram = stub_ram();
    let t = now();
    // the screen may sleep with them on: no frame comes then, and the next one is a whole one
    if ram.dots.over(t) || (!ram.dots.showing() && ram.dots_drawn == 0) {
        if release(ram) {
            stock!(LV_TIMER_DEL, fn(*mut u8) -> ())(ram.dots_timer as *mut u8);
            ram.dots_timer = 0;
        }
    } else if ram.dots.fading(t) || !ram.dots.showing() {
        repaint(ram.dots_n);
    }
}
