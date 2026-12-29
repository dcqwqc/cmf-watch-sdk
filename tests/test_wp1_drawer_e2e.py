import os
from pathlib import Path
import shutil
import struct
import tempfile
import time
import unittest

from tests import test_wp1_stub_e2e as emulator
from wp2apps import package, wp1

ROOT = Path(__file__).resolve().parent.parent
PACKAGES = Path(os.environ.get("CMF_WP1_PACKAGES", ROOT / "target/wp1"))
HOOKS = 0x183F0C40
SHARED = 0x187FFE40
SPARE = 0x187FFC80
UI_STACK, UI_STACK_SIZE = 0x01002E58, 0x1EE8
UI_STACK_RESERVE = 2048
OPENFORM_ROW = (200, 120)


class Wp1DrawerE2eTest(unittest.TestCase):
    _start_qemu = emulator.Wp1StubE2eTest._start_qemu
    _gdb_run = emulator.Wp1StubE2eTest._gdb_run

    @classmethod
    def setUpClass(cls) -> None:
        emulator.Wp1StubE2eTest.setUpClass.__func__(cls)
        names = ("wp1-core", "wp1-loader", "openform")
        if not cls.gdb or not all((PACKAGES / f"{name}.wp2app").is_file() for name in names):
            raise unittest.SkipTest("needs gdb and the packages of scripts/build-openform")
        cls.core, cls.loader, cls.openform = ((PACKAGES / f"{name}.wp2app").read_bytes() for name in names)

    def memory(self, address: int, size: int) -> bytes:
        with tempfile.NamedTemporaryFile() as out:
            self._gdb_run(self.port, [f"dump binary memory {out.name} {address:#x} {address + size:#x}"])
            return Path(out.name).read_bytes()

    def step(self) -> int:
        text = emulator._read_text(self.uart)
        new, self.read = text[self.read:], len(text)
        for word in ("FATAL", "FAULT", "SENTINEL"):
            self.assertNotIn(word, new)
        stack = self.memory(UI_STACK, UI_STACK_SIZE)
        self.assertEqual(stack[:4], b"\xf0" * 4)
        untouched = len(stack[4:]) - len(stack[4:].lstrip(b"\xaa"))
        self.assertGreater(untouched, UI_STACK_RESERVE)
        return new.count("tran=")

    def owned(self) -> bool:
        magic, *_, owned = struct.unpack("<4s4I", self.memory(SHARED, 20))
        self.assertEqual(magic, b"1WP2")
        return bool(owned)

    def press(self) -> None:
        emulator._send_button(self.input)
        time.sleep(3)

    def tap(self, x: int, y: int) -> None:
        emulator._send_tap(self.input, x, y)
        time.sleep(3)

    def ask_core(self, cmd: int, payload: bytes) -> bytes:
        self.assertLessEqual(SPARE + len(payload), SHARED)
        regs = [f"r{i}" for i in range(13)] + ["sp", "lr", "pc", "xpsr"]
        with tempfile.NamedTemporaryFile() as sent, tempfile.NamedTemporaryFile() as reply:
            Path(sent.name).write_bytes(payload)
            self._gdb_run(self.port, [
                f"tbreak *{emulator.WP1_OS_MUTEX_LOCK:#x}",
                "continue",
                *(f"set $saved_{r} = ${r}" for r in regs),
                f"restore {sent.name} binary {SPARE:#x}",
                "set $spin = ((unsigned)$sp - 32) & ~3",
                "set *(unsigned short *)$spin = 0xe7fe",
                "set $out = ((unsigned)$sp - 96) & ~3",
                "set $sp = ((unsigned)$sp - 112) & ~7",
                "set *(unsigned int *)$sp = 32",
                f"set $r0 = {cmd:#x}",
                f"set $r1 = {SPARE:#x}",
                f"set $r2 = {len(payload)}",
                "set $r3 = $out",
                "set $lr = $spin | 1",
                f"set $pc = *(unsigned int *){HOOKS + 0x10:#x} & ~1",
                "set $xpsr = $xpsr | 0x01000000",
                "tbreak *$spin",
                "continue",
                f"dump binary memory {reply.name} $out $out+32",
                *(f"set ${r} = $saved_{r}" for r in regs),
            ], timeout=40)
            return Path(reply.name).read_bytes()

    def boot(self, files: dict[str, bytes]) -> None:
        folder = Path(tempfile.mkdtemp(prefix="wp1-drawer-"))
        self.addCleanup(shutil.rmtree, folder, ignore_errors=True)
        self.port, self.read = emulator._free_tcp_port(), 0
        watch, _, self.input, _, self.uart = self._start_qemu(folder, files, "drawer", gdb_port=self.port)
        self.addCleanup(watch.stderr.close)
        self.addCleanup(watch.wait)
        self.addCleanup(watch.kill)
        self.step()

    def test_a_proven_drawer_and_app_never_write_flash(self) -> None:
        self.boot({"WP1CORE.BIN": self.core, "WP1LOAD.BIN": self.loader, "WP1A00.BIN": self.openform})
        self.press()
        self.assertGreater(self.step(), 0)
        self.assertFalse(self.owned())
        self.press()
        self.press()
        self.assertTrue(self.owned())
        self.tap(*OPENFORM_ROW)
        for _ in range(3):
            self.tap(200, 440)
        self.press()
        self.assertGreater(self.step(), 0)
        self.press()
        self.step()
        for _ in range(2):
            self.press()
            self.assertTrue(self.owned())
            self.tap(*OPENFORM_ROW)
            self.press()
            self.press()
            self.assertEqual(self.step(), 0)

    def test_a_drawer_brings_back_a_core_that_is_not_running(self) -> None:
        self.boot({"WP1CORE.BIN": self.core, "WP1LOAD.BIN": self.loader, "WP1CORE.FLG": b"wp1_"})
        hooks = (HOOKS + 0x08, HOOKS + 0x10, HOOKS + 0x14, HOOKS + 0x18, SHARED)
        self._gdb_run(self.port, [f"set *(unsigned char *){HOOKS + 0x1C:#x} = 0"]
                      + [f"set *(unsigned int *){address:#x} = 0" for address in hooks])
        self.press()
        self.step()
        self.assertFalse(self.owned())
        self.press()
        self.press()
        self.assertTrue(self.owned())
        self.step()

    def test_the_core_writes_an_uploaded_app_and_says_so(self) -> None:
        self.boot({"WP1CORE.BIN": self.core, "WP1LOAD.BIN": self.loader})
        app = package.pack(bytes(64), name="Upload", version=3, entry=0, kind=package.KIND_APP,
                           relocs=(), abi_minor=4, model="wp2")
        for chunk in wp1.build_push_chunks(2, app):
            self.assertEqual(self.ask_core(wp1.CMD_PUSH, chunk)[:4], b"WP1\0")
        found = wp1.parse_app(self.ask_core(wp1.CMD_MSG, bytes([wp1.MSG_SLOT_INFO, 2])))
        self.assertEqual((found.slot, found.name, found.image_bytes), (2, "Upload", 64))
        self.step()


if __name__ == "__main__":
    unittest.main()
