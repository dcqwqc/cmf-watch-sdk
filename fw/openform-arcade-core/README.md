# `openform-arcade-core`

Hardware-agnostic `no_std` arcade & mini-game engine shared across **CMF Watch Pro 1 (`Wp1Api 1.4/1.5`)** and **Openform** surfaces (Vello, Wayland, WASM, wearables).

## Openform Alignment (P01–P12)

- **Reusable primitives (`P02`):** Shared integer math (`math.rs`), zero-`isqrt` AA RGB565 rasterizer + 8-slot `DirtyList` (`raster.rs`), chained low-latency `SwipeTracker` (`input.rs`), and capability-derived rounded-bezel safe geometry (`safe.rs`: `DisplayCaps` + `SafeArea`).
- **Function separated from look (`P03`):** Every game consumes `&Skin` tokens (`skin.rs`: `MONO`, `PAPER`, `PASTEL`, `WARM`) through `SurfaceApp::render_skinned`, defaulting to strict OLED monochrome (`R == B, G == 2*R`).
- **Capability-adaptive (`P05`, `P10`):** `DisplayCaps::safe_area()` derives top/bottom/side clearance mathematically from `(width, height, corner_radius)` rather than hardcoding device classes.
- **Offline, local-first, zero-FPU (`P04`, `P06`, `P08`):** Pure 32-bit `Q12` trig + bit-shift restoring `isqrt` (zero `__aeabi_uldivmod`), compact `.rodata` `FONT_5X7` + vector-digit tables, incremental dirty-rect rendering, and close-only `store_save` (writes flash only when state changed).

## Packaged Standalone WP1 Apps (`scripts/build-wp1`)

| Package | Name | Highlights |
|---|---|---|
| `openform-arcade.wp2app` | `Circle Pong` | 60 Hz, smooth L/R rotation, cap-only redraws, asymptotic fair speed + `L1..L9` |
| `tetris.wp2app` | `Tetris` | Big `200x400` Guideline `10x20` board, 7-bag, SRS kicks, Hold, Next, Ghost, Soft/Hard Drop, `L1+..L15+` |
| `snake.wp2app` | `Snake` | Big `352x396` board, incremental tail/head flush, 2-deep turn queue, chained swipes + tap fallback, `L1+..L9+` |
| `game-2048.wp2app` | `2048` | Incremental per-tile diffing, `SwipeTracker`, 1-step Undo |
| `chess.wp2app` | `Chess` | Local AI + BLE `0x90A5` UCI bridge (`scripts/chess_bridge.py`) |
| `minesweeper.wp2app` | `Minesweeper` | `44 px` cells, long-press flag, chord reveal, `EZ / MD / HD` |
| `sudoku.wp2app` | `Sudoku` | Valid randomized 9x9 puzzles, corner-safe keypad, `EZ / MD / HD` |
| `tic-tac-toe.wp2app` | `Tic Tac Toe` | Unbeatable minimax AI + 2P pass-and-play |
| `hex-pulse.wp2app` | `Hex Pulse` | 60 Hz polar hexagon survival, `>= 72 px` guaranteed wave gap, `L1+..L9+` |
| `watch-bash.wp2app` | `Watch Bash` | 60 Hz 4-goal arena Pong vs. 3 AIs, `L1+..L9+` |
| `maze.wp2app` | `Maze` | Live `STK8321` tilt + touch fallback, incremental marble redraw, `SKIP` |
| `pet.wp2app` | `Pet` | Persistent companion with corner-safe stat bars & actions |

## Verification

```bash
cargo test -p openform-arcade-core --target x86_64-unknown-linux-gnu
./scripts/build-wp1
```
