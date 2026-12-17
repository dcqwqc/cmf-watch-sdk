"""Grid View (Settings > App view, the stock waterfall style; docs/recon.md "Grid View"). FMC: the Custom Apps icon
first, a tap opens the loader; all 25 stock icons after it (26: a last left icon, the scroll handler's neighbour is
the stub's hidden one). Cinder: an icon per installed app, then Heart Rate, Music, Find My Phone and Settings. Needs
target/app-wp2.bin and target/cinder/app-wp2.bin (scripts/build-fw [cinder]), target/loader.wp2app and hello.
Frames go to runs/grid/."""
import unittest
from unittest import skipUnless

from tests.e2e import harness
from tests.e2e.netsim import netsim, paired_nor
from tests.test_demo_e2e import save_png
from wp2apps import firmware, paths

OUT = paths.ROOT / "runs" / "grid"
RUNNING = harness.STUB_RAM + 6
SETTINGS_VIEW, APP_VIEW_Y, GRID_VIEW_Y = 0x44, 290, 320  # Settings > App view (view 160) > Grid View
# icon centres with the grid at the top: 96 px icons, row pitch 136, columns at x 29 / 185 / 341, 80 px padding
CENTRE = ((233, 128), (77, 196), (389, 196), (233, 264), (77, 332))
MUSIC_VIEW = 0x90


def tap(emu, i):
    x, y = CENTRE[i]
    emu.send(f"t 1 {x} {y}", f"t 0 {x} {y}", pause=3)


def grid_view(emu):
    """Picks Grid View in Settings, then opens the app list."""
    emu.call(harness.OPEN_VIEW, SETTINGS_VIEW, 0)
    emu.sleep(2)
    for y in (APP_VIEW_Y, GRID_VIEW_Y):
        emu.send(f"t 1 233 {y}", f"t 0 233 {y}", pause=3)
    open_grid(emu)


def open_grid(emu):
    emu.call(harness.OPEN_VIEW, harness.APPLIST_VIEW, 0)
    emu.sleep(3)


@skipUnless(harness.E2E, "set WP2_E2E=1 (needs the emulator, netsimd and gdb)")
class GridTest(unittest.TestCase):
    def boot(self, name, app):
        OUT.mkdir(parents=True, exist_ok=True)
        nor = firmware.stage_nor(paired_nor(), (paths.ROOT / app).read_bytes())
        port = self.enterContext(netsim())
        emu = self.enterContext(harness.Emu(name, nor=nor, hci_port=port))
        emu.wait_uart("launcher enter", 60)
        emu.keep_awake()
        for app_name in ("loader", "hello"):
            harness.cli_out(["install", paths.ROOT / "target" / f"{app_name}.wp2app", "--hci-port", port])
        harness.ready(emu)
        grid_view(emu)
        return emu

    def healthy(self, emu):
        uart = emu.uart()
        self.assertNotIn("FATAL", uart.upper())
        self.assertEqual(uart.count("*** Booting Zephyr"), 1, "guest rebooted")

    def test_fmc_custom_apps_icon(self):
        emu = self.boot("grid-fmc", "target/app-wp2.bin")
        save_png(OUT / "fmc.png", *emu.frame())
        for _ in range(4):  # to the end: the scroll handler runs over all 26 icons
            harness.swipe(emu, 233, 400, 233, 80, pause=2)
        save_png(OUT / "fmc-end.png", *emu.frame())
        open_grid(emu)  # built again at the saved scroll position, then back to the top
        for _ in range(5):
            harness.swipe(emu, 233, 80, 233, 400, pause=2)
        tap(emu, 0)
        self.assertEqual(harness.focused(emu), 0xF0)
        self.healthy(emu)

    def test_cinder_apps_and_kept_icons(self):
        emu = self.boot("grid-cinder", "target/cinder/app-wp2.bin")
        save_png(OUT / "cinder.png", *emu.frame())
        # icon 0: hello (slot 0); the crown press ends it and the loader pops back to the grid
        tap(emu, 0)
        self.assertEqual(emu.peek(RUNNING, 1), b"\x00")
        emu.send("c 1", "c 0", pause=4)
        self.assertEqual(emu.peek(RUNNING, 1), b"\xff")
        self.assertEqual(harness.focused(emu), harness.APPLIST_VIEW)
        save_png(OUT / "cinder-back.png", *emu.frame())
        # icon 2: Music, after Heart Rate; the other stock icons are hidden
        tap(emu, 2)
        self.assertEqual(harness.focused(emu), MUSIC_VIEW)
        # icon 4: Settings, the last one, on the left (5 icons: the stub's hidden neighbour after it)
        open_grid(emu)
        tap(emu, 4)
        self.assertEqual(harness.focused(emu), SETTINGS_VIEW)
        self.healthy(emu)


if __name__ == "__main__":
    unittest.main()
