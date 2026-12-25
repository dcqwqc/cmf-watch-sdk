# Openform watch cards: packet contract v0.1 (CMF Watch Pro 1, 410 x 502)

`fw/openform-cards` draws ADR 0052 Surface Packets. This is what a bridge needs to talk to it. Vectors:
`tests/fixtures/cards/vectors.json`.

State: built for the watch and exercised on a host. **Never run on a watch or in the firmware emulator.**

Everything marked **[proposal]** is a choice ADR 0052 leaves open. It needs the owner's decision.

## Read first: the transport is not safe for private content

The WP1 custom channel `0x90A5` (`fw/wp1-stub/src/ble.rs`) is plaintext and unauthenticated. ADR 0052 requires a
per-link pairing key that authenticates the link and an integrity check on each packet. Neither exists on this path:
any BLE client that connects can show content, and the same stub lets it install apps. Send synthetic or harmless
content only until the channel is sealed (a stub change).

## Declared capabilities (ADR 0052 section 2)

| Field | Value |
|---|---|
| `viewport` | 410 x 502, about 330 ppi |
| `shape` | `rect { corner_radius: 100 }` **[proposal]**: not measured on the panel |
| `color_depth` | 16 bit, RGB565 |
| `refresh` | continuous |
| `input` | `tap`, `drag` (vertical) |
| `max_payload_bytes` | 240 |
| `haptics` | present |
| `sensors` | absent for surfaces |
| `scalable_text` | absent |

## Downlink: one packet per mailbox message

The host writes the packet to the mailbox (`Wp1BleClient.send_raw`). One packet is one message: no fragmentation
**[proposal]**, because the mailbox holds one message of at most 240 bytes and every message is a flash write.

All integers are little-endian.

| Bytes | Field | Rule |
|---|---|---|
| 0 | `version` | `0x01` |
| 1 | `kind` | `1` full, `2` delta, `3` clear, `4` expire **[proposal: numbers]** |
| 2 | `surface_id` | 0..255. The deck shows surfaces in ascending id order |
| 3 | `flags` | 0 |
| 4-5 | `revision` | 1..65535. 0 is rejected **[proposal]** |
| 6-7 | `base_revision` | delta: non-zero. Otherwise 0 |
| 8-9 | `ttl_secs` | full and delta: 1..3600. clear and expire: 0 **[proposal]** |
| 10-11 | `body_len` | exactly the bytes that follow, at most 228. 0 for clear and expire |
| 12.. | body | ops: `opcode u8, length u8, payload` |

**`length` is one byte [proposal].** No payload that fits 228 bytes needs two, and it saves a byte per op.

A packet is taken whole or not at all. A rejected packet leaves the deck exactly as it was.

## Ops

`box` is `x u16, y u16, w u16, h u16` in pixels, `w` and `h` non-zero, inside the viewport. `color` is RGB565 u16.
Payload layouts are **[proposal]**: fixed fields first, resolved values only, no padding.

| Op | Name | Payload | Bytes |
|---|---|---|---|
| `0x01` | Text | box, color, `style u8`, UTF-8 (may be empty) | 11 + n |
| `0x02` | Rect | box, color, `radius u8` | 11 |
| `0x03` | Line | `x0, y0, x1, y1 u16`, color, `width u8` 2..64 | 11 |
| `0x04` | Arc | `cx, cy, r, start, sweep u16`, color, `width u8` 2..64 | 13 |
| `0x05` | TouchZone | box, `action_id u8`, `gestures u8` (1 tap, 2 drag, 3 both) | 10 |
| `0x06` | Haptic | `action_id u8`, `strength u8` 1..255 | 2 |

- **Text.** `style` low nibble: face 0..3, high nibble: align 0 left, 1 centre, 2 right. The client has one baked
  font, so a face stands for a type size: 0 = 32 px (line 38), 1 = 44 px (line 52), 2 = 64 px (line 76),
  3 = 128 px (line 153), digits and ` :.,+-−°%` only. Faces 1 and 2 also hold the icons `⏵ ⏸ ⏮ ⏭`. `h` must be at
  least one line. The client wraps at spaces (inside a word only if the word is wider than the box), draws as many
  lines as `h` holds, ends the last one with `…` if text is left, and never draws outside the box. Characters:
  ASCII, `ÄÖÜäöüßéèà€°·×–—−…„“”‚‘’`; anything else shows as `?` (face 3 rejects instead). Control characters and
  broken UTF-8 reject the packet. No newline.
- **Arc.** `r` is the outer radius, at least `width`. Degrees clockwise from 12 o'clock, `start` 0..359, `sweep`
  0..360, round ends. `sweep` 0 draws nothing.
- **Line.** Round ends, `width / 2` (rounded down) to each side.
- **TouchZone.** At least 44 x 44. At most 8, `action_id` unique, no overlap.
- **Haptic.** Played when a finger lands on the zone with the same `action_id`. It must name a zone of the surface.

## Where content may be

Inside the display shape inset by 12 px, with the top 56 px and the bottom 30 px kept for the client (offline mark,
page dots): `12 <= x <= 398`, `56 <= y <= 472`, corner radius 88 around centres 100 px from the display edges.

For a box with corner radius `r` (0 for Text and TouchZone; limited to half the shorter side):

```text
dx = max(100 - (x0 + r), (x1 - r) - 310, 0)
dy = max(100 - (y0 + r), (y1 - r) - 402, 0)
inside = r >= 88 or dx == 0 or dy == 0 or dx² + dy² <= (88 - r)²
```

A Line is checked as a box of side `2 * (width / 2)` with that radius around each end; an Arc as a box of side `2r`
with radius `r`. The one exception: a Rect `0, 0, 410, 502` with radius 0 is a background.

## Delta [proposal]

A delta replaces ops of the displayed surface in place. Each op in its body is `opcode, length, index u8, payload`:
`index` counts the ops of the stored surface from 0, the opcode must equal the stored one, indices rise strictly, and
`length` includes the index byte. The result is checked like a full packet and must fit 228 bytes. Adding or removing
ops needs a `full` (an empty Text or a sweep of 0 hides one). An empty delta only renews `ttl_secs`.

Why: no ids in the ops, nothing to merge, a handful of lines on the client, and the common change (a value, a
progress arc) is small.

A delta is dropped with `base-revision` when the surface is unknown or expired or `base_revision` is not its
revision; the bridge then sends a `full`. `revision` must be greater than the stored one. A `full` is accepted with
any revision **[proposal]**, so after 65535 the bridge sends a `full` with revision 1.

## Lifetime

- `ttl_secs` counts down on the watch. At 0, or on `expire`, the content is wiped and the card reads "Expired".
  `clear` removes the card. Both are accepted with any non-zero revision, and for an unknown id they do nothing.
- Eight surfaces. A ninth takes the place of an expired one that is not on screen, else `deck-full`.
- Content is held in RAM only; leaving the app or a reboot clears the deck (ADR 4.7).
- A message still in the mailbox survives on flash. The app throws it away when it opens, so it cannot appear hours
  later with a fresh TTL. The bytes stay on flash until then.
- Link down (a notification could not be sent): the surface stays, dimmed, marked "Offline". Actions are off and
  nothing is queued. The watch sees only the BLE link, so a bridge that died while the link is up goes unnoticed
  until the TTL ends.

## Uplink [proposal]

Notifications on `0x90A5`, `WP1M` + one of these (`Wp1BleClient.events` delivers the part after `WP1M`). `seq` rises
by one per frame and wraps. **Drop a frame whose `seq` equals the previous one**: the host stack can deliver a
notification twice, and a doubled action would toggle a lamp twice.

| Frame | Bytes |
|---|---|
| action | `C1, seq, surface_id, action_id, gesture, value i8, revision u16` |
| ack | `C2, seq, surface_id, revision u16, status u8` |
| alive | `C3, seq, surfaces u8`: on open and every 2 s; surfaces with live content |

The ADR's four event bytes are `surface_id, action_id, gesture, value`; `revision` is the one on screen. `gesture`:
1 tap (`value` 0), 2 drag (`value` = one step per 40 px, up positive, sent once on release).

`status`: 0 ok, 1 short, 2 too-long, 3 version, 4 kind, 5 flags, 6 body-length, 7 ttl, 8 revision, 9 base-revision,
10 opcode, 11 overrun, 12 op-size, 13 bounds, 14 value, 15 text, 16 zone, 17 haptic, 18 index, 19 deck-full.
`surface_id` and `revision` are copied from the packet (0 if shorter than a header).

## Bridge rules

1. Send only after an `alive`: the mailbox is shared, and whichever app is open takes the message.
2. One packet in flight. No ack in time: clear the mailbox (`MSG` subcommand `0x03`) and send a `full`.
3. `alive` with fewer surfaces than the bridge holds, `base-revision`, or a reconnect: send `full`.
4. Refuse an action whose `revision` is not the current one.
5. Send on change only. Every packet programs flash; do not stream progress once a second.
6. Honour lock-screen privacy; the watch has no wear or lock detection.

## Reference card compiler

`src/compose.rs` turns card data into `full` packets using `src/tokens.rs`, with the client's own font metrics. It is
the source of the golden pictures; the watch app does not call it. Its action ids: 1 primary (play, lamp, recipe
timer), 2 previous or less, 3 next or more. Player and timer packets run near 220 of 240 bytes, so a long title can
be cut by the byte limit, and a subtitle left out, while the screen still has room.

## Trying it without a watch

```bash
PYTHONPATH=src python3 -m wp2apps.wp1_cards --simulate scenarios.json --out out/
PYTHONPATH=src python3 -m unittest tests.test_wp1_cards
```

A scenario is `{"name": …, "skin": 0, "steps": [["packet", HEX], ["tick", ms], ["link", false], ["tap", x, y],
["hold", x, y], ["swipe", x0, y0, x1, y1]]}`. `OFC_BLESS=1` rewrites the golden pictures and vectors.
The font is rebuilt with `python3 scripts/bake-card-font.py --icon-font <Material Symbols Rounded TTF>`.

## Vectors

A JSON list. Each entry: put the packets in `before` on an empty watch, then send `packet`. `result` is `ok` or the
rejection name (the `status` list above), `ack` is the watch's answer with `seq` 0, and `decoded` (only for `ok`)
is what the client read from the packet. A rejected packet must leave the picture unchanged.
