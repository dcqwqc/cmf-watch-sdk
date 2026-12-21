"""scripts/publish-fmc: the per-model record lookup and the release notes (no network)."""
import importlib.machinery
import importlib.util
import contextlib
import hashlib
import io
import json
import tempfile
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

    def test_cinder_own_firmware_record_wp2_loader(self):
        mod = load({"FMC_LIVE_PATCHED_CINDER": "c1"})
        self.assertEqual(mod.live_id("cinder", "patched"), "c1")
        self.assertEqual(mod.BOARD["cinder"], mod.BOARD["wp2"])
        with self.assertRaises(SystemExit):
            mod.live_id("cinder", "loader")
        self.assertEqual(mod.tag_of({"kind": "custom", "stub": 14}, "cinder"), "cinder-stub-v14")
        self.assertIn("firmwares/cinder/wp2-stub", mod.PATHS["cinder"]["patched"])
        self.assertEqual(mod.changelog({"kind": "custom"}, "v1", 14, "n"), [{"version": "v1", "notes": "n", "stub": 14}])

    def test_unknown_model_refused(self):
        with self.assertRaises(SystemExit):
            load({}).live_id("wp9", "patched")


fmc = load({})


class ReleaseNotes(unittest.TestCase):
    def test_note_from_subject(self):
        self.assertEqual(fmc.note("feat(loader,sdk): GPS for apps (#21)"), "- GPS for apps.")
        self.assertEqual(fmc.note("Widget templates: columns cards (#23)"), "- Widget templates: columns cards.")
        self.assertEqual(fmc.note("fix: done."), "- Done.")

    def test_notes_leave_out_other_firmwares_and_internal_commits(self):
        subjects = ["Double press of the crown starts an app picked in the stock Settings (stub 25)",
                    "figOS stub: INFO of the shell's slot, INFO/BEGIN/DELETE of WASM_SLOT",
                    "feat(figos): figOS as an alternative Watch Pro 2 firmware, one image (#79)",
                    "feat(stub): a row per app in the Watch 3 Pro's stock app list (stub 21)",
                    "feat(wp3): goal buzz on a type 5 face widget's goal clips",
                    "refactor(core): app order and titles in wp2-core",
                    "feat(stub): Cinder's interactive back swipe (stub 17)"]
        kept = lambda model: [s for s in subjects if fmc.ours(s, model)]
        self.assertEqual(kept("cinder"), [subjects[0], subjects[6]])
        self.assertEqual(kept("wp2"), [subjects[0]])
        self.assertEqual(kept("wp3"), [subjects[0], subjects[3], subjects[4]])
        self.assertEqual(len(kept("figos")), 6)  # its own repository: only internal commits go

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
        self.assertEqual(fmc.tag_of({"kind": "custom", "stub": 19, "version": "1.0.0.73-figos.3"}, "figos"), "figos-v3")


class PromotionVerification(unittest.TestCase):
    def promote(self, tested, checksum=None):
        data = b"synthetic loader package"
        rec = {"published": False, "kind": "loader", "version": "test", "stub": 0,
               "description": "Synthetic release", "source": "https://example.invalid/sdk", "tested": tested}
        calls = []
        def call(method, path, token, fields=None, upload=None):
            calls.append((method, fields))
            return rec if path.endswith("/draft") else {"id": "live", "kind": "loader"}
        with tempfile.TemporaryDirectory() as out, mock.patch.object(fmc, "login", return_value="synthetic"), \
             mock.patch.object(fmc, "call", side_effect=call), mock.patch.object(fmc, "file_of", return_value=data), \
             mock.patch.object(fmc, "live_id", return_value="live"), contextlib.redirect_stdout(io.StringIO()):
            fmc.promote("draft", checksum or hashlib.sha256(data).hexdigest(), out)
            self.assertEqual((Path(out) / "loader.wp2app").read_bytes(), data)
        return calls

    def test_emulator_only_release_is_not_marked_hardware_tested(self):
        fields = next(fields for method, fields in self.promote("emulator") if method == "PATCH")
        self.assertEqual(fields["tested"], "emulator")

    def test_explicit_hardware_verification_is_preserved(self):
        fields = next(fields for method, fields in self.promote("hardware") if method == "PATCH")
        self.assertEqual(fields["tested"], "hardware")

    def test_unknown_verification_level_is_refused(self):
        for tested in (None, "unknown"):
            with self.subTest(tested=tested), self.assertRaisesRegex(SystemExit, "verification level"):
                self.promote(tested)

    def test_wrong_image_digest_is_refused(self):
        with self.assertRaisesRegex(SystemExit, "not the one"):
            self.promote("emulator", "0" * 64)



class LoaderDraft(unittest.TestCase):
    """A Watch 3 Pro loader draft against a fake FMC: `drafts` are the unpublished records it lists."""
    def draft(self, drafts=(), env=None, live_image=""):
        body = b"\0" * 16
        pkg = bytearray(b"WP2A\0\0\x01" + b"\0" * 0x39)
        pkg[0x38] = 2
        pkg[0x30:0x34] = __import__("zlib").crc32(body).to_bytes(4, "little")
        live = {"id": "live", "image": live_image, "name": "App Loader", "summary": "", "description": "d",
                "device": "watch_3_pro", "author": "a", "kind": "loader", "base": "", "stub": 0, "version": "0",
                "changelog": []}
        sent = []
        def call(method, path, token, fields=None, upload=None):
            if method == "GET":
                return {"items": list(drafts)} if "?" in path else live
            sent.append((method, path, fields))
            return {"id": path.rsplit("/", 1)[-1] if method == "PATCH" else "new"}
        out = io.StringIO()
        with tempfile.TemporaryDirectory() as d, mock.patch.object(fmc, "login", return_value="t"), \
             mock.patch.object(fmc, "call", side_effect=call), \
             mock.patch.object(fmc, "file_of", return_value=bytes(pkg) + body), \
             mock.patch.object(fmc, "live_id", return_value="live"), \
             mock.patch.dict(os.environ, {"GITHUB_SHA": "abc1234def", "FMC_NOTES": "first", "FMC_AUTO": "", **(env or {})}), \
             contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()):
            path = Path(d) / "loader-wp3.wp2app"
            path.write_bytes(bytes(pkg) + body)
            fmc.draft("loader", str(path), "wp3")
        return sent, out.getvalue().strip()

    def test_live_record_without_image_is_not_read(self):
        with mock.patch.object(fmc, "file_of", side_effect=AssertionError):
            sent, _ = self.draft()
        self.assertEqual(sent[0][0], "POST")
        self.assertEqual(sent[0][2]["kind"], "loader")

    def test_the_draft_of_the_same_record_is_replaced(self):
        other = {"id": "other", "name": "Someone's App Loader (draft 1111111)"}
        mine = {"id": "mine", "name": "App Loader (draft 0000000)"}
        sent, printed = self.draft([other, mine])
        self.assertEqual([(m, p) for m, p, _ in sent], [("PATCH", f"{fmc.RECORDS}/mine")])
        self.assertEqual(sent[0][2]["name"], "App Loader (draft abc1234)")
        self.assertEqual(printed, "mine")

    def test_nothing_new_is_skipped_on_push_refused_by_hand(self):
        with self.assertRaises(SystemExit) as e:  # the live loader is this same build
            self.draft(live_image="loader.wp2app")
        self.assertIn("refused", str(e.exception.code))
        with self.assertRaises(SystemExit) as e:
            self.draft(env={"FMC_AUTO": "1"}, live_image="loader.wp2app")
        self.assertEqual(e.exception.code, 0)


class CustomFirmwareDraft(unittest.TestCase):
    def test_version_counts_on_from_the_draft(self):
        live = {"id": "live", "image": "", "name": "figOS", "summary": "", "description": "d", "device": "watch_pro_2",
                "author": "a", "kind": "custom", "base": "", "stub": 0, "version": "1.0.0.73-figos.0", "changelog": []}
        old = {"id": "mine", "kind": "custom", "name": "figOS (draft 0000000)", "version": "1.0.0.73-figos.1",
               "changelog": [{"version": "1.0.0.73-figos.1", "notes": "first", "stub": 19}]}
        sent = []
        def call(method, path, token, fields=None, upload=None):
            if method == "GET":
                return {"items": [old]} if "?" in path else live
            sent.append(fields)
            return {"id": "mine"}
        img = bytearray(0x80)
        img[0x60:0x60 + 14] = b"jx402_01_3089c"
        with tempfile.TemporaryDirectory() as d, mock.patch.object(fmc, "login", return_value="t"), \
             mock.patch.object(fmc, "call", side_effect=call), mock.patch.object(fmc, "live_id", return_value="live"), \
             mock.patch.object(fmc.subprocess, "run", return_value=mock.Mock(stdout="ok", stderr="")), \
             mock.patch.dict(os.environ, {"GITHUB_SHA": "abc1234def", "FMC_NOTES": "second", "FMC_AUTO": ""}), \
             contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            path = Path(d) / "fw-figos.bin"
            path.write_bytes(bytes(img))
            fmc.draft("firmware", str(path), "figos")
        self.assertEqual(sent[0]["version"], "1.0.0.73-figos.2")
        self.assertEqual([e["version"] for e in json.loads(sent[0]["changelog"])],
                         ["1.0.0.73-figos.2", "1.0.0.73-figos.1"])

    def figos_draft(self, live_image, env):
        live = {"id": "live", "image": "fw.bin" if live_image is not None else "", "name": "figOS", "summary": "",
                "description": "d", "device": "watch_pro_2", "author": "a", "kind": "custom", "base": "", "stub": 19,
                "version": "1.0.0.73-figos.3", "changelog": [], "collectionId": "c"}
        img = bytearray(0x80)
        img[0x60:0x60 + 14] = b"jx402_01_3089c"
        sent = []
        def call(method, path, token, fields=None, upload=None):
            if path.startswith("/api/files/"):
                return live_image
            if method == "GET":
                return {"items": []} if "?" in path else live
            sent.append(fields)
            return {"id": "new"}
        with tempfile.TemporaryDirectory() as d, mock.patch.object(fmc, "login", return_value="t"), \
             mock.patch.object(fmc, "call", side_effect=call), mock.patch.object(fmc, "live_id", return_value="live"), \
             mock.patch.object(fmc.subprocess, "run", return_value=mock.Mock(stdout="ok", stderr="")), \
             mock.patch.dict(os.environ, {"GITHUB_SHA": "abc1234def", "FMC_NOTES": "n", "FMC_STUB": "19", **env}), \
             contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            path = Path(d) / "fw-figos.bin"
            path.write_bytes(bytes(img))
            if live_image == b"same":
                live_image = bytes(img)
            fmc.draft("firmware", str(path), "figos")
        return sent

    def test_figos_is_new_by_its_image_not_its_stub(self):
        sent = self.figos_draft(b"another image", {"FMC_AUTO": ""})  # the same stub as the live record's
        self.assertEqual(sent[0]["version"], "1.0.0.73-figos.4")
        self.assertEqual(sent[0]["stub"], 19)

    def test_figos_same_image_is_skipped_on_push(self):
        with self.assertRaises(SystemExit) as e:
            self.figos_draft(b"same", {"FMC_AUTO": "1"})
        self.assertEqual(e.exception.code, 0)


if __name__ == "__main__":
    unittest.main()
