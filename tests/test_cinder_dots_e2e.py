"""Cinder's page dots (docs/recon.md "Page dots"): a drag between the face and its card pages shows them at 6 o'clock,
they stay about 2 s after the pages rest, then fade and give their memory back; the control centre over the face shows
none. Needs target/cinder/app-wp2.bin (scripts/build-fw cinder). Frames go to runs/cinder-dots/."""
import re
import unittest
from unittest import skipUnless

from tests.e2e import harness
from tests.test_demo_e2e import save_png
from wp2apps import firmware, paths

OUT = paths.ROOT / "runs" / "cinder-dots"
DOTS, BLOCK = harness.STUB_RAM + 0xD00, harness.STUB_RAM + 0xD14  # StubRam dots (alpha at +12), dots_block
CLOCK_VIEW, FIRST_CARD, LAST_CARD = 16, 208, 209  # the stock's default card list


def spots(emu, name):
    """How bright the three dots' places are, left to right (the emulator's panel reads white as 160)."""
    w, h, px = emu.frame()
    save_png(OUT / f"{name}.png", *harness.round_panel(w, h, px))
    y = 233 + 222
    return [max(px[(y * w + x) * 3 + 1] for x in range(c - 1, c + 2)) for c in (213, 233, 253)]


@skipUnless(harness.E2E, "set WP2_E2E=1 (needs the emulator and gdb)")
class CinderDotsTest(unittest.TestCase):
    def test_dots_follow_the_pages(self):
        OUT.mkdir(parents=True, exist_ok=True)
        nor = firmware.stage_nor(harness.stock_nor(), (paths.ROOT / "target/cinder/app-wp2.bin").read_bytes())
        with harness.Emu("cinder-dots", nor=nor) as emu:
            emu.wait_uart("launcher enter", 400)
            emu.keep_awake()

            def shown():
                return emu.peek(DOTS + 12, 1)[0], harness.u32(emu, BLOCK) != 0

            def bright(which, name):
                got = spots(emu, name)
                self.assertGreater(got[which], 150, f"{name}: {got}")
                for i in {0, 1, 2} - {which}:
                    self.assertLess(got[i], 70, f"{name}: {got}")
                    self.assertGreater(got[i], 30, f"{name}: {got}")

            self.assertEqual(shown(), (0, False), "a face at rest")
            before, free = spots(emu, "0-face"), harness.settle(emu)[0]

            # half way: the finger holds the pages, the dots are there
            emu.send("t 1 420 233", "t 1 340 233", "t 1 260 233", "t 1 190 233", pause=0.5)
            self.assertEqual(shown(), (255, True))
            spots(emu, "1-drag")
            emu.send("t 1 100 233", "t 0 40 233", pause=1)
            self.assertEqual(harness.focused(emu), FIRST_CARD)
            bright(1, "2-first-card")
            emu.sleep(2.5)
            self.assertEqual(shown(), (0, False), "gone after the hold")
            self.assertLess(max(spots(emu, "3-gone")), 30, "off the panel")

            harness.swipe(emu, 420, 233, 40, 233, steps=4, pause=1)
            self.assertEqual(harness.focused(emu), LAST_CARD)
            bright(2, "4-last-card")
            # the list goes round: the next page is the face again
            harness.swipe(emu, 420, 233, 40, 233, steps=4, pause=1)
            self.assertEqual(harness.focused(emu), CLOCK_VIEW)
            bright(0, "5-face")
            emu.sleep(2.5)
            self.assertEqual(shown(), (0, False))
            self.assertEqual(spots(emu, "6-face"), before, "the face's own pixels again")
            self.assertEqual(harness.settle(emu)[0], free, "the memory is back")

            # the control centre and the app list are no pages; with the dots still on, they go at once
            harness.swipe(emu, 420, 233, 40, 233, steps=4, pause=0.2)
            self.assertEqual(shown(), (255, True))
            emu.send("c 1", "c 0", pause=1.5)
            harness.swipe(emu, 233, 40, 233, 420, steps=4, pause=1)
            spots(emu, "7-control-centre")
            self.assertEqual(shown(), (0, False))

            uart = emu.uart()
            self.assertNotIn("FATAL", uart.upper())
            self.assertEqual(uart.count("*** Booting Zephyr"), 1, "guest rebooted")
            print(re.findall(r"post fps \d+", uart)[-12:])


if __name__ == "__main__":
    unittest.main()
