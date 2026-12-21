"""/NAND2:, the FAT volume in res_e (stub nand2.rs, docs/recon.md "res_e as a second FAT volume"), on Cinder. The fixture
NAND carries the stock res_e (the Exercise videos): the stub must refuse it. With res_e as Cinder's OTA leaves it (the
empty SDFS) the volume is blank until `wp2apps volume --format`, which moves the installed apps there; new installs
follow, the apps start from it and the boot passes its res_e check. Needs target/cinder/app-wp2.bin and
target/loader.wp2app (scripts/build-fw cinder), target/hello.wp2app and target/vibration-lab.wp2app (scripts/build-app)."""
import json
import struct
import unittest
from unittest import skipUnless

from tests.e2e import harness
from tests.e2e.netsim import netsim, paired_nor
from tests.test_demo_e2e import save_png
from wp2apps import cli, firmware, paths

PART_GET = 0x100F727D
DISK_REGISTER = 0x100F4F09
DISK_NAND = 0x380019E8
DISK_WRITE, DISK_IOCTL = 0x101BB7A1, 0x101BB7CF  # disk_access_write(name, buf, sector, n); ioctl 5 = CTRL_SYNC
ALLOC = 0x10146A3D
S_SD = 0x1022D2EB  # "SD": a disk name no disk takes on the WP2
UI = b"ui_s"
OLD_APP, NEW_APP = b"/NAND:/wp2apps/0.pkg", b"/NAND2:/wp2apps/0.pkg"


def volume(port, *extra) -> dict:
    return json.loads(harness.cli_out(["volume", "--hci-port", port, *extra]))


def empty_res_e(emu):
    """Sector 0 of res_e becomes the empty SDFS Cinder's OTA writes (cli.EMPTY_SDFS), through a raw disk over it."""
    entry = emu.call(PART_GET, 2, 14, thread=UI)
    off = struct.unpack("<I", emu.peek(entry + 0xC, 4))[0]
    d = bytearray(emu.peek(DISK_NAND, 0x20))
    d[0:8] = bytes(8)
    struct.pack_into("<I", d, 8, S_SD)
    struct.pack_into("<II", d, 0x10, off >> 9, 1)
    disk = emu.call(ALLOC, 0x20, thread=UI)
    emu.poke(disk, bytes(d))
    assert emu.call(DISK_REGISTER, disk, thread=UI) == 0
    name, buf = harness.STUB_RAM + 0xE20, harness.STUB_RAM + 0xE70
    emu.poke(name, b"SD\0")
    emu.poke(buf, cli.EMPTY_SDFS.ljust(0x200, b"\0"))
    assert emu.call(DISK_WRITE, name, buf, 0, 1, thread=UI) == 0
    emu.call(DISK_IOCTL, name, 5, 0, thread=UI)


def read_at(emu, path: bytes, off: int, size: int) -> bytes:
    file, name, buf = harness.STUB_RAM + 0xE40, harness.STUB_RAM + 0xE20, harness.STUB_RAM + 0xE70
    emu.poke(name, path + b"\0")
    emu.poke(file, bytes(0x2C))
    assert emu.call(harness.FS_OPEN, file, name, 1, thread=UI) == 0, path
    try:
        assert emu.call(harness.FS_SEEK, file, off, 0, thread=UI) == 0
        n = emu.call(harness.FS_READ, file, buf, size, thread=UI)
    finally:
        emu.call(harness.FS_CLOSE, file, thread=UI)
    return emu.peek(buf, n) if 0 < n <= size else b""


def reset(emu):
    boots = emu.uart().count("*** Booting Zephyr")
    emu.gdb("monitor system_reset")
    harness.wait_boot(emu, boots)
    uart = emu.uart()
    return uart[uart.rfind("*** Booting Zephyr"):]


@skipUnless(harness.E2E, "set WP2_E2E=1 (needs the emulator, netsimd and gdb)")
class Nand2Test(unittest.TestCase):
    def assertSame(self, emu, path, app):
        """Samples of the file against the package: res_e writes the FTL lost come back as the old videos' bytes."""
        want = (paths.ROOT / "target" / f"{app}.wp2app").read_bytes()
        for off in [*range(0, len(want), 0x800), len(want) - 16]:
            self.assertEqual(read_at(emu, path, off, 16), want[off:off + 16], f"{path!r} at {off:#x}")

    def test_apps_move_to_nand2(self):
        nor = firmware.stage_nor(paired_nor(), (paths.ROOT / "target/cinder/app-wp2.bin").read_bytes())
        with netsim() as port, harness.Emu("nand2", nor=nor, hci_port=port) as emu:
            emu.wait_uart("launcher enter", 60)
            emu.keep_awake()
            for name in ("loader", "hello"):
                harness.cli_out(["install", paths.ROOT / "target" / f"{name}.wp2app", "--hci-port", port])
            # the stock res_e: 57 MB of SDFS, past the reserve; the apps stay on /NAND:
            self.assertEqual(volume(port), {"state": "blocked"})
            self.assertEqual(volume(port, "--format"), {"state": "blocked"})
            self.assertIsNotNone(harness.read_file(emu, OLD_APP, 4))

            harness.ready(emu)  # an idle guest after the BLE disconnect stalls emu.call
            empty_res_e(emu)
            boot = reset(emu)
            self.assertIn("/NAND:E check ok", boot)
            self.assertEqual(volume(port), {"state": "blank"})
            # the format moves hello (slot 0) and nothing of the system's
            self.assertEqual(volume(port, "--format"), {"before": "blank", "state": "mounted"})
            harness.ready(emu)
            self.assertIsNone(harness.read_file(emu, OLD_APP, 4))
            self.assertSame(emu, NEW_APP, "hello")
            self.assertEqual(harness.read_file(emu, b"/NAND:/wp2apps/L.pkg", 4), b"WP2A")
            self.assertIn("hello", harness.cli_out(["list", "--hci-port", port]))
            # a new install goes to /NAND2:
            harness.cli_out(["install", paths.ROOT / "target/vibration-lab.wp2app", "--hci-port", port])
            harness.ready(emu)
            self.assertSame(emu, b"/NAND2:/wp2apps/1.pkg", "vibration-lab")
            self.assertIsNone(harness.read_file(emu, b"/NAND:/wp2apps/1.pkg", 4))

            boot = reset(emu)
            self.assertIn("/NAND:E check ok", boot)
            self.assertEqual(volume(port), {"state": "mounted"}, "mounted at boot without a format")
            self.assertEqual(volume(port, "--format"), {"state": "mounted"}, "a mounted volume is left alone")
            harness.ready(emu)
            self.assertSame(emu, NEW_APP, "hello")
            self.assertSame(emu, b"/NAND2:/wp2apps/1.pkg", "vibration-lab")
            # hello starts from its row in the stock list, loaded from /NAND2:
            harness.to_app_list(emu, bottom=False)
            emu.send(f"t 1 233 {harness.APPS_ROW_Y}", f"t 0 233 {harness.APPS_ROW_Y}", pause=3)
            self.assertEqual(emu.peek(harness.STUB_RAM + 6, 1), b"\x00", "hello runs")
            save_png(paths.ROOT / "runs" / "nand2-hello.png", *emu.frame())


if __name__ == "__main__":
    unittest.main()
