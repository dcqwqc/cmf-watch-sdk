# OpenForm on the CMF Watch Pro 1 (`D395`, `11.0.0.57`)

The app draws what OpenForm sends and nothing of its own design. This page is what an adapter needs to talk to it.

State: `wp1-stub` v4 (`ABI 1.2`, K1-AES authenticated `0x90A1..=0x90FF`, `AT GETSECRET`/`SETSECRET` disabled),
`wp1-core` (`slot C`, `0x187FF000`), `wp1-loader` (`slot L`, ABI 1.5 + `W1HK` SRAM mailbox), and `openform-cards`
(`slot 0`, `DEMCR`/`DWT_CYCCNT` enabled) are deployed on physical `D395` (`11.0.0.57`) with live `C3 ALIVE` verified.
Speed, crash guards and memory of the drawer are in [wp1-drawer.md](wp1-drawer.md).
`openform-pair.py measure` and `OFW1:` QR pairing still require an awake-screen physical run.

| Part | Where |
|---|---|
| Boot core (`slot C`, `0x187FF000`) | `fw/wp1-core` |
| Watch app (`slot 0`) | `fw/openform-cards` |
| Loader (`slot L`, ABI 1.5 + `W1HK`) | `fw/wp1-loader` |
| Host end of the link | `src/wp2apps/wp1_link.py` |
| Pair and unpair | `scripts/openform-pair.py` |
| Simulator | `src/wp2apps/wp1_cards.py` |
| Build all 3 packages | `scripts/build-openform` |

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
| start pairing | `E1` |
| unpair | `E2` |
| confirm pairing | `E3`, salt (16), proof (16) |
| measure the finger movement | `E4` |

| Watch to host | Bytes |
|---|---|
| action | `C1, seq, surface_id, action_id, gesture, value i8, revision u16` |
| acknowledgement | `C2, seq, surface_id, revision u16, status` |
| alive | `C3, seq, live surfaces, next expected counter u32`: on opening and every 2 s |
| declaration | `C4, seq, …` (see `wp1_link.declaration`) |
| unpaired | `C5, seq` |
| measurement | `C6, seq, samples u16, moves u16, counted bits u16, ms touching u32, commonest movement change u16, different changes u8, commonest clock step u16, different steps u8` |

Once paired, every message in both directions is one of these inside the seal.

## Sealed link

`D0`, counter (u32), ciphertext, tag (16). ChaCha20-Poly1305; the first five bytes are the associated data; the nonce
is eight zero bytes and the counter. Each direction has its own key, HKDF-SHA256 of the 16 byte pairing secret with
the host's salt and the info `openform micro-surface link 1 down` or `… up`. The pairing proof is the tag of an empty
message under the down key with counter 0 and the associated data `openform micro-surface pair 1`.

A receiver takes only a counter above the last one it took. The watch writes a ceiling to flash before it uses
counters (every 256 received, every 4096 sent) and continues at the ceiling after a restart; the host reads the
watch's next expected counter from `alive`. If the flash write fails, nothing is sent or accepted. A damaged key file
means: show nothing, accept nothing but a new pairing.

### Threat model

The seal protects content and actions against someone who listens to or writes into the Bluetooth link while the
genuine app runs: they can neither read, forge nor replay a message. Learning the salt and proof leaves the 128 bit
secret to guess, which is only as strong as the finger movement it came from (see "Random numbers": not yet measured).
The secret never crosses Bluetooth. Whoever sees the code within its two minutes, and can write to the watch before the
computer does, can pair instead of you; your computer is then not accepted, so unpair on the watch and start again. The
bridge signs the computer in but does not encrypt: it listens on the phone itself only, and what forwards that port
(adb or SSH) has to protect it. There is no key exchange, so whoever later learns a secret can read recorded traffic of
that pairing. On **`wp1-stub` v4 (`ABI 1.2`)**, the unauthenticated custom-command gap is closed in flash: `AT GETSECRET` and
`AT SETSECRET` are NOP'd, plaintext `0x90A0` (`CMD_INFO`) scrubs telemetry while paired, and `0x90A1..=0x90FF`
(install, delete, buzz, open, and `0x90A5` SRAM mailbox) require the live K1-derived AES-128-CBC session key (`-13 EACCES`
otherwise). On older v3 stubs without authentication, anyone nearby could replace apps or read keys; upgrading to v4
eliminates that attack surface. While the watch is unpaired or shows a damaged state, an authenticated host can put the
pairing screen up (it cannot finish without seeing the code on screen). Someone physically holding the watch can still
unpair it or read its flash. After any suspicion: unpair, reinstall `slot C`, `slot L`, and `slot 0` over K1-AES, and
pair again.

## Pairing

The watch shows a one-time code, the phone scans it. Nothing is typed.

```bash
uv run --locked python scripts/openform-pair.py pair --bridge HOST:PORT
uv run --locked python scripts/openform-pair.py unpair
```

1. `pair` sends `E1`. The watch asks for a moving finger until it has collected enough, then shows the code.
2. On the phone, tap `Scan watch` in the Watch Bridge. The button works only while the computer is waiting, and the
   camera runs only while that view is open. Frames are not stored.
3. The phone sends the 16 byte secret to the computer (bridge frame `23`, after the computer asked with `13`).
4. The computer derives the keys and proves it with `E3`. The watch takes the proof only for the code on screen.

The code is a QR code (version 2, 12 px per module, about 0.9 mm) reading `OFW1:` and 32 hexadecimal digits. It works
once and lasts two minutes, then the watch shows a new one; after five the screen closes. Leaving the app discards it.
A wrong proof changes nothing and the fifth closes the screen. A second `E1` does not replace a code on screen. A
paired watch takes no unsealed message.

`unpair` erases the key on both sides. Without the computer: hold a still finger on the watch for five seconds while
no card is shown. If the computer lost its key file, do that and pair again. The keys are in
`~/.config/openform/watch-link.json`, readable by the owner only.

## Random numbers

No trustworthy random source is documented for this firmware, so the watch collects its own from the wearer
(`fw/openform-cards/src/random.rs`). Every touch sample (position, time, and the processor's cycle and tick counters)
goes into a SHA-256 pool. Only finger movement is counted: one bit for a sample that moved at least 4 px and changed
its movement by at least 2 px against the one before. A resting finger, taps and an even straight line count nothing,
and the clock is never counted. No code is made before 128 counted bits.

**Not yet trustworthy.** One bit per counted sample is an assumption. Before the pairing may protect real data,
`scripts/openform-pair.py measure --bridge HOST:PORT` has to run on the real watch, several times, with several people
and also with careless movement. It reports statistics only, never positions, clock values or the pool:

| To find out | Field | Needed |
|---|---|---|
| Touch samples arrive often enough | `samples`, `milliseconds_touching` | 128 counted bits in a few seconds |
| Positions really vary | `movement_change.bits_per_move_at_most` | well above 1 |
| Share of samples counted | `counted_bits` against `moves` | not near 0, not explained by one repeated change |
| The counters run and are readable | `clock_step.values` | far above 1; 1 means a stopped counter |

The two `at_most` values treat samples as independent, so they are upper bounds, not entropy estimates. Real finger
movement is correlated; an estimate that allows for that (for example NIST SP 800-90B) needs a recorded trace, which
this mode deliberately does not give. Reading the counters has not been tried on the watch either: if the app is not
allowed to, it crashes at the first touch of a pairing screen.

## Six digits

Comparing six digits (ADR 0059 §4) is **not built**, so pairing currently needs a camera that reads the watch. The
construction with published test vectors that was available is Bluetooth's Numeric Comparison (commitment `f4`, digits
`g2`, P-256). With it the app image is 138,661 bytes (137,565 with the compact AES), while the app package may be at
most 131,072 bytes. The same flow with X25519 in place of P-256 is an image of 122,541 bytes and would fit, but it is
then no longer that construction, and Openform does not invent one.

## Side button

| Press | What happens |
|---|---|
| Short, while a Bluetooth host is connected | `key` event (value 1) with the revision on screen, sent 450 ms later; `action_id` is the surface's first zone that lists `key`, else 0 |
| Twice within 450 ms | leaves to the list of apps, nothing is sent |
| Short, with no host connected, or on a pairing screen | leaves |
| Hold | not handled: the documents name no hold code for this firmware. The maker's power-off and reset holds are untouched |

"Connected" means any Bluetooth connection, the maker's phone app included. The double press is the sure way out.

## Opening and leaving

The loader starts the app named `OpenForm` when the app area opens (`wp2apps wp1 open` does that too). The list of
apps is shown instead after leaving, after a crash within ten seconds of the start, after a start that failed, and on
an opening within ten seconds after the firmware closed the running app.

## Own marks

The connection sentence before pairing, the collecting and code screens, page dots, `Offline` with dimmed content while the link is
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
