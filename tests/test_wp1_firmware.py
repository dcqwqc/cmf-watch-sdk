"""Unit tests for Watch Pro 1 (D395 / 11.0.0.57) exact-size in-place stub v1/v2/v3 patching and packages."""

from __future__ import annotations

import os
from pathlib import Path
import struct
import unittest

from wp2apps import firmware as fw, package

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_WP1_APP = Path.home() / "Projects/cmf-watch/work/wp1-fixture/app.bin"
DEFAULT_WP1_STUB = ROOT / "target/wp1/wp1-stub.bin"
DEFAULT_WP1_LOADER_BIN = ROOT / "target/wp1/wp1-loader.bin"
DEFAULT_WP1_LOADER_PKG = ROOT / "target/wp1/wp1-loader.wp2app"
DEFAULT_WP1_APP_BIN = ROOT / "target/wp1/wp1-sample-app.bin"
DEFAULT_WP1_APP_PKG = ROOT / "target/wp1/wp1-sample-app.wp2app"

NEIGHBOR_SERVICE_END_LIT = 0x100CFAB4
NEIGHBOR_INIT_START_LIT = 0x100D86E8


def _make_stub(
    *,
    magic: bytes = b"WP1S",
    version: int = 3,
    width: int = fw.WP1_SCREEN_W,
    height: int = fw.WP1_SCREEN_H,
    view_id: int = fw.WP1_VIEW_ID,
    reserved: int = 0,
    extra: bytes = b"wp1_app_view\0\x00\x00\x00",
    code_offset: int = 0x2C,
    name_offset: int = 0x2C,
) -> bytes:
    base = fw.APP_VBASE + fw.WP1_STUB_OFFSET
    body = bytearray(extra)
    common = (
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
    if version == 1:
        hdr = fw.WP1_STUB_HEADER.pack(*common)
    elif version == 2:
        hdr = fw.WP1_STUB_HEADER_V2.pack(*common, (base + code_offset) | 1)
    else:
        hdr = fw.WP1_STUB_HEADER_V3.pack(
            *common,
            (base + code_offset) | 1,
            (base + code_offset) | 1,
            (base + code_offset) | 1,
        )
    return hdr + bytes(body)


def _synthetic_wp1_app() -> bytearray:
    app = bytearray(fw.WP1_STOCK_APP_SIZE)
    app[:8] = b"ACTHHTCA"
    struct.pack_into("<H", app, 0x24, 0x200)
    struct.pack_into("<II", app, 0x200, 0x01002D40, 0x100A491D)
    # Seed untouched 0xFF alignment cave at 0x340..0x1000.
    app[fw.WP1_STUB_OFFSET:fw.WP1_STUB_OFFSET + fw.WP1_STUB_MAX] = b"\xff" * fw.WP1_STUB_MAX
    # Seed stock applist_view proc word and unused test_longview record in place.
    applist_proc_off = (fw.WP1_APPLIST_VIEW_REC - fw.APP_VBASE) + 4
    struct.pack_into("<I", app, applist_proc_off, fw.WP1_STOCK_APPLIST_PROC)
    lv_off = fw.WP1_TEST_LONGVIEW_REC - fw.APP_VBASE
    app[lv_off:lv_off + fw.VIEW_RECORD.size] = fw.WP1_STOCK_TEST_LONGVIEW
    # Seed stock BLE bl instruction at WP1_BLE_CALL.
    ble_off = fw.WP1_BLE_CALL - fw.APP_VBASE
    app[ble_off:ble_off + 4] = fw.thumb_bl(fw.WP1_BLE_CALL, fw.WP1_STOCK_BLE_READ)
    # Seed ui_view_create boundary literals plus neighbor literals (all must stay untouched).
    for lit in fw.WP1_VIEW_START_LITERALS:
        struct.pack_into("<I", app, lit - fw.APP_VBASE, fw.WP1_VIEW_TABLE)
    for lit in fw.WP1_VIEW_END_LITERALS:
        struct.pack_into("<I", app, lit - fw.APP_VBASE, fw.WP1_VIEW_TABLE_END)
    struct.pack_into("<I", app, NEIGHBOR_SERVICE_END_LIT - fw.APP_VBASE, fw.WP1_VIEW_TABLE)
    struct.pack_into("<I", app, NEIGHBOR_INIT_START_LIT - fw.APP_VBASE, fw.WP1_VIEW_TABLE_END)
    fw.fix_acth(app, size=fw.WP1_STOCK_ACTH_SIZE)
    fw.check_acth(app, max_len=fw.WP1_NOR_APP_SIZE)
    return app


class Wp1FirmwarePatchTest(unittest.TestCase):
    def test_add_stub_wp1_v3_inplace_cave_hooks_applist_longview_ble_and_fixes_acth(self) -> None:
        app = _synthetic_wp1_app()
        stub = _make_stub(version=3, extra=b"wp1_app_view\0")
        fw.add_stub_wp1(app, stub)
        fw.fix_acth(app, size=fw.WP1_STOCK_ACTH_SIZE)
        fw.check_acth(app, max_len=fw.WP1_NOR_APP_SIZE)
        self.assertEqual(len(app), fw.WP1_STOCK_APP_SIZE)
        self.assertEqual(app[fw.WP1_STUB_OFFSET:fw.WP1_STUB_OFFSET + 4], b"WP1S")
        self.assertEqual(struct.unpack_from("<I", app, 0x18)[0], fw.WP1_STOCK_ACTH_SIZE)

        # In-place applist_view (0x0012) proc points at stub.
        unpacked = fw.WP1_STUB_HEADER_V3.unpack_from(stub)
        applist_proc_off = (fw.WP1_APPLIST_VIEW_REC - fw.APP_VBASE) + 4
        self.assertEqual(struct.unpack_from("<I", app, applist_proc_off)[0], unpacked[10])

        # BLE_CALL patched to branch to ble_default.
        ble_off = fw.WP1_BLE_CALL - fw.APP_VBASE
        self.assertEqual(app[ble_off:ble_off + 4], fw.thumb_bl(fw.WP1_BLE_CALL, unpacked[11] & ~1))

        # test_longview slot (0x100374C8) replaced in place with view 0x00F0 (410x502).
        lv_off = fw.WP1_TEST_LONGVIEW_REC - fw.APP_VBASE
        name_va, proc_va, pres, z, vid, order, w, h = fw.VIEW_RECORD.unpack_from(app, lv_off)
        self.assertEqual((pres, z, vid, order, w, h), (0, 0, fw.WP1_VIEW_ID, fw.WP1_VIEW_ORDER, 410, 502))
        self.assertEqual(proc_va & 1, 1)
        self.assertGreaterEqual(name_va, fw.APP_VBASE + fw.WP1_STUB_OFFSET)

        # ui_view_create boundary literals and neighbor literals stay untouched.
        for lit, expected in (
            (fw.WP1_VIEW_START_LITERALS[0], fw.WP1_VIEW_TABLE),
            (fw.WP1_VIEW_END_LITERALS[0], fw.WP1_VIEW_TABLE_END),
            (NEIGHBOR_SERVICE_END_LIT, fw.WP1_VIEW_TABLE),
            (NEIGHBOR_INIT_START_LIT, fw.WP1_VIEW_TABLE_END),
        ):
            self.assertEqual(struct.unpack_from("<I", app, lit - fw.APP_VBASE)[0], expected)

    def test_add_stub_wp1_v1_keeps_stock_applist_and_ble(self) -> None:
        app = _synthetic_wp1_app()
        stub = _make_stub(version=1, code_offset=0x20, name_offset=0x20)
        fw.add_stub_wp1(app, stub)
        applist_proc_off = (fw.WP1_APPLIST_VIEW_REC - fw.APP_VBASE) + 4
        self.assertEqual(struct.unpack_from("<I", app, applist_proc_off)[0], fw.WP1_STOCK_APPLIST_PROC)
        ble_off = fw.WP1_BLE_CALL - fw.APP_VBASE
        self.assertEqual(app[ble_off:ble_off + 4], fw.thumb_bl(fw.WP1_BLE_CALL, fw.WP1_STOCK_BLE_READ))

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
        self.assertLessEqual(len(stub), fw.WP1_STUB_MAX)
        patched = fw.patch_wp1(stock, stub)
        self.assertEqual(len(patched), len(stock))
        fw.check_acth(patched, max_len=fw.WP1_NOR_APP_SIZE)

        # Vector table 0x200..0x340 untouched; stub lives in 0x340..0x1000 cave.
        self.assertEqual(patched[0x200:fw.WP1_STUB_OFFSET], stock[0x200:fw.WP1_STUB_OFFSET])
        self.assertEqual(patched[fw.WP1_STUB_OFFSET:fw.WP1_STUB_OFFSET + len(stub)], stub)

        # Outside ACTH header and cave, ONLY the allowlisted hook sites may differ.
        stub_ver = struct.unpack_from("<I", stub, 4)[0]
        lv_off = fw.WP1_TEST_LONGVIEW_REC - fw.APP_VBASE
        ble_off = fw.WP1_BLE_CALL - fw.APP_VBASE
        allowed = (
            set(range(lv_off, lv_off + fw.VIEW_RECORD.size))
            | set(range(ble_off, ble_off + 4))
        )
        if stub_ver >= 4:
            for rec_va, _ in fw.WP1_SURFACE_VIEWS:
                off = (rec_va - fw.APP_VBASE) + 4
                allowed.update(range(off, off + 4))
            for va in (fw.WP1_BOOT_CALL, fw.WP1_MSG_CALL, fw.WP1_KEY_CALL, fw.WP1_KEY_CB_LIT, fw.WP1_KEY_WL_SLOT):
                off = va - fw.APP_VBASE
                allowed.update(range(off, off + 4))
            for va in (fw.WP1_AT_GETSECRET_BR, fw.WP1_AT_SETSECRET_BR):
                off = va - fw.APP_VBASE
                allowed.update(range(off, off + 2))
        else:
            applist_proc_off = (fw.WP1_APPLIST_VIEW_REC - fw.APP_VBASE) + 4
            allowed.update(range(applist_proc_off, applist_proc_off + 4))

        unexpected = [
            off for off in range(fw.WP1_STUB_OFFSET + fw.WP1_STUB_MAX, len(stock))
            if patched[off] != stock[off] and off not in allowed
        ]
        self.assertEqual(unexpected, [])

        applist_proc_off = (fw.WP1_APPLIST_VIEW_REC - fw.APP_VBASE) + 4
        if stub_ver >= 4:
            unpacked = fw.WP1_STUB_HEADER_V4.unpack_from(stub)
            self.assertEqual(unpacked[15], fw.WP1_HOOKS_SRAM_ADDR)
            for rec_va, _ in fw.WP1_SURFACE_VIEWS:
                self.assertEqual(struct.unpack_from("<I", patched, (rec_va - fw.APP_VBASE) + 4)[0], unpacked[10])
            self.assertEqual(patched[fw.WP1_BOOT_CALL - fw.APP_VBASE:fw.WP1_BOOT_CALL - fw.APP_VBASE + 4], fw.thumb_bl(fw.WP1_BOOT_CALL, unpacked[13] & ~1))
            self.assertEqual(patched[fw.WP1_MSG_CALL - fw.APP_VBASE:fw.WP1_MSG_CALL - fw.APP_VBASE + 4], fw.thumb_bl(fw.WP1_MSG_CALL, unpacked[16] & ~1))
            self.assertEqual(patched[fw.WP1_KEY_CALL - fw.APP_VBASE:fw.WP1_KEY_CALL - fw.APP_VBASE + 4], fw.thumb_bl(fw.WP1_KEY_CALL, unpacked[14] & ~1))
            self.assertEqual(struct.unpack_from("<I", patched, fw.WP1_KEY_CB_LIT - fw.APP_VBASE)[0], unpacked[14])
            self.assertEqual(patched[fw.WP1_KEY_WL_SLOT - fw.APP_VBASE:fw.WP1_KEY_WL_SLOT - fw.APP_VBASE + 4], fw.WP1_NEW_KEY_WL_PAIR)
            self.assertEqual(patched[fw.WP1_AT_GETSECRET_BR - fw.APP_VBASE:fw.WP1_AT_GETSECRET_BR - fw.APP_VBASE + 2], fw.WP1_THUMB_NOP)
            self.assertEqual(patched[fw.WP1_AT_SETSECRET_BR - fw.APP_VBASE:fw.WP1_AT_SETSECRET_BR - fw.APP_VBASE + 2], fw.WP1_THUMB_NOP)
        else:
            unpacked = fw.WP1_STUB_HEADER_V3.unpack_from(stub)
            self.assertEqual(struct.unpack_from("<I", patched, applist_proc_off)[0], unpacked[10])
        self.assertEqual(patched[ble_off:ble_off + 4], fw.thumb_bl(fw.WP1_BLE_CALL, unpacked[11] & ~1))

        # ui_view_create boundary literals and neighbor literals remain identical to stock.
        for lit, expected in (
            (fw.WP1_VIEW_START_LITERALS[0], fw.WP1_VIEW_TABLE),
            (fw.WP1_VIEW_END_LITERALS[0], fw.WP1_VIEW_TABLE_END),
            (NEIGHBOR_SERVICE_END_LIT, fw.WP1_VIEW_TABLE),
            (NEIGHBOR_INIT_START_LIT, fw.WP1_VIEW_TABLE_END),
        ):
            self.assertEqual(struct.unpack_from("<I", patched, lit - fw.APP_VBASE)[0], expected)

    def test_compiled_loader_and_sample_app_packages(self) -> None:
        loader_path = Path(os.environ.get("CMF_WP1_LOADER_BIN", DEFAULT_WP1_LOADER_BIN))
        pkg_path = Path(os.environ.get("CMF_WP1_LOADER_PKG", DEFAULT_WP1_LOADER_PKG))
        app_bin_path = Path(os.environ.get("CMF_WP1_APP_BIN", DEFAULT_WP1_APP_BIN))
        app_pkg_path = Path(os.environ.get("CMF_WP1_APP_PKG", DEFAULT_WP1_APP_PKG))
        if not all(p.is_file() for p in (loader_path, pkg_path, app_bin_path, app_pkg_path)):
            self.skipTest("compiled WP1 loader/sample-app artifacts not present")

        loader = loader_path.read_bytes()
        at = loader.find(b"WP1L")
        self.assertGreaterEqual(at, 0, "WP1L API table missing from wp1-loader.bin")
        fields = struct.unpack_from("<4sHHHH27I", loader, at)
        magic, abi_major, abi_minor, width, height, *fn_ptrs = fields
        self.assertEqual(magic, b"WP1L")
        self.assertEqual((abi_major, abi_minor), (1, 5))
        self.assertEqual((width, height), (fw.WP1_SCREEN_W, fw.WP1_SCREEN_H))
        for fn_ptr in fn_ptrs:
            self.assertEqual(fn_ptr & 1, 1)
            self.assertLess(fn_ptr & ~1, len(loader))

        lpkg = package.parse(pkg_path.read_bytes())
        self.assertEqual((lpkg.kind, lpkg.model, lpkg.abi_minor, lpkg.entry), (package.KIND_LOADER, "wp1", 5, 0))
        self.assertEqual(lpkg.image, loader)
        self.assertGreater(len(lpkg.relocs), 0)

        app_img = app_bin_path.read_bytes()
        apkg = package.parse(app_pkg_path.read_bytes())
        self.assertEqual((apkg.kind, apkg.name, apkg.abi_minor, apkg.entry), (package.KIND_APP, "Hardware Lab", 2, 0))
        self.assertEqual(apkg.image, app_img)
        self.assertGreater(len(apkg.relocs), 0)

        arcade_pkg_path = ROOT / "target/wp1/openform-arcade.wp2app"
        if arcade_pkg_path.is_file():
            ark = package.parse(arcade_pkg_path.read_bytes())
            self.assertEqual((ark.kind, ark.name, ark.abi_minor, ark.entry), (package.KIND_APP, "Circle Pong", 4, 0))
            self.assertGreater(len(ark.relocs), 0)


if __name__ == "__main__":
    unittest.main()
