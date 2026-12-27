import contextlib
import importlib.util
import io
import json
from pathlib import Path
import tempfile
import unittest


SCRIPT = Path(__file__).with_name("generate-updater-manifest.py")
SPEC = importlib.util.spec_from_file_location("generate_updater_manifest", SCRIPT)
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


class GenerateUpdaterManifestTest(unittest.TestCase):
    def setUp(self):
        self.tempdir = tempfile.TemporaryDirectory()
        self.root = Path(self.tempdir.name)
        self.installer = self.root / "Apex Replay_0.3.0_x64-setup.exe"
        self.installer.write_bytes(b"installer")
        self.signature = Path(str(self.installer) + ".sig")
        self.signature.write_text("untrusted signature\nbase64==\n", encoding="utf-8")
        self.output = self.root / "output" / "latest.json"

    def tearDown(self):
        self.tempdir.cleanup()

    def generate(self, *extra):
        with contextlib.redirect_stdout(io.StringIO()):
            MODULE.main(["--tag", "v0.3.0", "--output", str(self.output), *extra])
        return json.loads(self.output.read_text(encoding="utf-8"))

    def test_discovers_nsis_signature_and_normalizes_github_asset_filename(self):
        notes = self.root / "notes.txt"
        notes.write_text("修复录制问题\n改进更新体验", encoding="utf-8")
        manifest = self.generate("--nsis-dir", str(self.root), "--notes-file", str(notes))
        self.assertEqual(manifest["version"], "0.3.0")
        self.assertEqual(manifest["notes"], "修复录制问题\n改进更新体验")
        self.assertTrue(manifest["pub_date"].endswith("Z"))
        platform = manifest["platforms"]["windows-x86_64"]
        self.assertEqual(platform["signature"], "untrusted signature\nbase64==")
        self.assertEqual(
            platform["url"],
            "https://github.com/w1034611853/apex/releases/download/v0.3.0/"
            "Apex.Replay_0.3.0_x64-setup.exe",
        )
        self.assertNotIn("%20", platform["url"])

    def test_explicit_paths_and_custom_repository(self):
        manifest = self.generate(
            "--exe",
            str(self.installer),
            "--sig",
            str(self.signature),
            "--repo",
            "example/replay",
            "--notes",
            "Bug fixes",
        )
        self.assertEqual(manifest["notes"], "Bug fixes")
        self.assertIn("example/replay", manifest["platforms"]["windows-x86_64"]["url"])

    def test_rejects_incomplete_explicit_paths(self):
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr), self.assertRaises(SystemExit) as raised:
            self.generate("--exe", str(self.installer))
        self.assertEqual(raised.exception.code, 2)
        self.assertIn("--exe requires --sig", stderr.getvalue())

    def test_rejects_ambiguous_nsis_directory(self):
        (self.root / "Other_0.3.0_x64-setup.exe").write_bytes(b"other")
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr), self.assertRaises(SystemExit) as raised:
            self.generate("--nsis-dir", str(self.root))
        self.assertEqual(raised.exception.code, 2)
        self.assertIn("expected exactly one", stderr.getvalue())


if __name__ == "__main__":
    unittest.main()
