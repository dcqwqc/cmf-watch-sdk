# The drawer on the Watch Pro 1: speed, guards and memory

Measured on the owner's `D395` (`11.0.0.57`) on 29 December 2026 with a timing build of the loader:

| Step | Watch | Emulator |
|---|---|---|
| Write a small file and sync it | 634 ms | 2 ms |
| Delete a small file | about 390 ms | 1 ms |
| Read the 16 KB drawer | 4 ms | 1 ms |
| Read the headers of 16 apps | 10 ms | 4 ms |
| Build the drawer | 90 ms | 41 ms |

Every write blocks the UI thread. The emulator does not model flash time, so count erases there (`tran=` in the UART
log) and never judge speed by its clock.

## Rules

1. Opening the drawer, opening an app and closing either never writes flash once they are proven.
2. No flash access from an LVGL event callback. Those run at the deepest point of the UI stack.
3. No frame above 1 KB in code that runs on the UI thread. The stack is 7,912 bytes at `0x01002E58`. An overflow stops
   the whole watch and drops Bluetooth until the side button is held.

## Proof instead of a guard on every start

`/NOR:/WP1OK.DAT` holds 17 checksums: the drawer, then slots 0 to 15. Each is the `body_crc` of a build that has already
run well.

- **Drawer.** If its checksum matches, `wp1-core` runs it from memory. If not, the stub runs it once behind
  `WP1BOOT.FLG`, and the drawer records itself after its first screen.
- **App.** If its checksum matches, it starts without a guard. If not, it runs behind `WP1APP.FLG` and is recorded when
  it closes after at least 10 seconds. An app that starts by itself is recorded at 10 seconds.
- A new build has another checksum, so it starts over.

## What stays in memory

| What | Where | Until |
|---|---|---|
| Core and shared state | `0x187FF000`, state at `0x187FFE40` (`api::Shared`) | restart |
| Drawer code | `ui_mem` RES, about 18 KB | a new drawer arrives |
| App list | inside the drawer | an app is added or removed |
| Icons, about 21 KB per row | `ui_mem` RES | 30 seconds after closing, or when an app needs the memory |

The external RAM is 8 MB: the stock framebuffer pool ends at `0x187DE000` and the LVGL heap with its header at
`0x187FE00C`. The core uses the free end.

The core stays marked as loaded until 10 seconds after the first watch face, because a restart before that must not
count as a crash.

## Uploads

The core collects an upload in memory, checks both checksums and writes the file once. A damaged upload leaves the old
app in place. Without free memory the stub writes it piece by piece as before. If the write fails, repeating the last
piece fails too; send the whole file again.

On the watch a 115 KB app takes 28 s and the 18 KB drawer 6 s, instead of 41 s for the drawer before.

## `fs_sync` is at `0x100A6229`

Until 29 December 2026 it was listed as `0x100A622B`, two bytes too far. That skips the instruction that loads the file
from its handle, so the call returned an error although closing the file still stored it. The stub ignores that result,
which hid it. The core and the drawer do not: uploads answered `-5`, and `store_save` could tell an app that saving had
failed. OpenForm sends and accepts nothing when it cannot save its counters.

`wp1-stub` v4 on the watch still has the old address. It is harmless there and no reason to flash.

## Commands on `0x90A5`

| Request | Reply |
|---|---|
| `04 slot` | slot, present, kind, minor, image size, name |
| `05` | core version, open, resident, last open in ms, changes, free UI stack, updates waiting |

`wp2apps wp1 apps` and `wp2apps wp1 health` print them. `CMD_OPEN` answers `-16` while a drawer is already open: a second
one on top of the first used to crash the watch.
