"""Headless QEMU E2E tests for Watch Pro 1 (D395 / 11.0.0.57) Stage 4:
multi-app /NOR:/ launcher, standalone zero-firmware-address Rust app, Crash Guard, and BLE channel.

Strictly offline — never touches physical hardware:
  Test 1 (test_applist_launcher_sample_app_motor_and_exit) — ZERO GDB:
    1. Stages /NOR:/WP1LOAD.BIN (ABI 1.1) and /NOR:/WP1A00.BIN (WP1 Hardware Lab standalone Rust app).
    2. Boots patched 11.0.0.57 -> presses side button -> opens applist_view (18) -> taps "WP1 APPS".
    3. Verifies cyan "WP1 LOADER RAM" launcher renders battery % + installed "WP1 Hardware Lab" row.
    4. Taps row 0 -> launcher relocates /NOR:/WP1A00.BIN into RES RAM with app Crash Guard and runs it.
    5. Visually verifies indigo/plum/gold/pink "WP1 APP: LAB" screen + VC9202 HR activation (set hr_flag:1).
    6. Taps pink "APP BUZZ" button -> confirms new non-zero motor PWM pulse in motor.log.
    7. Presses side button -> cleanly exits app back to cyan launcher (set hr_flag:0).
    8. Presses side button again -> cleanly exits launcher back to stock watch face (view 240 deleted).

  Test 2 (test_crash_guard_blocks_ram_loader_and_recovers) — ZERO GDB:
    1. Stages stale /NOR:/WP1BOOT.FLG alongside valid /NOR:/WP1LOAD.BIN.
    2. Side button -> tap "WP1 APPS" -> Crash Guard blocks RAM exec, shows red "CRASH GUARD SAFE",
       clears flag, and exits cleanly on side button.

  Test 3 (test_ble_channel_info_push_motor_and_delete) — Live QEMU + GDB:
    1. Verifies patched bl at 0x1008D268 (WP1_BLE_CALL) and WP1S v3 header in live memory.
    2. Exercises wp1_ble_handle in thread context:
       - CMD_INFO (0x90A0) returns 32-byte "WP1B" telemetry (ABI 1.1, battery %/mV, loader=1, mask=0x0001).
       - CMD_PUSH (0x90A1) writes /NOR:/WP1A01.BIN -> CMD_INFO mask becomes 0x0003.
       - CMD_DELETE (0x90A2) unlinks slot 1 -> CMD_INFO mask returns to 0x0001.
       - CMD_MOTOR (0x90A3) pulses vibration motor in motor.log.
"""

from __future__ import annotations

import os
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import tempfile
import time
import unittest

from PIL import Image

from wp2apps import firmware as fw, link, wp1

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_UTILS = ROOT.parent / "cmf-watch-utils"
DEFAULT_QEMU = ROOT.parent / "emulator-runtime/linux-x64/cmf-emulator-linux-x64/qemu-system-arm"
DEFAULT_ROM = ROOT.parent / "emulator-runtime/wp1-rom/cmf-emulator-wp1-rom/probe-rom.bin"
DEFAULT_FIXTURE = ROOT.parent / "work/wp1-fixture"
DEFAULT_STUB = ROOT / "target/wp1/wp1-stub.bin"
DEFAULT_LOADER_PKG = ROOT / "target/wp1/wp1-loader.wp2app"
DEFAULT_APP_PKG = ROOT / "target/wp1/wp1-sample-app.wp2app"
DEFAULT_FW_OTA = ROOT / "target/wp1/fw-wp1.bin"
ARTIFACT_DIR = ROOT / "runs/wp1-e2e"

WP1_UDISK_OFFSET = 0x01200000
WP1_UDISK_SIZE = 0x00400000
WP1_OS_MUTEX_LOCK = 0x10131514

WP1_PREVIEW_PATCHES = (
    (0x49196, bytes.fromhex("45d1"), bytes.fromhex("45e0")),
    (0x491D0, bytes.fromhex("2dd1"), bytes.fromhex("2de0")),
    (0x4B90A, bytes.fromhex("13b1"), bytes.fromhex("00bf")),
    (0x78002, bytes.fromhex("3fb9"), bytes.fromhex("07e0")),
)


def _free_tcp_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def _gdb_binary() -> str | None:
    return shutil.which("gdb-multiarch") or shutil.which("gdb")


def _apply_preview_bypass(patched_app: bytes) -> bytes:
    buf = bytearray(patched_app)
    for off, expected, replacement in WP1_PREVIEW_PATCHES:
        if buf[off:off + len(expected)] != expected:
            raise ValueError(f"unexpected preview byte at {off:#x}")
        buf[off:off + len(expected)] = replacement
    fw.fix_acth(buf)
    fw.check_acth(buf, max_len=fw.WP1_NOR_APP_SIZE)
    return bytes(buf)


def _stage_wp1_nor(base_nor: bytes, app: bytes, udisk_files: dict[str, bytes] | None = None) -> bytes:
    nor = bytearray(base_nor)
    nor[0x10000:0x10000 + fw.WP1_NOR_APP_SIZE] = app + b"\xff" * (fw.WP1_NOR_APP_SIZE - len(app))
    if udisk_files:
        with tempfile.TemporaryDirectory(prefix="wp1-udisk-") as td:
            tmp = Path(td)
            img = tmp / "udisk.img"
            img.write_bytes(nor[WP1_UDISK_OFFSET:WP1_UDISK_OFFSET + WP1_UDISK_SIZE])
            for fat_name, content in udisk_files.items():
                src = tmp / fat_name
                src.write_bytes(content)
                subprocess.run(
                    ["mcopy", "-o", "-i", str(img), str(src), f"::/{fat_name}"],
                    check=True,
                    capture_output=True,
                )
            updated = img.read_bytes()
            assert len(updated) == WP1_UDISK_SIZE
            nor[WP1_UDISK_OFFSET:WP1_UDISK_OFFSET + WP1_UDISK_SIZE] = updated
    return bytes(nor)


def _read_text(path: Path) -> str:
    return path.read_text(encoding="utf-8", errors="replace") if path.is_file() else ""


def _wait_for(predicate, timeout: float = 20.0, step: float = 0.2) -> bool:
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if predicate():
            return True
        time.sleep(step)
    return False


def _send_button(input_txt: Path, hold: float = 0.25) -> None:
    with input_txt.open("a", encoding="utf-8") as f:
        f.write("button 1\n")
        f.flush()
    time.sleep(hold)
    with input_txt.open("a", encoding="utf-8") as f:
        f.write("button 0\n")
        f.flush()


def _send_tap(input_txt: Path, x: int, y: int, hold: float = 0.2) -> None:
    with input_txt.open("a", encoding="utf-8") as f:
        f.write(f"touch {x} {y} 1\n")
        f.flush()
    time.sleep(hold)
    with input_txt.open("a", encoding="utf-8") as f:
        f.write(f"touch {x} {y} 0\n")
        f.flush()


def _color_close(rgb: tuple[int, int, int], target: tuple[int, int, int], tol: int = 8) -> bool:
    return all(abs(a - b) <= tol for a, b in zip(rgb, target))


def _frame_stats(ppm_path: Path) -> dict[str, int]:
    """Classify pixels on the 410x502 panel accounting for stock brightness scaling (level 2 ≈ 175/255)."""
    with Image.open(ppm_path) as im:
        im = im.convert("RGB")
        w, h = im.size
        colors = im.getcolors(maxcolors=250000) or []
        black = sum(c for c, rgb in colors if rgb[0] <= 8 and rgb[1] <= 8 and rgb[2] <= 8)
        # Neutral dark grey (0x18C3..0x2945 -> ~14..45 at brightness level 2, R≈G≈B)
        dark_grey = sum(
            c for c, rgb in colors
            if 12 <= rgb[0] <= 52 and abs(rgb[0] - rgb[1]) <= 6 and abs(rgb[0] - rgb[2]) <= 6
        )
        # Neutral mid grey (ring/muted text)
        mid_grey = sum(
            c for c, rgb in colors
            if 53 <= rgb[0] <= 134 and abs(rgb[0] - rgb[1]) <= 8 and abs(rgb[0] - rgb[2]) <= 8
        )
        white = sum(
            c for c, rgb in colors
            if rgb[0] >= 135 and rgb[1] >= 135 and rgb[2] >= 135 and abs(rgb[0] - rgb[2]) <= 14
        )
        chromatic = sum(
            c for c, rgb in colors
            if max(rgb) - min(rgb) > 18
        )
    return {
        "w": w,
        "h": h,
        "black": black,
        "dark_grey": dark_grey,
        "mid_grey": mid_grey,
        "white": white,
        "chromatic": chromatic,
    }


def _pixel_diff_count(p1: Path, p2: Path) -> int:
    with Image.open(p1) as a, Image.open(p2) as b:
        ba = a.convert("RGB").tobytes()
        bb = b.convert("RGB").tobytes()
    return sum(1 for i in range(0, min(len(ba), len(bb)), 3) if ba[i:i + 3] != bb[i:i + 3])


class Wp1StubE2eTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.utils_dir = Path(os.environ.get("CMF_WATCH_UTILS", DEFAULT_UTILS))
        cls.qemu = Path(os.environ.get("CMF_WP1_QEMU", DEFAULT_QEMU))
        cls.rom = Path(os.environ.get("CMF_WP1_ROM", DEFAULT_ROM))
        cls.fixture = Path(os.environ.get("CMF_WP1_FIXTURE", DEFAULT_FIXTURE))
        cls.stub_bin = Path(os.environ.get("CMF_WP1_STUB_BIN", DEFAULT_STUB))
        cls.loader_pkg = Path(os.environ.get("CMF_WP1_LOADER_PKG", DEFAULT_LOADER_PKG))
        cls.app_pkg = Path(os.environ.get("CMF_WP1_APP_PKG", DEFAULT_APP_PKG))
        cls.mcopy = shutil.which("mcopy")
        cls.gdb = _gdb_binary()
        missing = [
            name
            for name, p in (
                ("cmf-watch-utils", cls.utils_dir),
                ("wp1 qemu", cls.qemu),
                ("wp1 rom", cls.rom),
                ("wp1 fixture", cls.fixture / "app.bin"),
                ("wp1-stub.bin", cls.stub_bin),
                ("wp1-loader.wp2app", cls.loader_pkg),
                ("wp1-sample-app.wp2app", cls.app_pkg),
            )
            if not p.exists()
        ]
        if not cls.mcopy:
            missing.append("mcopy (mtools)")
        if missing:
            raise unittest.SkipTest(f"WP1 E2E prerequisites missing: {', '.join(missing)}")

    def _start_qemu(
        self,
        tmp: Path,
        udisk_files: dict[str, bytes],
        tag: str,
        *,
        gdb_port: int | None = None,
        patched_app: bytes | None = None,
    ):
        if patched_app is None:
            stock = (self.fixture / "app.bin").read_bytes()
            stub = self.stub_bin.read_bytes()
            patched_app = fw.patch_wp1(stock, stub)
        patched_preview = _apply_preview_bypass(patched_app)
        nor_bytes = _stage_wp1_nor((self.fixture / "nor.bin").read_bytes(), patched_preview, udisk_files)

        nor_path = tmp / "nor.bin"
        nor_path.write_bytes(nor_bytes)
        shutil.copyfile(self.rom, tmp / "probe-rom.bin")
        frame_ppm = tmp / "frame.ppm"
        input_txt = tmp / "input.txt"
        input_txt.touch()
        motor_log = tmp / "motor.log"
        uart_log = tmp / "uart0.log"

        env = os.environ.copy()
        env.update({
            "QEMU_WP1_FRAME": str(frame_ppm),
            "QEMU_WP1_INPUT": str(input_txt),
            "QEMU_WP1_MOTOR_LOG": str(motor_log),
        })
        argv = [
            str(self.qemu),
            "-M", "wp1-startup-probe",
            "-L", str(tmp),
            "-bios", str(nor_path),
            "-display", "none",
            "-monitor", "none",
            "-serial", "none",
            "-chardev", f"file,id=wp1-console,path={uart_log}",
            "-icount", "shift=3,align=off",
        ]
        if gdb_port is not None:
            argv += ["-gdb", f"tcp:127.0.0.1:{gdb_port}"]

        qproc = subprocess.Popen(
            argv,
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
        )

        booted = _wait_for(
            lambda: (
                frame_ppm.is_file()
                and frame_ppm.stat().st_size > 100000
                and "system reboot, type 0x0!" in _read_text(uart_log)
                and "post fps" in _read_text(uart_log).split("system reboot, type 0x0!")[-1]
            ),
            timeout=45.0,
        )
        self.assertTrue(booted, f"[{tag}] WP1 failed to reach watch face:\n{_read_text(uart_log)[-2000:]}")
        time.sleep(0.4)
        return qproc, frame_ppm, input_txt, motor_log, uart_log

    def _open_wp1_via_applist(
        self,
        frame_ppm: Path,
        input_txt: Path,
        uart_log: Path,
        tag: str,
    ) -> None:
        ARTIFACT_DIR.mkdir(parents=True, exist_ok=True)
        with Image.open(frame_ppm) as im:
            im.convert("RGB").save(ARTIFACT_DIR / f"{tag}-01-watchface.png")

        # WP1 stub v4 (zero pill): pressing the physical side button opens applist_view (view 18),
        # which directly mounts /NOR:/WP1LOAD.BIN in RAM (or falls back to stock applist_view on Crash Guard).
        uart_before_app = len(_read_text(uart_log))
        _send_button(input_txt)
        applist_ok = _wait_for(
            lambda: "view 18 layout finished" in _read_text(uart_log)[uart_before_app:],
            timeout=12.0,
        )
        self.assertTrue(applist_ok, f"[{tag}] side button did not open applist_view (view 18):\n{_read_text(uart_log)[-2500:]}")
        time.sleep(0.5)
        with Image.open(frame_ppm) as im:
            im.convert("RGB").save(ARTIFACT_DIR / f"{tag}-02-applist.png")

    def _gdb_run(self, port: int, commands: list[str], timeout: float = 20.0) -> str:
        assert self.gdb is not None
        args = [
            self.gdb,
            "--batch",
            "-ex", "set pagination off",
            "-ex", "set architecture armv7e-m",
            "-ex", f"target remote 127.0.0.1:{port}",
        ]
        for cmd in commands:
            args += ["-ex", cmd]
        args += ["-ex", "detach"]
        res = subprocess.run(args, capture_output=True, text=True, timeout=timeout)
        self.assertEqual(res.returncode, 0, f"gdb failed:\nSTDOUT:\n{res.stdout}\nSTDERR:\n{res.stderr}")
        return res.stdout

    def test_applist_launcher_sample_app_motor_and_exit(self) -> None:
        loader_bytes = self.loader_pkg.read_bytes()
        app_bytes = self.app_pkg.read_bytes()
        with tempfile.TemporaryDirectory(prefix="wp1-stage4-app-") as td:
            tmp = Path(td)
            qproc = None
            uart_log = tmp / "uart0.log"
            try:
                qproc, frame_ppm, input_txt, motor_log, uart_log = self._start_qemu(
                    tmp,
                    {"WP1LOAD.BIN": loader_bytes, "WP1A00.BIN": app_bytes},
                    "app",
                )
                self._open_wp1_via_applist(frame_ppm, input_txt, uart_log, "app")

                launcher_png = ARTIFACT_DIR / "app-03-launcher.png"
                with Image.open(frame_ppm) as im:
                    im.convert("RGB").save(launcher_png)

                lstats = _frame_stats(frame_ppm)
                self.assertEqual((lstats["w"], lstats["h"]), (fw.WP1_SCREEN_W, fw.WP1_SCREEN_H))
                self.assertGreater(lstats["black"], 150000, f"missing OLED black launcher bg: {lstats}")
                self.assertGreater(lstats["dark_grey"], 12000, f"missing 104x104 stock-exact icon circles: {lstats}")
                self.assertGreater(lstats["white"], 1500, f"missing white app pictograms & labels: {lstats}")
                self.assertEqual(lstats["chromatic"], 0, f"monochrome launcher must have zero color: {lstats}")

                # Tap slot 0 ("Hardware Lab") at (205, 120) -> launches standalone app from /NOR:/WP1A00.BIN!
                uart_before_launch = len(_read_text(uart_log))
                _send_tap(input_txt, 205, 120)
                app_started = _wait_for(
                    lambda: "set hr_flag:1" in _read_text(uart_log)[uart_before_launch:],
                    timeout=10.0,
                )
                self.assertTrue(app_started, f"sample app did not activate VC9202 HR:\n{_read_text(uart_log)[-2500:]}")
                time.sleep(0.6)

                app_png = ARTIFACT_DIR / "app-04-sample-app.png"
                with Image.open(frame_ppm) as im:
                    im.convert("RGB").save(app_png)

                astats = _frame_stats(frame_ppm)
                self.assertGreater(astats["black"], 60000, f"missing OLED black app bg: {astats}")
                self.assertGreater(astats["dark_grey"], 60000, f"missing neutral dark cards: {astats}")
                self.assertGreater(astats["white"], 18000, f"missing white header/bar/CTA: {astats}")
                self.assertEqual(astats["chromatic"], 0, f"monochrome Hardware Lab should have zero color: {astats}")

                # Tap white "Test Haptics" button at (205, 429) -> confirms motor PWM pulse!
                motor_before = _read_text(motor_log).splitlines()
                _send_tap(input_txt, 205, 429)
                buzzed = _wait_for(
                    lambda: len(_read_text(motor_log).splitlines()) > len(motor_before),
                    timeout=6.0,
                )
                self.assertTrue(buzzed, f"APP BUZZ did not trigger motor.log:\n{_read_text(motor_log)}")
                new_lines = _read_text(motor_log).splitlines()[len(motor_before):]
                self.assertTrue(
                    any(len(ln.split()) >= 2 and int(ln.split()[1]) > 0 for ln in new_lines),
                    f"no non-zero motor duty in {new_lines}",
                )

                # Side button #1 inside app -> key whitelist delivers MSG_VIEW_KEY -> returns to Apps drawer!
                uart_before_back = len(_read_text(uart_log))
                _send_button(input_txt)
                backed = _wait_for(
                    lambda: "set hr_flag:0" in _read_text(uart_log)[uart_before_back:],
                    timeout=10.0,
                )
                self.assertTrue(backed, f"side button #1 did not stop sample app back to drawer:\n{_read_text(uart_log)[-2000:]}")
                time.sleep(0.5)
                back_png = ARTIFACT_DIR / "app-04b-back-to-drawer.png"
                with Image.open(frame_ppm) as im:
                    im.convert("RGB").save(back_png)
                bstats = _frame_stats(frame_ppm)
                self.assertEqual(bstats["chromatic"], 0, f"expected monochrome Apps drawer after side button #1: {bstats}")
                self.assertGreater(_pixel_diff_count(app_png, back_png), 40000)

                # Side button #2 in Apps drawer -> cleanly deletes view 18 and returns to watch face!
                uart_before_exit = len(_read_text(uart_log))
                _send_button(input_txt)
                exited = _wait_for(
                    lambda: "view 18 deleted" in _read_text(uart_log)[uart_before_exit:],
                    timeout=10.0,
                )
                self.assertTrue(exited, f"side button #2 did not exit Apps drawer (view 18):\n{_read_text(uart_log)[-2000:]}")
                time.sleep(0.5)

                exit_png = ARTIFACT_DIR / "app-05-watchface.png"
                with Image.open(frame_ppm) as im:
                    im.convert("RGB").save(exit_png)
                self.assertGreater(_pixel_diff_count(back_png, exit_png), 50000)

                full_uart = _read_text(uart_log)
                self.assertNotIn("ZEPHYR FATAL", full_uart)
                self.assertNotIn("MllcFailedHook", full_uart)
            finally:
                if uart_log.is_file():
                    ARTIFACT_DIR.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(uart_log, ARTIFACT_DIR / "app-uart0.log")
                if qproc is not None:
                    if qproc.stderr is not None:
                        qproc.stderr.close()
                    qproc.terminate()
                    try:
                        qproc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        qproc.kill()

    def test_crash_guard_blocks_ram_loader_and_recovers(self) -> None:
        """Stages stale WP1BOOT.FLG alongside valid WP1LOAD.BIN. Verifies v4 Crash Guard unlinks the flag,
        enters Safe Mode, and falls cleanly through to 100% unmodified stock applist_view (no brick!)."""
        loader_bytes = self.loader_pkg.read_bytes()
        with tempfile.TemporaryDirectory(prefix="wp1-crash-guard-") as td:
            tmp = Path(td)
            qproc = None
            uart_log = tmp / "uart0.log"
            try:
                qproc, frame_ppm, input_txt, _, uart_log = self._start_qemu(
                    tmp,
                    {"WP1LOAD.BIN": loader_bytes, "WP1BOOT.FLG": b"WP1G"},
                    "guard",
                )
                self._open_wp1_via_applist(frame_ppm, input_txt, uart_log, "guard")
                guard_png = ARTIFACT_DIR / "guard-03-stock-fallback.png"
                with Image.open(frame_ppm) as im:
                    im.convert("RGB").save(guard_png)

                # Stock applist_view is monochrome with a large bright highlighted row-0 Exercise circle (~12.7k white px)
                # and logs stock "preload view 18, status 1" — proving Crash Guard bypassed our RAM loader cleanly.
                stats = _frame_stats(frame_ppm)
                self.assertGreater(stats["black"], 120000, f"stock fallback applist missing black bg: {stats}")
                self.assertGreater(stats["white"], 9000, f"Crash Guard did not fall back to stock applist_view (missing bright row-0 Exercise circle): {stats}")
                self.assertIn("preload view 18, status 1", _read_text(uart_log), "stock applist_view preload log missing")

                uart_before_exit = len(_read_text(uart_log))
                _send_button(input_txt)
                exited = _wait_for(
                    lambda: "view 18 deleted" in _read_text(uart_log)[uart_before_exit:],
                    timeout=10.0,
                )
                self.assertTrue(exited, f"stock fallback applist did not exit cleanly:\n{_read_text(uart_log)[-2500:]}")
                full_uart = _read_text(uart_log)
                self.assertNotIn("ZEPHYR FATAL", full_uart)
                self.assertNotIn("MllcFailedHook", full_uart)
            finally:
                if uart_log.is_file():
                    ARTIFACT_DIR.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(uart_log, ARTIFACT_DIR / "guard-uart0.log")
                if qproc is not None:
                    if qproc.stderr is not None:
                        qproc.stderr.close()
                    qproc.terminate()
                    try:
                        qproc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        qproc.kill()

    def test_ble_channel_info_push_motor_and_delete(self) -> None:
        if not self.gdb:
            self.skipTest("gdb / gdb-multiarch not available")

        stub = self.stub_bin.read_bytes()
        unpacked = fw.WP1_STUB_HEADER_V4.unpack_from(stub)
        ble_default_va, ble_handle_va = unpacked[11], unpacked[12]
        boot_hook_va, key_hook_va, hooks_addr, msg_hook_va = unpacked[13], unpacked[14], unpacked[15], unpacked[16]
        expected_ble_bl = struct.unpack("<I", fw.thumb_bl(fw.WP1_BLE_CALL, ble_default_va & ~1))[0]
        expected_boot_bl = struct.unpack("<I", fw.thumb_bl(fw.WP1_BOOT_CALL, boot_hook_va & ~1))[0]
        expected_msg_bl = struct.unpack("<I", fw.thumb_bl(fw.WP1_MSG_CALL, msg_hook_va & ~1))[0]
        expected_key_bl = struct.unpack("<I", fw.thumb_bl(fw.WP1_KEY_CALL, key_hook_va & ~1))[0]

        with tempfile.TemporaryDirectory(prefix="wp1-ble-chan-") as td:
            tmp = Path(td)
            port = _free_tcp_port()
            qproc = None
            uart_log = tmp / "uart0.log"
            try:
                qproc, _, _, motor_log, uart_log = self._start_qemu(
                    tmp,
                    {"WP1LOAD.BIN": self.loader_pkg.read_bytes(), "WP1A00.BIN": self.app_pkg.read_bytes()},
                    "ble",
                    gdb_port=port,
                )
                motor_before = _read_text(motor_log).splitlines()
                regs = [f"r{i}" for i in range(13)] + ["sp", "lr", "pc", "xpsr"]

                def call_ble(tag: str, cmd_id: int, payload_bytes: bytes) -> list[str]:
                    cmds = []
                    for idx, b in enumerate(payload_bytes):
                        cmds.append(f"set *(unsigned char *)($inbuf + {idx}) = {b:#x}")
                    cmds += [
                        f"set $r0 = {cmd_id:#x}",
                        "set $r1 = $inbuf",
                        f"set $r2 = {len(payload_bytes)}",
                        "set $r3 = $outbuf",
                        "set *(unsigned int *)$sp = 80",
                        "set $lr = $spin | 1",
                        f"set $pc = {ble_handle_va & ~1:#x}",
                        "set $xpsr = $xpsr | 0x01000000",
                        "tbreak *$spin",
                        "continue",
                        f'printf "{tag}_RC=%d\\n", $r0',
                        f'printf "{tag}_W0=0x%08x W1=0x%08x W2=0x%08x W3=0x%08x\\n", *(unsigned int *)$outbuf, *(unsigned int *)($outbuf+4), *(unsigned int *)($outbuf+8), *(unsigned int *)($outbuf+12)',
                    ]
                    return cmds

                push_payload = bytes([1, 3]) + struct.pack("<I", 0) + b"WP1_BLE_PUSH"
                msg_payload = b"\x01HELLO"
                skey = bytes(range(1, 17))
                aes_msg_ct = link.encrypt(skey, b"\x01SECRET!")
                aes_info_ct = link.encrypt(skey, b"\x01")
                set_skey_cmds = [f"set *(unsigned char *)(0x1800d147 + {i}) = {b:#x}" for i, b in enumerate(skey)]
                zero_skey_cmds = [f"set *(unsigned char *)(0x1800d147 + {i}) = 0" for i in range(16)]
                gdb_cmds = [
                    f"x/1wx {fw.WP1_BLE_CALL:#x}",
                    f"x/1wx {fw.WP1_BOOT_CALL:#x}",
                    f"x/1wx {fw.WP1_MSG_CALL:#x}",
                    f"x/1wx {fw.WP1_KEY_CALL:#x}",
                    f"x/1hx {fw.WP1_AT_GETSECRET_BR:#x}",
                    f"x/1hx {fw.WP1_AT_SETSECRET_BR:#x}",
                    f"tbreak *{WP1_OS_MUTEX_LOCK:#x}",
                    "continue",
                    f'printf "W1HK_MAGIC=0x%08x\\n", *(unsigned int *){hooks_addr:#x}',
                    *(f"set $saved_{r} = ${r}" for r in regs),
                    "set $spin = ((unsigned)$sp - 32) & ~3",
                    "set *(unsigned short *)$spin = 0xe7fe",
                    "set $inbuf = ((unsigned)$sp - 160) & ~3",
                    "set $outbuf = ((unsigned)$sp - 272) & ~3",
                    "set $sp = ((unsigned)$sp - 304) & ~7",
                    *call_ble("INFO1", 0x90A0, b""),
                    *call_ble("PUSH1", 0x90A1, push_payload),
                    *call_ble("INFO2", 0x90A0, b""),
                    *call_ble("DEL1", 0x90A2, bytes([1])),
                    *call_ble("INFO3", 0x90A0, b""),
                    *call_ble("MSG1", 0x90A5, msg_payload),
                    f'printf "SRAM_INBOX_LEN=%u\\n", *(unsigned short *)({hooks_addr:#x} + 30)',
                    *call_ble("MOT1", 0x90A3, bytes([200, 0])),
                    # Live K1-AES + privacy scrub verification on Cortex-M4:
                    # 1) Pair K1 with zero session key -> plaintext CMD_INFO is scrubbed (slots/battery=0, auth_required=1)
                    #    and encrypted CMD_MSG is rejected with -13 when session key is zero!
                    "set *(unsigned int *)0x180d84bc = 0x11223344",
                    *zero_skey_cmds,
                    *call_ble("INFO_PAIRED_SCRUB", 0x90A0, b""),
                    *call_ble("ZEROSKEY_REJECT", 0x90A5, aes_msg_ct),
                    # 2) Install live session key -> plaintext still rejected (-13), encrypted CMD_INFO returns full
                    #    telemetry (slots=0x0001, battery>0), and encrypted CMD_MSG writes 7 bytes to SRAM inbox!
                    *set_skey_cmds,
                    *call_ble("PLAIN_REJECT", 0x90A5, b"\x01BAD"),
                    *call_ble("AES_INFO", 0x90A0, aes_info_ct),
                    *call_ble("AES_MSG", 0x90A5, aes_msg_ct),
                    f'printf "SRAM_INBOX_LEN_AES=%u\\n", *(unsigned short *)({hooks_addr:#x} + 30)',
                    "set *(unsigned int *)0x180d84bc = 0",
                    *(f"set ${r} = $saved_{r}" for r in regs),
                ]
                gdb_out = self._gdb_run(port, gdb_cmds, timeout=25.0)
                ARTIFACT_DIR.mkdir(parents=True, exist_ok=True)
                (ARTIFACT_DIR / "ble-gdb.log").write_text(gdb_out, encoding="utf-8")

                # Verify patched bl instructions + disabled AT GETSECRET/SETSECRET + live W1HK SRAM table!
                self.assertIn(f"0x{expected_ble_bl:08x}", gdb_out.lower(), f"BLE_CALL bl mismatch:\n{gdb_out}")
                self.assertIn(f"0x{expected_boot_bl:08x}", gdb_out.lower(), f"BOOT_CALL bl mismatch:\n{gdb_out}")
                self.assertIn(f"0x{expected_msg_bl:08x}", gdb_out.lower(), f"MSG_CALL bl mismatch:\n{gdb_out}")
                self.assertIn(f"0x{expected_key_bl:08x}", gdb_out.lower(), f"KEY_CALL bl mismatch:\n{gdb_out}")
                self.assertGreaterEqual(gdb_out.lower().count("0xbf00"), 2, f"AT GETSECRET/SETSECRET not NOP'd:\n{gdb_out}")
                self.assertIn("W1HK_MAGIC=0x4b483157", gdb_out, f"W1HK SRAM table not initialized at boot:\n{gdb_out}")

                # Verify INFO1: ABI 1.2 (W1 byte 1 = 0x02), "WP1B", mask=0x0001, auth_required=0
                self.assertIn("INFO1_RC=32", gdb_out)
                self.assertIn("INFO1_W0=0x42315057", gdb_out)
                info1_line = gdb_out.split("INFO1_W0=")[1].splitlines()[0]
                self.assertIn("W3=0x00000001", info1_line)
                w1_val = int(info1_line.split("W1=")[1].split()[0], 16)
                self.assertEqual((w1_val & 0xFF, (w1_val >> 8) & 0xFF), (1, 2))

                # Verify PUSH1 -> INFO2 mask=0x0003 -> DEL1 -> INFO3 mask=0x0001
                self.assertIn("PUSH1_RC=4", gdb_out)
                self.assertIn("PUSH1_W0=0x00315057", gdb_out)
                self.assertIn("W3=0x00000003", gdb_out.split("INFO2_W0=")[1].splitlines()[0])
                self.assertIn("DEL1_RC=4", gdb_out)
                self.assertIn("W3=0x00000001", gdb_out.split("INFO3_W0=")[1].splitlines()[0])

                # Verify zero-flash-wear SRAM mailbox (CMD_MSG 0x90A5 wrote 5 bytes directly to W1HK.inbox)
                self.assertIn("MSG1_RC=4", gdb_out)
                self.assertIn("MSG1_W0=0x00315057", gdb_out)
                self.assertIn("SRAM_INBOX_LEN=5", gdb_out)

                # Verify paired K1 scrubs plaintext CMD_INFO (battery=0, slots=0, only auth_required=1 in W3)
                scrub_line = gdb_out.split("INFO_PAIRED_SCRUB_W0=")[1].splitlines()[0]
                self.assertIn("W1=0x00000201", scrub_line)
                self.assertIn("W2=0x00000000", scrub_line)
                self.assertIn("W3=0x00010000", scrub_line)

                # Verify zero session key rejects even valid ciphertext (-13 = 0xF3)
                self.assertIn("ZEROSKEY_REJECT_RC=4", gdb_out)
                self.assertIn("ZEROSKEY_REJECT_W0=0xf3315057", gdb_out)

                # Verify plaintext rejected (-13), encrypted CMD_INFO returns 48B AES ciphertext, encrypted CMD_MSG round-trips!
                self.assertIn("PLAIN_REJECT_RC=4", gdb_out)
                self.assertIn("PLAIN_REJECT_W0=0xf3315057", gdb_out)
                self.assertIn("AES_INFO_RC=48", gdb_out)
                self.assertIn("AES_MSG_RC=16", gdb_out)
                self.assertIn("SRAM_INBOX_LEN_AES=7", gdb_out)
                aes_line = gdb_out.split("AES_MSG_W0=")[1].splitlines()[0]
                aes_words = [int(tok.split("=")[-1], 16) for tok in aes_line.split()]
                aes_reply_ct = struct.pack("<4I", *aes_words)
                self.assertEqual(link.decrypt(skey, aes_reply_ct), b"WP1\x00")

                # Verify MOT1 succeeded and triggered motor.log!
                self.assertIn("MOT1_RC=4", gdb_out)
                self.assertIn("MOT1_W0=0x00315057", gdb_out)
                buzzed = _wait_for(
                    lambda: len(_read_text(motor_log).splitlines()) > len(motor_before),
                    timeout=5.0,
                )
                self.assertTrue(buzzed, f"BLE CMD_MOTOR did not trigger motor.log:\n{_read_text(motor_log)}")
            finally:
                if uart_log.is_file():
                    ARTIFACT_DIR.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(uart_log, ARTIFACT_DIR / "ble-uart0.log")
                if qproc is not None:
                    if qproc.stderr is not None:
                        qproc.stderr.close()
                    qproc.terminate()
                    try:
                        qproc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        qproc.kill()


    def test_virtual_aota_extract_and_boot(self) -> None:
        """Stage 5 virtual-AOTA proof: verifies target/wp1/fw-wp1.bin, extracts its nested app.bin,
        boots headless in WP1 QEMU, and opens the RAM launcher via native applist tap."""
        fw_ota_path = Path(os.environ.get("CMF_WP1_FW_OTA", DEFAULT_FW_OTA))
        if not fw_ota_path.is_file():
            self.skipTest("target/wp1/fw-wp1.bin not present; run scripts/build-wp1")
        ota_bytes = fw_ota_path.read_bytes()
        info = wp1.verify_aota_wp1(ota_bytes)
        self.assertEqual(info["agps_bytes"], 1242696)
        extracted_app = wp1.extract_app_wp1(ota_bytes)

        with tempfile.TemporaryDirectory(prefix="wp1-aota-boot-") as td:
            tmp = Path(td)
            qproc = None
            uart_log = tmp / "uart0.log"
            try:
                qproc, frame_ppm, input_txt, _, uart_log = self._start_qemu(
                    tmp,
                    {"WP1LOAD.BIN": self.loader_pkg.read_bytes(), "WP1A00.BIN": self.app_pkg.read_bytes()},
                    "aota",
                    patched_app=extracted_app,
                )
                self._open_wp1_via_applist(frame_ppm, input_txt, uart_log, "aota")
                stats = _frame_stats(frame_ppm)
                self.assertGreater(stats["black"], 150000, f"AOTA-extracted app did not open OLED black launcher: {stats}")
                self.assertGreater(stats["white"], 1500, f"AOTA-extracted app missing white icons/labels: {stats}")
                self.assertGreater(stats["dark_grey"], 12000, f"AOTA-extracted app missing 104x104 icon circles: {stats}")
                self.assertEqual(stats["chromatic"], 0, f"AOTA launcher should be pure monochrome: {stats}")
                full_uart = _read_text(uart_log)
                self.assertNotIn("ZEPHYR FATAL", full_uart)
                self.assertNotIn("MllcFailedHook", full_uart)
            finally:
                if uart_log.is_file():
                    ARTIFACT_DIR.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(uart_log, ARTIFACT_DIR / "aota-uart0.log")
                if qproc is not None:
                    if qproc.stderr is not None:
                        qproc.stderr.close()
                    qproc.terminate()
                    try:
                        qproc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        qproc.kill()


    def test_openform_arcade_launcher_and_games(self) -> None:
        """Stages monochrome loader + Circle Pong + OpenForm Canvas + Hardware Lab, verifies the
        zero-pill 104x104 Apps drawer, launches Circle Pong, drags the paddle, returns to drawer on
        side button #1, and exits to watchface on side button #2."""
        arcade_pkg = ROOT / "target/wp1/openform-arcade.wp2app"
        canvas_pkg = ROOT / "target/wp1/openform-canvas.wp2app"
        if not arcade_pkg.is_file() or not canvas_pkg.is_file():
            self.skipTest("openform-arcade.wp2app or openform-canvas.wp2app missing")
        with tempfile.TemporaryDirectory(prefix="wp1-arcade-") as td:
            tmp = Path(td)
            qproc = None
            uart_log = tmp / "uart0.log"
            try:
                qproc, frame_ppm, input_txt, _, uart_log = self._start_qemu(
                    tmp,
                    {
                        "WP1LOAD.BIN": self.loader_pkg.read_bytes(),
                        "WP1A00.BIN": arcade_pkg.read_bytes(),
                        "WP1A01.BIN": canvas_pkg.read_bytes(),
                        "WP1A02.BIN": self.app_pkg.read_bytes(),
                    },
                    "arcade",
                )
                self._open_wp1_via_applist(frame_ppm, input_txt, uart_log, "arcade")
                menu_png = ARTIFACT_DIR / "arcade-03-apps-menu.png"
                with Image.open(frame_ppm) as im:
                    im.convert("RGB").save(menu_png)
                mstats = _frame_stats(frame_ppm)
                self.assertGreater(mstats["black"], 150000, f"expected OLED black menu: {mstats}")
                self.assertGreater(mstats["dark_grey"], 12000, f"expected 104x104 icon circles: {mstats}")
                self.assertEqual(mstats["chromatic"], 0, f"menu must be strictly monochrome: {mstats}")

                # Tap slot 0 ("Circle Pong") at (205, 120)
                _send_tap(input_txt, 205, 120)
                time.sleep(0.8)
                circle_png = ARTIFACT_DIR / "arcade-04-circle-pong.png"
                with Image.open(frame_ppm) as im:
                    im.convert("RGB").save(circle_png)
                cstats = _frame_stats(frame_ppm)
                self.assertGreater(cstats["black"], 160000, f"Circle Pong bg not OLED black: {cstats}")
                self.assertGreater(cstats["dark_grey"] + cstats["mid_grey"], 12000, f"Circle Pong ring missing: {cstats}")
                self.assertGreater(cstats["white"], 1800, f"Circle Pong paddle/ball missing: {cstats}")
                self.assertEqual(cstats["chromatic"], 0, f"Circle Pong must be strictly monochrome: {cstats}")
                self.assertGreater(_pixel_diff_count(menu_png, circle_png), 15000)

                # Hold right half of screen (360, 251) to rotate smoothly
                with input_txt.open("a", encoding="utf-8") as f:
                    f.write("touch 360 251 1\n")
                time.sleep(0.35)
                with input_txt.open("a", encoding="utf-8") as f:
                    f.write("touch 360 251 0\n")
                time.sleep(0.35)
                moved_png = ARTIFACT_DIR / "arcade-05-circle-moved.png"
                with Image.open(frame_ppm) as im:
                    im.convert("RGB").save(moved_png)
                self.assertGreater(_pixel_diff_count(circle_png, moved_png), 1500)

                # Side button #1 returns to Apps drawer; side button #2 exits view 18 to watch face
                _send_button(input_txt)
                time.sleep(0.5)
                uart_before_exit = len(_read_text(uart_log))
                _send_button(input_txt)
                exited = _wait_for(
                    lambda: "view 18 deleted" in _read_text(uart_log)[uart_before_exit:],
                    timeout=10.0,
                )
                self.assertTrue(exited, f"side button did not exit Circle Pong & drawer:\n{_read_text(uart_log)[-2000:]}")
                full_uart = _read_text(uart_log)
                self.assertNotIn("ZEPHYR FATAL", full_uart)
                self.assertNotIn("MllcFailedHook", full_uart)
            finally:
                if uart_log.is_file():
                    ARTIFACT_DIR.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(uart_log, ARTIFACT_DIR / "arcade-uart0.log")
                if qproc is not None:
                    if qproc.stderr is not None:
                        qproc.stderr.close()
                    qproc.terminate()
                    try:
                        qproc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        qproc.kill()

    def test_docklys_games_suite_qemu(self) -> None:
        """Boots Docklys Games (10 skinnable monochrome modules) in QEMU, verifies monochrome menu,
        launches 2048, opens Chess and Pet, and exits cleanly via side button with zero heap faults."""
        games_pkg = ROOT / "target/wp1/openform-games.wp2app"
        if not games_pkg.is_file():
            self.skipTest("openform-games.wp2app missing")
        with tempfile.TemporaryDirectory(prefix="wp1-games-") as td:
            tmp = Path(td)
            qproc = None
            uart_log = tmp / "uart0.log"
            try:
                qproc, frame_ppm, input_txt, _, uart_log = self._start_qemu(
                    tmp,
                    {
                        "WP1LOAD.BIN": self.loader_pkg.read_bytes(),
                        "WP1A00.BIN": games_pkg.read_bytes(),
                    },
                    "games",
                )
                self._open_wp1_via_applist(frame_ppm, input_txt, uart_log, "games")
                # Tap slot 0 ("Docklys Games") at (205, 120)
                _send_tap(input_txt, 205, 120)
                time.sleep(0.8)
                menu_png = ARTIFACT_DIR / "games-03-menu.png"
                with Image.open(frame_ppm) as im:
                    im.convert("RGB").save(menu_png)
                mstats = _frame_stats(frame_ppm)
                self.assertGreater(mstats["black"], 150000, f"Games menu bg not OLED black: {mstats}")
                self.assertEqual(mstats["chromatic"], 0, f"Games menu default MONO must have zero color: {mstats}")

                # Tap row 0 (2048) at (205, 110)
                _send_tap(input_txt, 205, 110)
                time.sleep(0.7)
                g2048_png = ARTIFACT_DIR / "games-04-2048.png"
                with Image.open(frame_ppm) as im:
                    im.convert("RGB").save(g2048_png)
                gstats = _frame_stats(frame_ppm)
                self.assertEqual(gstats["chromatic"], 0, f"2048 MONO must have zero color: {gstats}")
                self.assertGreater(_pixel_diff_count(menu_png, g2048_png), 30000)

                # Side button #1 inside 2048 -> Docklys Games consumes MSG_VIEW_KEY -> back to Games menu!
                _send_button(input_txt)
                time.sleep(0.6)
                # Tap row 3 (CHESS) on page 1 at (205, 316)
                _send_tap(input_txt, 205, 316)
                time.sleep(0.7)
                chess_png = ARTIFACT_DIR / "games-05-chess.png"
                with Image.open(frame_ppm) as im:
                    im.convert("RGB").save(chess_png)
                self.assertGreater(_pixel_diff_count(g2048_png, chess_png), 20000)

                # Back via side button -> page 2 -> PET
                _send_button(input_txt)
                time.sleep(0.6)
                _send_tap(input_txt, 205, 464)
                time.sleep(0.6)
                _send_tap(input_txt, 205, 316)
                time.sleep(0.7)
                pet_png = ARTIFACT_DIR / "games-06-pet.png"
                with Image.open(frame_ppm) as im:
                    im.convert("RGB").save(pet_png)
                self.assertGreater(_pixel_diff_count(chess_png, pet_png), 20000)

                # Side button #1 -> Games menu; #2 -> Apps drawer; #3 -> watch face (view 18 deleted)
                _send_button(input_txt)
                time.sleep(0.5)
                _send_button(input_txt)
                time.sleep(0.5)
                uart_before_exit = len(_read_text(uart_log))
                _send_button(input_txt)
                exited = _wait_for(
                    lambda: "view 18 deleted" in _read_text(uart_log)[uart_before_exit:],
                    timeout=10.0,
                )
                self.assertTrue(exited, f"side button did not exit Docklys Games:\n{_read_text(uart_log)[-2000:]}")
                full_uart = _read_text(uart_log)
                self.assertNotIn("ZEPHYR FATAL", full_uart)
                self.assertNotIn("MllcFailedHook", full_uart)
            finally:
                if uart_log.is_file():
                    ARTIFACT_DIR.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(uart_log, ARTIFACT_DIR / "games-uart0.log")
                if qproc is not None:
                    if qproc.stderr is not None:
                        qproc.stderr.close()
                    qproc.terminate()
                    try:
                        qproc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        qproc.kill()


if __name__ == "__main__":
    unittest.main()
