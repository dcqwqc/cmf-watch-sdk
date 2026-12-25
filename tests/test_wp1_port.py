"""The whole OpenForm app on this machine: button, sealed link, pairing, declaration. No radio, no watch."""

from __future__ import annotations

import asyncio
import importlib.util
import json
import os
from pathlib import Path
import random
import re
import tempfile
import unittest
from unittest import mock

from PIL import Image, ImageChops

from tests import cards_fixtures as fx
from wp2apps import wp1_cards as cards, wp1_link as wl

ROOT = Path(__file__).resolve().parents[1]
CAPABILITY = ROOT.parents[1] / "platform/sdk/src/micro_surface/capability.rs"
CODE = "23456789ACEHKPTX2345"
KEY_ZONE = fx.packet(fx.zone(action=7, gestures=8), surface_id=3, revision=9)


def cell(symbol: str) -> tuple[int, int]:
    i = wl.SYMBOLS.index(symbol)
    return 37 + 84 * (i % 4) + 42, 136 + 72 * (i // 4) + 36


def type_code(port: cards.Port, code: str) -> list[bytes]:
    out = []
    for symbol in code:
        out += port.tap(*cell(symbol))
    return out


def pair(port: cards.Port, code: str = CODE) -> tuple[wl.HostLink, list[bytes], list[bytes]]:
    store = []
    host = wl.HostLink(code, store.append)
    assert port.message(host.pair_message()) == []
    return host, type_code(port, code), store


def opened(host: wl.HostLink, messages: list[bytes]) -> list[bytes]:
    return [frame for m in messages if (frame := host.open(m)) is not None]


class Button(unittest.TestCase):
    def setUp(self):
        self.port = cards.Port()
        self.port.alive()
        self.port.sent()

    def ready(self):
        self.assertTrue(self.port.key())
        self.port.tick(1000)
        self.port.sent()
        self.assertEqual(self.port.message(KEY_ZONE)[0][-1], 0)

    def actions(self, frames: list[bytes]) -> list[str]:
        return [f[2:].hex() for f in frames if f[0] == wl.ACTION]

    def test_short_press_is_a_key_event_with_the_revision_on_screen(self):
        self.ready()
        self.assertTrue(self.port.key())
        self.assertEqual(self.actions(self.port.sent()), [], "sent before a second press was ruled out")
        self.assertEqual(self.actions(self.port.tick(400)), [])
        self.assertEqual(self.actions(self.port.tick(100)), ["030704010900"])
        self.assertEqual(self.actions(self.port.tick(1000)), [], "sent twice")

    def test_the_revision_is_the_one_at_the_press(self):
        self.ready()
        self.port.key()
        self.port.message(fx.packet(fx.zone(action=7, gestures=8), surface_id=3, revision=10))
        self.assertEqual(self.actions(self.port.tick(500)), ["030704010900"])

    def test_double_press_leaves_and_sends_nothing(self):
        self.ready()
        self.assertTrue(self.port.key())
        self.port.tick(300)
        self.assertFalse(self.port.key())
        self.assertEqual(self.actions(self.port.sent() + self.port.tick(1000)), [])

    def test_double_press_leaves_while_loading_and_when_the_link_drops(self):
        self.assertTrue(self.port.key(), "nothing on screen yet, but a host is there")
        self.assertFalse(self.port.key())
        self.assertTrue(self.port.key())
        self.port.conditions(link=False)
        self.assertFalse(self.port.key())

    def test_short_press_leaves_without_a_host(self):
        self.port.conditions(link=False)
        self.assertFalse(self.port.key())

    def test_pairing_screen_is_left_with_one_press(self):
        self.port.message(wl.HostLink(CODE, lambda _: None).pair_message())
        self.assertFalse(self.port.key())

    def test_no_other_key_code_is_taken(self):
        for code in (0, 1, 0x02000001, 0x08000001, 0x10000001, 0x20000001, 0x40000001, 0x04000002):
            self.assertFalse(self.port.key(code), hex(code))
        self.assertEqual(self.port.sent(), [])

    def test_key_is_declared_only_once_the_firmware_delivered_one(self):
        self.assertEqual(self.port.message(KEY_ZONE)[0][-1], 16, "a key zone needs the key input")
        self.port.key()
        declared = [f for f in self.port.sent() if f[0] == wl.DECLARATION]
        self.assertIn("key", wl.declaration(declared[0])["profile"]["capabilities"]["input"])
        self.assertEqual(self.port.message(KEY_ZONE)[0][-1], 0)


class Link(unittest.TestCase):
    def test_pairing_then_both_directions(self):
        port = cards.Port()
        host, replies, _ = pair(port)
        self.assertTrue(all(m[0] == wl.SEALED for m in replies))
        self.assertEqual([f[0] for f in opened(host, replies)], [wl.ALIVE, wl.DECLARATION])
        ack = opened(host, port.message(host.seal(fx.card("lamp"))))
        self.assertEqual((ack[0][0], ack[0][-1]), (wl.ACK, 0))
        event = opened(host, port.tap(205, 250))
        self.assertEqual(event[0][2:].hex(), "010101000100")

    def test_nothing_secret_leaves_in_the_clear(self):
        port = cards.Port()
        host = wl.HostLink(CODE, lambda _: None)
        air = [host.pair_message()]
        port.message(air[0])
        air += type_code(port, CODE) + [host.seal(fx.card("clock"))]
        air += port.message(air[-1])
        state = port.state()
        for secret in (CODE.encode(), state[8:40], state[40:72], "Zahnärztin".encode()):
            self.assertFalse(any(secret in m for m in air))

    def test_unsealed_is_refused_once_paired(self):
        port = cards.Port()
        host, _, _ = pair(port)
        port.message(host.seal(fx.card("value")))
        before = port.pixels()
        other = wl.HostLink("2" * 20, lambda _: None)
        for data in (fx.card("lamp"), b"\xe0", b"\xe2", other.pair_message(), other.seal(fx.card("lamp")), b"", b"\xd0"):
            self.assertEqual(port.message(data), [], data.hex())
        self.assertEqual(port.pixels(), before)

    def test_replay_and_reorder_are_refused_also_after_a_restart(self):
        port = cards.Port()
        host, _, _ = pair(port)
        first, second = host.seal(fx.card("lamp")), host.seal(fx.card("value"))
        self.assertTrue(port.message(second))
        self.assertEqual(port.message(second) + port.message(first), [])
        for _ in range(3):
            port = cards.Port(port.state())
            self.assertEqual(port.message(first) + port.message(second), [])
            alive = opened(host, port.alive())
            self.assertEqual(alive[0][0], wl.ALIVE)
            self.assertTrue(port.message(host.seal(fx.card("lamp"))), "the host cannot catch up after a restart")

    def test_watch_counters_never_repeat_across_restarts(self):
        port = cards.Port()
        _, sent, _ = pair(port)
        for _ in range(4):
            for _ in range(50):
                sent += port.alive()
            port = cards.Port(port.state())
        counters = [m[1:5] for m in sent]
        self.assertEqual(len(counters), len(set(counters)))

    def test_flash_is_written_rarely_and_a_failed_write_stops_the_link(self):
        port = cards.Port()
        host, _, _ = pair(port)
        for revision in range(1, 201):
            self.assertTrue(port.message(host.seal(fx.card("lamp", revision=revision))))
        self.assertEqual(port.saves(), 1)
        port = cards.Port(port.state())
        port.conditions(flash=False)
        self.assertEqual(port.alive(), [], "a counter was used without being reserved")
        self.assertEqual(port.message(host.seal(fx.card("lamp"))), [])

    def test_host_refuses_replayed_events_also_after_its_restart(self):
        port = cards.Port()
        host, replies, store = pair(port)
        opened(host, replies)
        port.message(host.seal(fx.card("lamp")))
        event = port.tap(205, 250)
        self.assertEqual(len(opened(host, event)), 1)
        again = wl.HostLink.restore(store[-1], store.append)
        self.assertEqual(opened(host, event) + opened(again, event), [])
        port.sent()
        self.assertTrue(port.message(again.seal(fx.card("value"))))

    def test_wrong_code_changes_nothing_and_five_close_the_screen(self):
        port = cards.Port()
        blank = port.pixels()
        port.message(wl.HostLink(CODE, lambda _: None).pair_message())
        for _ in range(5):
            self.assertNotEqual(port.pixels(), blank)
            self.assertEqual(type_code(port, "3" * 20), [])
            self.assertEqual(port.buzz(), 255)
        self.assertEqual((port.pixels(), port.state()), (blank, b""))

    def test_delete_and_a_competing_pair_start(self):
        port = cards.Port()
        host = wl.HostLink(CODE, lambda _: None)
        port.message(host.pair_message())
        port.tap(*cell("X"))
        port.message(wl.HostLink("4" * 20, lambda _: None).pair_message())
        port.tap(205, 450)
        self.assertEqual([f[0] for f in opened(host, type_code(port, CODE))], [wl.ALIVE, wl.DECLARATION])

    def test_pairing_closes_by_itself(self):
        port = cards.Port()
        blank = port.pixels()
        port.message(wl.HostLink(CODE, lambda _: None).pair_message())
        port.tick(179_999)
        self.assertNotEqual(port.pixels(), blank)
        port.tick(1)
        self.assertEqual(port.pixels(), blank)

    def test_unpair_from_the_host_erases_the_key(self):
        port = cards.Port()
        host, _, _ = pair(port)
        port.message(host.seal(fx.card("lamp")))
        gone = opened(host, port.message(host.seal(bytes([wl.UNPAIR]))))
        self.assertEqual(gone[0][0], wl.UNPAIRED)
        self.assertEqual(port.state(), b"")
        self.assertEqual(port.message(host.seal(fx.card("lamp")))[0][-1], 3, "still opens the old key")

    def test_unpair_on_the_watch_needs_five_still_seconds_and_no_live_surface(self):
        port = cards.Port()
        host, _, _ = pair(port)
        port.touch(cards.DOWN, 200, 250)
        port.tick(4_900)
        port.touch(cards.UP, 200, 250)
        port.tick(4_900)
        self.assertTrue(port.state())
        port.message(host.seal(fx.card("value")))
        port.touch(cards.DOWN, 200, 250)
        port.tick(6_000)
        self.assertTrue(port.state(), "erased while a surface was live")
        port = cards.Port(port.state())
        port.touch(cards.DOWN, 200, 250)
        port.tick(5_000)
        self.assertEqual(port.state(), b"")

    def test_damaged_state_shows_nothing_and_can_be_paired_again(self):
        port = cards.Port()
        pair(port)
        state = port.state()
        rng = random.Random(4)
        for _ in range(300):
            bad = bytearray(state)
            bad[rng.randrange(len(bad))] ^= 1 << rng.randrange(8)
            broken = cards.Port(bytes(bad[:rng.choice((len(bad), rng.randrange(1, len(bad))))]))
            self.assertEqual(broken.message(fx.card("lamp")) + broken.alive(), [])
        host, replies, _ = pair(broken)
        self.assertTrue(opened(host, replies))

    def test_wiped_state_is_unpaired(self):
        self.assertTrue(cards.Port(bytes(84)).message(fx.card("lamp")))

    def test_fuzz_sealed(self):
        rng = random.Random(57)
        port = cards.Port()
        host, _, _ = pair(port)
        good = host.seal(fx.card("value"))
        self.assertTrue(port.message(good))
        shown, state = port.pixels(), port.state()
        fresh = [host.seal(fx.card(name, revision=2)) for name in fx.SAMPLES]
        fresh += [host.seal(bytes([wl.UNPAIR])), host.seal(bytes([wl.DECLARE])), good]
        for i in range(60_000):
            data = bytearray(rng.choice(fresh))
            original = bytes(data)
            for _ in range(rng.choice((1, 1, 2, 5))):
                what = rng.randrange(4)
                if what == 0 and data:
                    data[rng.randrange(len(data))] ^= 1 << rng.randrange(8)
                elif what == 1 and len(data) > 5:
                    data[1:5] = rng.randbytes(4)
                elif what == 2:
                    del data[rng.randrange(len(data) + 1):]
                else:
                    data += rng.randbytes(rng.randrange(1, 9))
            if bytes(data) == original:
                continue
            self.assertEqual(port.message(bytes(data[:240])), [], data.hex())
            if i % 5000 == 0:
                self.assertEqual((port.pixels(), port.state()), (shown, state))
        self.assertEqual((port.pixels(), port.state()), (shown, state))
        self.assertTrue(port.message(host.seal(fx.card("lamp", revision=3))), "the fuzz run broke the link")

    def test_fuzz_inside_the_seal_and_the_host_side(self):
        rng = random.Random(58)
        port = cards.Port()
        host, _, _ = pair(port)
        for _ in range(4_000):
            plain = bytes([rng.choice((1, 0xE0, 0xE1, rng.randrange(256)))]) + rng.randbytes(rng.randrange(219))
            if plain == bytes([wl.UNPAIR]):
                continue
            for reply in port.message(host.seal(plain)):
                bad = bytearray(reply)
                bad[rng.randrange(len(bad))] ^= 1 << rng.randrange(8)
                self.assertIsNone(host.open(bytes(bad)))
                self.assertIsNotNone(host.open(reply))


class OwnScreens(unittest.TestCase):
    def check(self, port: cards.Port, name: str):
        picture, path = port.picture(), ROOT / f"tests/fixtures/cards/{name}.png"
        if os.environ.get("OFC_BLESS"):
            picture.save(path, optimize=True)
        golden = Image.open(path).convert("RGBA")
        self.assertIsNone(ImageChops.difference(picture, golden).getbbox(alpha_only=False), name)

    def test_the_connection_sentence_and_the_code_screen(self):
        port = cards.Port()
        self.check(port, "unpaired")
        port.message(wl.HostLink(CODE, lambda _: None).pair_message())
        type_code(port, CODE[:6])
        self.check(port, "pairing")


class Phone:
    """The BLE client the pairing script uses, wired to the app, with the owner typing the code."""

    def __init__(self, port: cards.Port):
        self.port, self.events, self.opened = port, asyncio.Queue(), 0

    def hear(self, messages: list[bytes]):
        for message in messages:
            self.events.put_nowait(message)

    async def open_apps(self):
        self.opened += 1
        self.hear(self.port.alive())

    async def send_raw(self, data: bytes):
        self.hear(self.port.message(data))
        if data[0] == wl.PAIR:
            self.hear(type_code(self.port, CODE))


class PairingScript(unittest.TestCase):
    def setUp(self):
        spec = importlib.util.spec_from_file_location("openform_pair", ROOT / "scripts/openform-pair.py")
        self.script = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.script)
        self.script.ALREADY_OPEN_SECONDS = 0.01

    def test_pair_then_unpair_leaves_no_key_behind(self):
        port, said = cards.Port(), []
        phone = Phone(port)
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(wl, "new_code", lambda: CODE):
            path = Path(folder) / "link.json"
            asyncio.run(self.script.pair(phone, path, said.append))
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            self.assertEqual(json.loads(said[-1])["app_version"], 2)
            self.assertEqual(len(port.state()), 84)
            with self.assertRaises(SystemExit):
                port.alive()
                phone = Phone(port)
                asyncio.run(self.script.pair(phone, path, said.append))
            phone = Phone(port)
            asyncio.run(self.script.unpair(phone, path, said.append))
            self.assertEqual((port.state(), path.exists(), phone.opened), (b"", False, 1))


class Declaration(unittest.TestCase):
    def ask(self) -> dict:
        return wl.declaration(cards.Port().message(bytes([wl.DECLARE]))[0])

    def test_fields(self):
        rounded = json.loads((ROOT / "tests/fixtures/cards/surface-packet-v0.1.json").read_text())["profiles"]["rounded"]
        said = self.ask()
        want = rounded["capabilities"] | {"max_payload_bytes": 219, "sensors": [], "scalable_text": False}
        self.assertEqual(said["profile"], {"capabilities": want, "safe_area": rounded["safe_area"]})
        self.assertEqual({k: v for k, v in said.items() if k != "profile"},
                         {"battery_percent": 73, "charging": True, "app_version": 2, "firmware": "11.0.0.57"})

    def test_the_declared_payload_is_the_real_limit(self):
        port = cards.Port()
        host, _, _ = pair(port)
        limit = self.ask()["profile"]["capabilities"]["max_payload_bytes"]
        room = limit - 12 - 13
        self.assertEqual(opened(host, port.message(host.seal(fx.packet(fx.text(value="x" * room)))))[0][-1], 0)
        self.assertEqual(len(host.seal(fx.packet(fx.text(value="x" * room)))), 240)
        self.assertEqual(cards.reason(cards.Port().message(fx.packet(fx.text(value="x" * (room + 1))))[0][-1]), "too-long")

    def test_names_match_the_sdk(self):
        if not CAPABILITY.is_file():
            self.skipTest("the platform is not next to this checkout")
        source = CAPABILITY.read_text()

        def fields(name: str) -> set[str]:
            return set(re.findall(r"pub (\w+):", re.search(rf"pub struct {name} \{{(.*?)\n\}}", source, re.S)[1]))

        profile = self.ask()["profile"]
        self.assertEqual(set(profile), fields("ClientProfile"))
        self.assertEqual(set(profile["capabilities"]), fields("SurfaceCapabilities"))
        self.assertEqual(set(profile["safe_area"]), fields("SafeArea"))
        self.assertEqual(set(profile["capabilities"]["viewport"]), fields("SurfaceViewport"))


if __name__ == "__main__":
    unittest.main()
