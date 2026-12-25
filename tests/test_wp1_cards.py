"""`fw/openform-cards` on this machine: the pictures, packets and fuzz run use the watch code.

`OFC_BLESS=1` rewrites the golden pictures and vectors.
"""

from __future__ import annotations

import json
import os
from pathlib import Path
import random
import re
import shutil
import subprocess
import unittest

from PIL import Image, ImageChops

from tests import cards_fixtures as fx
from wp2apps import package, wp1_cards as cards

ROOT = Path(__file__).resolve().parents[1]
GOLDEN = ROOT / "tests/fixtures/cards"
BLESS = bool(os.environ.get("OFC_BLESS"))


def bless_or_read(path: Path, value: str) -> str:
    if BLESS:
        path.write_text(value)
    return path.read_text()


def outside_panel() -> list[int]:
    out = []
    for y in range(cards.HEIGHT):
        for x in range(cards.WIDTH):
            dx = max(cards.CORNER - x - 0.5, x + 0.5 - (cards.WIDTH - cards.CORNER), 0)
            dy = max(cards.CORNER - y - 0.5, y + 0.5 - (cards.HEIGHT - cards.CORNER), 0)
            if dx * dx + dy * dy > cards.CORNER ** 2:
                out.append(y * cards.WIDTH + x)
    return out


class Pictures(unittest.TestCase):
    def test_golden(self):
        hidden = outside_panel()
        for name, scenario in fx.scenarios().items():
            with self.subTest(name):
                watch = cards.play(scenario)
                pixels = memoryview(watch.pixels()).cast("H")
                self.assertEqual({pixels[i] for i in hidden}, {pixels[0]}, "something reaches into a round corner")
                picture, path = watch.picture(), GOLDEN / f"{name}.png"
                if BLESS:
                    picture.save(path, optimize=True)
                golden = Image.open(path).convert("RGBA")
                self.assertIsNone(ImageChops.difference(picture, golden).getbbox(alpha_only=False))

    def test_nothing_is_cut_in_ordinary_cards(self):
        for skin in (0, 1):
            for name in fx.SAMPLES:
                ops = cards.describe(fx.card(name, skin=skin))["ops"]
                self.assertEqual([o["text"] for o in ops if o["op"] == "text" and "…" in o["text"]], [], name)

    def test_contrast(self):
        source = (ROOT / "fw/openform-cards/src/tokens.rs").read_text()

        def light(value: int, dim: bool) -> float:
            v = (value >> 8 & 0xF800) | (value >> 5 & 0x07E0) | (value >> 3 & 0x001F)
            if dim:
                v -= (v >> 2) & 0x39E7
            channels = ((v >> 11) / 31, (v >> 5 & 63) / 63, (v & 31) / 31)
            lin = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in channels]
            return 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]

        skins = re.findall(r"Skin \{\n(.*?)\n    \},", source, re.S)
        self.assertEqual(len(skins), 2)
        for body in skins:
            c = {k: int(v, 16) for k, v in re.findall(r"(\w+): rgb\(0x(\w+)\)", body)}
            pairs = [("text", "bg"), ("muted", "bg"), ("accent", "bg"), ("on_accent", "accent"),
                     ("on_warn", "warn")]
            for fg, bg in pairs:
                for dim in (False, True):
                    if dim and fg in ("on_warn", "on_accent"):
                        continue
                    a, b = sorted((light(c[fg], dim), light(c[bg], dim)), reverse=True)
                    self.assertGreaterEqual((a + 0.05) / (b + 0.05), 4.5, (fg, bg, dim))


class Packets(unittest.TestCase):
    def test_vectors(self):
        path = GOLDEN / "vectors.json"
        stored = json.loads(bless_or_read(path, json.dumps(fx.vectors(), indent=1, ensure_ascii=False) + "\n"))
        self.assertGreaterEqual(sum(v["result"] == "ok" for v in stored), 12)
        self.assertGreaterEqual(sum(v["result"] != "ok" for v in stored), 12)
        for v in stored:
            with self.subTest(v["name"]):
                watch = cards.Watch()
                for hexed in v["before"]:
                    self.assertEqual(watch.receive(bytes.fromhex(hexed)), "ok")
                before = watch.pixels()
                data = bytes.fromhex(v["packet"])
                ack = watch.ack(data)
                self.assertEqual(ack.hex(), v["ack"])
                self.assertEqual(cards.reason(ack[5]), v["result"])
                if v["result"] == "ok":
                    self.assertEqual(cards.describe(data), v["decoded"])
                else:
                    self.assertEqual(watch.pixels(), before, "a rejected packet changed the picture")

    def test_random_geometry_draws_without_a_fault(self):
        rng = random.Random(3)

        def u(low: int, high: int) -> int:
            return rng.choice((low, high, rng.randrange(low, high + 1), rng.randrange(low, high + 1)))

        watch = cards.Watch()
        drawn = {"line": 0, "arc": 0, "rect": 0, "text": 0}
        for revision in range(1, 4000):
            kind = rng.choice(tuple(drawn))
            colour = rng.randrange(65536)
            body = {
                "line": lambda: fx.line(u(44, 366), u(88, 440), u(44, 366), u(88, 440), colour, u(2, 64)),
                "arc": lambda: fx.arc(u(176, 234), u(232, 296), u(2, 165), u(0, 359), u(0, 360), colour, u(2, 64)),
                "rect": lambda: fx.rect(u(44, 200), u(88, 240), u(1, 166), u(1, 200), colour, u(0, 255)),
                "text": lambda: fx.text(u(44, 200), u(88, 240), u(1, 166), u(38, 200), size=u(0, 2),
                                        value="Wg " * u(0, 60)),
            }[kind]()
            if watch.receive(fx.packet(body, revision=revision)) == "ok":
                drawn[kind] += 1
                watch.pixels()
        self.assertTrue(all(n > 50 for n in drawn.values()), drawn)

    def test_every_truncation_and_extension_is_rejected(self):
        watch = cards.Watch()
        self.assertEqual(watch.receive(fx.card("player")), "ok")
        before = watch.pixels()
        newer = fx.card("lamp", revision=2)
        for data in [newer[:n] for n in range(len(newer))] + [newer + b"\0", newer + newer]:
            self.assertNotEqual(watch.receive(data), "ok", data.hex())
        self.assertEqual(watch.pixels(), before)

    def test_delta_equals_the_full_packet(self):
        a, b = cards.Watch(), cards.Watch()
        a.receive(fx.packet(fx.rect() + fx.text(value="eins"), revision=1))
        self.assertEqual(a.receive(fx.packet(fx.indexed(1, fx.text(value="zweiundzwanzig")), kind=2, revision=2,
                                             base=1)), "ok")
        b.receive(fx.packet(fx.rect() + fx.text(value="zweiundzwanzig"), revision=2))
        self.assertEqual(a.pixels(), b.pixels())

    def test_the_compiler_only_makes_valid_packets(self):
        rng = random.Random(1)
        words = ["a", "Ü", "Donaudampfschifffahrt", "…", "€", "𝄞", " ", "und", "1", "W" * 30]

        def text() -> str:
            return " ".join(rng.choice(words) for _ in range(rng.randrange(30)))

        for _ in range(600):
            number = lambda: rng.choice((0, 1, 99, 3600, 359999, 2**32 - 1))
            step = rng.choice(("", "tracks", 15, 255))
            kind, *fields = rng.choice((
                ("clock", text(), text(), text(), text()),
                ("lamp", text(), rng.randrange(2), rng.randrange(256)),
                ("player", text(), text(), 1, rng.choice(("", f"{number()}/{number()}")), step),
                ("timer", text(), text(), 0, number(), number()),
                ("recipe", text(), text(), 1, number()),
                ("value", text(), text(), text()),
            ))
            skin = rng.randrange(2)
            data = cards.compose(kind, *fields, skin=skin)
            self.assertLessEqual(len(data), cards.MAX_PACKET)
            self.assertEqual(cards.Watch(skin).receive(data), "ok", (kind, fields, cards.describe(data)))

    def test_fuzz(self):
        rng = random.Random(52)
        seeds = [bytes.fromhex(v["packet"]) for v in fx.vectors()]
        watch = cards.Watch()
        accepted = 0
        for i in range(40_000):
            data = bytearray(rng.choice(seeds))
            for _ in range(rng.choice((1, 1, 2, 4, 9))):
                what = rng.randrange(5)
                if what == 0 and data:
                    data[rng.randrange(len(data))] = rng.randrange(256)
                elif what == 1 and data:
                    data[rng.randrange(len(data))] ^= 1 << rng.randrange(8)
                elif what == 2:
                    del data[rng.randrange(len(data) + 1):]
                elif what == 3:
                    data += rng.randbytes(rng.randrange(8))
                elif len(data) >= 12:
                    at = rng.randrange(12, len(data) + 1)
                    data[at:at] = rng.choice(seeds)[12:]
                    del data[240:]
            if len(data) >= 12 and rng.random() < 0.8:
                data[10:12] = (len(data) - 12).to_bytes(2, "little")
            accepted += watch.receive(bytes(data)) == "ok"
            if i % 7 == 0:
                watch.touch(rng.randrange(3), rng.randrange(-500, 900), rng.randrange(-500, 900))
            if i % 101 == 0:
                watch.link(rng.random() < 0.8)
                watch.tick(rng.choice((100, 100_000, 2**32 - 1)))
                watch.pixels()
        self.assertGreater(accepted, 1000, "the fuzzer no longer gets past the checks")


class Deck(unittest.TestCase):
    def setUp(self):
        self.watch = cards.Watch()
        for i, name in enumerate(("lamp", "player"), 1):
            self.assertEqual(self.watch.receive(fx.card(name, surface_id=i, revision=7, ttl=10)), "ok")

    def test_tap_drag_and_swipe(self):
        tap = self.watch.gesture((205, 250))
        self.assertEqual(tap["buzz"], 160)
        self.assertEqual(tap["event"], {"surface_id": 1, "action_id": 1, "gesture": 1, "value": 0, "revision": 7,
                                        "frame": "c100010101000700"})
        self.assertEqual(self.watch.gesture((205, 300), (210, 180))["event"]["value"], 3)
        self.assertEqual(self.watch.gesture((205, 200), (205, 290))["event"]["value"], -2)
        self.assertIsNone(self.watch.gesture((300, 250), (80, 250))["event"])
        self.assertEqual(self.watch.gesture((50, 296))["event"]["action_id"], 2)
        self.assertIsNone(self.watch.gesture((205, 296), (205, 340))["event"], "a slipped finger is no tap")
        self.watch.gesture((80, 250), (300, 250))
        self.assertEqual(self.watch.gesture((205, 250))["event"]["surface_id"], 1)

    def test_offline_and_expired_send_nothing(self):
        self.watch.link(False)
        self.assertEqual(self.watch.gesture((205, 250)), {"redraw": False, "buzz": 0, "event": None})
        self.watch.link(True)
        self.assertFalse(self.watch.tick(9_999))
        self.assertTrue(self.watch.tick(1))
        self.assertIsNone(self.watch.gesture((205, 250))["event"])
        self.assertEqual(self.watch.receive(fx.packet(fx.indexed(0, fx.rect()), kind=2, revision=8, base=7)),
                         "base-revision")

    def test_a_new_packet_cancels_the_press(self):
        self.watch.touch(cards.DOWN, 205, 250)
        self.watch.receive(fx.card("lamp", revision=8))
        self.assertIsNone(self.watch.touch(cards.UP, 205, 250)["event"])

    def test_eight_surfaces_then_full_until_one_is_free(self):
        for i in range(3, 9):
            self.assertEqual(self.watch.receive(fx.card("value", surface_id=i)), "ok")
        self.assertEqual(self.watch.receive(fx.card("value", surface_id=9)), "deck-full")
        self.watch.receive(fx.packet(kind=4, surface_id=3, ttl=0))
        self.assertEqual(self.watch.receive(fx.card("value", surface_id=9)), "ok")


class WatchBuild(unittest.TestCase):
    def test_app_fits_its_slot(self):
        objcopy = shutil.which("llvm-objcopy") or shutil.which("arm-none-eabi-objcopy")
        if not objcopy or not shutil.which("cargo"):
            self.skipTest("cargo or objcopy missing")
        subprocess.run(["cargo", "build", "--offline", "--release", "-j4", "-p", "openform-cards"],
                       cwd=ROOT / "fw", check=True, capture_output=True)
        elf = ROOT / "fw/target/thumbv7em-none-eabi/release/openform-cards"
        flat = cards.BUILD / "openform-cards.bin"
        cards.BUILD.mkdir(parents=True, exist_ok=True)
        subprocess.run([objcopy, "-O", "binary", "--set-section-flags", ".data=alloc,load,contents", elf, flat],
                       check=True)
        image, linked = flat.read_bytes(), elf.read_bytes()
        packed = package.pack(image, name="Openform Cards", version=1, entry=package.check_elf(image, linked),
                              relocs=package.relocations(linked), abi_minor=4, model="wp2")
        print(f"openform-cards: image {len(image)} B of {package.APP_SIZE}, package {len(packed)} B")
        self.assertLessEqual(len(image), package.APP_SIZE)
        self.assertEqual(package.parse(packed).name, "Openform Cards")


if __name__ == "__main__":
    unittest.main()
