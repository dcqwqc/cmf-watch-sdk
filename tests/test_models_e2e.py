"""An app declared for the Watch 3 Pro only does not start on the Watch Pro 2 loader (docs/abi-1.4.md, "Watch models")."""
import unittest
from unittest import mock, skipUnless

from tests.e2e import harness
from wp2apps import icon, package, paths


def retagged(name: str, model: str) -> bytes:
    """target/<name>.wp2app with its app_features! record declaring `model` only."""
    pkg = package.parse((paths.ROOT / "target" / f"{name}.wp2app").read_bytes())
    at = icon.DESC.size + icon.SIDE * icon.SIDE * 3 if icon.parse(pkg.image) is not None else 0
    assert pkg.image[at:at + 4] == b"WP2F", f"{name} declares no app_features!"
    image = pkg.image[:at + 5] + bytes([package.APP_MODELS[model]]) + pkg.image[at + 6:]
    return package.pack(image, name=pkg.name, version=pkg.version, entry=pkg.entry, relocs=pkg.relocs,
                        abi_minor=pkg.abi_minor, widget_icons=pkg.widget_icons)


@skipUnless(harness.E2E, "set WP2_E2E=1 (needs the emulator, netsimd and gdb)")
class ModelsTest(unittest.TestCase):
    def test_app_for_another_model_does_not_start(self):
        (paths.ROOT / "target" / "hello-wp3.wp2app").write_bytes(retagged("hello", "wp3"))
        # wp2apps install refuses it (test_install); the loader must too, for any other installer
        with mock.patch.object(package, "models", return_value=list(package.APP_MODELS)), \
                harness.installed(["loader", "hello-wp3"], name="models") as (emu, _):
            with self.assertRaisesRegex(RuntimeError, "did not start"):
                harness.open_app(emu, row=0, pause=0.5)  # the menu shows "Error -95" for 2 s
            (emu.run / "error.ppm").write_bytes((emu.run / "frame.ppm").read_bytes())
            self.assertEqual(harness.u32(emu, harness.STUB_RAM + harness.APP_BLOCK_OFF), 0)


if __name__ == "__main__":
    unittest.main()
