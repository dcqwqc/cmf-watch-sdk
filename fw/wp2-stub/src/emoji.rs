// Emoji pack (docs/emoji.md): the stock text font sans32 takes its emoji from the font that FUN_10182950 opens at
// boot. Its `bl fs_open` (0x101829A8) comes here: the pack in EMOJI_SLOT when one is installed, else the stock
// file it asked for. The stock path still names the font everywhere else (its 24 KiB glyph cache size is looked up
// by that name).
use core::mem::transmute;
use wp2_core::fs::{self, File};
use wp2_core::layout::{data_path, slot_path, EMOJI_SLOT};
use wp2_core::stock::FS_OPEN;

const ENOENT: i32 = -2;

pub extern "C" fn wp2_emoji_open(file: *mut u8, path: *const u8, flags: u32) -> i32 {
    let open: extern "C" fn(*mut u8, *const u8, u32) -> i32 = unsafe { transmute(FS_OPEN as usize) };
    let pack = slot_path(EMOJI_SLOT, false);
    apply_pending(&pack);
    // a failed open leaves the file object free again (fs_open clears its mount on error)
    let rc = open(file, pack.as_ptr(), flags);
    if rc >= 0 { rc } else { open(file, path, flags) }
}

// The reader keeps M.pkg open from boot on, and FAT refuses to unlink or replace an open file: an install leaves its
// checked pack in M.new, a removal an empty M.new (ble.rs), and the next boot applies it here, before the open.
// If M.pkg is still busy (an open after boot) M.new waits for a later boot.
fn apply_pending(pack: &[u8]) {
    let new = data_path(EMOJI_SLOT, true);
    let mut f: File = [0; 0x2C];
    if fs::open(&mut f, &new, fs::READ) < 0 {
        return;
    }
    let mut b = [0u8; 1];
    let install = fs::read(&mut f, &mut b) == 1;
    fs::close(&mut f);
    let rc = fs::unlink(pack);
    if rc < 0 && rc != ENOENT {
        return;
    }
    if !install || fs::rename(&new, pack) < 0 {
        fs::unlink(&new);
    }
}
