import importlib.util
import re
import shutil
import tempfile
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("bump_version", ROOT / "scripts/bump-version.py")
BUMP = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BUMP)


class BumpVersionTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        shutil.copy2(ROOT / "Cargo.toml", self.root / "Cargo.toml")
        shutil.copy2(ROOT / "Cargo.lock", self.root / "Cargo.lock")
        for manifest in (ROOT / "crates").glob("*/Cargo.toml"):
            destination = self.root / manifest.relative_to(ROOT)
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(manifest, destination)

    def tearDown(self):
        self.temp.cleanup()

    def version(self):
        text = (self.root / "Cargo.toml").read_text()
        section = text.split("[workspace.package]", 1)[1].split("\n[", 1)[0]
        return re.search(r'^version = "([^"]+)"', section, re.MULTILINE).group(1)

    def lock_versions(self):
        text = (self.root / "Cargo.lock").read_text()
        packages = {}
        for block in re.split(r"(?=^\[\[package\]\])", text, flags=re.MULTILINE):
            name = re.search(r'^name = "([^"]+)"$', block, re.MULTILINE)
            version = re.search(r'^version = "([^"]+)"$', block, re.MULTILINE)
            if name and name.group(1).startswith("telarterm-"):
                packages[name.group(1)] = version.group(1)
        return packages

    def test_feature_bump_increments_minor_and_resets_patch(self):
        before = self.version()
        expected = f"0.{int(before.split('.')[1]) + 1}.0"
        self.assertEqual(BUMP.bump(self.root, "minor"), (before, expected))
        self.assertEqual(self.version(), expected)
        self.assertEqual(set(self.lock_versions().values()), {expected})

    def test_fix_bump_increments_patch_only(self):
        before = self.version()
        expected = f"0.{before.split('.')[1]}.{int(before.split('.')[2]) + 1}"
        self.assertEqual(BUMP.bump(self.root, "patch"), (before, expected))
        self.assertEqual(self.version(), expected)
        self.assertEqual(set(self.lock_versions().values()), {expected})


if __name__ == "__main__":
    unittest.main()
