"""Cinder's app list (firmwares/cinder, docs/firmwares.md "Stock app list"): a row per installed app at the top of the
stock list, then only the kept stock rows (Heart Rate, Music, Find My Phone, Settings); a tap starts the app, its end comes back to the list. Needs
target/cinder/app-wp2.bin (scripts/build-fw cinder), target/loader.wp2app and hello (scripts/build-app). Frames go
to runs/cinder/."""
import unittest
from unittest import skipUnless

from tests.e2e import harness
from tests.e2e.netsim import netsim, paired_nor
from tests.test_demo_e2e import save_png
from wp2apps import firmware, paths

OUT = paths.ROOT / "runs" / "cinder"
RUNNING = harness.STUB_RAM + 6
ROW_Y = lambda row: harness.APPS_ROW_Y + 104 * row  # list rows: 96 px and 8 apart (docs/recon.md)
MUSIC_VIEW = 0x90  # stock row 12's target (docs/recon.md "Stock app list")
LOADER_VIEW = 0xF0


@skipUnless(harness.E2E, "set WP2_E2E=1 (needs the emulator, netsimd and gdb)")
class CinderAppListTest(unittest.TestCase):
    def test_apps_in_the_stock_list(self):
        OUT.mkdir(parents=True, exist_ok=True)
        nor = firmware.stage_nor(paired_nor(), (paths.ROOT / "target/cinder/app-wp2.bin").read_bytes())
        with netsim() as port, harness.Emu("cinder", nor=nor, hci_port=port) as emu:
            emu.wait_uart("launcher enter", 60)
            emu.keep_awake()
            for name in ("loader", "hello"):
                harness.cli_out(["install", paths.ROOT / "target" / f"{name}.wp2app", "--hci-port", port])
            harness.ready(emu)
            harness.to_app_list(emu, bottom=False)
            save_png(OUT / "list.png", *emu.frame())

            # row 0: hello (slot 0) starts; the crown press ends it and the loader pops back to the list
            emu.send(f"t 1 233 {ROW_Y(0)}", f"t 0 233 {ROW_Y(0)}", pause=3)
            self.assertEqual(emu.peek(RUNNING, 1), b"\x00")
            emu.send("c 1", "c 0", pause=4)
            self.assertEqual(emu.peek(RUNNING, 1), b"\xff")
            self.assertEqual(harness.focused(emu), harness.APPLIST_VIEW)
            save_png(OUT / "back.png", *emu.frame())

            # a long press on row 0: the loader shows hello's action sheet, not the app; Cancel pops back to the list
            harness.to_app_list(emu, bottom=False)
            emu.send(f"t 1 200 {ROW_Y(0)}", pause=1.5)
            emu.send(f"t 0 200 {ROW_Y(0)}", pause=2)
            self.assertEqual(harness.focused(emu), LOADER_VIEW)
            self.assertEqual(emu.peek(RUNNING, 1), b"\xff", "the long press started the app")
            save_png(OUT / "sheet.png", *emu.frame())  # icon, name, size, Widget, Page, Watch face, …
            # Delete and Cancel are below the screen: the crown scrolls the sheet to its end (Cancel at y 328, Delete above)
            emu.send(*["r -80"] * 12, pause=2)
            save_png(OUT / "sheet-end.png", *emu.frame())
            emu.send("t 1 233 328", "t 0 233 328", pause=3)
            self.assertEqual(harness.focused(emu), harness.APPLIST_VIEW)
            save_png(OUT / "sheet-back.png", *emu.frame())

            # row 2: Music, the second kept stock row after Heart Rate; the stock rows between them are hidden
            harness.to_app_list(emu, bottom=False)
            emu.send(f"t 1 233 {ROW_Y(2)}", f"t 0 233 {ROW_Y(2)}", pause=3)
            self.assertEqual(harness.focused(emu), MUSIC_VIEW)
            save_png(OUT / "music.png", *emu.frame())


if __name__ == "__main__":
    unittest.main()
