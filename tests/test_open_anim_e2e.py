"""The open animation (docs/recon.md "Open animation"), the mirror of the back swipe: a new screen slides in from the
right, cut to its circle, while the old one moves a quarter of the width to the left under it, then the old one goes.
Cinder: a tap that pushes a stock view (fw/wp2-stub/src/open.rs, stub 19), the stock list into the loader's view
(which waits for the app's first screen); a push that is no tap (gdb's OPEN_VIEW, the incoming-call box) stays
instant. FMC: an app opened from the Custom Apps menu slides in over the menu (fw/wp2-loader/src/swipe.rs open).
StubRam open_ms stretches the slide so frames in its middle can be caught. Frames go to runs/open/; the composer's
fps during the slides is printed. Needs target/cinder/app-wp2.bin, target/app-wp2.bin, target/loader.wp2app, hello
and lv-demo (scripts/build-fw, scripts/build-app)."""
import re
import unittest
from unittest import skipUnless

from tests.e2e import harness
from tests.e2e.netsim import netsim, paired_nor
from tests.test_demo_e2e import save_png
from tests.test_e2e import BTCALL_MSGBOX, MSGBOX_CLOSE, MSGBOX_POPUP, START, dismiss_popup
from tests.test_swipe_back_e2e import changed, fps, lit, lit_columns, press_drag, running, strip
from wp2apps import firmware, paths

OUT = paths.ROOT / "runs" / "open"
R = harness.STUB_RAM
STATE, OPENS, OPEN_MS = R + 0xC14, R + 0xC20, R + 0xC24  # StubRam open_state, opens, open_ms (stub 19)
BACKS = R + 0xC00  # StubRam swipe_backs (stub 17)
LIST, SETTINGS, APP_VIEW, LOADER, CLOCK = harness.APPLIST_VIEW, 0x44, 0xA0, 0xF0, 0x10
SETTINGS_Y = 338  # the list scrolled to its end: Heart Rate, Music, Find My Phone, Settings
SLIDE = 3  # open.rs State::Slide


def stretch(emu, ms):
    emu.poke(OPEN_MS, ms.to_bytes(2, "little"))


def state(emu):
    return emu.peek(STATE, 1)[0]


def tap(emu, x, y, pause=0.3):
    emu.send(f"t 1 {x} {y}", f"t 0 {x} {y}", pause=pause)


def frames(emu, name, n=6, every=0.3):
    """`n` frames of the round panel, `every` s apart, to runs/open/<name>-<i>.png; returns them."""
    out = []
    for i in range(n):
        w, h, px = harness.round_panel(*emu.frame())
        save_png(OUT / f"{name}-{i}.png", w, h, px)
        out.append((w, h, px))
        emu.sleep(every)
    return out


def lit_share(frame, x0, x1):
    """Share of lit pixels in columns x0..x1, rows 120..340."""
    w, _, px = frame
    xs, ys = range(x0, x1), range(120, 340)
    return sum(1 for y in ys for x in xs if max(px[(y * w + x) * 3:(y * w + x) * 3 + 3]) > 24) / (len(xs) * len(ys))


@skipUnless(harness.E2E, "set WP2_E2E=1 (needs the emulator, netsimd and gdb)")
class OpenAnimationTest(unittest.TestCase):
    def cinder_slide(self, emu, name, x, y, frm, to):
        """A tap at x, y opens `to` over `frm` with the slide stretched to 2 s: frames in its middle show both (the old
        one at the left), then `to` alone has the focus and `frm` is deleted."""
        opens, mark = harness.u32(emu, OPENS), len(emu.uart())
        stretch(emu, 2000)
        tap(emu, x, y)
        shots = frames(emu, name, n=8, every=0.25)
        stretch(emu, 0)
        emu.sleep(1.5)
        uart = emu.uart()[mark:]
        self.assertIn(f"view_stack: jump {frm} -> {to}", uart)
        self.assertIn(f"view {frm} deleted", uart)
        self.assertEqual(harness.focused(emu), to)
        self.assertEqual(harness.u32(emu, OPENS), opens + 1, f"{name}: no slide")
        self.assertEqual(state(emu), 0)
        # some frame in the middle: the old screen shows left of the new one
        self.assertTrue(any(lit_share(f, 20, 90) > 0.03 and lit_share(f, 300, 440) > 0.03 for f in shots[1:-1]),
                        f"{name}: no frame with both screens")
        print(f"\n{name}: fps {fps(emu, mark)}")
        return shots

    def test_cinder(self):
        OUT.mkdir(parents=True, exist_ok=True)
        nor = firmware.stage_nor(paired_nor(), (paths.ROOT / "target/cinder/app-wp2.bin").read_bytes())
        with netsim() as port, harness.Emu("open-cinder", nor=nor, hci_port=port) as emu:
            emu.wait_uart("launcher enter", 400)
            emu.keep_awake()
            for name in ("loader", "hello"):
                harness.cli_out(["install", paths.ROOT / "target" / f"{name}.wp2app", "--hci-port", port])
            harness.ready(emu)

            # the stock list -> Settings -> App view: tapped, both slide
            harness.to_app_list(emu, bottom=True)
            self.cinder_slide(emu, "list-settings", 233, SETTINGS_Y, LIST, SETTINGS)
            self.cinder_slide(emu, "settings-appview", 233, 290, SETTINGS, APP_VIEW)

            # the back swipe after an animated open: the App view goes, Settings is back
            backs = harness.u32(emu, BACKS)
            emu.send(*(f"t 1 {x} 233" for x in (20, 40, 60, 90, 130, 170, 210, 250)), pause=1)
            emu.send("t 0 250 233", pause=3)
            self.assertEqual(harness.u32(emu, BACKS), backs + 1)
            self.assertEqual(harness.focused(emu), SETTINGS)

            # a tap in the middle of the slide: the new view is there at once, the tap does nothing more
            opens, mark = harness.u32(emu, OPENS), len(emu.uart())
            stretch(emu, 3000)
            tap(emu, 233, 290)
            emu.sleep(0.6)
            self.assertEqual(state(emu), SLIDE)
            tap(emu, 233, 233, pause=0.5)
            self.assertEqual(state(emu), 0, "the tap did not end the slide")
            stretch(emu, 0)
            emu.sleep(2)
            uart = emu.uart()[mark:]
            self.assertEqual(re.findall(r"view_stack: jump (\d+) -> (\d+)", uart), [(str(SETTINGS), str(APP_VIEW))])
            self.assertIn(f"view {SETTINGS} deleted", uart)
            self.assertEqual(harness.focused(emu), APP_VIEW)
            self.assertEqual(harness.u32(emu, OPENS), opens, "a cut slide counted as done")
            save_png(OUT / "tap-during.png", *harness.round_panel(*emu.frame()))

            # pushes that are no tap stay instant: gdb's open of Settings, the incoming-call box over it
            harness.to_app_list(emu, bottom=False)
            opens, mark = harness.u32(emu, OPENS), len(emu.uart())
            emu.call(harness.OPEN_VIEW, SETTINGS, 0)
            self.assertEqual(state(emu), 0)
            emu.sleep(1)
            self.assertIn(f"view {LIST} deleted", emu.uart()[mark:])
            self.assertEqual(harness.focused(emu), SETTINGS)
            emu.call(MSGBOX_POPUP, BTCALL_MSGBOX, 0)
            harness.wait_popup(emu, True)
            self.assertEqual(state(emu), 0)
            save_png(OUT / "call-instant.png", *emu.frame())
            emu.call(MSGBOX_CLOSE, BTCALL_MSGBOX, 0)
            harness.wait_popup(emu, False)
            self.assertEqual(harness.u32(emu, OPENS), opens, "a push without a tap slid")

            # the stock list -> hello in the loader's view: it slides in with hello's first screen, not a blank
            harness.to_app_list(emu, bottom=False)
            shots = self.cinder_slide(emu, "list-hello", 233, harness.APPS_ROW_Y, LIST, LOADER)
            self.assertNotEqual(emu.peek(START + 6, 1), b"\xff", "hello does not run")
            slid = [f for f in shots if lit_share(f, 20, 90) > 0.03 and lit_share(f, 300, 440) > 0.03]
            self.assertTrue(slid)

            # the button in the middle of it: the clock, and both views gone
            emu.send("c 1", "c 0", pause=4)  # hello ends, back to the list
            harness.to_app_list(emu, bottom=False)
            mark = len(emu.uart())
            stretch(emu, 3000)
            tap(emu, 233, harness.APPS_ROW_Y)
            emu.sleep(0.5)
            emu.send("c 1", "c 0", pause=4)
            stretch(emu, 0)
            self.assertEqual(state(emu), 0)
            uart = emu.uart()[mark:]
            print(f"\nbutton during the slide: {re.findall(r'view_stack: [^(]*', uart)}")
            self.assertNotIn("ZEPHYR FATAL ERROR", emu.uart())
            self.assertEqual(emu.uart().count("*** Booting Zephyr"), 1, "guest rebooted")
            save_png(OUT / "button-during.png", *emu.frame())

    def test_fmc_menu(self):
        OUT.mkdir(parents=True, exist_ok=True)
        apps = ["hello", "lv-demo"]
        with harness.installed(["loader", *apps], name="open-fmc") as (emu, port):
            dismiss_popup(emu)
            harness.ready(emu)
            harness.open_apps(emu)
            menu = strip(emu, 120)
            for row, app in enumerate(apps):
                y = 180 + 128 * row  # wp2-loader menu.rs
                mark = len(emu.uart())
                stretch(emu, 2000)
                tap(emu, 200, y)
                shots = frames(emu, f"menu-{app}", n=8, every=0.25)
                stretch(emu, 0)
                emu.sleep(1)
                self.assertTrue(running(emu), f"{app} did not start")
                self.assertTrue(any(lit_share(f, 20, 90) > 0.03 and lit_share(f, 300, 440) > 0.03 for f in shots[1:-1]),
                                f"{app}: no frame with the menu under the app")
                print(f"\n{app}: fps {fps(emu, mark)}")
                self.assertGreater(changed(strip(emu, 120), menu), 0.05, f"{app}: the menu stayed")

                # the back swipe still works after the open: back to the menu
                press_drag(emu, 40, 240)
                press_drag(emu, 240, 400, steps=3)
                emu.send("t 0 400 233", pause=3)
                self.assertFalse(running(emu), f"{app}: the back swipe did not end it")
                self.assertEqual(emu.peek(START + 4, 3), b"\x01\x01\xff", "menu")

            # a tap in the middle: the app is in place at once
            stretch(emu, 3000)
            tap(emu, 200, 180)
            emu.sleep(0.8)
            tap(emu, 233, 233, pause=1)
            now = strip(emu, 120)
            stretch(emu, 0)
            emu.sleep(2)
            self.assertTrue(running(emu))
            self.assertLess(changed(strip(emu, 120), now), 0.05, "the tap did not end the slide")
            save_png(OUT / "menu-tap-during.png", *harness.round_panel(*emu.frame()))

            # the button in the middle: hello ends, the menu is back in place
            emu.send("c 1", "c 0", pause=3)
            self.assertFalse(running(emu))
            stretch(emu, 3000)
            tap(emu, 200, 180)
            emu.sleep(0.8)
            emu.send("c 1", "c 0", pause=3)
            stretch(emu, 0)
            emu.sleep(2)
            self.assertFalse(running(emu), "hello still runs")
            self.assertEqual(emu.peek(START + 4, 3), b"\x01\x01\xff", "menu")
            self.assertLess(changed(strip(emu, 120), menu), 0.05, "the menu is not back in place")
            left, _ = lit_columns(emu)
            save_png(OUT / "menu-button-during.png", *emu.frame())
            print(f"\nmenu after the button: leftmost lit column {left}")
            uart = emu.uart()
            self.assertNotIn("ZEPHYR FATAL ERROR", uart)
            self.assertEqual(uart.count("*** Booting Zephyr"), 1, "guest rebooted")


if __name__ == "__main__":
    unittest.main()
