# Stage 6 Blueprint: Source-Built Zephyr OS for CMF Watch Pro 1 (`ATS3085C`)

Target hardware: **CMF Watch Pro 1** (`D395` / `lark`, board `ats3085c_jx_watch_ext_nor_max`, Actions **ATS3085C** Cortex-M4F).
Reference architecture: [`fmctools/firmware-wp2-badapple`](https://github.com/fmctools/firmware-wp2-badapple) + Actions Technology Zephyr SDK (`lvgl/lv_port_actions_technology`), adapted cleanly from `ATS3089C` (WP2/WP3) to **`ATS3085C`** (WP1).

> **Hard Safety Boundary:** Never flash a full source-built Zephyr `SYSTEM` image onto your only sealed daily-driver D395. Stage 6 replaces the entire early-boot and BLE stack; validate in `wp1-startup-probe` QEMU first, then test physically **only on a spare donor D395** after verifying UART HostDL (`0x1009DFCD`) cold-restore on open pads.

---

## 1. Key Differences vs. Watch Pro 2 (`firmware-wp2-badapple`)

| Feature | Watch Pro 2 (`JX402`) | Watch Pro 1 (`D395` / `11.0.0.57`) |
|---|---|---|
| **SoC / Core** | Actions `ATS3089C` (Cortex-M33) | Actions **`ATS3085C`** (Cortex-M4F, `armv7em-none-eabi`) |
| **External RAM** | 8 MiB PSRAM (`0x38000000`) | **No PSRAM** (`--psram=0--` in boot log); on-chip SRAM + `0x180F4800` (`0x2FC290` B RES heap) |
| **Flash Storage** | SPI NOR + 128 MiB SPI NAND (`/NAND:`) | **32 MiB SPI NOR only** (`0x02000000` B, 8,192 × 4 KiB pages, XIP at `0x10000000`, `/NOR:`) |
| **Display** | 466×466 round AMOLED | **410×502 rectangular AMOLED** (`jx06001_icna3310` QSPI `0x40064020`, blanking GPIO35) |
| **Controls** | Capacitive touch + rotary crown | Capacitive touch (`CST820` / `CHSC1716` on `I2C_0`) + **single physical side button** (`onoffkey`) |
| **Sensors** | 6-axis IMU + HR/SpO2 + GPS | **STK8321** 3-axis accel (`I2CMT_0`, `0x1F`, no gyro), **VC9202** optical PPG (`I2CMT_1`, `0x33`, INT GPIO63), **AG3352** GPS (`UART_2` `0x40040000`, IRQ 24) |
| **AOTA Packaging** | XZ-compressed `TEMP.bin` & resources | **Uncompressed** nested `TEMP.bin` + 1,242,696 B AGPS trailer (already implemented in `src/wp2apps/wp1.py`) |

---

## 2. Verified Pinmux Table (Captured Live from `11.0.0.57` `uart0.log`)

These 22 pinmux writes execute during `z_sys_init` (`0x100A5AD9`) before peripheral drivers probe:

| Pin(s) | `ctl_reg` Value | Verified Role |
|---|---|---|
| `28`, `29` | `0x4125` | `UART_0` console TX/RX |
| `53`, `54` | `0x4127` | `UART_2` (`AG3352` GPS TX/RX) |
| `0`, `1`, `2`, `3` | `0x3021` | `SPI_0` 4-line XIP NOR data/clk/cs |
| `6`, `7` | `0x3821` | `SPI_0` NOR quad lines |
| `20` | `0x303C` | Clock / system control pin |
| `49`, `50` | `0x311A` | `I2CMT_0` (`STK8321` accel `0x1F`) |
| `51`, `52` | `0x311B` | `I2CMT_1` (`VC9202` optical `0x33`) |
| `24`, `25` | `0x3808` | `I2C_0` (`CST820` / `CHSC1716` touch) |
| `30` | `0x7813` | `LCDC` QSPI clock/CS |
| `14`, `15`, `16`, `17`, `34` | `0x7013` | `LCDC` QSPI 4-lane AMOLED data + TE/reset (`icna3310`) |
| `35` | Input rising-edge IRQ | Panel TE / blanking signal |
| `63` | Input IRQ | `VC9202` optical FIFO interrupt |

---

## 3. Starter Board Scaffold (`fw/wp1-zephyr-board/`)

`fw/wp1-zephyr-board/boards/arm/ats3085c_wp1/` provides the clean-room starter Zephyr board definition:
- `ats3085c_wp1.dts` — 32 MiB SPI NOR flash (`fw0_sys` slot `0x10000..0x1B0000`), `UART_0`, `UART_2` (GPS), `I2C_0` (touch), `I2CMT_0` (STK8321), `I2CMT_1` (VC9202), QSPI `lcdc` (`410×502`), `PWM` ch4 motor, `onoffkey` side button.
- `ats3085c_wp1_defconfig` & `Kconfig.board` — Cortex-M4F, `CONFIG_LVGL=y`, `CONFIG_BT=y`, `CONFIG_OTA_BACKEND_BLUETOOTH=y`, `CONFIG_FILE_SYSTEM_FAT=y` (`/NOR:`).

### Bring-Up Sequence (When Donor D395 + Actions SDK Are Ready)
1. Drop `fw/wp1-zephyr-board/boards/arm/ats3085c_wp1` into `action_technology_sdk/zephyr/boards/arm/`.
2. Build a minimal hello-world + BLE OTA (`02f00000-...`) Zephyr image producing a valid `ACTH` binary (`img_size <= 0x1A0000`, `SP` in `0x01000000+`, `VTOR = 0x10000200`).
3. Package via **`wp2apps ota-image --model wp1 --app build/app.bin --output fw-wp1-zephyr.bin --version-code 0x10002`**.
4. Boot and verify display (`icna3310`), touch (`CST820`), side button (`onoffkey`), sensors (`STK8321`/`VC9202`), and BLE OTA recovery in **`wp1-startup-probe` QEMU** before touching donor hardware.
