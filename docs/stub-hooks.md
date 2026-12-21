# Adding a stub hook (WP2)

A stub hook makes the stock `app.bin` call our code: `wp2apps firmware` rewrites a `bl`, a literal or a table entry
to point into the stub. Each hook is one new field in the stub header. Every feature so far followed these steps.
Watch 3 Pro has its own header (`firmwares/fmc/wp3-stub`, `WP3_*` in `firmware.py`).

## 1. Find the patch site

- Look in `docs/recon.md` first. Most stock handlers are already named there (launcher key handler, view stack push,
  gestures, AOD, wake, the Settings list, …). To add a row to a stock list, follow "Settings: Double press".
- Disassemble: `uv run python scripts/recon/thumb_dis.py 0x1005DB08 40`. The first run extracts the stock app.bin
  into `runs/recon/app.bin`. For C pseudocode: `scripts/recon/decomp` (Ghidra).
- Pick the narrowest site:
  - a `bl` (patch with `thumb_bl`, the hook usually tail-calls the stock target);
  - a function-pointer literal (patch the word): first check that the image holds the value only once;
  - a table entry.
- Before patching, check the bytes at the site against the stock: `put()` refuses bytes it does not expect.

## 2. Stub (`fw/wp2-stub`)

- Put the hook in a module, e.g. `src/key.rs`, as an `extern "C" fn` with the stock signature. Call stock code
  through `transmute` of its address | 1.
- `src/lib.rs`: add a field at the end of `StubHeader` (`Option<…>` when a firmware may go without the hook) and
  raise `HEADER.version`. Set the field in `HEADER`. Firmwares that use `..wp2_stub::HEADER` pick it up.
- Stub budget: `STUB_MAX` in `firmware.py` covers the stub plus its view table. Keep hooks small. Leave file I/O and
  UI to the loader where you can, and hand them over through `StubRam`.

## 3. Core (`fw/wp2-core/src/layout.rs`)

- Raise `STUB_VERSION` and add a line to the changelog above it. The loader gates features on
  `stub_ram().version() >= N`, so a new loader still runs on an older stub.
- Add new `StubRam` fields at the end only (e2e tests read fields by offset). `stub_ram_offsets` checks the old
  offsets.

## 4. Patcher (`src/wp2apps/firmware.py`)

- Add `STUB_HEADER_Vn`: the previous header format plus one `I`.
- Add the site's constants with their stock value (`KEY_LITERAL, STOCK_KEY = …`), plus a comment pointing to recon.
- In `add_stub`, register the version in `header = {…}`, extend the unpacked tuple (`(*rest[5:], *(0,) * N)[:N]`)
  and `hooks`, raise `range(1, n + 1)`, then add the `put(...)`.
- Add a unit test in `tests/test_firmware.py` (copy `test_v12_key_and_settings_hooks`): stock bytes at the site, our pointer
  after `patch`.

## 5. Build and prove it in the emulator

```bash
nix-shell -p llvm --run "scripts/build-fw fmc"   # loader + target/app-wp2.bin
scripts/build-app hello 1                        # apps the test installs, if missing
scripts/e2e tests.test_<feature>_e2e             # emulator, netsim, gdb with their env
```

e2e input: `c 1`/`c 0` presses the crown, `r 80` turns it, `t 1 x y`/`t 0 x y` touches. Use `emu.send(...)`
(125 ms between lines). For state, read `emu.peek(harness.STUB_RAM + off, n)`, `harness.focused(emu)` (the view)
and `harness.read_file`. Look at the screenshots (`save_png`) before you call a UI done.
