"""Cinder's interactive back swipe (docs/recon.md "Cinder: interactive back swipe"): a right drag from the left edge
moves the stock view with the finger; let go short of 130 px it slides back, past it the view slides out and the
stock back key pops it, once. A right swipe from mid-screen still pops at once (the stock path), and the face's card
pages keep their own drag. Needs target/cinder/app-wp2.bin (scripts/build-fw cinder). Frames go to runs/cinder-swipe/."""
import re
import unittest
from unittest import skipUnless

from tests.e2e import harness
from tests.test_demo_e2e import save_png
from wp2apps import firmware, paths

OUT = paths.ROOT / "runs" / "cinder-swipe"
STATE, X, BACKS = harness.STUB_RAM + 0xBFA, harness.STUB_RAM + 0xBFE, harness.STUB_RAM + 0xC00  # StubRam swipe_*
CLOCK_VIEW, SETTINGS_VIEW, APP_VIEW = 16, 0x44, 0xA0  # Settings > App view (y 290)


def drag(emu, xs, *, frame=None):
    """Finger down at xs[0], through the rest, up at the last; `frame`: a png of the screen before the lift."""
    emu.send(*(f"t 1 {x} 233" for x in xs), pause=1)
    if frame:
        save_png(OUT / frame, *emu.frame())
    emu.send(f"t 0 {xs[-1]} 233", pause=3)


SHORT = (20, 40, 60, 80, 100)
LONG = (20, 40, 60, 90, 130, 170, 210, 250)


@skipUnless(harness.E2E, "set WP2_E2E=1 (needs the emulator and gdb)")
class CinderSwipeTest(unittest.TestCase):
    def test_back_swipe_follows_the_finger(self):
        OUT.mkdir(parents=True, exist_ok=True)
        nor = firmware.stage_nor(harness.stock_nor(), (paths.ROOT / "target/cinder/app-wp2.bin").read_bytes())
        with harness.Emu("cinder-swipe", nor=nor) as emu:
            emu.wait_uart("launcher enter", 400)
            emu.keep_awake()
            emu.call(harness.OPEN_VIEW, SETTINGS_VIEW, 0)
            emu.sleep(2)
            emu.send("t 1 233 290", "t 0 233 290", pause=3)
            self.assertEqual(harness.focused(emu), APP_VIEW)

            def backs():
                return harness.u32(emu, BACKS)

            # short: the view follows, then slides back; nothing pops
            mark = len(emu.uart())
            drag(emu, SHORT, frame="short-mid.png")
            save_png(OUT / "short-after.png", *emu.frame())
            self.assertEqual(harness.focused(emu), APP_VIEW)
            self.assertEqual(emu.peek(STATE, 1), b"\0")
            self.assertEqual(emu.peek(X, 2), b"\0\0", "back at its place")
            self.assertNotIn("view_stack: jump", emu.uart()[mark:])
            self.assertEqual(backs(), 0)

            # long: out and one pop, App view -> Settings, then Settings -> the face
            for at, to in ((APP_VIEW, SETTINGS_VIEW), (SETTINGS_VIEW, CLOCK_VIEW)):
                with self.subTest(view=at):
                    mark, before = len(emu.uart()), backs()
                    drag(emu, LONG, frame=f"long-mid-{at:#x}.png")
                    self.assertEqual(re.findall(r"view_stack: jump (\d+) -> (\d+)", emu.uart()[mark:]),
                                     [(str(at), str(to))])
                    self.assertEqual(harness.focused(emu), to)
                    self.assertEqual(backs(), before + 1)
                    save_png(OUT / f"long-after-{at:#x}.png", *emu.frame())

            # a right swipe from mid-screen is the stock's: it pops at once, without the slide
            emu.call(harness.OPEN_VIEW, SETTINGS_VIEW, 0)
            emu.sleep(2)
            mark, before = len(emu.uart()), backs()
            harness.swipe(emu, 150, 233, 450, 233, steps=3, pause=3)
            self.assertEqual(re.findall(r"view_stack: jump (\d+) -> (\d+)", emu.uart()[mark:]),
                             [(str(SETTINGS_VIEW), str(CLOCK_VIEW))])
            self.assertEqual(backs(), before)

            # the face's pages keep their drag: left to the first card, then right from the edge back to the face
            harness.swipe(emu, 420, 233, 40, 233, steps=4)
            self.assertNotEqual(harness.focused(emu), CLOCK_VIEW)
            drag(emu, LONG)
            self.assertEqual(harness.focused(emu), CLOCK_VIEW)
            self.assertEqual(backs(), before)

            # the app list itself: back to the face
            emu.send("c 1", "c 0", pause=3)
            self.assertEqual(harness.focused(emu), harness.APPLIST_VIEW)
            drag(emu, LONG, frame="long-mid-list.png")
            self.assertEqual(harness.focused(emu), CLOCK_VIEW)
            self.assertEqual(backs(), before + 1)

            uart = emu.uart()
            self.assertNotIn("FATAL", uart.upper())
            self.assertEqual(uart.count("*** Booting Zephyr"), 1, "guest rebooted")


if __name__ == "__main__":
    unittest.main()
