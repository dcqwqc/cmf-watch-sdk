"""Stub 13: a type 5 face widget (Briqbot) that sets the opt-in byte plays clip 1 again from its first frame when the
screen wakes; without it the clip holds (docs/recon.md, "Screen wake"). The face is the owner's stock Briqbot in
WP2_WP3_FACES, never committed; the opted-in copy is written into the run directory. The panel blanks by auto-sleep
under a BLE session (S1), as tests/test_back_e2e.py ScreenOffTest; AOD itself is not modelled. Needs
target/app-wp2.bin from scripts/build-fw, WP2_QEMU, gdb and netsimd."""
import shutil
import struct
import unittest
import zlib
from pathlib import Path
from unittest import skipUnless

from tests.e2e import harness
from tests import test_back_e2e  # not its classes: unittest would run them here
from tests.test_wp3faces_e2e import APP, FACES, TYPES, boot_face

STUB_ELF = harness.paths.ROOT / "fw/target/thumbv7em-none-eabi/release/fmc-wp2-stub"
WAKES = harness.STUB_RAM + 0xBF0  # StubRam::wakes
# lv_timer_t +0xC: the widget; the widget record +0x18: the 0x5C payload's byte +0x14, +0x24: the State
FRAME, CLIP = 0xC, 0xD  # State, repr(C)
CLIP_ENDS = (39, 89, 158)


def crc(data: bytes) -> int:
    return zlib.crc32(data, 0xFFFFFFFF) ^ 0xFFFFFFFF


def opted_in(face: bytes) -> bytes:
    """The face with byte +0x14 of its type 5 widget's 0x5C payload set to 1 and the header CRC (head and tail
    copy: word 0 = CRC of header bytes 4..36 and the tag section) made again."""
    at = face.index(bytes.fromhex("5c19000500"))
    assert face[at + 3 + 0x14] == 0, "already set"
    out = bytearray(face)
    out[at + 3 + 0x14] = 1
    end = 39 + struct.unpack_from("<H", out, 37)[0]
    struct.pack_into("<I", out, 0, crc(bytes(out[4:36]) + bytes(out[36:end])))
    out[-36:] = out[:36]
    return bytes(out)


@skipUnless(harness.E2E and FACES.is_dir() and APP.is_file() and STUB_ELF.is_file() and harness.QEMU.is_file()
            and shutil.which("gdb"), "set WP2_E2E=1, WP2_WP3_FACES and WP2_QEMU, put gdb on PATH, run scripts/build-fw")
class WakeClipTest(unittest.TestCase):
    def run_face(self, face: Path) -> tuple[int, list[tuple[int, int]], int]:
        """(the widget's flag byte, (clip, frame) at the end of clip 1, of clip 2 after a tap and after a blank
        and a wake, wakes counted); asserts one boot and no fault."""
        from tests.e2e.netsim import netsim
        from tests.test_api_e2e import session
        import asyncio

        *_, run = boot_face(face, APP, 3, keep_nand=True)
        self.addCleanup((run.parent / "import/nand.bin").unlink, missing_ok=True)
        frame_due = harness.symbol(STUB_ELF, "frame_due")
        nor = harness.patched_paired_nor()
        with netsim() as port, harness.Emu("wakeclip", nor=nor, fixtures=run.parent / "fixtures",
                                           hci_port=port) as emu:
            emu.wait_uart("launcher enter", 90)

            async def bind():
                async with session(port):
                    pass
            asyncio.run(bind())
            harness.ready(emu)
            out = emu.gdb(f"tbreak *{frame_due & ~1:#x}", "continue",
                          'printf "widget %u\\n", *(unsigned *)($r0 + 0xC)')
            widget = int(out.split("widget ")[-1].split()[0])
            flag = emu.peek(widget + 0x18, 1)[0]
            state = harness.u32(emu, widget + 0x24)

            def played(clip: int) -> tuple[int, int]:
                for _ in range(40):
                    now = tuple(emu.peek(state + FRAME, 2)[::-1])  # (clip, frame)
                    if now == (clip, CLIP_ENDS[clip]):
                        break
                    emu.sleep(0.5)
                return now

            seen = [played(0)]
            emu.send("t 1 233 233", "t 0 233 233", pause=1)
            seen.append(played(1))
            before = harness.u32(emu, WAKES)
            test_back_e2e.ScreenOffTest.blank_and_wake(emu, port)
            seen.append(played(0) if flag == 1 else tuple(emu.peek(state + FRAME, 2)[::-1]))
            wakes = harness.u32(emu, WAKES) - before
            uart = emu.uart()
            self.assertEqual((uart.count("*** Booting Zephyr"), uart.count("ZEPHYR FATAL ERROR")), (1, 0))
        return flag, seen, wakes

    def test_opted_in_replays_the_first_clip(self):
        face = harness.RUNS / "wakeclip-briqbot-replay.bin"
        face.parent.mkdir(parents=True, exist_ok=True)
        face.write_bytes(opted_in((FACES / TYPES[5]).read_bytes()))
        flag, seen, wakes = self.run_face(face)
        self.assertEqual(flag, 1)
        self.assertGreaterEqual(wakes, 1, "late-resume not counted")
        self.assertEqual(seen, [(0, 39), (1, 89), (0, 39)])

    def test_stock_briqbot_holds_its_clip(self):
        flag, seen, wakes = self.run_face(FACES / TYPES[5])
        self.assertEqual(flag, 0)
        self.assertGreaterEqual(wakes, 1, "late-resume not counted")
        self.assertEqual(seen, [(0, 39), (1, 89), (1, 89)])


if __name__ == "__main__":
    unittest.main()
