//! The previous screen under a back swipe (docs/recon.md "Back swipe: the previous screen underneath"), JX402
//! 1.0.0.73 only. A push deletes the view below it, so while a stock view (or the loader's view) follows the finger
//! the stack's previous entry is created again under it, the way the pop would create it, and slides in from a
//! quarter of the width to the left. A swipe that goes back leaves it there for the pop: its create of the same
//! plain view finds it ("view %u already created"), its view_cache_init2 of the face finds the cache up ("view_cache:
//! already init"), and the delete of the top view focuses it. A swipe that springs back deletes it again.
//! Stock view manager facts this relies on:
//! - views are a list sorted by order, the head drawn on top, and a new view goes before the first one of the same
//!   or a higher order; so the dragged view's order byte is 0 until the new one is in the list (below it), then back
//! - a new view of the same or a higher order than the focused one never takes the focus
//! - the view stack's entries `{cache, group, presenter, u16 id, u16 main}`; a group is left alone (none seen)
//!
//! The dragged view is cut to its own circle, as on the Watch 3 Pro: the composer has no shape clip, so every step
//! writes the view underneath into the dragged view's own pixels outside its circle (pixels its round panel never
//! shows at rest), and blacks out the view underneath outside its circle (stock views leave stale blocks there).

/// Columns `lo..hi` of row `y` that the round `w`×`w` panel shows (pixel centres in the circle of radius w/2).
pub fn span(y: i32, w: i32) -> (i32, i32) {
    let dy = 2 * y + 1 - w;
    let q = w * w - dy * dy;
    if q < 0 {
        return (w / 2, w / 2);
    }
    let s = isqrt(q as u32) as i32;
    // |2x + 1 - w| <= s
    ((w - s) / 2, (w - 1 + s) / 2 + 1)
}

pub(crate) fn isqrt(n: u32) -> u32 {
    let mut x = 0u32;
    let mut b = 1u32 << 30;
    let mut n = n;
    while b > n {
        b >>= 2;
    }
    while b != 0 {
        if n >= x + b {
            n -= x + b;
            x = (x >> 1) + b;
        } else {
            x >>= 1;
        }
        b >>= 2;
    }
    x
}

/// x of the view underneath while the one on top is at `top_x` (0..=w): from -w/4 to 0
pub fn under_x(top_x: i32, w: i32) -> i32 {
    (top_x.clamp(0, w) - w) / 4
}

/// What one swipe made: the view underneath (0: none), whether it is the face's view cache, and the dragged view's
/// order while it is lowered.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Under {
    pub view: u16,
    pub top: u16,
    pub order: u8,
    pub lowered: u8,
    pub cache: u8,
    pub _pad: u8,
}

#[cfg(target_os = "none")]
mod stock {
    use super::{span, under_x, Under};
    use core::mem::transmute;

    const STACK: u32 = 0x1018_9444; // literal: the view stack, count at +0xA0
    const VIEWS: u32 = 0x1018_DC74; // literal: the view manager, list head at +0
    const CREATE: usize = 0x101D_72F5; // ui_view_create(id, presenter, flags)
    const DELETE: usize = 0x101D_7313; // ui_view_delete(id)
    const CACHE_INIT: usize = 0x1018_A4E1; // view_cache_init2(dsc, focus, main)
    const CACHE_DEINIT: usize = 0x1018_A6F1; // view_cache_deinit()
    const SET_DRAG_POS: usize = 0x1018_BFA9; // (id, x, y)
    const FOCUS_UPDATE: usize = 0x1018_C055; // (node, 0): focuses a shown, on-screen node of a lower order than the focus
    const SHOW: u32 = 2; // UI_CREATE_FLAG_SHOW, as the stack's jump creates a plain view
    // view context: +0 next, +4 entry (id at +0x10), +0x13 order, +0x20 surface
    const ENTRY: usize = 4;
    const ORDER: usize = 0x13;
    const FOCUSED: usize = 0x15;
    const SURFACE: usize = 0x20;
    // surface: +0x10 graphic buffers [2], +0x18 u8 count, +0x1A u8 the one posted last; graphic buffer: u16 w, h,
    // stride (px), u8 bpp at +6, pixels at +0xC
    const BUFS: u32 = 0x10;
    const COUNT: u32 = 0x18;
    const POSTED: u32 = 0x1A;

    fn rd(addr: u32) -> u32 {
        unsafe { (addr as *const u32).read_volatile() }
    }

    fn rd16(addr: u32) -> u16 {
        unsafe { (addr as *const u16).read_volatile() }
    }

    fn node(id: u16) -> *mut u8 {
        let mut n = rd(rd(VIEWS)) as *mut u8;
        while !n.is_null() {
            let entry = unsafe { (n.add(ENTRY) as *const u32).read() };
            if rd16(entry + 0x10) == id {
                return n;
            }
            n = unsafe { (n as *const u32).read() } as *mut u8;
        }
        core::ptr::null_mut()
    }

    fn rd8(addr: u32) -> u8 {
        unsafe { (addr as *const u8).read_volatile() }
    }

    /// Buffer `i` of a view (or its last posted one, `i` None): w×w RGB565 rows, else null.
    fn pixels(n: *mut u8, i: Option<u32>, w: i32) -> *mut u16 {
        let s = if n.is_null() { 0 } else { unsafe { (n.add(SURFACE) as *const u32).read() } };
        if s == 0 {
            return core::ptr::null_mut();
        }
        let i = i.unwrap_or(rd8(s + POSTED) as u32);
        let b = if i < rd8(s + COUNT) as u32 && i < 2 { rd(s + BUFS + 4 * i) } else { 0 };
        let w = w as u16;
        if b == 0 || rd16(b) != w || rd16(b + 2) != w || rd16(b + 4) != w || rd8(b + 6) != 16 {
            return core::ptr::null_mut();
        }
        rd(b + 0xC) as *mut u16
    }

    fn sync(px: *mut u16, w: i32) {
        crate::load::sync_psram(px as *mut u8, (w * w * 2) as u32);
    }

    /// The dragged view at `top_x` cut to its circle: outside it, its buffers get what is on the screen there (the
    /// view underneath, black where there is none or `u` is gone).
    fn cut(u: &Under, top_x: i32, w: i32) {
        let src = pixels(node(u.view), None, w);
        if !src.is_null() && u.view != 0 {
            for y in 0..w {
                let (lo, hi) = span(y, w);
                let row = unsafe { src.add((y * w) as usize) };
                unsafe {
                    core::ptr::write_bytes(row, 0, lo as usize);
                    core::ptr::write_bytes(row.add(hi as usize), 0, (w - hi) as usize);
                }
            }
            sync(src, w);
        }
        let src = if u.view == 0 { core::ptr::null_mut() } else { src };
        let v = node(u.top);
        // the view underneath at x under_x: the dragged view's column x is its column x + shift
        let shift = top_x - under_x(top_x, w);
        for i in 0..2 {
            let dst = pixels(v, Some(i), w);
            if dst.is_null() {
                continue;
            }
            for y in 0..w {
                let (lo, hi) = span(y, w);
                let row = unsafe { dst.add((y * w) as usize) };
                // columns on the screen only: x + top_x < w
                for (a, b) in [(0, lo), (hi, w)] {
                    let b = b.min(w - top_x);
                    if a >= b {
                        continue;
                    }
                    // from the view underneath where it has pixels, else black
                    let have = if src.is_null() { a } else { b.min(w - shift).max(a) };
                    unsafe {
                        if have > a {
                            core::ptr::copy_nonoverlapping(
                                src.add((y * w + a + shift) as usize),
                                row.add(a as usize),
                                (have - a) as usize,
                            );
                        }
                        core::ptr::write_bytes(row.add(have as usize), 0, (b - have) as usize);
                    }
                }
            }
            sync(dst, w);
        }
    }

    /// `top` follows the finger now: create the stack's previous entry under it. False if `top` is not the stack's
    /// top, the entry below is a group or its view lives already.
    pub fn open(u: &mut Under, top: u16) -> bool {
        close(u);
        let stack = rd(STACK);
        let n = unsafe { *((stack + 0xA0) as *const u8) } as u32;
        if n < 2 {
            return false;
        }
        let (t, b) = (stack + (n - 1) * 0x10, stack + (n - 2) * 0x10);
        let below = rd16(b + 0xC);
        let v = node(top);
        if rd16(t + 0xC) != top || rd(b + 4) != 0 || below == 0 || !node(below).is_null() || v.is_null() {
            return false;
        }
        unsafe {
            u.order = *v.add(ORDER);
            *v.add(ORDER) = 0;
        }
        (u.top, u.lowered, u.view) = (top, 1, below);
        let dsc = rd(b);
        if dsc == 0 {
            let create: extern "C" fn(u32, u32, u32) -> i32 = unsafe { transmute(CREATE) };
            create(below as u32, rd(b + 8), SHOW);
        } else {
            // the face: its cache made as the pop makes it (the face shown, its pages loaded hidden)
            let init: extern "C" fn(u32, u32, u32) -> i32 = unsafe { transmute(CACHE_INIT) };
            u.cache = 1;
            init(dsc, below as u32, rd16(b + 0xE) as u32);
        }
        true
    }

    fn restore(u: &mut Under) {
        if u.lowered != 0 {
            let v = node(u.top);
            if !v.is_null() {
                unsafe { *v.add(ORDER) = u.order };
            }
            u.lowered = 0;
        }
    }

    /// The top view is at `top_x`: the one underneath follows (once it is in the list, the top view's order is back).
    pub fn place(u: &mut Under, top_x: i32, w: i32) {
        if u.view == 0 || node(u.view).is_null() {
            return;
        }
        restore(u);
        let set: extern "C" fn(u32, i32, i32) -> i32 = unsafe { transmute(SET_DRAG_POS) };
        set(u.view as u32, under_x(top_x, w), 0);
        cut(u, top_x, w);
    }

    /// `u.top` takes the focus (its order one below for the view manager's check, back on the next `place`): a view
    /// without it is painted once when shown and then not again (its surface keeps one buffer), docs/recon.md "Open
    /// animation".
    /// True once it has it.
    pub fn focus(u: &mut Under) -> bool {
        let v = node(u.top);
        if v.is_null() {
            return false;
        }
        if unsafe { *v.add(FOCUSED) } != 0 {
            return true;
        }
        let order = unsafe { *v.add(ORDER) };
        if u.lowered == 0 && order != 0 {
            unsafe { *v.add(ORDER) = order - 1 };
            (u.order, u.lowered) = (order, 1);
        }
        let update: extern "C" fn(*mut u8, u32) = unsafe { transmute(FOCUS_UPDATE) };
        update(v, 0);
        unsafe { *v.add(FOCUSED) != 0 }
    }

    /// The view `id` is in the view manager's list.
    pub fn alive(id: u16) -> bool {
        id != 0 && !node(id).is_null()
    }

    /// The view stack's top entry's view id (0: empty).
    pub fn stack_top() -> u16 {
        let stack = rd(STACK);
        let n = unsafe { *((stack + 0xA0) as *const u8) } as u32;
        if n == 0 { 0 } else { rd16(stack + (n - 1) * 0x10 + 0xC) }
    }

    /// The top view goes: the pop takes what is underneath as its own.
    pub fn keep(u: &mut Under) {
        restore(u);
        *u = Under::default();
    }

    /// The dragged view is being deleted: if a pop did it, what is underneath is the stack's top now (kept), else it
    /// goes.
    pub fn settle(u: &mut Under) {
        let stack = rd(STACK);
        let n = unsafe { *((stack + 0xA0) as *const u8) } as u32;
        if u.view != 0 && n >= 1 && rd16(stack + (n - 1) * 0x10 + 0xC) == u.view {
            keep(u)
        } else {
            close(u)
        }
    }

    /// The swipe springs back (or its view is deleted): what is underneath goes.
    pub fn close(u: &mut Under) {
        restore(u);
        if u.top != 0 {
            // home: what the dragged view's corners showed goes black again
            cut(&Under { view: 0, ..*u }, 0, crate::gfx::W as i32);
        }
        if u.cache != 0 {
            let deinit: extern "C" fn() -> i32 = unsafe { transmute(CACHE_DEINIT) };
            deinit();
        } else if u.view != 0 {
            let delete: extern "C" fn(u32) -> i32 = unsafe { transmute(DELETE) };
            delete(u.view as u32);
        }
        *u = Under::default();
    }
}

#[cfg(target_os = "none")]
pub use stock::{alive, close, focus, keep, open, place, settle, stack_top};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn span_is_the_panel_circle() {
        let w = 466;
        assert_eq!(span(233, w), (0, 466));
        assert_eq!(span(0, w), span(465, w));
        for y in 0..w {
            let (lo, hi) = span(y, w);
            assert_eq!(lo + hi, w, "row {y} symmetric");
            for x in 0..w {
                let (dx, dy) = (2 * x + 1 - w, 2 * y + 1 - w);
                assert_eq!(dx * dx + dy * dy <= w * w, (lo..hi).contains(&x), "{x},{y}");
            }
        }
    }

    #[test]
    fn under_slides_in_from_a_quarter() {
        assert_eq!(under_x(0, 466), -116);
        assert_eq!(under_x(466, 466), 0);
        assert_eq!(under_x(233, 466), -58);
        assert_eq!(under_x(-20, 466), -116);
        assert_eq!(under_x(600, 466), 0);
        // the view underneath always reaches the one on top: no black gap
        for x in 0..=466 {
            assert!(under_x(x, 466) + 466 >= x);
        }
    }
}
