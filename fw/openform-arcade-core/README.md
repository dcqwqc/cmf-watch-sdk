# `openform-arcade-core`

Hardware-agnostic `no_std` arcade & mini-game engine shared across **CMF Watch Pro 1 (`Wp1Api 1.4/1.5`)** and future **Openform** surfaces (Vello, Wayland, WASM, wearables).

## Design Principles

- **Zero FPU, zero 64-bit division (`__aeabi_uldivmod`):** Pure 32-bit `Q12` trig (`sin_q12`, `cos_q12`, `atan2_u16`) and bit-shift restoring `isqrt`.
- **Zero-`isqrt` AA RGB565 rasterizer (`raster.rs`):** Squared-distance linear edge bands, 2D half-plane arc/paddle composition, compact `.rodata` Bezier stroke table for smooth numerals, and an 8-slot `DirtyList` so `canvas_flush_area` flushes only changed sprites.
- **Strict OLED Monochrome by default (`skin.rs`):** Pure `#000000` black, `#FFFFFF` white, and neutral greys (`R == B, G == 2*R`) with optional user/OS `Skin` tokens (`MONO`, `PAPER`, `PASTEL`, `WARM`).
- **Portable surface contract (`lib.rs`):** Every standalone game implements `SurfaceApp` (`init`, `step(&InputFrame, &mut SaveState) -> HapticCue`, `render(&mut Surface)`).

## Packaged WP1 Apps (`scripts/build-wp1`)

| Package | Name | Contents |
|---|---|---|
| `openform-arcade.wp2app` | `Circle Pong` | 60 Hz monochrome Circle Pong (left/right hold rotation, cap-only incremental redraw) |
| `hex-pulse.wp2app` | `Hex Pulse` | 60 Hz polar hexagon survival |
| `watch-bash.wp2app` | `Watch Bash` | 60 Hz 4-goal arena Pong vs. 3 AIs |
| `openform-games.wp2app` | `Docklys Games` | 10 skinnable games (`2048`, `Snake`, `Slither`, `Chess` + BLE UCI bridge via `scripts/chess_bridge.py`, `Blocks`, `Mines`, `Sudoku`, `Tic-Tac-Toe`, `Pet`, `Maze`) |

## Host Tests

```bash
cargo test -p openform-arcade-core --target x86_64-unknown-linux-gnu
```
