"""Offline Cinder layout checks with synthetic AOTA packages."""
from pathlib import Path
import tempfile
import unittest

from fwkit import aota
from scripts.recon.cinder_storage import BLOCK, MIB, TRIALS, compare, layout, payloads
from wp2apps.firmware import xz_chunks


class StorageTest(unittest.TestCase):
    def test_contiguous_and_aligned(self):
        for trial, expected in (("stock", 10), ("keep-b", 83.5), ("small-b", 91.375)):
            parts = layout(trial)
            cursor = 0
            for _, start, length in parts.values():
                self.assertEqual(start, cursor)
                self.assertEqual(length % BLOCK, 0)
                cursor += length
            self.assertEqual(parts[40][2], expected * MIB)
            self.assertEqual(cursor, TRIALS[trial][2])

    def test_boundaries(self):
        self.assertFalse(compare({14: 58777088}, "stock"))
        for trial in ("keep-b", "small-b"):
            self.assertFalse(compare({14: MIB}, trial))
            self.assertEqual(len(compare({14: MIB + 1, 254: 4 * MIB}, trial)), 2)
        self.assertTrue(compare({11: BLOCK + 1}, "small-b"))
        self.assertFalse(compare({11: BLOCK + 1}, "keep-b"))

    def package(self, board="jx402_01_3089c", fid=14):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        path = Path(folder.name) / "test.bin"
        xml = f"""<ota_firmware><firmware_version><board_name>{board}</board_name></firmware_version>
        <partitions><partition><file_name>res_e.bin</file_name><name>res_e</name>
        <storage_id>2</storage_id><file_id>{fid}</file_id></partition></partitions></ota_firmware>"""
        hdr = bytearray(aota.HDR_SIZE)
        hdr[:4] = b"AOTA"
        path.write_bytes(aota.build(hdr, xml.encode(), [("res_e.bin", xz_chunks(bytes(MIB + 1)))], b""))
        return path

    def test_compressed_size_can_hide_overflow(self):
        path = self.package()
        self.assertLess(path.stat().st_size, MIB)
        sizes = payloads(path)
        self.assertEqual(sizes, {14: MIB + 1})
        self.assertTrue(compare(sizes, "keep-b"))

    def test_reject_other_boards_and_wrong_mapping(self):
        for path in (self.package(board="other"), self.package(fid=11)):
            with self.assertRaises(ValueError):
                payloads(path)

    def test_reject_corruption(self):
        path = self.package()
        data = bytearray(path.read_bytes())
        data[32] ^= 1
        path.write_bytes(data)
        with self.assertRaisesRegex(ValueError, "checksum"):
            payloads(path)
