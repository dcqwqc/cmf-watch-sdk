# Emoji pack

The stock notifications draw emoji from one font, `/NAND:C/emoji28.font` (52 Twemoji on the Watch Pro 2). Stub 15
lets the phone or a computer replace it with a pack of up to 1024 emoji of its own, installed over BLE like an app.
Watch Pro 2 only for now; the Watch 3 Pro stub refuses the slot.

```bash
wp2apps emoji pack path/to/pngs --output pack.font            # <code point>.png files, e.g. Twemoji's 72x72/
wp2apps emoji install pack.font --address <watch> --reboot     # shows from the next start
wp2apps emoji remove --address <watch> --reboot                # the stock 52 again
```

- A pack replaces the stock font, it is not added to it: put the stock emoji in too if you want them (Twemoji has
  them all; licence CC-BY 4.0, keep the attribution with the pack).
- An emoji the font lacks is drawn as U+1F53E: the stock reader loads that glyph at open as its stand-in
  (`FUN_10185BBC`, UART `wrong default emoji code, not found` without it, and then the pack's first glyph stands
  in). The packer adds a grey outlined box there unless the folder has its own `1f53e.png`.
- Only code points from U+1F300 up show. Lower ones (❤ U+2764, ✅, ☀, ⭐) go to the text font, which has no colour; the
  packer leaves them out and says so. Sequences (👨‍👩‍👧, flags) are drawn as their parts. Skin tone modifiers
  (U+1F3FB..U+1F3FF) also go to the emoji font: the packer adds them blank with advance 0, so 👋🏽 shows as 👋.
- Every firmware with stub 15 has the hook (FMC and Cinder take it from `wp2_stub::HEADER`); without a pack the
  watch shows the stock 52 as before.
- Artwork with a licence that forbids redistribution (Apple Color Emoji) is for your own watch only: never commit it
  or ship it with a release.
- The font opens once, at boot: an installed or removed pack shows from the next start (`--reboot` restarts the watch
  with `AT REBOOT`).
- A pack goes over the install channel at 128 B a request: about 2.7 KB per emoji, so 450 emoji are 1.2 MB.

## How it works

- The stock text font `sans32` opens the emoji font at boot as its fallback for code points above U+1F2FF
  (`FUN_100DF9A0` → `FUN_10185A38` → `FUN_10182950`). That open reads the 16-byte header and the whole index into RAM
  (16 B per emoji, from a small stock heap), then reads each glyph's pixels with seek + read into a 24 KiB cache when
  it is drawn. File mapping is off (`0x101D73AA` returns 0), so any file system works, the writable FAT too.
- Stub header version 6 points `bl fs_open` at `0x101829A8` (inside `FUN_10182950`) at `wp2_emoji_open`
  (`fw/wp2-stub/src/emoji.rs`): it opens `/NAND:/wp2apps/M.pkg` and, when there is none, the stock path it was asked
  for. The stock path still names the font for the cache size lookup (`0x101EACC0`: `emoji28.font` → `0x6000`).
- Install: `BEGIN`/`DATA`/`END` with slot `EMOJI_SLOT` (`0xFD`) write `M.tmp`; at `END` the stub reads it again and
  renames it to `M.new` only if the CRC and every rule of `wp2_core::emoji::Check` hold. `DELETE 0xFD` leaves an
  empty `M.new`. The reader keeps `M.pkg` open from boot on and FAT refuses to remove or replace an open file, so the
  hook applies `M.new` at the next boot, before its open: a pack becomes `M.pkg`, an empty file removes it. A stub
  before 15 answers `BadRequest` to both.
- The rules guard the stock reader, which trusts the file and runs at every boot: a pack that crashed it would
  crash every start. Header `u32 0, u32 count, 8 zero bytes`, 1..1024 entries, code points ascending and at most
  U+10FFFF, every glyph 30 × 30 (the reader sizes its cache slots with a heuristic a bigger glyph could overflow), its
  pixels past the index and inside the file. A missing pack costs nothing: no file, the stock font.
- The loader's `Api::emoji_read` (FILE cmd 5) reads the pack too when there is one, else the stock font.

## Format

The stock `emoji28.font`, all little-endian:

```text
header  u32 0, u32 count, 8 zero bytes
index   count x {u32 code point, u16 w = 30, u16 h = 30, u32 offset from the file start, u16 advance, u16 y}
pixels  w * h * 3 bytes per glyph: alpha << 18 | red << 12 | green << 6 | blue, 6 bits each
```

Stock entries have advance 33 and y 7; the packer writes the same. An advance of 0 makes a glyph take no room.

## Emulator

`tests/test_emoji_e2e.py` installs a pack, restarts and compares the index the stock reader loaded (font object
`0x380436F8`: `+0x30` index, `+0x34` count, `+0x48` open) with the pack's, refuses a 31 × 30 glyph, installs a second
pack over the open first one and removes it. Recon on 2026-12-17 also asked the reader for the pixels (`0x10183764` the entry, `0x101835D8` the pixels): byte
for byte the pack's. The test leaves that out: called through gdb on a stock thread's stack the reader later stopped
the guest (watchdog). Nothing is drawn: the emulator stops on alpha images, and the glyph cache is not 64-byte aligned,
which stops its Display Engine model (`0x4006C020`, docs/recon.md). The real watch draws the stock emoji from the same
cache.

## Credits

The emoji font's pixel format and the codepoint split at U+1F300 were first described by
[cmf-watch3pro-languages](https://github.com/chrispetrou/cmf-watch3pro-languages) (Watch 3 Pro, AGPL-3.0); read as
documentation only, no code taken.
