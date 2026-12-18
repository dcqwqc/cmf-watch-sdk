"""Emoji packs (src/wp2apps/emoji.py, docs/emoji.md): PNGs to the stock emoji font format and the checks the stub
makes (wp2_core::emoji)."""
from pathlib import Path
import struct
import tempfile
import unittest
import zlib

from wp2apps import emoji


def png(w: int, h: int, rgba: bytes) -> bytes:
    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))
    rows = b"".join(b"\0" + rgba[y * w * 4:(y + 1) * w * 4] for y in range(h))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


class EmojiTest(unittest.TestCase):
    def test_pixel_format(self):
        self.assertEqual(emoji.pixel(255, 0, 0, 255), (63 << 18 | 63 << 12).to_bytes(3, "little"))
        self.assertEqual(emoji.pixel(0, 0, 255, 0), (63).to_bytes(3, "little"))

    def test_pack_round_trip(self):
        red = emoji.glyph(30, 30, bytes((255, 0, 0, 255)) * 900)
        green = emoji.glyph(30, 30, bytes((0, 255, 0, 255)) * 900)
        data = emoji.build({0x1F339: green, 0x1F308: red})
        tones = list(emoji.TONES)
        self.assertEqual(emoji.check(data), [0x1F308, 0x1F339, *tones, emoji.MISSING])
        entries = {e[0]: e for e in (emoji.ENTRY.unpack_from(data, 16 + 16 * i) for i in range(8))}
        cp, w, h, off, adv, y = entries[0x1F308]
        self.assertEqual((w, h, adv, y), (30, 30, 33, 7))
        self.assertEqual(data[off:off + emoji.GLYPH], red)
        self.assertEqual(len(data), 16 + 8 * (16 + emoji.GLYPH))
        # a tone takes no room and draws nothing, whatever the folder had for it
        _, _, _, off, adv, _ = entries[0x1F3FD]
        self.assertEqual((adv, data[off:off + emoji.GLYPH]), (0, bytes(emoji.GLYPH)))
        own = emoji.build({emoji.MISSING: red, 0x1F3FB: red})
        self.assertEqual(emoji.check(own), [*tones, emoji.MISSING])
        self.assertEqual(own.count(red), 1, "a pack's own stand-in stays, a tone is blank")

    def test_check_refuses_what_the_stub_refuses(self):
        good = bytearray(emoji.build({0x1F308: bytes(emoji.GLYPH), 0x1F339: bytes(emoji.GLYPH)}))
        self.assertEqual(len(emoji.check(bytes(good))), 8)
        cases = {"count": (4, struct.pack("<I", 9)), "width": (16 + 4, struct.pack("<H", 31)),
                 "order": (32, struct.pack("<I", 0x1F300)), "offset": (16 + 8, struct.pack("<I", 20))}
        for name, (at, raw) in cases.items():
            bad = bytearray(good)
            bad[at:at + len(raw)] = raw
            with self.subTest(name), self.assertRaises(ValueError):
                emoji.check(bytes(bad))
        with self.assertRaises(ValueError):
            emoji.check(bytes(good[:-1]))
        with self.assertRaises(ValueError):
            emoji.build({n: bytes(emoji.GLYPH) for n in range(0x1F600, 0x1F600 + emoji.MAX_COUNT)})

    def test_scale_keeps_colour_and_edges(self):
        # 72x72 (Twemoji's size): left half opaque blue, right half transparent
        rgba = b"".join(bytes((0, 0, 255, 255)) * 36 + bytes(4) * 36 for _ in range(72))
        out = emoji.scale(72, 72, rgba)
        self.assertEqual(len(out), 30 * 30 * 4)
        self.assertEqual(out[:4], bytes((0, 0, 255, 255)))
        self.assertEqual(out[29 * 4:30 * 4], bytes(4))
        with self.assertRaises(ValueError):
            emoji.scale(72, 36, bytes(72 * 36 * 4))

    def test_code_points_and_folder(self):
        self.assertEqual(emoji.code_point("1f308"), 0x1F308)
        self.assertEqual(emoji.code_point("2764-fe0f"), 0x2764)
        self.assertEqual(emoji.code_point("U+1F600"), 0x1F600)
        self.assertIsNone(emoji.code_point("1f468-200d-1f469"))
        self.assertIsNone(emoji.code_point("rainbow"))
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            solid = png(72, 72, bytes((255, 0, 255, 255)) * 72 * 72)
            for name in ("1f308.png", "2764-fe0f.png", "1f468-200d-1f469.png"):
                (folder / name).write_bytes(solid)
            (folder / "1f339.png").write_bytes(b"not a png")
            glyphs, skipped = emoji.from_dir(folder)
        self.assertEqual(list(glyphs), [0x1F308])
        self.assertEqual(glyphs[0x1F308], emoji.pixel(255, 0, 255, 255) * 900)
        self.assertEqual(len(skipped), 3)
        self.assertTrue(any("text font" in s for s in skipped))


if __name__ == "__main__":
    unittest.main()
