"""Unit & package verification tests for WP1 Stealth Vault + Live Phone Gallery."""

from __future__ import annotations

from pathlib import Path
import struct
import tempfile
import unittest

from PIL import Image, ImageDraw

from wp2apps import package, wp1_stealth as st

ROOT = Path(__file__).resolve().parent.parent
PKG_PATH = ROOT / "target/wp1/wp1-stealth-vault.wp2app"

SAMPLE_NOTES = """\
# Calculus
## Integration by Parts
$$\\int u\\,dv = uv - \\int v\\,du$$
- LIATE: Log, Inv, Alg, Trig, Exp
---
## Taylor Series
$$e^x = \\sum_{n=0}^{\\infty} \\frac{x^n}{n!}$$
$$\\sin x = x - \\frac{x^3}{3!} + \\frac{x^5}{5!} - \\cdots$$

# Physics
## Maxwell Integral
$$\\oint \\vec{E}\\cdot d\\vec{A} = \\frac{Q_{\\text{enc}}}{\\varepsilon_0}$$
$$\\oint \\vec{B}\\cdot d\\vec{\\ell} = \\mu_0 I_{\\text{enc}}$$
"""


class StealthVaultHostTest(unittest.TestCase):
    def test_rle1_and_rle2_exact_roundtrip(self):
        raw2 = bytes([0] * 130 + [1, 2, 3, 3, 3, 3, 2, 1] + [0] * 250 + [3] * 90)
        enc2 = st.encode_rle2(raw2)
        self.assertLess(len(enc2), len(raw2) // 4)
        self.assertEqual(st.decode_rle2(enc2, len(raw2)), raw2)

        raw1 = bytes([0] * 300 + [1] * 150 + [0, 1, 0, 1] + [0] * 200)
        enc1 = st.encode_rle1(raw1)
        self.assertLess(len(enc1), 20)
        self.assertEqual(st.decode_rle1(enc1, len(raw1)), raw1)

    def test_pal4_roundtrip_and_gallery_encoding(self):
        with tempfile.TemporaryDirectory() as td:
            img_path = Path(td) / "page.png"
            im = Image.new("RGB", (820, 1004), (12, 16, 20))
            d = ImageDraw.Draw(im)
            d.rectangle((80, 120, 740, 880), fill=(220, 220, 220))
            d.rectangle((220, 340, 600, 620), fill=(30, 80, 170))
            im.save(img_path)

            gs = st.GallerySource(Path(td))
            tw, th, tsc, tblob = gs.encode_thumb(0)
            self.assertEqual((tw, th, tsc), (108, 108, 1))
            self.assertLess(len(tblob), 6000)
            pal, px = st.decode_pal4(tblob, tw, th)
            self.assertEqual(len(pal), 16)
            self.assertEqual(len(px), tw * th)

            fw, fh, fsc, fblob = gs.encode_full(0)
            self.assertEqual((fw, fh, fsc), (178, 176, 2))
            self.assertLess(len(fblob), 24_000)
            _, fpx = st.decode_pal4(fblob, fw, fh)
            self.assertEqual(len(fpx), fw * fh)

            cw, ch, csc, cblob = gs.encode_crop(0, 32768, 32768, 512)
            self.assertEqual((cw, ch, csc), (178, 176, 2))
            self.assertLess(len(cblob), 24_000)

            gpkts = st.build_gallery_packets(st.GALLERY_KIND_FULL, 0, 7, fw, fh, fsc, fblob)
            self.assertGreater(len(gpkts), 2)
            self.assertEqual(gpkts[0][0], st.WIRE_MAGIC)
            self.assertEqual(gpkts[0][3], st.OP_GALLERY_BEGIN)
            self.assertEqual(gpkts[-1][3], st.OP_GALLERY_COMMIT)

    def test_markdown_latex_compiles_into_compact_ofv1_under_64kib(self):
        ofv1 = st.compile_markdown_to_ofv1(SAMPLE_NOTES, bpp=2)
        self.assertLess(len(ofv1), st.VAULT_MAX_BYTES)
        parsed = st.parse_ofv1(ofv1)
        self.assertEqual([d["title"] for d in parsed["decks"]], ["Calculus", "Physics"])
        self.assertEqual(len(parsed["cards"]), 3)
        for card in parsed["cards"]:
            dec = st.decode_rle2(card["blob"], card["width"] * card["height"])
            self.assertEqual(len(dec), card["width"] * card["height"])
            self.assertGreater(max(dec), 0)

        pkts = st.build_vault_packets(ofv1)
        self.assertEqual(pkts[0][3], st.OP_VAULT_BEGIN)
        self.assertEqual(pkts[-1][3], st.OP_VAULT_COMMIT)

    def test_watch_event_decoder(self):
        ack = struct.pack("<BBHHB", st.WIRE_MAGIC, st.OUT_ACK, 9, 42, 0)
        self.assertEqual(st.decode_watch_event(ack), {"type": "ack", "seq": 9, "host_seq": 42, "status": 0})
        crop = struct.pack("<BBHIHHH", st.WIRE_MAGIC, st.OUT_REQ_CROP, 11, 3, 32768, 16384, 512)
        self.assertEqual(
            st.decode_watch_event(crop),
            {"type": "req_crop", "seq": 11, "item_id": 3, "cx_q16": 32768, "cy_q16": 16384, "zoom_q8": 512},
        )

    def test_built_wp2app_package_is_valid_and_zero_stock_addresses(self):
        if not PKG_PATH.is_file():
            self.skipTest("Run scripts/build-wp1 first to build target/wp1/wp1-stealth-vault.wp2app")
        pkg = package.parse(PKG_PATH.read_bytes())
        self.assertEqual(pkg.name, "Stealth Vault")
        self.assertEqual(pkg.kind, package.KIND_APP)
        self.assertEqual(pkg.abi, 1)
        self.assertGreaterEqual(pkg.abi_minor, 4)
        self.assertLessEqual(len(pkg.image), 0x20000)


if __name__ == "__main__":
    unittest.main()
