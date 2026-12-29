"""Stage 5 & Stage 6 verification tests for Watch Pro 1 (D395 / 11.0.0.57).

Covers:
  1. WP1 BLE host wire protocol (frame_wp1, parse_info vs live QEMU capture, parse_status, push chunks).
  2. Byte-identical round-trip reconstruction of the stock D395 11.0.0.57 AOTA archive.
  3. Full patched WP1 AOTA build (fw-wp1.bin), anti-brick safety audit (audit_aota_wp1),
     stock rollback image (fw-wp1-revert-stock.bin), tamper rejection, and external `fwkit verify`.
  4. Stage 6 standalone zero-OEM ATS3085C bare-metal kernel (`fw/wp1-blank-os`) QEMU boot proof.
"""

from __future__ import annotations

import asyncio
import hashlib
import os
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import time
import unittest

from wp2apps import firmware as fw, link, wp1

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_STOCK_OTA = ROOT.parent / "firmware/D395-11.0.0.57-stock-OTA.bin"
DEFAULT_STUB_BIN = ROOT / "target/wp1/wp1-stub.bin"
DEFAULT_BLANK_OS = ROOT / "target/wp1/app-wp1-blank-os.bin"
DEFAULT_UTILS = ROOT.parent / "cmf-watch-utils"
DEFAULT_QEMU = ROOT.parent / "emulator-runtime/linux-x64/cmf-emulator-linux-x64/qemu-system-arm"
DEFAULT_ROM = ROOT.parent / "emulator-runtime/wp1-rom/cmf-emulator-wp1-rom/probe-rom.bin"
DEFAULT_FIXTURE = ROOT.parent / "work/wp1-fixture"


class Wp1BleProtocolTest(unittest.TestCase):
    def test_frame_wp1_and_parser_roundtrip(self) -> None:
        payload = bytes([0xFF, 3]) + struct.pack("<I", 0) + b"HELLO"
        wire = wp1.frame_wp1(wp1.CMD_PUSH, payload, seq=7)
        parser = link.Parser()
        parsed = parser.feed(wire)
        self.assertEqual(parsed, [(link.SYSTEM, wp1.CMD_PUSH, payload)])

    def test_parse_info_matches_live_qemu_capture(self) -> None:
        raw = struct.pack(
            "<IIIIfffBBH",
            0x42315057,
            0x00570101,
            0x01001003,
            0x00000001,
            0.0,
            0.0,
            1.0,
            72,
            0,
            5,
        )
        info = wp1.parse_info(raw)
        self.assertEqual((info.abi_major, info.abi_minor), (1, 1))
        self.assertEqual(info.battery_percent, 87)
        self.assertFalse(info.charging)
        self.assertEqual(info.battery_mv, 4099)
        self.assertFalse(info.hr_enabled)
        self.assertTrue(info.loader_present)
        self.assertEqual(info.installed_slots, [0])
        self.assertAlmostEqual(info.accel_xyz[2], 1.0, places=3)
        self.assertEqual((info.hr_bpm, info.hr_valid), (72, 5))

    def test_apps_and_health(self) -> None:
        class Watch(wp1.Wp1BleClient):
            async def _request(self, cmd_id, payload=b"", timeout=6.0, *, force_aes=False):
                assert cmd_id == wp1.CMD_MSG
                if payload[0] == wp1.MSG_HEALTH:
                    return bytes([5, 2, 1, 1]) + struct.pack("<IIIB", 42, 7, 3000, 2) + bytes(15)
                slot = payload[1]
                name = {0: b"OpenForm", 4: b"Tetris"}.get(slot, b"")
                return struct.pack("<BBBBI24s", slot, bool(name), 0, 4, 100 * slot, name)

        watch = Watch(None)
        self.assertEqual(asyncio.run(watch.apps()), [wp1.Wp1App(0, "OpenForm", 0), wp1.Wp1App(4, "Tetris", 400)])
        self.assertEqual(asyncio.run(watch.health()), wp1.Wp1Health(2, True, True, 42, 7, 3000, False, True))
        with self.assertRaises(ValueError):
            wp1.parse_health(b"WP1\xea" + bytes(28))

    def test_parse_status_and_push_chunks(self) -> None:
        self.assertEqual(wp1.parse_status(b"WP1\x00"), 0)
        with self.assertRaises(ValueError):
            wp1.parse_status(b"WP1\xeb")
        with self.assertRaises(ValueError):
            wp1.parse_status(b"BAD\x00")

        data = bytes(range(256)) * 2
        chunks = list(wp1.build_push_chunks(wp1.SLOT_LOADER, data))
        self.assertEqual(len(chunks), 3)
        s0, f0, o0 = struct.unpack_from("<BBI", chunks[0])
        s1, f1, o1 = struct.unpack_from("<BBI", chunks[1])
        s2, f2, o2 = struct.unpack_from("<BBI", chunks[2])
        self.assertEqual((s0, f0, o0, len(chunks[0]) - 6), (0xFF, 1, 0, 240))
        self.assertEqual((s1, f1, o1, len(chunks[1]) - 6), (0xFF, 0, 240, 240))
        self.assertEqual((s2, f2, o2, len(chunks[2]) - 6), (0xFF, 2, 480, 32))
        self.assertEqual(b"".join(c[6:] for c in chunks), data)


class Wp1AotaPackagingAndAuditTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.stock_ota_path = Path(os.environ.get("CMF_WP1_STOCK_OTA", DEFAULT_STOCK_OTA))
        cls.stub_path = Path(os.environ.get("CMF_WP1_STUB_BIN", DEFAULT_STUB_BIN))
        cls.utils_dir = Path(os.environ.get("CMF_WATCH_UTILS", DEFAULT_UTILS))
        if not cls.stock_ota_path.is_file():
            raise unittest.SkipTest("local WP1 11.0.0.57 stock OTA not present")
        cls.stock_ota = cls.stock_ota_path.read_bytes()

    def test_stock_aota_roundtrip_is_byte_identical(self) -> None:
        self.assertEqual(hashlib.sha256(self.stock_ota).hexdigest(), wp1.WP1_STOCK_OTA_SHA256)
        stock_app = wp1.extract_app_wp1(self.stock_ota)
        rebuilt = wp1.build_aota_wp1(self.stock_ota, stock_app)
        self.assertEqual(rebuilt, self.stock_ota, "unmodified WP1 AOTA rebuild must be byte-identical")

    def test_patched_aota_and_stock_revert_pass_anti_brick_audit_and_fwkit(self) -> None:
        if not self.stub_path.is_file():
            self.skipTest("compiled target/wp1/wp1-stub.bin not present")
        stock_app = wp1.extract_app_wp1(self.stock_ota)
        patched_app = fw.patch_wp1(stock_app, self.stub_path.read_bytes())

        rebuilt = wp1.build_aota_wp1(self.stock_ota, patched_app, version_code=0x10001)
        audit = wp1.audit_aota_wp1(rebuilt, self.stock_ota)
        self.assertTrue(audit["safe_audit_passed"])
        self.assertTrue(audit["exact_stock_size"])
        self.assertEqual(audit["mode"], "wp1_stub_patched")
        self.assertEqual(audit["version_code"], "0x10001")
        self.assertEqual(audit["total_bytes"], len(self.stock_ota))
        self.assertEqual(audit["temp_size"], 0x1A4200)
        self.assertEqual(audit["app_size"], 0x19B880)
        self.assertLessEqual(audit["changed_stock_bytes"], 84)
        self.assertGreater(audit["changed_stock_bytes"], 0)
        self.assertEqual(audit["agps_bytes"], 1242696)
        self.assertIn("ota_view", audit["critical_views_intact"])

        # Stock rollback image (100% unmodified stock app.bin, version_code=0x100FF).
        revert = wp1.build_stock_revert_aota_wp1(self.stock_ota, version_code=0x100FF)
        raudit = wp1.audit_aota_wp1(revert, self.stock_ota)
        self.assertTrue(raudit["safe_audit_passed"])
        self.assertEqual(raudit["mode"], "stock_revert")
        self.assertEqual(raudit["changed_stock_bytes"], 0)
        self.assertEqual(wp1.extract_app_wp1(revert), stock_app)

        # Anti-brick audit must REJECT any unauthorized modification to stock code (e.g. ota_view).
        bad_app = bytearray(patched_app)
        bad_app[0x46680] ^= 0xFF
        fw.fix_acth(bad_app)
        bad_ota = wp1.build_aota_wp1(self.stock_ota, bytes(bad_app), version_code=0x10001)
        with self.assertRaises(ValueError):
            wp1.audit_aota_wp1(bad_ota, self.stock_ota)

        # Temp-only AOTA omits resource partitions and AGPS trailer.
        temp_only = wp1.build_aota_wp1(self.stock_ota, patched_app, version_code=0x10001, temp_only=True)
        tinfo = wp1.verify_aota_wp1(temp_only)
        self.assertEqual(tinfo["outer_entries"], ["ota.xml", "TEMP.bin"])
        self.assertEqual(tinfo["agps_bytes"], 0)

        # Cross-check both patched & stock-revert AOTAs with external `fwkit verify`.
        if self.utils_dir.is_dir():
            with tempfile.TemporaryDirectory(prefix="wp1-fwkit-verify-") as td:
                for fname, blob in (("fw-wp1.bin", rebuilt), ("fw-wp1-revert-stock.bin", revert)):
                    out = Path(td) / fname
                    out.write_bytes(blob)
                    res = subprocess.run(
                        ["uv", "run", "fwkit", "verify", str(out)],
                        cwd=self.utils_dir,
                        capture_output=True,
                        text=True,
                        timeout=30,
                    )
                    self.assertEqual(res.returncode, 0, f"fwkit verify {fname} failed:\n{res.stdout}\n{res.stderr}")


class Wp1Stage6BlankOsBootTest(unittest.TestCase):
    def test_zero_oem_blank_os_boots_on_ats3085c_qemu(self) -> None:
        blank_path = Path(os.environ.get("CMF_WP1_BLANK_OS", DEFAULT_BLANK_OS))
        qemu = Path(os.environ.get("CMF_WP1_QEMU", DEFAULT_QEMU))
        rom = Path(os.environ.get("CMF_WP1_ROM", DEFAULT_ROM))
        fixture_nor = Path(os.environ.get("CMF_WP1_FIXTURE", DEFAULT_FIXTURE)) / "nor.bin"
        if not all(p.is_file() for p in (blank_path, qemu, rom, fixture_nor)):
            self.skipTest("Stage 6 blank-os binary or WP1 QEMU runtime not present")

        blank = blank_path.read_bytes()
        fw.check_acth(blank, max_len=fw.WP1_NOR_APP_SIZE)
        # Stage pure blank-os binary at NOR 0x10000 (zero stock OEM firmware bytes in fw0_sys).
        nor = bytearray(fixture_nor.read_bytes())
        nor[0x10000:0x10000 + fw.WP1_NOR_APP_SIZE] = blank + b"\xff" * (fw.WP1_NOR_APP_SIZE - len(blank))

        with tempfile.TemporaryDirectory(prefix="wp1-blank-os-") as td:
            tmp = Path(td)
            nor_path = tmp / "nor.bin"
            nor_path.write_bytes(nor)
            shutil.copyfile(rom, tmp / "probe-rom.bin")
            uart_log = tmp / "uart0.log"
            frame_ppm = tmp / "frame.ppm"
            env = os.environ.copy()
            env["QEMU_WP1_FRAME"] = str(frame_ppm)
            qproc = subprocess.Popen(
                [
                    str(qemu),
                    "-M", "wp1-startup-probe",
                    "-L", str(tmp),
                    "-bios", str(nor_path),
                    "-display", "none",
                    "-monitor", "none",
                    "-serial", "none",
                    "-chardev", f"file,id=wp1-console,path={uart_log}",
                ],
                env=env,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            try:
                end = time.monotonic() + 8.0
                uart = ""
                while time.monotonic() < end:
                    if uart_log.is_file():
                        uart = uart_log.read_text(encoding="utf-8", errors="replace")
                        if "Stage 6 blank-canvas kernel ready" in uart and frame_ppm.is_file() and frame_ppm.stat().st_size > 100000:
                            break
                    time.sleep(0.1)
                self.assertIn("[WP1-BLANK-OS] ATS3085C Cortex-M4F booted (zero OEM code)", uart)
                self.assertIn("410x502 ICNA3310 RGB565 frame presented via DMA1+LCDC", uart)
                self.assertIn("Stage 6 blank-canvas kernel ready", uart)
                self.assertNotIn("EXCEPTION TRAP", uart)
                self.assertNotIn("PANIC", uart)

                from PIL import Image
                art_dir = ROOT / "runs/wp1-e2e"
                art_dir.mkdir(parents=True, exist_ok=True)
                with Image.open(frame_ppm) as im:
                    im = im.convert("RGB")
                    self.assertEqual(im.size, (fw.WP1_SCREEN_W, fw.WP1_SCREEN_H))
                    im.save(art_dir / "stage6-blank-os.png")
                    colors = im.getcolors(maxcolors=250000) or []
                    white = sum(c for c, rgb in colors if rgb == (255, 255, 255))
                    sage = sum(c for c, rgb in colors if 150 <= rgb[0] <= 190 and rgb[1] >= 215 and 150 <= rgb[2] <= 190)
                    sky = sum(c for c, rgb in colors if 150 <= rgb[0] <= 190 and 190 <= rgb[1] <= 220 and rgb[2] >= 230)
                    dark = sum(c for c, rgb in colors if rgb[0] <= 45 and rgb[1] <= 45 and rgb[2] <= 45)
                self.assertGreater(white, 80000, f"missing pure white Swiss-grid canvas: white={white}")
                self.assertGreater(sage, 20000, f"missing pastel sage band: sage={sage}")
                self.assertGreater(sky, 40000, f"missing pastel sky band: sky={sky}")
                self.assertGreater(dark, 10000, f"missing charcoal bar: dark={dark}")
            finally:
                qproc.terminate()
                try:
                    qproc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    qproc.kill()


if __name__ == "__main__":
    unittest.main()
