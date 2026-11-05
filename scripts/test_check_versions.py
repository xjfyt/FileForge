"""Version checker tests using manifests only; no Cargo or document inputs."""
from pathlib import Path
import tempfile
import unittest

from check_versions import check_versions


class VersionChecks(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        self.manifest = self.root / "Cargo.toml"
        self.lock = self.root / "Cargo.lock"
        self.manifest.write_text(
            '[workspace]\nmembers = ["crates/core", "crates/cli", "crates/mcp"]\n'
            '[workspace.package]\nversion = "0.0.1"\n', encoding="utf-8"
        )
        entries = []
        for name in ("core", "cli", "mcp"):
            member = self.root / "crates" / name
            member.mkdir(parents=True)
            (member / "Cargo.toml").write_text(
                f'[package]\nname = "fileforge-{name}"\nversion.workspace = true\n',
                encoding="utf-8",
            )
            entries.append(f'[[package]]\nname = "fileforge-{name}"\nversion = "0.0.1"\n')
        self.lock.write_text("\n".join(entries), encoding="utf-8")

    def test_matching_versions(self):
        self.assertEqual(check_versions(self.root), [])

    def test_wrong_workspace_version(self):
        self.manifest.write_text(self.manifest.read_text().replace("0.0.1", "0.1.0"))
        self.assertTrue(any("must be 0.0.1" in e for e in check_versions(self.root)))

    def test_each_lock_version_must_match(self):
        original = self.lock.read_text()
        for name in ("core", "cli", "mcp"):
            with self.subTest(name=name):
                self.lock.write_text(original.replace(
                    f'name = "fileforge-{name}"\nversion = "0.0.1"',
                    f'name = "fileforge-{name}"\nversion = "0.1.0"',
                ))
                self.assertEqual(len(check_versions(self.root)), 1)

    def test_member_must_inherit(self):
        member = self.root / "crates/core/Cargo.toml"
        member.write_text(member.read_text().replace('version.workspace = true', 'version = "0.0.1"'))
        self.assertTrue(any("must inherit" in e for e in check_versions(self.root)))

    def test_missing_local_entry(self):
        self.lock.write_text(self.lock.read_text().replace(
            'name = "fileforge-mcp"', 'name = "other-package"'
        ))
        self.assertTrue(any("exactly one" in e for e in check_versions(self.root)))

    def test_duplicate_local_entry(self):
        self.lock.write_text(self.lock.read_text() +
                            '\n[[package]]\nname = "fileforge-mcp"\nversion = "0.0.1"\n')
        self.assertTrue(any("exactly one" in e for e in check_versions(self.root)))

    def test_registry_versions_are_unrelated(self):
        self.lock.write_text(self.lock.read_text() +
                            '\n[[package]]\nname = "fileforge-mcp"\nversion = "0.1.0"\n'
                            'source = "registry+https://github.com/rust-lang/crates.io-index"\n')
        self.assertEqual(check_versions(self.root), [])


if __name__ == "__main__":
    unittest.main()
