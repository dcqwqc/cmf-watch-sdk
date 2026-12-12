# Cinder: a custom firmware on the stock core

2026-12-12. Repos: `cmf-watch-sdk` (stub, loader, apps, `wp2apps`), then `fmctools/companion` (iPhone side).

## Intent

The owner wants the watch off Nothing: no Nothing X, no stock app clutter, our apps in the stock menu next to
the stock ones, and a voice assistant. **Cinder** is a separate firmware build for that. The stock `app.bin` stays the core (BLE stack, drivers,
sensors, power, ANCS/AMS); everything the user sees and every phone link is ours. The name: only the "ember" of the
stock firmware is kept, the rest is new. The current `-fmc` firmware stays as it is, next to it.

## Goals (first version)

1. **Our apps in the stock menu.** The stock app list stays the launcher (crown press on the face, as today). Every
   installed app gets its own row there, like a stock app: its package icon (letter circle without one), its name,
   the phone's order (`WP2ORDER`, `docs/app-order.md`). A tap starts the app directly; leaving it returns to the
   list. The single "Custom Apps" row goes away in Cinder.
2. **Stock apps hidden.** Stock rows not on the keep list are hidden from the same list (their code stays in flash).
3. **No Nothing X.** The companion pairs, binds, sets the time and pushes the weather. iPhone notifications keep
   arriving over ANCS with Nothing X uninstalled.
4. **Assistant.** Hold to talk in an `assistant` app → audio over BLE → host (Mac daemon first, the companion later)
   → speech to text → Claude → a short answer on the screen.
5. About shows `1.0.0.73-cinder`; the build goes to `target/cinder/` (`app-wp2.bin`, `fw-wp2.bin`).

## Non-goals

- A firmware written from scratch. The Zephyr core, the BLE stack and the drivers are not replaced.
- Wi-Fi: the watch has none (no driver or strings in `app.bin`). Anything online goes through the phone or the Mac.
- Health sync (steps, sleep, heart rate to HealthKit), alarms and contacts from the phone: later, after recon of the
  stock sync commands.
- Android. Without ANCS it needs its own notification push; not now.
- Watch 3 Pro.
- Spoken answers (TTS to the speaker): later, the speaker path already exists (`audio_write`, `adpcm`).

## Anti-goals

- A watch that needs the loader to be usable. The list is built by the stub; a missing or broken loader only makes
  our rows fail to start, the stock rows and Settings keep working. If the stub cannot build our rows (a short
  read, no heap), the list shows the stock rows as in stock.
- Losing the stock OTA path (AGENTS.md rule 3): back to stock firmware must always work.
- Audio leaving the watch without the user holding the button; audio or transcripts stored or logged by default.

## Constraints found

- The app list is a packed 25-row stock table (`docs/recon.md`, "Plan 2, task 10"): rows cannot be removed, only
  hidden; the stub already owns the list layout (`wp2_applist_layout`).
- The app list is built by the stub's `wp2_applist_layout` over the stock layout: today it adds one row as the last
  child and re-chains the stock rows under it, with the stock fisheye applied by a stub cb (`docs/recon.md`,
  "The patch (P5, option D)"). Cinder generalises that from one row to up to 16 and hides stock rows
  (`LV_OBJ_FLAG_HIDDEN`, left out of the chain). `data[8]` stays 25, the stock unload frees what it built, our rows
  die with the screen. Only the list style; the waterfall style (property `0x2C == 1`) has no rows of ours.
- Icons: the package icon is a 96×96 CF 5 image at image offset 0 (`docs/app-icons.md`), the stock row format. One
  RES block is ≈ 27.7 KiB; 16 rows would be ≈ 440 KiB on top of the 25 stock icons, which the stock loads even for
  hidden rows. The RES heap budget for that is not measured; fallback: icons only for rows near the screen, or the
  letter circle.
- Starting an app from a row: app pages already run an app in its own view (`0xF8 + slot` for slots 0..7,
  `0x100..0x107` for 8..15, `docs/abi-1.4.md`), but are started at LAYOUT as a card. Unknown whether a page view
  pushed from the list (`[16, 18, 0xF8 + slot]`) behaves as an app (back, crown, pause). Fallback: the row jumps to
  `0xF0` with the slot in `StubRam`, the loader starts that app at once and leaves to the list, not to its menu.
- On-watch delete and reorder live in the loader menu, which no row opens any more in Cinder: the phone does both.
- Bind: our host already does the stock bind (`0x8047` + `0x8049`, `src/wp2apps/link.py`), which shows the "Paired"
  popup once. A watch never bound has a zero session word: app messages to a `K` host fail with `-107`
  (`docs/recon.md`, "Project 2"). A companion bind fixes it; no stub change needed.
- Time: `0x8004` (known). Weather: `weather_data_rsp` exists in `app.bin`, its opcode and payload are not mapped.
- ANCS and AMS clients are in `app.bin` (`ANCS N subscribe success`, `AMS RC subscribe`). Unknown: whether the stock
  shows ANCS notifications without a setting Nothing X writes (a global switch or per-app filters).
- Mic: `mic::Voice`, 8 kHz mono after downsampling; raw 16 kB/s, IMA ADPCM 4 kB/s (`adpcm.rs` exists for the other
  direction). App-to-host throughput over `K` has not been measured.
- Every step is proven in the emulator; the watch is flashed once at the end, with the owner's yes (AGENTS.md rule 1).

## Approach

Cinder is a firmware folder, `firmwares/cinder/` (docs/firmwares.md), not a fork: its `firmware.toml` and a thin
stub binary that takes the core's `wp2_stub::HEADER` and replaces the app-list hook with its own. Code both firmwares
could use (row building, icon loading) goes into `fw/wp2-stub`. Apps and the
loader still come over BLE as today; the companion installs the Cinder set on first pairing.

## Stages

Each stage ends with an e2e test in `tests/` on the emulator.

1. **Folder and label.** `firmwares/cinder/` with the FMC hooks as they are, `make fw FIRMWARE=cinder`.
2. **Stock menu.** Recon first: map the 25 stock rows to names, measure the RES heap with all icons, try a page
   view pushed from the list. Then the stub: hide the rows off the keep list (a fixed table in the stub; first cut
   Settings, Timer, Stopwatch, Alarm, Flashlight), one row per installed app in `WP2ORDER` order, a tap starts it.
3. **No Nothing X.** Recon: weather opcode, the ANCS gate (static, then emulator with a Bumble ANCS server on
   Netsim if the static answer is unclear). Then a host-side `wp2apps setup` (bond, bind, time, weather) as the
   reference for the companion, and the companion port.
4. **Assistant.** First a throughput probe (an app sending ADPCM frames to a host, count what arrives). Then the
   `assistant` app (hold button → record → send; answer text on screen, scrollable) and a Mac daemon: speech to text,
   Claude, reply. The companion takes the daemon's place later.

## Open questions

- The keep list: which stock apps stay (the owner decides at stage 2).
- Speech to text on the Mac: Apple Speech (a small Swift helper) or a local Whisper model.
- Does Cinder go to FMC as its own firmware record, or only to the owner's watch?
