"""An app as the watch face (stub 20, wp2-stub view.rs wp2_face_presenter): the long-press sheet's "Watch face" row
makes hello the face (the clock view 16 runs it through the loader), the row again gives the stock face back, and
deleting the face app over BLE leaves the stock face. Needs target/cinder/app-wp2.bin (scripts/build-fw cinder),
target/loader.wp2app and hello (scripts/build-app). Frames go to runs/face-app/."""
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
FACE_ROW_Y = 328  # the sheet's third row (Watch face) after slow_drag(400 -> 200): menu.rs sheet_y(2) + 56 - 200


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

            def toggle_face():
                harness.to_app_list(emu, bottom=False)
                emu.send(f"t 1 200 {ROW_Y(0)}", pause=1.5)
                emu.send(f"t 0 200 {ROW_Y(0)}", pause=2)
                emu.send("t 1 233 400", *[f"t 1 233 {y}" for y in range(390, 190, -10)], pause=1)
                emu.send("t 0 233 200", pause=2)
                emu.send(f"t 1 233 {FACE_ROW_Y}", f"t 0 233 {FACE_ROW_Y}", pause=3)
                emu.send("c 1", "c 0", pause=4)  # the crown press goes back to the face
                self.assertEqual(harness.focused(emu), CLOCK_VIEW)

            toggle_face()
            self.assertEqual(running(), b"\x00", "hello is not running as the face")
            save_png(OUT / "face.png", *emu.frame())

            toggle_face()
            self.assertEqual(running(), b"\xff", "the stock face did not come back")
            save_png(OUT / "stock.png", *emu.frame())

            # the face app deleted from the host while the app list is on top: the next face is the stock one
            toggle_face()
            self.assertEqual(running(), b"\x00")
            emu.send("c 1", "c 0", pause=4)
            self.assertEqual(harness.focused(emu), harness.APPLIST_VIEW)
            harness.cli_out(["remove", "--slot", "0", "--hci-port", port])
            emu.send("c 1", "c 0", pause=4)
            self.assertEqual(harness.focused(emu), CLOCK_VIEW)
            self.assertEqual(running(), b"\xff", "a deleted face app still runs")
            save_png(OUT / "deleted.png", *emu.frame())


if __name__ == "__main__":
    unittest.main()
