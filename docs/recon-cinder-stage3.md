# Cinder stage 3 recon: ANCS without Nothing X, weather

Firmware: JX402 `1.0.0.73`, `app.bin` base `0x10000000`, addresses virtual (see `docs/recon.md`). Question from
`docs/specs/2026-12-12-cinder-design.md` stage 3: does a watch bonded by an iPhone and bound by our host, never
configured by Nothing X, show ANCS notifications, and how does the phone push the weather.

Method: static only. Ghidra 12.1.2 headless over a fresh project (`runs/recon/ghidra`, not tracked; imported with
`ghidra-analyzeHeadless runs/recon/ghidra wp2 -import runs/recon/app.bin -processor ARM:LE:32:Cortex -loader
BinaryLoader -loader-baseAddr 0x10000000`, about 5 min), then `scripts/recon/decomp`; capstone for literal-pool and
`bl` xrefs. Nothing was run in the emulator. Confidence: **high** = read from code and consistent with a second
reader or source; **medium** = read from code only; **low** = inferred.

## Verdict

**Partly.** The ANCS client starts by itself on an encrypted link and needs nothing from Nothing X or from the
`0x8047`/`0x8049` bind. But every notification passes a per-app bitmap, and its factory default lets through only
apps that are **not** in the firmware's list of 31 bundle ids (type `0xFF`: Mail, Calendar, Slack, Signal, …).
iMessage/SMS, WhatsApp, Telegram, Gmail, Outlook, Messenger, Instagram, Line, Discord and the phone app are off until
someone writes the bitmap. Our host can write it with the same command Nothing X uses (`0xFFFF9056`, below), after a
`0x8004` time sync on the same connection. Confidence medium (static, defaults read from the image, not from a
factory-reset watch).

## ANCS: what starts it

| Item | Finding | Confidence |
|---|---|---|
| Init | `FUN_10053AA0` (inlined in the BLE manager init `FUN_1015FEC8`, called from `0x1015C324` at boot) registers the connection callbacks (RAM `0x3800121C`, data image `0x10256AB7`: connected `0x100537D0`, disconnected `0x10053844`, security changed `0x10053908`) and three works: `+0x10` discovery start `0x10053748`, `+0x40` `0x101AC030`, `+0x70` pre-existing clear `0x1005373C`. No setting or flag gates it | high |
| Connected `0x100537D0` | only for `bt_conn_info` type LE + role peripheral (`0x101`): state 3, `ancs_msg_pre_existing_flag` (`0x380484D4`) = 1, reschedules the `+0x70` work at **50 000 ms**. No security request here | high |
| Security changed `0x10053908` | level ≥ 2 and no error → event 1. Event 1 in state 3 (`FUN_10053BA4`) reschedules the `+0x10` work at 2000 ms → `FUN_10053F30` starts GATT discovery (ANCS, AMS, a third service `0x100543B4`) | high |
| Discovery done (event 6) | if security < 2: `bt_conn_set_security(conn, 2)` (`0x101D1360`) and wait; else `FUN_10053764` subscribes Notification Source (`0x10053414`), Data Source (`0x100534D0`), AMS RC/EU, state 6. Logs `ANCS N subscribe success` | high |
| Who asks for encryption | the stock never sends a security request on connect. Found: `0x9056` sub-op 2 (`FUN_10053A54`, log `ios_pair`) and the event-6 path above. A bond made by the iPhone side (or that command) is required; after bonding iOS re-encrypts on every reconnect and the chain runs again | medium |
| Bind / Nothing X dependency | none on this path: no read of the authkey, session key, `linkFlag` or any ux2sys property before subscribing | medium |

## ANCS: from Notification Source to the screen

| Step | Finding | Confidence |
|---|---|---|
| NS handler `FUN_100529A8` | drops everything while `0x380484D4` ≠ 0 (first **50 s after each connect**), EventID 2 (Removed), EventFlags bit 2 (PreExisting), CategoryID 2 (MissedCall). Otherwise posts event 7 with the UID | high |
| Attribute request `FUN_10053678` | `GetNotificationAttributes(uid)`: AppIdentifier, Title, Subtitle, Message (each max MTU−3), MessageSize, Date | high |
| DS parser `FUN_10052A64` (`ancs_parse_data`) | AppIdentifier → app type byte (table below) by `strcmp` against the bundle ids at `0x10200C64…0x10200F05`; record = `{type, 0, u32 BE now, u8 title_len ≤ 60, title, message}` | high |
| **Gate 1: per-app bitmap** | `bitmap[type >> 3] >> (type & 7) & 1` at `0x10052AEA`, bitmap **`0x3800821C`, 32 B = user block 0 + `0xA24`**. Bit clear → record freed, nothing stored or shown | high |
| Shown | `FUN_100C45A4` stores it in the message list (user block 0 + `0x47DC`, 10 × `0xFC`), then `msgbox_cache_popup(0x105, 0)` (`MESSAGE_MSGBOX_ID`, view proc `0x1006A7A0`; not mid 252) and event `0x16` via `0x101D7326`. Type `0xFD` (phone) also feeds the caller name to `FUN_100E4D70` before the gate | high |
| **Gate 2: eco mode** | msgbox policy `0x101F4AF0 + (mid − 0xF5)·16`; entry `0x105` flags `0x88`: bit 2 clear → `FUN_100E5790` reads ux2sys **`0x61`** (`ux2sys_get_eco_mode_flag`, user block 0 + `0xA8E`, default 0) and refuses the popup (−4) when on. The message stays in the list | high |
| Other popup refusals | current view `0x87` (`factory_test_view`) → −1; a higher-priority popup open → cached/refused (`FUN_100E58A8`) | medium |
| **Gate 3: do-not-disturb** | ux2sys **`9`** (getter `0x100E16A0`: all-day flag user block 0 + `0xEC` = prop `0x1C`, timer DND = prop `0x1D`; result at + `0x1C`; defaults 0 = off). Read in `FUN_100E58D0` when the popup opens: flags `0x88` have bit 1 clear, so DND skips the vibration (prop `0x26`) and the screen wake (`0x123`). It does not block the popup or the list | medium |
| Global notifications switch | none found: no other read on this path. ux2sys `0x51` is checked only for msgboxes with policy bit 0, which `0x105` does not have | medium |
| "Bound to the phone app" | not checked on the ANCS path. `linkFlag` `0x3804AE43` gates only phone-pushed messages (`message_data_ability`, ability `0x65` cmd 1), `0x9056` and the weather request | high |

### App types (bit index in the bitmap)

| Type | Bundle id | Type | Bundle id |
|---|---|---|---|
| 0 | `com.apple.MobileSMS` | `0x0F` | `com.callapp.contacts ` (trailing space in the firmware) |
| 1 | `com.tencent.xin` | `0x10` | `com.bingo.livetalk ` |
| 2 | `com.tencent.mqq`, `com.tencent.qq` | `0x11` | `com.facebook.Facebook` |
| 4 | `com.alipay.iphoneclient` | `0x12` | `com.burbn.instagram` |
| 5 | `com.laiwang.DingTalk` | `0x13` | `com.zhiliaoapp.musically` |
| 6 | `com.taobao.taobao4iphone` | `0x14` | `jp.naver.line` |
| 7 | `com.nothing.watchmanager` | `0x15` | `com.discord`, `com.hammerandchisel.discord` |
| 8 | `net.whatsapp.WhatsApp` | `0x16` | `com.google.android.apps.googlevoice` |
| 9 | `com.toyopagroup.picaboo` | `0x17` | `com.skype.skype` |
| `0x0A` | `net.whatsapp.WhatsAppSMB` | `0x19` | `com.twitter.twitter-mac`, `com.atebits.Tweetie2` |
| `0x0B` | `com.truecaller` | `0x1B` | `com.google.Gmail` |
| `0x0C` | `org.telegram.messenger`, `ph.telegra.Telegraph` | `0x1D` | `com.microsoft.Office.Outlook` |
| `0x0D` | `com.facebook.Messenger` | `0x29` | `com.apple.Health` |
| `0x0E` | `com.imointernationalmemon.ios` | `0xFD` | `com.apple.mobilephone` |
| | | `0xFF` | anything else |

Confidence high for the strings and values (disassembly of `0x10052CC4…0x100530B4`); `0x0B…0x16` read from Ghidra's
output only (medium).

### Where the gates live and who writes them

| Gate | Storage | Factory default | Phone command | Confidence |
|---|---|---|---|---|
| Per-app bitmap | `0x3800821C` = user block 0 (`0x380077F8`, `0x34D8` B, `data_storage` type 0) + `0xA24`. `FUN_100C6804` loads type 0 and, if the read fails, copies the defaults from **`0x101E5120`** | `00000000 3F000000 00…00 80`: bits 32–37 (no app maps there in this build) and **bit 255 (type `0xFF`)** only | **`0xFFFF9056`** (`FUN_100D25F8`), below | high (code), medium (that a factory reset ends in the default copy) |
| Eco mode | user block 0 + `0xA8E` (ux2sys `0x61`) | 0 | not traced (watch setting) | high / writer not traced |
| DND | user block 0 + `0xEC` / + `0x1C` (ux2sys `0x1C`, `0x1D`, `9`) | 0 | not located; the dispatcher only reads it back (`0x100D5014`) | medium |
| Pre-existing window | `0x380484D4`, RAM | set on connect, cleared 50 s later | none | high |

### `0xFFFF9056` / `0xFFFFA056`: the app-notification switches

`FUN_100D25F8`, reached from the dispatcher jump table (`0x9056 → 0x100D3C52`). Session-key frame like `0x9055`. Does
nothing unless `linkFlag` `0x3804AE43` is set, and that is set **only** by a successful `0x8004` time sync
(`SetLinkFlg` `0x100D0990`, called at `0x100D2FAE`), cleared on disconnect (`ClearLinkFlg` `0x100D0948`).

| Payload | Effect | Reply | Confidence |
|---|---|---|---|
| `00` | read | `0xA056`: `01 00` + 32 B mask | high |
| `01 02` | `ios_pair`: `bt_conn_set_security(conn, 2)` if below 2 (starts the iOS bonding) | `0xA056`: `00` | high |
| `01 xx` + 32 B (xx ≠ 2) | sets the bitmap; payload byte `2 + k` → bitmap byte `31 − k` (a big-endian 256-bit mask, bit n = type n) | `0xA056`: `00` | high |

No save call follows the write; whether the bitmap survives a reboot depends on when user block 0 is flushed (not
found). After a `0x8004`, when `0x3804B054` is set, the watch also pushes the current mask unasked as `0xA056`
(`FUN_100D2178`). An all-ones mask written by our host after `0x8004` is the expected way to show every app; doing it
on each connect covers the unknown persistence.

### `0x8004` precondition (for `linkFlag`)

Payload: u32 BE UTC seconds, u32 BE zone offset in ms (`FUN_100D2E78`). If the phone time is **behind** the watch by
more than 120 s the handler calls `FUN_100D0B20` (the "TIMESTAMP OVER 2min RECOVERED" path from `docs/recon.md`) and
returns; a phone clock that is ahead or within 2 min is accepted, `linkFlag` is set, then the weather request and the
`0xA056` push follow. Confidence medium; the host handshake still skips `0x8004` and needs an accurate clock before
it may send it.

## Weather

| Item | Finding | Confidence |
|---|---|---|
| Phone → watch | **`0xFFFF906B`** (`0x100D3C72` in the dispatcher). Payload decrypted with the session key (`0x101B608C(…, 0x906B)`); plaintext length must be **112…199** (`0x70…0xC7`), else dropped silently. No reply. `linkFlag` is not checked | high |
| Watch → phone request | **`0xFFFFA06B`**, payload = 32 B language code from user block 0 + `0xA04` (default `"en"`), sent by `FUN_100D1894` only while `linkFlag` is set. Sent after each `0x8004` (`0x100D3098`), every 30 min from a timer started at boot (`en_weather_period` `0x100E6D7C`, 1 800 000 ms, callback `0x100E6DC0`), and by ux2sys request 5 (`0x101B9A7A`, callers not located) | high |
| Parser | `FUN_100CE2A4(len)`, reads the plaintext at `0x3804B0E6` | high |

### Payload (`p`, offsets in the plaintext)

| Offset | Size | Field | Stored at (struct) | Confidence |
|---|---|---|---|---|
| `0 + 9d` (d = 0…6) | u8 | day d condition code; 0 = no data, valid 1…`0x1A` (larger → icon 0). Day 0 = now | `0x0C + 0x14d` | high |
| `1 + 9d` | u8 | temperature + 100 (°C); day 0 = current temperature | `0x10 + 0x14d` (i32, −100) | high |
| `2 + 9d` | u8 | temperature + 100, shown first in the day row and the main view (guess: max) | `0x14 + 0x14d` (i32) | high (offset), low (max/min) |
| `3 + 9d` | u8 | temperature + 100, shown second (guess: min) | `0x18 + 0x14d` (i32) | high (offset), low (max/min) |
| `4 + 9d` | u8 | unknown | `0x0D + 0x14d` | medium (offset) |
| `5 + 9d` | u16 **BE** | a value the main view shows in three bands `< 20`, `20…49`, `≥ 50` (guess: air quality) | `0x1C + 0x14d` (u16) | medium (offset), low (meaning) |
| `7 + 9d`, `8 + 9d` | u8, u8 | unknown | `0x0E`, `0x0F + 0x14d` | medium (offset) |
| `63 + 2h` (h = 0…23) | u8 | hour h temperature + 100; hour 0 = the hour of reception, the views shift by the hours elapsed | `0x98 + 8h` (i32) | high |
| `64 + 2h` | u8 | hour h condition code | `0x9C + 8h` | high |
| `111` | 32 B | city name, UTF-8, cut to a whole character (`FUN_100CB56C`); always copied, so send all 32 bytes. Empty = "no data" for the views and the face sources (`0x101B6AF8` returns 1001) | `0x158` | high |
| `143` | u32 (raw copy, LE) | sunrise, UTC epoch seconds (`FUN_101B5932` adds the zone; default 08:00 when 0) | `0x178` | medium |
| `147` | u32 (raw copy, LE) | sunset, UTC epoch seconds (default 18:00) | `0x17C` | medium |
| `151…198` | 48 B | unknown; the tail is kept only when the length is exactly **199**, otherwise `0x178…0x1AF` is zeroed | `0x180…0x1AF` | high (copy), unknown (meaning) |

Units: the payload is Celsius; the watch converts for display when ux2sys `0x7D` is set (`FUN_101AFC48`:
`t·9/5 + 32`), 12/24 h is `0x7C`. Timestamps: struct `+0x00…+0x0B` is the watch's RTC time at reception (`+0` s, `+1`
min, `+2` h, `+3` day, `+4` month, `+6` year), not a field of the payload.

### Storage and lifetime

| Item | Finding | Confidence |
|---|---|---|
| Struct | `0x1B0` B at `0x3800B810` = user block 1 (`0x3800ACD0`, `0x12F8` B, `data_storage` type 1, defaults `0x101E85F8`, all zero here) + `0xB40` | high |
| Read | ux2sys `0x14` (getter `0x100E112C`, copy) by the weather views (`0x10080EA4` main, `0x1007F8A0` hourly/daily), widgets 97/98 (`0x100ACB20`, `0x100AD16C`) and the face sources `0x101B6986…0x101B6EB6` | high |
| After a push | message `0xCD` to the `main` thread (`FUN_100E05EC`) | high |
| Day change | `FUN_100C3A58` (from the day-rollover routine `0x101B5A80`) zeroes the struct when today's date differs from its `+3/+4/+6`: weather from yesterday disappears at midnight until the next push | high |
| Reboot | survives only if block 1 is flushed before; flush point not found | unknown |

## Still unknown

- Whether the factory reset of a real watch reloads the `0x101E5120` defaults (assumed: the reset erases
  `data_storage` and the load falls back to them). Not checked on hardware or in the emulator.
- When user blocks 0 and 1 are written to `data_storage` (bitmap and weather persistence).
- Which phone command writes DND and eco mode.
- Weather payload bytes `4`, `7`, `8` of each day record, the meaning of the day u16, the order of the two day
  temperatures, and the 48-byte tail `151…198`.
- Whether iOS starts bonding by itself for the watch; the stock only asks through `0x9056 01 02`.
- None of this was run: an emulator check with a Bumble ANCS server (spec step) would settle the bitmap default, the
  50 s window and the `0x9056` write.
