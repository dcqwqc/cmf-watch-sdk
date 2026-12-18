"""Emoji pack (docs/emoji.md, stub 15): `wp2apps emoji install` puts a pack into the emoji slot, and from the next
boot the stock emoji font reader (the one sans32 draws notifications with) has its index; a bad pack is refused and
is not taken; a second pack replaces the first (open since boot: the stub applies installs and removals at the
next boot, docs/emoji.md); `emoji remove` brings the stock font back. The emulator cannot draw the glyphs (alpha
images stop it, docs/emoji.md) and calling the reader through gdb on a stock thread's stack is not safe, so the test
reads the reader's index in RAM: the code points and file offsets it will fetch pixels by. Needs target/app-wp2.bin
(scripts/build-fw). WP2_NETSIM_INSTANCE=93."""
import asyncio
import struct
import unittest
from unittest import skipUnless

from tests.e2e import harness
from wp2apps import cli, emoji, install, paths

EMOJI_FONT = 0x380436F8  # the stock reader's single font object: +0x30 index, +0x34 count, +0x48 open
STOCK_COUNT, STOCK_FIRST = 52, 0x1F3BE
BOOT = "*** Booting Zephyr"
OUT = paths.ROOT / "runs" / "emoji"


def solid(r, g, b) -> bytes:
    return emoji.glyph(30, 30, bytes((r, g, b, 255)) * 900)


PACK = emoji.build({0x1F308: solid(255, 0, 255), 0x1F339: solid(0, 255, 0), 0x1F44B: solid(0, 0, 255)})
PACK2 = emoji.build({0x1F600: solid(255, 255, 0)})


def index(emu) -> bytes | None:
    """The index the reader loaded at boot, None when the font is not open."""
    base, count = struct.unpack("<2I", emu.peek(EMOJI_FONT + 0x30, 8))
    return emu.peek(base, count * emoji.ENTRY.size) if harness.u32(emu, EMOJI_FONT + 0x48) == 1 else None


def pack_index(data: bytes) -> bytes:
    count = struct.unpack_from("<I", data, 4)[0]
    return data[emoji.HEAD.size:emoji.HEAD.size + count * emoji.ENTRY.size]


def reboot_with(emu, *args) -> str:
    boots = emu.uart().count(BOOT)
    out = harness.cli_out(["emoji", *args, "--reboot"])
    harness.wait_boot(emu, boots)
    harness.ready(emu)  # a connection right after the boot can fail (test_app_pages_e2e)
    return out


@skipUnless(harness.E2E, "set WP2_E2E=1 (needs the emulator, netsimd, gdb and llvm-nm)")
class EmojiPackTest(unittest.TestCase):
    def test_install_refuse_remove(self):
        with harness.installed([], name="emoji") as (emu, port):
            stock = index(emu)
            self.assertEqual(len(stock), STOCK_COUNT * emoji.ENTRY.size)
            self.assertEqual(struct.unpack_from("<I", stock)[0], STOCK_FIRST)

            OUT.mkdir(parents=True, exist_ok=True)
            (OUT / "pack.font").write_bytes(PACK)
            out = reboot_with(emu, "install", OUT / "pack.font", "--hci-port", port)
            self.assertIn(f'"glyphs": {len(emoji.check(PACK))}', out)  # three, the tones and the stand-in
            self.assertEqual(index(emu), pack_index(PACK))
            self.assertNotIn("wrong default emoji code", emu.uart().rsplit(BOOT, 1)[-1])

            # a glyph of 31 x 30 would overflow the reader's cache: the stub refuses the pack
            bad = bytearray(PACK)
            bad[16 + 4:16 + 6] = struct.pack("<H", 31)
            args = type("Args", (), {"hci_port": port, "address": None})()
            with self.assertRaisesRegex(ValueError, "INVALID"):
                asyncio.run(cli.with_watch(args, lambda s: install.upload(s, emoji.EMOJI_SLOT, bytes(bad))))
            harness.ready(emu)

            # the first pack is open: the second waits for the boot
            (OUT / "pack2.font").write_bytes(PACK2)
            reboot_with(emu, "install", OUT / "pack2.font", "--hci-port", port)
            self.assertEqual(index(emu), pack_index(PACK2))

            reboot_with(emu, "remove", "--hci-port", port)
            self.assertEqual(index(emu), stock)


if __name__ == "__main__":
    unittest.main()
