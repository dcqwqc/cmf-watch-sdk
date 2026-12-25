"""Wp1Api 1.3 and 1.4 (raw touch, mailbox, BLE stream, saved file) and OpenForm Canvas.

Host tests need nothing. The QEMU tests boot the patched 11.0.0.57 like test_wp1_stub_e2e and drive the canvas with
injected touches. The emulator has no BLE link, so gdb marks the session connected and stands in for
`wewear_ble_send_data`: it prints each frame the app hands to the stock firmware and returns 0.
"""

from __future__ import annotations

import asyncio
import math
from pathlib import Path
import re
import struct
import subprocess
import tempfile
import time
import unittest

from PIL import Image

from tests import test_wp1_stub_e2e as e2e
from wp2apps import firmware as fw, link, wp1, wp1_canvas as cv

CANVAS_PKG = e2e.ROOT / "target/wp1/openform-canvas.wp2app"
WEWEAR_SESSION = 0x18027EF4
BLE_SEND_DATA = 0x10088F28
KEY_VIEW_IDS = 0x1593D2  # u16[32]: the views the stock launcher forwards keys to


class FakeGatt:
    """A watch behind a host that delivers every notification twice, as BlueZ does with the D395."""

    def __init__(self):
        self.files = {}
        self.inflight = 0
        self.fail_once = {448}

    async def subscribe(self, uuid, callback):
        if uuid == link.CMD_N:
            self.notify = callback

    async def write(self, _uuid, data, response=True):
        _, n, c1, seq, _, c2 = link.HEADER.unpack_from(data)
        body = data[link.HEADER.size:]
        assert n == len(body) and self.inflight == 0, "a request overtook the one before it"
        self.inflight += 1
        asyncio.get_running_loop().call_later(0.002, self.answer, c1, seq, c2, body)

    def answer(self, c1, seq, c2, body):
        self.inflight -= 1
        slot, flags, off = struct.unpack_from("<BBI", body)
        status = 0
        if off in self.fail_once:
            self.fail_once.remove(off)
            status = 0xFB
        else:
            old = b"" if flags & 1 else self.files[slot]
            self.files[slot] = old[:off] + body[6:]
        reply = link.HEADER.pack(link.HEAD, 4, c1, seq, 1, c2) + b"WP1" + bytes([status])
        self.notify(reply)
        self.notify(reply)


class Wp1HostTest(unittest.TestCase):
    def test_push_survives_doubled_notifications_and_a_failed_chunk(self):
        async def run():
            gatt = FakeGatt()
            client = wp1.Wp1BleClient(gatt)
            await client.attach()
            client.chunk_size = 224
            data = bytes(range(256)) * 5
            await client.push(1, data, validate_package=False)
            self.assertEqual(gatt.files[1], data)
        asyncio.run(run())

    def test_unsolicited_frames_are_events_not_replies(self):
        async def run():
            client = wp1.Wp1BleClient(FakeGatt())
            await client.attach()
            frame = wp1.frame_wp1(wp1.CMD_MSG, b"WP1M" + b"\x01\x03\x05\x00\x02", seq=0)
            client._feed(frame[:7])
            client._feed(frame[7:])
            self.assertTrue(client.replies.empty())
            self.assertEqual(cv.decode(client.events.get_nowait()), cv.Event(5, "cleared"))
        asyncio.run(run())

    def test_canvas_codec(self):
        raw = struct.pack("<BBHII", 1, 1, 9, 409 | 501 << 12 | 1 << 24, 0)
        self.assertEqual(cv.decode(raw), cv.Touch(9, (cv.Point(409, 501, "down"), cv.Point(0, 0, "up"))))
        self.assertEqual(cv.decode(bytes([1, 2, 1, 0, 7, 0, 3, 1])), cv.Ack(1, 7, 3, True))
        self.assertEqual(cv.decode(bytes([1, 4, 3, 0, 0x49, 0xFA, 10])), cv.Pen(3, 0xFA49, 10))
        self.assertEqual(cv.rgb("#ffffff"), 0xFFFF)
        self.assertEqual(cv.parse_command("dot 10 20 5 #ff0000".split()), (cv.dot(10, 20, 5, 0xF800),))
        for bad in (b"", b"\x02\x01\x00\x00", b"\x01\x01\x00\x00\x01"):
            with self.assertRaises(ValueError):
                cv.decode(bad)
        for ops in cv.DEMO:
            cv.packet(1, *ops)


class Wp1CanvasE2eTest(unittest.TestCase):
    setUpClass = classmethod(e2e.Wp1StubE2eTest.setUpClass.__func__)
    _start_qemu = e2e.Wp1StubE2eTest._start_qemu
    _open_wp1_via_applist = e2e.Wp1StubE2eTest._open_wp1_via_applist

    def setUp(self):
        if not CANVAS_PKG.is_file() or not self.gdb:
            self.skipTest("openform-canvas.wp2app or gdb missing")
        tmp = tempfile.TemporaryDirectory(prefix="wp1-canvas-")
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)

    def boot(self, tag, extra=None, patched_app=None):
        port = e2e._free_tcp_port()
        files = {"WP1LOAD.BIN": self.loader_pkg.read_bytes(), "WP1A00.BIN": CANVAS_PKG.read_bytes(), **(extra or {})}
        proc, self.frame, self.input, self.motor, self.uart = self._start_qemu(
            self.tmp, files, tag, gdb_port=port, patched_app=patched_app)
        self.addCleanup(proc.wait)
        self.addCleanup(proc.terminate)
        self.addCleanup(proc.stderr.close)
        self._open_wp1_via_applist(self.frame, self.input, self.uart, tag)
        self.tag = tag
        self.log = self.tmp / "gdb.log"
        cmds = self.tmp / "trace.gdb"
        cmds.write_text(f"""set pagination off
set architecture armv7e-m
target remote 127.0.0.1:{port}
set $s = *(unsigned int *){WEWEAR_SESSION:#x}
printf "SESSION %08x flags %02x stream %08x\\n", $s, *(unsigned char *)($s + 4), *(unsigned int *)($s + 0x18)
set *(unsigned char *)($s + 4) = *(unsigned char *)($s + 4) | 1
hbreak *{BLE_SEND_DATA:#x}
commands
silent
printf "FRAME %d\\n", $r1
x/80xb $r0
set $r0 = 0
set $pc = $lr
continue
end
continue
""")
        self.gdb_out = self.log.open("w")
        self.addCleanup(self.gdb_out.close)
        gdb = subprocess.Popen([self.gdb, "--batch", "-x", str(cmds)], stdout=self.gdb_out, stderr=subprocess.STDOUT)
        self.addCleanup(gdb.wait)
        self.addCleanup(gdb.kill)
        self.assertTrue(e2e._wait_for(lambda: "SESSION" in self.log.read_text(), 10), self.log.read_text())
        time.sleep(0.5)
        e2e._send_tap(self.input, 205, 154)

    def packets(self):
        out = []
        for part in self.log.read_text().split("FRAME ")[1:]:
            n = int(part.split()[0])
            raw = bytes(int(v, 16) for v in re.findall(r"\t0x([0-9a-f]{2})\b", part))
            if len(raw) < 80:  # still being written
                break
            head, body = raw[:11], raw[11:n]
            magic, length, c1, seq, one, c2 = link.HEADER.unpack(head)
            if (c1, c2) != (link.SYSTEM, wp1.CMD_MSG):
                continue
            self.assertEqual((magic, length, seq, one, body[:4]), (link.HEAD, n - 11, 0, 1, b"WP1M"))
            out.append(cv.decode(body[4:]))
        return out

    def points(self):
        return [p for m in self.packets() if isinstance(m, cv.Touch) for p in m.points]

    def wait(self, predicate, what, timeout=10):
        self.assertTrue(e2e._wait_for(predicate, timeout),
                        f"{what}\n{self.log.read_text()[-1500:]}\n{e2e._read_text(self.uart)[-1200:]}")

    def drag(self, *path, step=0.06):
        for x, y in path:
            with self.input.open("a") as f:
                f.write(f"touch {x} {y} 1\n")
            time.sleep(step)
        with self.input.open("a") as f:
            f.write(f"touch {path[-1][0]} {path[-1][1]} 0\n")

    def shot(self, name):
        time.sleep(0.5)
        with Image.open(self.frame) as im:
            im = im.convert("RGB")
        im.save(e2e.ARTIFACT_DIR / f"{self.tag}-{name}.png")
        return im

    def tap(self, at):
        e2e._send_tap(self.input, *at)
        time.sleep(0.3)

    def assertPage(self, im, box, msg):
        """Nothing but black, the dot that opens the tray aside."""
        im = im.copy()
        im.paste((0, 0, 0), (188, 463, 222, 497))
        self.assertEqual(im.crop(box).getcolors(), [((box[2] - box[0]) * (box[3] - box[1]), (0, 0, 0))], msg)

    def healthy(self):
        uart = e2e._read_text(self.uart)
        for bad in ("ZEPHYR FATAL", "MllcFailedHook"):
            self.assertNotIn(bad, uart)

    def test_strokes_stream_and_host_packets_draw(self):
        host = cv.packet(77, cv.rect(40, 300, 100, 60, 0xF800), cv.dot(300, 330, 20, 0x001F), cv.text("HI LEVI"),
                         cv.OUTBOX, cv.HELLO)
        self.boot("canvas", {"WP1MSG.IN": host})
        self.wait(lambda: any(isinstance(m, cv.Ack) for m in self.packets()), "host packet not acknowledged")
        got = self.packets()
        self.assertEqual(got[0], cv.Event(1, "ready", (410, 502)))
        ack = next(m for m in got if isinstance(m, cv.Ack))
        self.assertEqual((ack.host_seq, ack.done, ack.ok), (77, 5, True))
        im = self.shot("03-host")
        self.assertGreater(im.getpixel((90, 330))[0], 120)
        self.assertGreater(im.getpixel((300, 330))[2], 120)
        self.assertEqual(im.getpixel((205, 200)), (0, 0, 0))
        self.assertTrue(any(im.getpixel((x, y))[0] > 60 for x in range(120, 290) for y in range(24, 68)), "no status text")

        # Right, down and left again: the right swipe is what makes stock views go back.
        path = [(60 + 20 * i, 120) for i in range(14)] + [(320, 120 + 20 * i) for i in range(1, 7)] + [(200, 240), (100, 240)]
        self.drag(*path)
        self.wait(lambda: self.points() and self.points()[-1].state == "up", "no release streamed")
        points = self.points()
        self.assertEqual((points[0].state, points[0].x, points[0].y), ("down", 60, 120))
        self.assertEqual((points[-1].x, points[-1].y), (100, 240))
        self.assertEqual({p.state for p in points[1:-1]}, {"move"})
        self.assertTrue({(p.x, p.y) for p in points} <= set(path), "streamed a point that was never touched")
        self.assertGreater(len(points), 10)
        im = self.shot("04-stroke")
        for x, y in ((60, 120), (200, 120), (320, 180), (150, 240)):
            self.assertGreater(im.getpixel((x, y))[1], 100, f"no ink at {x},{y}")
        self.assertNotIn("view 240 deleted", e2e._read_text(self.uart))

        # The packets are numbered without a gap, so a host can tell what it missed.
        seqs = [m.seq for m in self.packets()]
        self.assertEqual(seqs, list(range(1, len(seqs) + 1)))

        # A finger that rests in place clears; it doesn't count as a stroke.
        with self.input.open("a") as f:
            f.write("touch 205 250 1\n")
        for i in range(14):  # a real finger never keeps quite still
            time.sleep(0.05)
            with self.input.open("a") as f:
                f.write(f"touch {205 + i % 3 * 3} {250 - i % 2 * 5} 1\n")
        self.wait(lambda: any(isinstance(m, cv.Event) and m.name == "cleared" for m in self.packets()), "hold did not clear")
        with self.input.open("a") as f:
            f.write("touch 205 250 0\n")
        self.assertPage(self.shot("05-cleared"), (0, 0, 410, 502), "not cleared")

        # Side button: the app says goodbye and the stock watch face comes back.
        e2e._send_button(self.input)
        self.wait(lambda: "view 240 deleted" in e2e._read_text(self.uart), "side button did not leave")
        self.wait(lambda: isinstance(self.packets()[-1], cv.Event) and self.packets()[-1].name == "exit", "no exit event")
        self.shot("06-watchface")
        self.healthy()

    def test_circle_is_round_and_side_button_leaves_where_keys_are_forwarded(self):
        """Stock 11.0.0.57 never forwards keys to 0x00F0. This image does, in place of one stock view."""
        app = bytearray(fw.patch_wp1((self.fixture / "app.bin").read_bytes(), self.stub_bin.read_bytes()))
        self.assertEqual(struct.unpack_from("<H", app, KEY_VIEW_IDS + 62)[0], 0x50)
        struct.pack_into("<H", app, KEY_VIEW_IDS + 62, fw.WP1_VIEW_ID)
        fw.fix_acth(app)
        self.boot("canvaskey", patched_app=bytes(app))
        self.wait(lambda: self.packets(), "canvas did not start")
        time.sleep(0.5)  # the launch is still finishing: a touch now gets lost
        # A fast circle arrives as a few distant points. Its ink has to be round, not an octagon: at the corners
        # straight lines would run 9 px outside this radius.
        turn = [(205 + 120 * math.cos(math.pi * i / 4), 260 + 120 * math.sin(math.pi * i / 4)) for i in range(11)]
        self.drag(*((round(x), round(y)) for x, y in turn))
        self.wait(lambda: self.points() and self.points()[-1].state == "up", "no stroke")
        im = self.shot("03-circle")
        for i in range(6, 78):
            a = math.pi * 2 * i / 72
            at = (round(205 + 111 * math.cos(a)), round(260 + 111 * math.sin(a)))
            self.assertGreater(im.getpixel(at)[1], 100, f"no ink at {i * 5} degrees")
        e2e._send_button(self.input)
        self.wait(lambda: self.packets()[-1] == cv.Event(self.packets()[-1].seq, "exit"), "the button did not leave the canvas")
        self.assertGreater(e2e._frame_stats(self.frame)["w"], 0)
        self.healthy()

    def test_tray_undo_eraser_and_saved_drawing(self):
        dot, beside = (205, 480), [(60 + 20 * i, 150) for i in range(15)]
        color = lambda i: (50 + 62 * i, 358)
        tool = lambda i: (50 + 62 * i, 438)
        self.boot("tray")
        self.wait(lambda: self.packets(), "canvas did not start")
        time.sleep(0.5)
        blank = self.shot("03-blank")
        self.assertPage(blank, (0, 0, 410, 502), "a new page is not black")
        self.assertGreater(blank.getpixel(dot)[1], 100, "no dot")

        self.tap(dot)
        self.assertNotEqual(self.shot("04-tray").getpixel((205, 400)), (0, 0, 0), "the tray did not open")
        self.tap(color(4))
        self.tap(tool(2))
        self.assertFalse(self.points(), "taps in the tray were streamed as drawing")
        im = self.shot("05-tray-red-thick")
        self.assertGreater(im.getpixel(color(4))[0], 120)

        # A stroke beside the tray closes it and draws with what was picked: red, 10 px to each side.
        self.drag(*beside)
        self.wait(lambda: self.points() and self.points()[-1].state == "up", "no stroke")
        self.assertEqual([(m.color, m.r) for m in self.packets() if isinstance(m, cv.Pen)], [(0xFA49, 10)])
        im = self.shot("06-red")
        for at in ((100, 150), (200, 143), (300, 157)):
            r, g, b = im.getpixel(at)
            self.assertTrue(r > 120 and g < 90, f"{at} is {(r, g, b)}")
        self.assertPage(im, (0, 200, 410, 502), "the tray stayed")

        # The eraser cuts a gap; undo closes it again, pixel for pixel.
        self.tap(dot)
        self.tap(tool(0))
        self.tap(tool(3))
        self.shot("07-tray-eraser")
        self.drag((200, 100), (200, 130), (200, 160), (200, 200))
        time.sleep(0.3)
        im2 = self.shot("08-erased")
        self.assertEqual(im2.getpixel((200, 150)), (0, 0, 0))
        self.assertGreater(im2.getpixel((150, 150))[0], 120)
        self.tap(dot)
        self.tap(tool(4))
        self.assertTrue(any(isinstance(m, cv.Event) and m.name == "undone" for m in self.packets()))
        self.assertEqual(self.shot("09-undone").crop((0, 0, 410, 300)).tobytes(), im.crop((0, 0, 410, 300)).tobytes())

        # Clear, then undo it.
        self.tap(tool(5))
        self.assertPage(self.shot("10-cleared"), (0, 0, 410, 502), "not cleared")
        self.tap(dot)
        self.tap(tool(4))
        self.tap(tool(3))  # back to the pen
        self.drag((60, 260), (90, 270), (120, 250))
        time.sleep(0.3)
        before = self.shot("11-before-leaving")
        self.assertGreater(before.getpixel((200, 150))[0], 120)

        # Leave with the side button and come back: the same picture.
        e2e._send_button(self.input)
        self.wait(lambda: "view 240 deleted" in e2e._read_text(self.uart), "side button did not leave")
        self.wait(lambda: isinstance(self.packets()[-1], cv.Event) and self.packets()[-1].name == "exit", "no exit event")
        time.sleep(1)
        self._open_wp1_via_applist(self.frame, self.input, self.uart, self.tag + "-again")
        e2e._send_tap(self.input, 205, 154)
        self.wait(lambda: isinstance(self.packets()[-1], cv.Event) and self.packets()[-1].name == "ready", "no second start")
        time.sleep(0.5)
        self.assertEqual(self.shot("12-back").tobytes(), before.tobytes(), "the drawing came back different")
        self.healthy()

    @staticmethod
    def saved(words, tools=1 | 1 << 8):
        h = 0x811C9DC5
        for w in words:
            h = (h ^ w) * 0x01000193 & 0xFFFFFFFF
            h = (h << 5 | h >> 27) & 0xFFFFFFFF
        return struct.pack(f"<4sIII{len(words)}I", b"INK1", len(words), h, tools, *words)

    def test_full_page_opens_refuses_ink_and_can_be_cleared(self):
        words = []
        while len(words) < 8192:  # strokes of 32 words all over the page, the last one ends exactly at the limit
            i = len(words) // 32
            y = 90 + i * 7 % 340
            words.append(1 << 31 | 2 << 16 | 0x5F17)
            words += [20 + (i * 13 + k * 12) % 370 | (y + k % 3 * 6) << 12 for k in range(31)]
        self.boot("full", {"WP1D00.DAT": self.saved(words)})
        self.wait(lambda: self.packets(), "a full page did not open", timeout=20)
        time.sleep(1)
        im = self.shot("03-full")
        self.assertGreater(sum(n for n, c in im.getcolors(250000) if c[1] > 100), 5000, "the saved drawing is missing")
        self.drag((100, 60), (200, 60), (300, 60))
        time.sleep(0.5)
        self.assertFalse(self.points(), "drew on a full page")
        self.assertTrue(any(self.shot("04-refused").getpixel((x, y))[0] > 60 for x in range(80, 330) for y in range(24, 68)),
                        "does not say the page is full")
        self.tap((205, 480))
        self.tap((360, 438))
        self.assertPage(self.shot("05-cleared"), (0, 0, 410, 502), "not cleared")
        self.drag((100, 160), (200, 160), (300, 160))
        self.wait(lambda: self.points() and self.points()[-1].state == "up", "no ink after clearing")
        self.assertGreater(self.shot("06-ink").getpixel((200, 160))[1], 100)
        self.healthy()

    def test_damaged_save_opens_as_a_new_page(self):
        good = self.saved([1 << 31 | 4 << 16 | 0xFFFF, 100 | 200 << 12, 300 | 200 << 12])
        self.boot("damaged", {"WP1D00.DAT": good[:-3] + b"\x55" + good[-2:]})
        self.wait(lambda: self.packets(), "canvas did not start")
        time.sleep(0.5)
        self.assertPage(self.shot("03-new"), (0, 0, 410, 502), "a damaged save was drawn")
        self.healthy()


if __name__ == "__main__":
    unittest.main()
