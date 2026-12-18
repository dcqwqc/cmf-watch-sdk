"""The back swipe follows the finger (fw/wp2-loader/src/swipe.rs): a drag from the left rim moves the app's frame (image,
LVGL root, direct display) or the menu; a short one springs back and the app goes on, a long one goes back as the stock
back key would: to the menu (FMC) or, for an app started from the stock list, to that list (Cinder). What it goes back
to shows underneath while it moves (docs/recon.md "Back swipe: the previous screen underneath"): the menu behind the
app's frame, the stock app list under the loader's view (made by the swipe and kept by the pop). An app that owns
back keeps the stock swipe. Frames go to runs/swipe/; the composer's fps while a frame is held mid-drag is printed."""
import re
import unittest
from unittest import skipUnless

from tests.e2e import harness
from tests.e2e.netsim import netsim, paired_nor
from tests.test_demo_e2e import save_png
from tests.test_e2e import START, dismiss_popup
from wp2apps import firmware, paths

OUT = paths.ROOT / "runs" / "swipe"
RUNNING = START + 6
Y = 233


def running(emu):
    return emu.peek(RUNNING, 1) != b"\xff"


def press_drag(emu, x0, x1, steps=6):
    """Finger down at the rim and moved to x1, still down."""
    emu.send(*(f"t 1 {x0 + (x1 - x0) * i // steps} {Y}" for i in range(steps + 1)), pause=0.3)


def lit_columns(emu):
    """Leftmost and rightmost column with a lit pixel on the middle third of the panel's rows."""
    w, h, rgb = emu.frame()
    cols = [x for x in range(w) if any(max(rgb[(y * w + x) * 3:(y * w + x) * 3 + 3]) > 40 for y in range(h // 3, 2 * h // 3, 4))]
    return (cols[0], cols[-1]) if cols else (None, None)


def strip(emu, right):
    """The pixels of the strip 30..right-10, rows 120..340: what the frame uncovers."""
    w, h, px = emu.frame()
    return [px[(y * w + x) * 3:(y * w + x) * 3 + 3] for y in range(120, 340) for x in range(30, max(31, right - 10))]


def lit(emu, right):
    """Share of lit pixels (not black) in the strip."""
    px = strip(emu, right)
    return sum(1 for p in px if max(p) > 24) / len(px)


def changed(a, b):
    """Share of pixels that differ between two strips."""
    return sum(1 for p, q in zip(a, b) if max(abs(i - j) for i, j in zip(p, q)) > 24) / len(a)


def fps(emu, mark):
    return [int(n) for n in re.findall(r"post fps (\d+)", emu.uart()[mark:])]


@skipUnless(harness.E2E, "set WP2_E2E=1 (needs the emulator, netsimd and gdb)")
class SwipeBackTest(unittest.TestCase):
    def test_fmc_apps_and_menu(self):
        OUT.mkdir(parents=True, exist_ok=True)
        apps = ["hello", "lv-demo", "direct-cube"]  # the menu's three rows on screen
        with harness.installed(["loader", *apps], name="swipe") as (emu, port):
            dismiss_popup(emu)
            harness.ready(emu)
            harness.open_apps(emu)
            save_png(OUT / "menu.png", *emu.frame())
            for row, app in enumerate(apps):
                y = 180 + 128 * row  # wp2-loader menu.rs
                emu.send(f"t 1 200 {y}", f"t 0 200 {y}", pause=3)
                self.assertTrue(running(emu), f"{app} did not start")
                left, _ = lit_columns(emu)
                bare = strip(emu, 120)

                # short: the frame follows over the menu, then springs back and the menu goes; the app goes on
                press_drag(emu, 40, 160)
                save_png(OUT / f"{app}-short-mid.png", *harness.round_panel(*emu.frame()))
                self.assertGreater(changed(strip(emu, 120), bare), 0.05, f"{app}: no menu under the frame")
                emu.send(f"t 0 160 {Y}", pause=2)
                self.assertTrue(running(emu), f"{app}: a short drag ended it")
                self.assertLess(changed(strip(emu, 120), bare), 0.05, f"{app}: the menu stayed")
                if left is not None:
                    # the cube turns: its leftmost corner wanders a little
                    self.assertLess(abs(lit_columns(emu)[0] - left), 40, f"{app}: the frame did not come back")

                # held mid-drag for 3 s: the composer's fps while the frame is off 0
                mark = len(emu.uart())
                press_drag(emu, 40, 240)
                for i in range(24):
                    emu.send(f"t 1 {240 + i % 2 * 4} {Y}", pause=0)
                save_png(OUT / f"{app}-mid.png", *harness.round_panel(*emu.frame()))
                print(f"\n{app}: fps held mid-drag {fps(emu, mark)}")

                # long: out, and back to the menu
                mark = len(emu.uart())
                press_drag(emu, 240, 400, steps=3)
                emu.send(f"t 0 400 {Y}", pause=3)
                self.assertFalse(running(emu), f"{app}: a long drag did not end it")
                self.assertEqual(emu.peek(START + 4, 3), b"\x01\x01\xff", "menu")
                self.assertEqual(harness.focused(emu), 240)
                self.assertNotIn("view_stack: jump", emu.uart()[mark:])
                save_png(OUT / f"{app}-back.png", *emu.frame())

            # the menu itself: a short drag over the stock app list (made, then deleted again), a long one pops to it
            mark = len(emu.uart())
            press_drag(emu, 40, 140)  # under a third of the width
            save_png(OUT / "menu-short-mid.png", *harness.round_panel(*emu.frame()))
            self.assertGreater(lit(emu, 100), 0.05, "no app list under the menu")
            emu.send(f"t 0 140 {Y}", pause=3)
            self.assertIn("view 18 deleted", emu.uart()[mark:])
            self.assertEqual(harness.focused(emu), 240)
            mark = len(emu.uart())
            press_drag(emu, 40, 240)
            save_png(OUT / "menu-mid.png", *harness.round_panel(*emu.frame()))
            self.assertGreater(lit(emu, 200), 0.05, "no app list under the menu")
            press_drag(emu, 240, 400, steps=3)
            emu.send(f"t 0 400 {Y}", pause=3)
            self.assertIn("view_stack: jump 240 -> 18", emu.uart()[mark:])
            self.assertIn("view 18 already created", emu.uart()[mark:], "the pop took the list the swipe made")
            self.assertEqual(harness.focused(emu), harness.APPLIST_VIEW)
            uart = emu.uart()
            self.assertNotIn("ZEPHYR FATAL ERROR", uart)
            self.assertEqual(uart.count("*** Booting Zephyr"), 1, "guest rebooted")

    def test_cinder_back_to_the_stock_list(self):
        OUT.mkdir(parents=True, exist_ok=True)
        nor = firmware.stage_nor(paired_nor(), (paths.ROOT / "target/cinder/app-wp2.bin").read_bytes())
        with netsim() as port, harness.Emu("swipe-cinder", nor=nor, hci_port=port) as emu:
            emu.wait_uart("launcher enter", 400)
            emu.keep_awake()
            for name in ("loader", "hello", "back-owner"):
                harness.cli_out(["install", paths.ROOT / "target" / f"{name}.wp2app", "--hci-port", port])
            harness.ready(emu)
            harness.to_app_list(emu, bottom=False)
            emu.send(f"t 1 233 {harness.APPS_ROW_Y}", f"t 0 233 {harness.APPS_ROW_Y}", pause=3)  # row 0: hello
            self.assertTrue(running(emu))
            mark = len(emu.uart())
            press_drag(emu, 40, 260)
            save_png(OUT / "cinder-mid.png", *harness.round_panel(*emu.frame()))
            self.assertGreater(lit(emu, 220), 0.05, "no app list under the app")
            press_drag(emu, 260, 400, steps=3)
            emu.send(f"t 0 400 {Y}", pause=4)
            self.assertFalse(running(emu))
            uart = emu.uart()[mark:]
            # straight to the list: the loader's menu (view 240 focused on its own) never shows
            self.assertEqual(re.findall(r"view_stack: jump (\d+) -> (\d+)", uart), [("240", "18")])
            self.assertIn("view 18 already created", uart, "the pop took the list the swipe made")
            self.assertEqual(harness.focused(emu), harness.APPLIST_VIEW)
            save_png(OUT / "cinder-back.png", *emu.frame())

            # row 1: back-owner owns back: no drag, the stock swipe stays its BUTTON (it returns on its third)
            harness.to_app_list(emu, bottom=False)
            row1 = harness.APPS_ROW_Y + 104  # list rows: 96 px and 8 apart (tests/test_cinder_e2e.py)
            emu.send(f"t 1 233 {row1}", f"t 0 233 {row1}", pause=3)
            self.assertTrue(running(emu))
            left, _ = lit_columns(emu)
            press_drag(emu, 40, 260)
            self.assertEqual(lit_columns(emu)[0], left, "back-owner's frame moved")
            emu.send(f"t 0 260 {Y}", pause=3)
            self.assertTrue(running(emu), "back-owner ended on the swipe")
            for _ in range(4):
                if running(emu):
                    emu.send("c 1", "c 0", pause=2)
            self.assertFalse(running(emu))


if __name__ == "__main__":
    unittest.main()
