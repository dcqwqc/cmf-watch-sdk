"""firmwares/<name>/firmware.toml (wp2apps.build.load, docs/firmwares.md)."""

from pathlib import Path
import tempfile
import unittest

from wp2apps import build, paths


class LoadTest(unittest.TestCase):
    def load(self, text):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "firmware.toml").write_text(text)
            return build.load(Path(tmp))

    def test_fmc(self):
        cfg = build.load(paths.ROOT / "firmwares/fmc")
        self.assertEqual((cfg["out"], cfg["wp2"]["stub"], cfg["wp3"]["stub"]), ("target", "fmc-wp2-stub", "fmc-wp3-stub"))
        for model in ("wp2", "wp3"):  # the crate the manifest names is the one in the folder
            self.assertIn(f'name = "{cfg[model]["stub"]}"', (paths.ROOT / f"firmwares/fmc/{model}-stub/Cargo.toml").read_text())

    def test_refusals(self):
        for text, what in (("[wp2]\nstub = 'x'\nwaek = 1\n", "unknown"), ("[wp4]\nstub = 'x'\n", "unknown"),
                           ("out = 'target'\n", "no model"), ("[wp3]\nweak = 1\n", "unknown"), ("[wp2]\n", "no stub")):
            with self.subTest(text), self.assertRaisesRegex(ValueError, what):
                self.load(text)


if __name__ == "__main__":
    unittest.main()
