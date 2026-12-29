# Watch Pro 1 (`D395` / `11.0.0.57`) Clean-Room Reconnaissance

Target: **CMF Watch Pro 1** (`D395` / `lark`, board `ats3085c_jx_watch_ext_nor_max`, Actions **ATS3085C** Cortex-M4F, Zephyr RTOS + LVGL 8.x, 410x502 AMOLED).
Stock reference: `11.0.0.57` (`app.bin` length `0x19B880` / 1,685,632 bytes, SHA-256 `c1575158e9c741dffedbf7b4ecdf2372036f0616521d10a5433feb29f8a280f1`, mapped at `0x10000000`).
Verification method: Capstone Thumb-2 disassembly + live `gdb` (`armv7e-m`) attached to `wp1-startup-probe` QEMU (`emulator-v0.1.0-preview.12`). **Zero writes to physical hardware.**

Confidence levels: **high** = verified in both disassembly and live QEMU/GDB or boot log; **medium** = verified from disassembly/tables only.

---

## 1. ACTH Header, Memory Map & Stub Placement

| Item | Address / Value | Confidence | Evidence |
|---|---|---|---|
| Base XIP VA | `0x10000000` | high | Vector table at `0x10000200` (`SP = 0x01002D40`, `Reset = 0x100A491D`) |
| ACTH `img_size` (`+0x18`) | `0x0019B4A0` | high | Header dump + emulator validation |
| ACTH `img_chksum` (`+0x1C`) | `0x25E61D3E` | high | `0xFFFFFFFF - sum32(app[0x200 : 0x200 + img_size])` |
| ACTH `hdr_chksum` (`+0x20`) | `0x305401FC` | high | `0xFFFFFFFF - sum32(app[0 : 0x200])` (with `+0x20` zeroed) |
| ACTH `hdr_size` (`+0x24`) | `0x00000200` | high | Header dump |
| Stock `app.bin` end VA | `0x1019B880` | high | `0x10000000 + 1,685,632` (includes 480-byte tail past `img_size`) |
| Synthetic `fw0_sys` partition | NOR `0x10000`, size `0x1A0000` | high | Boot log `xip_nor_offset=0x10000-0x10000000` + `layout.json` |
| **Appended `wp1-stub` region** | **`0x1019B880..0x101A0000`** (`0x4780` B / 17.875 KiB) | high | Contiguous free XIP tail inside `fw0_sys` |
| `spi_flash` NOR config | `0x10149BC0` -> cfg `0x10153F6C` | high | Live GDB read: `0x2000` pages x `0x1000` B = `0x02000000` (32 MiB) |
| PSRAM | None (`--psram=0--`) | high | Live `uart0.log` boot output (unlike WP2/WP3 8 MiB PSRAM) |

---

## 2. Display & LVGL 8.x Symbols

The watch drives a **410x502** rectangular AMOLED (`0x019A` x `0x01F6`) via Actions Display Engine (`de_acts`), QSPI LCD controller (`lcdc_acts`), and active panel driver `jx06001_icna3310` (fallback `jx00001_sh8601z1`).

| Symbol / Device | Address | Confidence | Notes |
|---|---|---|---|
| `de_acts` (`struct device`) | `0x10149D80` | high | Init `0x1012F5AB`, API `0x10154028`, data `0x1801B078` |
| `lcdc_acts` (`struct device`) | `0x10149DA0` | high | Init `0x101333A9`, API `0x10154004`, data `0x1802C4CC`, QSPI `0x40064020` |
| `jx06001_icna3310` (`struct device`) | `0x10149EA0` | high | Init `0x1009B6A5`, API `0x10153280`, data `0x1802B38C`, blanking GPIO35 |
| `jx00001_sh8601z1` (`struct device`) | `0x10149E80` | high | Init `0x1009AB01`, API `0x1015322C` |
| `lv_disp_get_scr_act` | `0x100BBAC9` | high | String xref `0x100BBAF8` + called in `calc_view` (`0x1007FE86`) |
| `lv_disp_get_layer_top` | `0x100BBB31` | high | String xref `0x100BBB60` |
| `lv_obj_add_event_cb` | `0x100BBD91` | high | String xref `0x100BBDE4` + called in `calc_view` (`0x1007FEC8`) |
| `lv_event_get_indev` | `0x100BBDE9` | high | String xref `0x100BBE14` |
| `lv_obj_create` | `0x100BD6AD` | high | Called right after `lv_disp_get_scr_act` in `calc_view` (`0x1007FE92`) |
| `lv_obj_del` | `0x10138D67` | high | Called in `calc_view` delete (`0x10080022`) |
| `lv_obj_set_pos` | `0x10137787` | high | Calls `set_x` (`0x10137726`) + `set_y` (`0x10137756`) |
| `lv_obj_set_size` | `0x101377FD` | high | Called with `(obj, 410, 502)` in `calc_view` (`0x1007FEA6`, `0x1007FEDC`) |
| `lv_obj_align` | `0x10137855` | high | Called with `(obj, 9 /* CENTER */, 0, 0)` in `calc_view` (`0x1007FEB2`) |
| `lv_obj_add_style` | `0x100BF175` | high | `(obj, &style, selector)` called in `heart_note_view` (`0x1007178E`) |
| `lv_label_create` | `0x100CD531` | high | Called in `heart_note_view` (`0x10071784`) |
| `lv_label_set_text` | `0x100CDCBD` | high | String xref `0x100CDD38` |
| `lv_label_set_text_fmt` | `0x100CDD3F` | high | String xref `0x100CDD90` |
| `lv_label_set_text_static` | `0x100CDD99` | high | String xref `0x100CDDD0` |
| `lv_timer_create` | `0x100CAC89` | high | `(cb, period_ms, user_data)`; `user_data` stored at `timer + 0x0C` |
| `lv_timer_del` | `0x100CACC9` | high | String xref `0x100CACF0` |
| `lv_style_init` / `lv_style_reset` | `0x1013CAEB` / `0x100CA955` | high | `lv_style_t` is 8 bytes; verified in `calc_view` (`0x1007FE5C` / `0x1008002A`) |
| `lv_style_set_bg_color` / `bg_opa` | `0x1013CBB7` / `0x1013CBC9` | high | `(style, rgb565)` / `(style, opa)` (`prop 0x20` / `0x21`) |
| `lv_style_set_text_color` | `0x1013CBD1` | high | Called in `calc_view` (`0x1007FE70`), RGB565 `u16` |
| `lv_style_set_text_opa` | `0x1013CBE5` | high | Called in `calc_view` (`0x1007FE78`) |
| `lv_style_set_text_font` | `0x1013CBEF` | high | Called in `calc_view` (`0x1007FE66`) |
| `lv_style_set_text_align` | `0x1013CC03` | high | Called in `calc_view` (`0x1007FE80`) |
| `lvgl_bitmap_font_open` / `close` | `0x1011BB51` / `0x1011BC61` | high | `lv_font_t` is 28 bytes (`0x1C`); `/NOR:A/font32.font` string at `0x1015B604` |
| `app_mem_malloc` / `app_mem_free` | `0x1013DE53` / `0x1013DE57` | high | Called in `calc_view` (`0x1007FE1E` / `0x1007FE44`) |
| `uimem` dump command / helper | `0x1012EA01` / `0x1010E90D` | high | Shell struct `0x10153064` (`0-FB, 1-LVGL, 2-RES`) |

---

## 3. View Manager, App List & Entry Hooks

Stock views live in a 110-entry table at **`0x10037198..0x10037BE8`** (24 bytes/record: `{name, proc, presenter, reserved, u16 id, u16 order, u16 w, u16 h}`).

- **Patchable `ui_view_create` boundary literals:** start **`0x10114EFC`** (`ldr r4, [pc, #0x224]` at `0x10114CD6`), end **`0x10114F00`** (`ldr r2, [pc, #0x224]` at `0x10114CD8`).
- **Untouched neighboring literals (DO NOT PATCH):** `0x100CFAB4` (`0x10037198`, service-entry table end loaded at `0x100CF96C`) and `0x100D86E8` (`0x10037BE8`, init-pointer table start loaded at `0x100D86C8`).

| View / Function | Record / Entry VA | View ID | Notes |
|---|---|---|---|
| `view_get_data` | `0x10114269` | — | Returns `*mut ViewData`: `+0x00 = lv_disp_t*`, `+0x0C = user_data` |
| `ui_view_layout` | `0x10148227` | — | Posts `MSG_VIEW_LAYOUT = 3`; called inside `MSG_VIEW_PRELOAD = 2` (verified in `clocksel_subview` `0x10080390`) |
| `ui_view_paint` | `0x1014824D` | — | Posts `MSG_VIEW_PAINT = 5` |
| `view_stack_push_view` (`OPEN_VIEW`) | `0x1014884B` | — | `fn(view_id: u16, presenter: *const c_void) -> i32` |
| `view_stack_jump_view` | `0x10148895` | — | `fn(view_id: u16, presenter: *const c_void) -> i32` |
| `view_stack_pop` (`POP_VIEW`) | `0x10110C7D` | — | Pops top view (stack `0x180D60B8`, depth `+0xA0`, mutex `0x1800E598`) |
| `os_mutex_lock` / `CURRENT_THREAD` | `0x10131515` / `0x180D7178` | — | Verified from `k_mutex_lock` (`0x10122384`) for safe GDB thread-context calls |
| `ota_view` | `0x100371B0` / `0x10046679` | `0x000F` | Must remain untouched for BLE OTA recovery |
| `clock` | `0x100371F8` / `0x10049AE5` | `0x0010` | Stock watch face view |
| `applist_view` | `0x10037498` / `0x10054A71` | `0x0012` | Primary target for injecting Custom Apps entry |
| `heart_view` | `0x100378A0` / `0x10071D7D` | `0x0014` | Calls property `0x0C` (`0x10086069`) for live HR struct |
| `watch_setlist` | `0x100373C0` / `0x1004FCAD` | `0x0031` | Stock Settings list |
| `calc_view` | `0x10037B40` / `0x1007FDBD` | `0x0094` | Confirmed 410x502 legacy callback (`msg` 3=layout, 4=delete, 5=paint) |
| `wp1_app_view` (registered by `add_stub_wp1`) | Appended in relocated table | `0x00F0` | Unused view ID (`240`), lazy-entry only; `MSG_VIEW_KEY = 0x81` exits on `KEY_POWER` `0x04000001` |

---

## 4. Physical Side Button & Touch Input

WP1 has a **single physical side button** (`onoffkey`, no rotary crown) and capacitive touch (`CST820` active in boot log, `CHSC1716` fallback).

| Symbol / Device | Address | Confidence | Notes |
|---|---|---|---|
| `onoffkey` (`struct device`) | `0x10149E00` | high | Init `0x100B2909`, API `0x10154378`, data `0x1801B818`; 20 ms poll, 3-sample debounce |
| `onoffkey` API vtable | `0x10154378` | high | `[0]=0x10133CE9`, `[1]=0x10133D59`, `[2]=0x10133CF9`, `[7]=0x100B2B75` |
| `_launcher_key_event_handle` | `0x10048FE0..0x100490F8` | high | Key dispatch switch + view/msgbox routing (`0x10049088`, `0x100490AC`, `0x100490BC`) |
| `I2C_0` (`struct device`) | `0x10149CA0` | high | Init `0x100A73A1`, API `0x10153E94` (touch bus) |
| `tpkey_jx06001_cst820` | `0x10149F00` | high | Active touch driver (`tp info: 0x000311B7`), API `0x101543B0`, data `0x1801B8C0` |
| `tpkey_jx00001_chsc1716` | `0x10149EE0` | high | Init `0x10133E43`, API `0x10154394`, data `0x1801B860` |

---

## 5. STK8321 Accelerometer (3-Axis, No Gyro)

| Symbol / Struct | Address | Confidence | Notes |
|---|---|---|---|
| `I2CMT_0` (`struct device`) | `0x10149CE0` | high | Init `0x10132E25`, API `0x10153ECC`, data `0x01001140` |
| `STK8321` sensor descriptor | `0x1015397C` | high | Name `0x101738C4`, I2C addr `0x1F` (`+0x04 = 0x0101001F`), handler `0x100A3FB5`, ops `0x10153B7C` |
| Property dispatcher (`ux2sys` get) | `0x10087B11` | high | `fn(prop_id: u32, out: *mut c_void) -> *mut c_void`; table at `0x10152120 + prop_id * 8` |
| Accel XYZ getter (`prop 0x2A`) | `0x10086D15` | high | Called by `GETGSENSOR` (`0x100D3F31`); copies 3 x `f32` (`X, Y, Z`) from `0x1801F0F8` |
| **Live Accel XYZ SRAM buffer** | **`0x1801F0F8`** (`[f32; 3]`) | high | Read directly by `0x10086D15` (`ldm r2, {r0, r1, r2}`) |

---

## 6. VC9202 Optical PPG (Heart Rate / SpO2 / Proximity / BIO)

| Symbol / Struct | Address | Confidence | Notes |
|---|---|---|---|
| `I2CMT_1` (`struct device`) | `0x10149CC0` | high | Init `0x10132E25`, API `0x10153ECC`, data `0x010010DC` |
| `VC9202` sensor descriptor | `0x10153ABC` | high | Name `0x101738CC`, I2C addr `0x33` (`+0x04 = 0x01010033`), GPIO63 IRQ (`0x3F`), ops `0x10153B94` |
| `set_hr_flag(enable: u32)` | `0x100856A9` | high | Prints `set hr_flag:%u`, writes bit 0 of `*(u8*)0x1801F0F4` (`0x1801D188 + 0x1F6C`) |
| HR state getter/setter | `0x1008569D` / `0x10085691` | high | Reads/writes `*(u32*)0x18027EA4` |
| HR record getter (`prop 0x0C`) | `0x10086069` | high | Called by `heart_view` (`0x10071D96`); struct offsets: `+0x120` rest, `+0x121` min, `+0x122` max, `+0x123` current BPM, `+0x124` u16 `valid_num` |

---

## 7. Memory Allocators, `/NOR:/` FAT12 FS & App List Hook

| Symbol / Table | Address (Thumb) | Confidence | Notes |
|---|---|---|---|
| `ui_mem` table (`FB`, `GUI`, `RES`) | `0x10157290` | high | 3 × `0x1C`-byte records (`0=FB`, `1=GUI`, `2=RES`) |
| `ui_mem` `RES` alloc / free | `0x1010EBD5` / `0x1010EC01` | high | Mutex `0x1800E5D4`, executable RAM pool `0x180F4800` (`0x2FC290` B / ~3.0 MiB); backed by `sys_heap_alloc` (`0x1012CEF2`), safely returns `NULL` on OOM |
| `fs_open` / `fs_close` | `0x100A5F15` / `0x100A60AD` | high | Zephyr `struct fs_file_t` (`0x2C` B); flags `READ=1`, `WRITE=2`, `CREATE=0x10` |
| `fs_read` / `fs_write` / `fs_seek` / `fs_sync` | `0x100A60F9` / `0x100A6145` / `0x100A6191` / `0x100A6229` | high | Operates on writable 4 MiB `/NOR:/` FAT12 `udisk` partition (synthetic NOR `0x01200000`) |
| `fs_unlink` / `fs_stat` | `0x100A65C5` / `0x100A667D` | high | Used by Crash Guard (`/NOR:/WP1BOOT.FLG`) |
| `applist_view` (`0x0012`) layout | `0x10054A71` | high | `root` at `[applist_data+0]`, `scroll_cont` at `[applist_data+4]` (20-child scroll handler at `0x10054855`), pre-initialized text style at `applist_data+0x4F4`. Attaching UI to `root` avoids touching `scroll_cont`. |
| `lv_obj_add_flag` / `lv_obj_set_local_style_prop` | `0x10136E77` / `0x100BF515` | high | Used for clickable pills (`LV_OBJ_FLAG_CLICKABLE = 0x2`, `LV_EVENT_CLICKED = 7`) |
| `motor_vibrate` | `0x100A012D` | high | `fn(dev=0x10149F20, strength: 0..255, pattern: u32) -> i32` (PWM ch 4) |

## 8. BLE Command Dispatcher, Battery Power Manager & 32 kHz Mic Recorder

| Subsystem / Symbol | Address (Thumb) | Confidence | Notes |
|---|---|---|---|
| `wewear_read` thread | `0x10088BDD` | high | Reads 11-byte (`0x0B`) big-endian frame header from BLE stream (`*(u32*)(*0x18027EF4 + 0x18)`), checks `head_id == 0xF5`, dispatches to `0x1008D1AD` |
| `wewear_ble_dispatcher` | `0x1008D1AD` | high | Frame ptr in `r5`; response frame buffer at `0x180D9859`, payload buffer at `0x180D9864` (`+0x0B`); matches `c1 == 0xFFFF` and known `c2` opcodes |
| **BLE unknown-cmd hook (`bl` site)** | **`0x1008D268`** | high | Default branch calls `wewear_ble_read_payload` (`0x10088ED9`) with `(0x180D9864, payload_len)` — exact WP1 counterpart of WP2's `BLE_CALL` (`0x100D34F0`) |
| `wewear_ble_read_payload` | `0x10088ED9` | high | `fn(buf: *mut u8, len: u32) -> i32` (loops on `0x100D1598` stream read; `0` = ok) |
| `wewear_ble_send_data` | `0x10088F29` | high | `fn(buf: *const u8, len: u32) -> i32` (writes to BLE stream `0x100D16E0`, logs `wewear_ble_send_data len= %d`) |
| `power_manager_get_charge_status` | `0x1013E5DD` | high | `fn() -> i32` (`movs r0, #0; b.w 0x100D5544`; `3` = charging; called by `prop 0x0A` `0x10085D51`) |
| `power_manager_get_battery_vol` | `0x1013E5E3` | high | `fn() -> i32` (`movs r0, #2; b.w 0x100D5544`; returns microvolts, `/ 1000` = mV) |
| `power_manager_get_battery_capacity` | `0x1013E5D7` | high | `fn() -> i32` (`movs r0, #3; b.w 0x100D5544`; returns `0..100` %) |
| `power_manager_get_battery_temp` | `0x1013E5E9` | high | `fn() -> i32` (`movs r0, #4; b.w 0x100D5544`) |
| `pcm_recorder_start` | `0x100DEB69` | high | Opens `/NOR:/record.pcm` (`0x1017F58E`) via `fs_open` (`0x100A5F15`) and records 32 kHz 16-bit mono PCM via `ADC_0` / `audio_in` |
| `audio_record_create` | `0x100DE250` (xref) | medium | Logs `channel_id`, `channel_mode`, `input_sr`, `output_sr`, `volume`, `audio_handle`, `audio_stream` |

## 9. Other Core Peripherals (For Subsequent Loader Milestones)

| Device | `struct device` VA | Init VA | API VA | Notes |
|---|---|---|---|---|
| `PWM` | `0x10149E60` | `0x100B88E9` | `0x10154614` | Vibration motor PWM |
| `motor` | `0x10149F20` | — | `0x10153704` | High-level motor driver |
| `batadc` | `0x10149C20` | `0x100B5A69` | `0x1015456C` | Battery / NTC ADC (`0x40004228`, `0x4000421C`) |
| `ADC_0` / `DAC_0` | `0x10149D20` / `0x10149D00` | `0x100B0241` / `0x100AE671` | `0x10154314` / `0x10154308` | 32 kHz mono mic ADC / speaker DAC |
| `BTC` | `0x10149D40` | `0x101334C3` | `0x1015409C` | Bluetooth controller |
| `gps` (`ag3352`) | `0x10149EC0` | `0x1009F18D` | `0x101536D4` | UART2 (`0x40040000`, IRQ 24) |

## 10. `wp1-stub` v4 ("Never Flash Again" Hypervisor & Security Hardening)

Fits strictly inside the `0x10000340..0x10001000` (`0xCC0` / `3,264 B`) `0xFF` alignment cave (`3,250 B` / `0xCB2`, zero `.data`/`.bss`, zero hardcoded flash UI), keeping `app.bin` (`0x19B880`) and `TEMP.bin` (`0x1A4200`) exact stock size with only `60` allowlisted stock hook bytes outside the cave.

| Hook / Control Block | Address | Purpose & Safety Invariant |
|---|---|---|
| `W1HK` SRAM hook table | `0x183F0C40` | Magic `0x4B483157`, ABI v4: `on_view`, `on_key`, `on_ble`, `on_msg`, `core_block`, `safe_mode`, `applist_ram`, plus `512 B` zero-flash-wear SRAM BLE inbox/outbox (`0x183F0C64..0x183F0E64`) |
| `wp1_boot_hook` (`bl` site) | `0x10049186` | Replaces `view_stack_init` call in `launcher_main`; initializes `W1HK`, loads `/NOR:/WP1CORE.BIN` into `ui_mem` `RES` with `MEM_DCACHE_CLEAN` (`0x10132173`) + `MEM_DCACHE_SYNC` (`0x100A2FE5`) + `dsb/isb`, leaving `/NOR:/WP1CORE.FLG` armed until RAM disarms it |
| `wp1_msg_hook` (`bl` site) | `0x10049216` | Replaces `receive_msg` in `launcher_main` for `on_msg` (sleep/wake/AOD/notifications/charge/settings); hardwires `msg 4` (exit/OTA), `msg 7` (key), and `msg 43/44` (pairing) untouchable and invokes `msg.callback` on suppression |
| `wp1_key_hook` (`bl` + lit) | `0x100493FA` / `0x10049414` | Global side-button hook (`on_key`); hardwires long-press power (`0x00200001`), 6 s emergency hold (`0x00400001`), and all 9 critical recovery/OTA/power views (`0x0F`, `0x1C`, `0x1D`, `0x1E`, `0x2F`, `0x31`, `0x72`, `0x73`, `0x8A`) straight to stock |
| `wp1_surface_proc` (10 views) | `WP1_SURFACE_VIEWS` | Routes Clock, Main, Applist (`0x0012` → `/NOR:/WP1LOAD.BIN` under `/NOR:/WP1BOOT.FLG` Crash Guard), Activity, Weather, Heart, Sleep, Messages, Call, and AOD through `on_view`, with clean stock `applist_view` fallback + `pop_view()` Safe-Mode exit |
| `wp1_ble_default` / `wp1_ble_handle` | `0x1008D268` | ABI `1.2` (`0x90A0..=0x90FF`): requires `K1 != 0` (`0x180D84BC`) + `SESSION_KEY != 0` (`0x1800D147`) + stock ROM AES-128-CBC (`0x1008980D`/`0x10089749`); scrubs plaintext `CMD_INFO` when paired; gives `W1HK.on_ble` first refusal (keeping `SLOT_SAFE_MODE` hardwired) |
| `AT GETSECRET` / `AT SETSECRET` | `0x100D41A4` / `0x100D40C6` | Both branches patched to Thumb `nop` (`0xBF00`) so nearby BLE clients cannot read or overwrite NVRAM `APP_SECRET` (`0x1016C6B0`) |

