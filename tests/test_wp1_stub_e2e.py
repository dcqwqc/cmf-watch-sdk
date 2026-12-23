"""Headless QEMU + live GDB end-to-end verification for Watch Pro 1 (D395 / 11.0.0.57) wp1-stub.

Strictly offline: boots the patched app.bin in the local wp1-startup-probe QEMU emulator,
verifies 410x502 rendering with zero fatal logs, and attaches GDB to inspect the live WP1S
stub header and view name mapped at 0x1019B880. Never touches physical hardware.
"""

from __future__ import annotations

import json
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

from wp2apps import firmware as fw

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_UTILS = ROOT.parent / "cmf-watch-utils"
DEFAULT_QEMU = ROOT.parent / "emulator-runtime/linux-x64/cmf-emulator-linux-x64/qemu-system-arm"
DEFAULT_ROM = ROOT.parent / "emulator-runtime/wp1-rom/cmf-emulator-wp1-rom/probe-rom.bin"
DEFAULT_FIXTURE = ROOT.parent / "work/wp1-fixture"
DEFAULT_STUB = ROOT / "target/wp1/wp1-stub.bin"


def _free_tcp_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def _gdb_binary() -> str | None:
    return shutil.which("gdb-multiarch") or shutil.which("gdb")


class Wp1StubE2eTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.utils_dir = Path(os.environ.get("CMF_WATCH_UTILS", DEFAULT_UTILS))
        cls.qemu = Path(os.environ.get("CMF_WP1_QEMU", DEFAULT_QEMU))
        cls.rom = Path(os.environ.get("CMF_WP1_ROM", DEFAULT_ROM))
        cls.fixture = Path(os.environ.get("CMF_WP1_FIXTURE", DEFAULT_FIXTURE))
        cls.stub_bin = Path(os.environ.get("CMF_WP1_STUB_BIN", DEFAULT_STUB))
        cls.gdb = _gdb_binary()
        missing = [
            name
            for name, p in (
                ("cmf-watch-utils", cls.utils_dir),
                ("wp1 qemu", cls.qemu),
                ("wp1 rom", cls.rom),
                ("wp1 fixture", cls.fixture / "app.bin"),
                ("wp1-stub.bin", cls.stub_bin),
            )
            if not p.exists()
        ]
        if missing:
            raise unittest.SkipTest(f"WP1 E2E prerequisites missing: {', '.join(missing)}")

    def _build_patched_app(self, tmp: Path) -> tuple[Path, bytes, bytes]:
        stock = (self.fixture / "app.bin").read_bytes()
        stub = self.stub_bin.read_bytes()
        patched = fw.patch_wp1(stock, stub)
        out = tmp / "app-wp1-stub.bin"
        out.write_bytes(patched)
        return out, stub, patched

    def test_headless_boot_and_live_gdb_header(self) -> None:
        with tempfile.TemporaryDirectory(prefix="wp1-stub-e2e-") as td:
            tmp = Path(td)
            patched_path, stub, _ = self._build_patched_app(tmp)

            # 1. Headless boot through cmf-watch-utils wp1-stock profile with patched app.bin
            run_dir = tmp / "emu-run"
            cmd = [
                "uv", "run", "cmf-watch-utils", "emu", "run",
                "--profile", "wp1-stock",
                "--fixtures", str(self.fixture),
                "--app", str(patched_path),
                "--rom", str(self.rom),
                "--qemu", str(self.qemu),
                "--headless",
                "--seconds", "10",
                "--output", str(run_dir),
            ]
            proc = subprocess.run(cmd, cwd=self.utils_dir, capture_output=True, text=True, timeout=60)
            self.assertEqual(proc.returncode, 0, f"emu run failed:\n{proc.stdout}\n{proc.stderr}")

            report = json.loads((run_dir / "report.json").read_text(encoding="utf-8"))
            self.assertEqual(report.get("outcome"), "completed")

            uart = (run_dir / "uart0.log").read_text(encoding="utf-8", errors="replace")
            self.assertNotIn("ZEPHYR FATAL", uart)
            self.assertIn("jx06001_icna3310", uart)

            with Image.open(run_dir / "frame.ppm") as im:
                self.assertEqual(im.size, (fw.WP1_SCREEN_W, fw.WP1_SCREEN_H))
                colors = im.getcolors(maxcolors=250000) or []
                nonblack = sum(c for c, rgb in colors if rgb != (0, 0, 0))
            self.assertGreater(nonblack, 1000, "expected rendered non-black pixels on 410x502 panel")

            # 2. Live GDB inspection of WP1S stub header & view_name mapped at 0x1019B880
            if not self.gdb:
                self.skipTest("gdb / gdb-multiarch not available")

            port = _free_tcp_port()
            qproc = subprocess.Popen(
                [
                    str(self.qemu),
                    "-M", "wp1-startup-probe",
                    "-L", str(self.rom.parent),
                    "-bios", str(run_dir / "nor.bin"),
                    "-kernel", str(patched_path),
                    "-display", "none",
                    "-monitor", "none",
                    "-serial", "none",
                    "-gdb", f"tcp:127.0.0.1:{port}",
                    "-S",
                ],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            try:
                time.sleep(0.7)
                expected_words = struct.unpack_from("<8I", stub, 0)
                view_name_va = expected_words[5]
                gdb_out = subprocess.run(
                    [
                        self.gdb, "--batch",
                        "-ex", "set architecture armv7e-m",
                        "-ex", f"target remote 127.0.0.1:{port}",
                        "-ex", f"x/8wx {fw.APP_VBASE + fw.WP1_STUB_OFFSET:#x}",
                        "-ex", f"x/s {view_name_va:#x}",
                        "-ex", "detach",
                    ],
                    capture_output=True,
                    text=True,
                    timeout=15,
                    check=True,
                ).stdout
            finally:
                qproc.terminate()
                try:
                    qproc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    qproc.kill()

            for w in expected_words:
                self.assertIn(f"0x{w:08x}", gdb_out.lower(), f"missing header word 0x{w:08x} in:\n{gdb_out}")
            self.assertIn('"wp1_app_view"', gdb_out, f"missing view_name string in:\n{gdb_out}")


if __name__ == "__main__":
    unittest.main()
