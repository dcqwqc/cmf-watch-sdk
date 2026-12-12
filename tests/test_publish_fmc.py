"""scripts/publish-fmc: the per-model record lookup and the release notes (no network)."""
import importlib.machinery
import importlib.util
import os
from pathlib import Path
import unittest
from unittest import mock

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "publish-fmc"


def load(env):
    with mock.patch.dict(os.environ, env, clear=False):
        loader = importlib.machinery.SourceFileLoader("publish_fmc", str(SCRIPT))
        spec = importlib.util.spec_from_loader("publish_fmc", loader)
        mod = importlib.util.module_from_spec(spec)
        loader.exec_module(mod)
    return mod


class PublishFmcModels(unittest.TestCase):
    def test_wp2_records_unchanged(self):
        mod = load({})
        self.assertEqual(mod.live_id("wp2", "patched"), "kqbnulphohzw2wb")
        self.assertEqual(mod.live_id("wp2", "loader"), "bfe60t13x4bgbgc")
        self.assertEqual(mod.BOARD["wp2"], "jx402_01_3089c")

    def test_wp3_needs_its_own_records(self):
        mod = load({"FMC_LIVE_PATCHED_WP3": "", "FMC_LIVE_LOADER_WP3": ""})
        with self.assertRaises(SystemExit) as e:
            mod.live_id("wp3", "patched")
        self.assertIn("FMC_LIVE_PATCHED_WP3", str(e.exception))

    def test_wp3_records_from_env(self):
        mod = load({"FMC_LIVE_PATCHED_WP3": "p3", "FMC_LIVE_LOADER_WP3": "l3"})
        self.assertEqual(mod.live_id("wp3", "patched"), "p3")
        self.assertEqual(mod.live_id("wp3", "loader"), "l3")
        self.assertEqual(mod.BOARD["wp3"], "jx402_08")
        self.assertEqual(mod.LOADER_MODEL, {"wp2": 0, "wp3": 2})

    def test_unknown_model_refused(self):
        with self.assertRaises(SystemExit):
            load({}).live_id("wp9", "patched")


fmc = load({})


class ReleaseNotes(unittest.TestCase):
    def test_note_from_subject(self):
        self.assertEqual(fmc.note("feat(loader,sdk): GPS for apps (#21)"), "- GPS for apps.")
        self.assertEqual(fmc.note("Widget templates: columns cards (#23)"), "- Widget templates: columns cards.")
        self.assertEqual(fmc.note("fix: done."), "- Done.")

    def test_changelog_prepends_and_replaces_same_version(self):
        live = {"kind": "patched", "changelog": [{"version": "v2", "stub": 9, "notes": "old"},
                                                 {"version": "v1", "stub": 8, "notes": "x"}]}
        self.assertEqual(fmc.changelog(live, "v2", 10, "new"),
                         [{"version": "v2", "notes": "new", "stub": 10}, {"version": "v1", "stub": 8, "notes": "x"}])
        self.assertEqual(fmc.changelog({"kind": "loader"}, "d", 0, "n"), [{"version": "d", "notes": "n"}])

    def test_tags_and_sources_per_model(self):
        rec = {"kind": "patched", "stub": 3}
        self.assertEqual(fmc.tag_of(rec), "stub-v3")
        self.assertEqual(fmc.tag_of(rec, "wp3"), "wp3-stub-v3")
        self.assertEqual(fmc.tag_of({"kind": "loader", "version": "2026-11-29-abc1234"}, "wp3"),
                         "wp3-loader-2026-11-29-abc1234")
        self.assertEqual(fmc.PATHS["wp3"]["patched"][0], "firmwares/fmc/wp3-stub")


if __name__ == "__main__":
    unittest.main()
