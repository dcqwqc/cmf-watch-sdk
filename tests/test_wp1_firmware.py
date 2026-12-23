"""Unit tests for Watch Pro 1 (D395 / 11.0.0.57) stub validation and ACTH patching."""

from __future__ import annotations

import os
from pathlib import Path
import struct
import unittest

from wp2apps import firmware as fw

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_WP1_APP = Path.home() / "Projects/cmf-watch/work/wp1-fixture/app.bin"
DEFAULT_WP1_STUB = ROOT / "target/wp1/wp1-stub.bin"


def _make_stub(
    *,
    magic: bytes = b"WP1S",
    version: int = 1,
    width: int = fw.WP1_SCREEN_W,
    height: int = fw.WP1_SCREEN_H,
    view_id: int = fw.WP1_VIEW_ID,
    reserved: int = 0,
    extra: bytes = b"wp1_app_view\0\x00\x00\x00",
    code_offset: int = 0x20,
    name_offset: int = 0x20,
) -> bytes:
    base = fw.APP_VBASE + fw.WP1_STUB_OFFSET
    body = bytearray(extra)
    hdr = fw.WP1_STUB_HEADER.pack(
        magic,
        version,
        width,
        height,
        view_id,
        reserved,
        (base + code_offset) | 1,
        base + name_offset,
        (base + code_offset) | 1,
        (base + code_offset) | 1,
    )
    return hdr + bytes(body)


def _synthetic_wp1_app() -> bytearray:
    app = bytearray(fw.WP1_STUB_OFFSET)
    app[:8] = b"ACTHHTCA"
    struct.pack_into("<H", app, 0x24, 0x200)
    struct.pack_into("<II", app, 0x200, 0x01002D40, 0x100A491D)
    fw.fix_acth(app, size=0x19B4A0)
    fw.check_acth(app, max_len=fw.WP1_NOR_APP_SIZE)
    return app


class Wp1FirmwarePatchTest(unittest.TestCase):
    def test_add_stub_wp1_appends_aligned_and_fixes_acth(self) -> None:
        app = _synthetic_wp1_app()
        stub = _make_stub(extra=b"wp1_app_view\0")  # intentionally non-4-byte-aligned
        self.assertNotEqual(len(stub) % 4, 0)
        fw.add_stub_wp1(app, stub)
        fw.fix_acth(app)
        fw.check_acth(app, max_len=fw.WP1_NOR_APP_SIZE)
        self.assertEqual(len(app) % 4, 0)
        self.assertEqual(app[fw.WP1_STUB_OFFSET:fw.WP1_STUB_OFFSET + 4], b"WP1S")
        self.assertEqual(struct.unpack_from("<I", app, 0x18)[0], len(app) - 0x200)

    def test_rejects_bad_magic_and_geometry(self) -> None:
        for kwargs in (
            {"magic": b"WP2S"},
            {"version": 99},
            {"width": 466, "height": 466},
            {"view_id": 0x0094},
            {"reserved": 1},
        ):
            with self.assertRaises(ValueError):
                fw.add_stub_wp1(_synthetic_wp1_app(), _make_stub(**kwargs))

    def test_rejects_out_of_bounds_pointer_and_oversize_stub(self) -> None:
        with self.assertRaises(ValueError):
            fw.add_stub_wp1(_synthetic_wp1_app(), _make_stub(code_offset=0x1000))
        with self.assertRaises(ValueError):
            fw.add_stub_wp1(_synthetic_wp1_app(), _make_stub(name_offset=0x1000))
        with self.assertRaises(ValueError):
            fw.add_stub_wp1(_synthetic_wp1_app(), _make_stub(extra=b"\x00" * fw.WP1_STUB_MAX))

    def test_rejects_wrong_stock_sha256(self) -> None:
        with self.assertRaises(ValueError):
            fw.patch_wp1(bytes(_synthetic_wp1_app()), _make_stub())

    def test_patch_real_stock_and_compiled_stub(self) -> None:
        app_path = Path(os.environ.get("CMF_WP1_STOCK_APP", DEFAULT_WP1_APP))
        stub_path = Path(os.environ.get("CMF_WP1_STUB_BIN", DEFAULT_WP1_STUB))
        if not app_path.is_file() or not stub_path.is_file():
            self.skipTest("local WP1 stock app.bin or compiled target/wp1/wp1-stub.bin not present")
        stock = app_path.read_bytes()
        stub = stub_path.read_bytes()
        patched = fw.patch_wp1(stock, stub)
        fw.check_acth(patched, max_len=fw.WP1_NOR_APP_SIZE)
        # Stock code/tables before WP1_STUB_OFFSET must be untouched except ACTH header size/checksums
        self.assertEqual(patched[0x200:fw.WP1_STUB_OFFSET], stock[0x200:fw.WP1_STUB_OFFSET])
        self.assertEqual(patched[fw.WP1_STUB_OFFSET:fw.WP1_STUB_OFFSET + len(stub)], stub)

    def test_compiled_loader_retains_wp1l_api_table(self) -> None:
        loader_path = Path(os.environ.get("CMF_WP1_LOADER_BIN", ROOT / "target/wp1/wp1-loader.bin"))
        if not loader_path.is_file():
            self.skipTest("compiled target/wp1/wp1-loader.bin not present")
        loader = loader_path.read_bytes()
        self.assertGreaterEqual(len(loader), 32)
        magic, abi_major, abi_minor, width, height, read_accel, set_hr, read_hr = struct.unpack_from(
            "<4sHHHHIII", loader, 8
        )
        self.assertEqual(magic, b"WP1L")
        self.assertEqual((abi_major, abi_minor), (1, 0))
        self.assertEqual((width, height), (fw.WP1_SCREEN_W, fw.WP1_SCREEN_H))
        for fn_ptr in (read_accel, set_hr, read_hr):
            self.assertEqual(fn_ptr & 1, 1)
            self.assertLess(fn_ptr & ~1, len(loader))


if __name__ == "__main__":
    unittest.main()
