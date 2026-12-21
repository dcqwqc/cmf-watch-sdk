"""An app as the watch face (stub 20, wp2-stub view.rs wp2_face_presenter): the long-press sheet's "Watch face" row
makes hello the face (the clock view 16 runs it through the loader), the row again gives the stock face back, and
deleting the face app over BLE leaves the stock face. The always-on display of face-clock: its grey frame gets to the panel
and follows the minutes. Needs target/cinder/app-wp2.bin (scripts/build-fw cinder), target/loader.wp2app, hello and
face-clock (scripts/build-app). Frames go to runs/face-app/."""
import time
import unittest
from unittest import skipUnless

from tests.e2e import harness
from tests.e2e.netsim import netsim, paired_nor
from tests.test_demo_e2e import save_png
from wp2apps import firmware, paths

OUT = paths.ROOT / "runs" / "face-app"
RUNNING = harness.STUB_RAM + 6
ROW_Y = lambda row: harness.APPS_ROW_Y + 104 * row
CLOCK_VIEW = 0x10
ONLY_ROW_Y = 290  # its first row, not scrolled
UX2SYS_SET = 0x100E08B9
AOD_MODE, AOD_FROM, AOD_TO = 0x6D, 0x6F, 0x70  # mode 1: on between the two minutes, all day when they are equal
SCRATCH = harness.STUB_RAM + 0xE20
FACE_ROW_Y = 328  # the sheet's third row (Watch face) after slow_drag(400 -> 200): menu.rs sheet_y(2) + 56 - 200


def toggle_face(test, emu, only=False):
    """The "Watch face" row of the first app's sheet: its third, or the first of an app that declares nothing else."""
    harness.to_app_list(emu, bottom=False)
    emu.send(f"t 1 200 {ROW_Y(0)}", pause=1.5)
    emu.send(f"t 0 200 {ROW_Y(0)}", pause=2)
    if not only:
        emu.send("t 1 233 400", *[f"t 1 233 {y}" for y in range(390, 190, -10)], pause=1)
        emu.send("t 0 233 200", pause=2)
    y = ONLY_ROW_Y if only else FACE_ROW_Y
    emu.send(f"t 1 233 {y}", f"t 0 233 {y}", pause=3)
    emu.send("c 1", "c 0", pause=4)  # the crown press goes back to the face
    test.assertEqual(harness.focused(emu), CLOCK_VIEW)


@skipUnless(harness.E2E, "set WP2_E2E=1 (needs the emulator, netsimd and gdb)")
class FaceAppTest(unittest.TestCase):
    def test_app_as_the_face(self):
        OUT.mkdir(parents=True, exist_ok=True)
        nor = firmware.stage_nor(paired_nor(), (paths.ROOT / "target/cinder/app-wp2.bin").read_bytes())
        with netsim() as port, harness.Emu("cinder", nor=nor, hci_port=port) as emu:
            emu.wait_uart("launcher enter", 60)
            emu.keep_awake()
            for name in ("loader", "hello"):
                harness.cli_out(["install", paths.ROOT / "target" / f"{name}.wp2app", "--hci-port", port])
            harness.ready(emu)
            running = lambda: emu.peek(RUNNING, 1)

            toggle_face(self, emu)
            self.assertEqual(running(), b"\x00", "hello is not running as the face")
            save_png(OUT / "face.png", *emu.frame())

            toggle_face(self, emu)
            self.assertEqual(running(), b"\xff", "the stock face did not come back")
            save_png(OUT / "stock.png", *emu.frame())

            # the face app deleted from the host while the app list is on top: the next face is the stock one
            toggle_face(self, emu)
            self.assertEqual(running(), b"\x00")
            emu.send("c 1", "c 0", pause=4)
            self.assertEqual(harness.focused(emu), harness.APPLIST_VIEW)
            harness.cli_out(["remove", "--slot", "0", "--hci-port", port])
            emu.send("c 1", "c 0", pause=4)
            self.assertEqual(harness.focused(emu), CLOCK_VIEW)
            self.assertEqual(running(), b"\xff", "a deleted face app still runs")
            save_png(OUT / "deleted.png", *emu.frame())

    def test_always_on_display_follows_the_minutes(self):
        """The stock stops the UI timer in AOD: a frame that waits for it stays off the panel until the wake."""
        OUT.mkdir(parents=True, exist_ok=True)
        nor = firmware.stage_nor(paired_nor(), (paths.ROOT / "target/cinder/app-wp2.bin").read_bytes())
        with netsim() as port, harness.Emu("cinder-aod", nor=nor, hci_port=port) as emu:
            emu.wait_uart("launcher enter", 60)
            emu.keep_awake()
            for name in ("loader", "face-clock"):
                harness.cli_out(["install", paths.ROOT / "target" / f"{name}.wp2app", "--hci-port", port])
            harness.ready(emu)
            toggle_face(self, emu, only=True)
            self.assertEqual(emu.peek(RUNNING, 1), b"\x00", "face-clock is not running as the face")
            # the charger's box now: over a sleeping screen it would bring the stock AOD
            harness.popup(emu)
            harness.wait_popup(emu, True)
            harness.close_popup(emu)
            emu.sleep(2)
            # only now: the stock face's own AOD overlay stops the emulator (VG-Lite)
            for prop, value in ((AOD_MODE, 1), (AOD_FROM, 0), (AOD_TO, 0)):
                emu.poke(SCRATCH, value.to_bytes(4, "little"))
                with (emu.run / "input.txt").open("a") as f:
                    f.write("r 80\nr -80\n")  # input keeps the UI thread running for the call
                emu.call(UX2SYS_SET, prop, SCRATCH, 4, thread=b"ui_s")
            lit = lambda: sum(b > 16 for b in emu.frame()[2]) // 3
            awake = lit()
            emu.gdb(f"set *(unsigned *)*(unsigned *){harness.AWAKE_PTR:#x} = 1500")
            for _ in range(6):
                emu.sleep(2)
                if lit() < awake / 3:
                    break
            save_png(OUT / "aod.png", *emu.frame())
            self.assertTrue(0 < lit() < awake / 3, f"no always-on frame: {lit()} lit pixels, {awake} awake")
            first = emu.frame()[2]
            end = time.monotonic() + 80  # the watch's clock is the host's; guest seconds run faster while it idles
            while emu.frame()[2] == first:
                self.assertLess(time.monotonic(), end, "the always-on frame did not follow the minute")
                time.sleep(2)
            save_png(OUT / "aod-next.png", *emu.frame())
            self.assertTrue(0 < lit() < awake / 3)


if __name__ == "__main__":
    unittest.main()
