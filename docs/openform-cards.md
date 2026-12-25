# OpenForm on the CMF Watch Pro 1 (`D395`, `11.0.0.57`)

The app draws what OpenForm sends and nothing of its own design. This page is what an adapter needs to talk to it.

State: built for the watch and tested on a computer. **This version has never run on the watch or in a firmware
emulator.**

| Part | Where |
|---|---|
| Watch app | `fw/openform-cards` |
| Loader that starts it | `fw/wp1-loader` (ABI 1.5) |
| Host end of the link | `src/wp2apps/wp1_link.py` |
| Pair and unpair | `scripts/openform-pair.py` |
| Simulator | `src/wp2apps/wp1_cards.py` |
| Build both packages | `scripts/build-openform` |

## Packets

The watch reads the platform's `surface-packet-v0.1`: envelope, ops, delta, receiver rules, profile rules and action
event are defined there. A copy of its `vectors.json` runs against the watch code
(`tests/fixtures/cards/surface-packet-v0.1.json`), and a test fails when the copy and the platform differ. What this
client adds:

- Eight surfaces, shown in ascending `surface_id`, changed by a sideways swipe. A ninth replaces an expired one that
  is not on screen, else the status is `deck-full`.
- A tap needs a finger that moves at most 16 px. A drag sends one step per 40 px on release, up positive.
- One font, four steps of 18, 24, 30 and 36 px lines. A character it lacks shows as `?`. It has ASCII, Latin-1 and
  `–—…„“”‚‘’€−`.
- Content lives in RAM only. Leaving the app or restarting the watch clears it.
- Long press and crown are not declared. The watch has no crown.

Status in an acknowledgement: 0 ok, 1 short, 2 too-long, 3 version, 4 kind, 5 flags, 6 body-length, 7 ttl,
8 revision, 9 base-revision, 10 opcode, 11 overrun, 12 op-size, 13 bounds, 14 value, 15 text, 16 zone, 17 haptic,
18 index, 19 deck-full.

## Declaration

The host sends the one byte `E0`; the watch answers with `C4`, and also sends it after pairing and after the first
press of the side button. `wp1_link.declaration` turns it into the SDK's `ClientProfile`. The fixed values are all in
`fw/openform-cards/src/profile.rs`.

| Field | Value |
|---|---|
| `viewport` | 410 x 502, 330 ppi |
| `shape` | `rect`, corner radius 100 (assumed, not measured) |
| `color_depth` | color, 16 bit |
| `refresh` | continuous |
| `input` | `tap`, `drag`, and `key` once the firmware has delivered a press to the app |
| `max_payload_bytes` | 219: a 240 byte message minus 21 bytes of seal |
| `haptics` | yes |
| `sensors` | none |
| `scalable_text` | no |
| safe area | margin 12, top 56, bottom 30 |

It also carries battery percent (255: unknown), charging, app version and firmware version.

## Messages

One message per mailbox write on `0x90A5`; notifications come back on the same command. All integers little-endian.

| Host to watch | Bytes |
|---|---|
| surface packet | as the platform defines it |
| declare | `E0` |
| start pairing | `E1`, salt (16), proof (16) |
| unpair | `E2` |

| Watch to host | Bytes |
|---|---|
| action | `C1, seq, surface_id, action_id, gesture, value i8, revision u16` |
| acknowledgement | `C2, seq, surface_id, revision u16, status` |
| alive | `C3, seq, live surfaces, next expected counter u32`: on opening and every 2 s |
| declaration | `C4, seq, …` (see `wp1_link.declaration`) |
| unpaired | `C5, seq` |

Once paired, every message in both directions is one of these inside the seal.

## Sealed link

`D0`, counter (u32), ciphertext, tag (16). ChaCha20-Poly1305; the first five bytes are the associated data; the nonce
is eight zero bytes and the counter. Each direction has its own key, HKDF-SHA256 of the pairing code (as ASCII) with
the host's salt and the info `openform micro-surface link 1 down` or `… up`. The pairing proof is the tag of an empty
message under the down key with counter 0 and the associated data `openform micro-surface pair 1`.

A receiver takes only a counter above the last one it took. The watch writes a ceiling to flash before it uses
counters (every 256 received, every 4096 sent) and continues at the ceiling after a restart; the host reads the
watch's next expected counter from `alive`. If the flash write fails, nothing is sent or accepted. A damaged key file
means: show nothing, accept nothing but a new pairing.

**Random numbers.** No trustworthy random source is documented for this firmware, so the watch makes none. The host
makes the pairing code (20 symbols of 16, 80 bit) and the salt; the watch only derives keys from what is typed.

### Pairing and unpairing

```bash
uv run --locked python scripts/openform-pair.py pair
uv run --locked python scripts/openform-pair.py unpair
```

`pair` shows a code; type it on the watch. The screen closes after three minutes or five wrong codes. `unpair` erases
the key on both sides. Without the computer: hold a still finger on the watch for five seconds while no card is shown.
If the computer lost its key file, do that and pair again. The keys are in
`~/.config/openform/watch-link.json`, readable by the owner only.

### Threat model

The seal protects content and actions against someone who listens to or writes into the Bluetooth link while the
genuine app runs: they can neither read, forge nor replay a message, and learning the salt and proof leaves 80 bits to
guess. It does not protect against someone nearby who uses the firmware's custom commands, which need no
authentication: they can read battery, motion, heart rate and the list of installed apps (`0x90A0`), install or
replace any app and the loader (`0x90A1`), delete them (`0x90A2`), buzz (`0x90A3`), open the app area (`0x90A4`) and
overwrite or clear the mailbox (`0x90A5`). Whoever installs code can read the key file, decrypt recorded traffic (there
is no forward secrecy), show false content, imitate the pairing screen to learn a new code, or leave a loader that does
not start. While the watch is unpaired or shows a damaged state, anyone can put the code screen up, and while it is
unpaired anyone can show content. Anyone can stop the link. Someone holding the watch can unpair it or read its flash.
After any suspicion: remove the app and the loader, install both again and pair again. Closing this needs
authenticated install commands, which is a firmware change.

## Side button

| Press | What happens |
|---|---|
| Short, while a Bluetooth host is connected | `key` event (value 1) with the revision on screen, sent 450 ms later; `action_id` is the surface's first zone that lists `key`, else 0 |
| Twice within 450 ms | leaves to the list of apps, nothing is sent |
| Short, with no host connected, or on the code screen | leaves |
| Hold | not handled: the documents name no hold code for this firmware. The maker's power-off and reset holds are untouched |

"Connected" means any Bluetooth connection, the maker's phone app included. The double press is the sure way out.

## Opening and leaving

The loader starts the app named `OpenForm` when the app area opens (`wp2apps wp1 open` does that too). The list of
apps is shown instead after leaving, after a crash within ten seconds of the start, after a start that failed, and on
an opening within ten seconds after the firmware closed the running app.

## Own marks

The connection sentence before pairing, the code screen, page dots, `Offline` with dimmed content while the link is
down (nothing is queued) and `Expired`. Colours are Openform Dark neutrals, generated by
`scripts/openform-tokens.py` into `tokens.rs`.

## Trying it without a watch

```bash
uv run --locked python -m unittest tests.test_wp1_port tests.test_wp1_cards
(cd fw && cargo test -p wp1-loader --target x86_64-unknown-linux-gnu)
PYTHONPATH=src python3 -m wp2apps.wp1_cards --simulate scenarios.json --out out/
```

A scenario is `{"name": …, "steps": [["packet", HEX], ["tick", ms], ["link", false], ["tap", x, y], ["hold", x, y],
["swipe", x0, y0, x1, y1]]}`. `OFC_BLESS=1` rewrites the golden pictures. The font is rebuilt with
`python3 scripts/bake-card-font.py`. `wp1_cards.compose` makes example cards for setup and tests; the watch app has no
card layouts.
