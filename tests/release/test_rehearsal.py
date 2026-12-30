"""Negative controls for promotion. These tiny files never leave a temporary folder."""

import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import version
from rehearse import PLATFORMS, ROOT, pack, render
from verify import verify


class Release(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def test_missing_binary_and_mode(self):
        manifest = self.root / "extension.json"
        manifest.write_text("{}")
        binary = self.root / "package"
        self.assertRaisesRegex(ValueError, "invalid package manifest", pack,
                               self.root / "test.tar.gz", "package", manifest, binary)
        manifest.write_text(json.dumps(dict(kind="command", name="package")))
        for present in (False, True):
            if present:
                binary.write_bytes(b"sample")
                binary.chmod(0o644)
            with self.assertRaises(ValueError):
                pack(self.root / "test.tar.gz", "package", manifest, binary)

    def test_mixed_commit_wrong_suffix_missing_evidence_and_changed_archive(self):
        commit = "a" * 40

        def check():
            verify(self.root, "1.0.0", commit, names=["extension", "other"])

        installer = hashlib.sha256(render("1.0.0", commit).encode()).hexdigest()
        for target, suffix in PLATFORMS.items():
            (self.root / (suffix + ".log")).write_text("fixture")
            for package in ("extension", "other"):
                name = f"{package}-1.0.0-{suffix}.tar.gz"
                asset = self.root / name
                asset.write_bytes(b"sample")
                record = dict(target=target, archive=name, tool="1.0.0", host="1.7.0", commit=commit, query="query",
                              total=1, sha256=hashlib.sha256(b"sample").hexdigest(), installer=installer)
                evidence = self.root / (name + ".json")
                evidence.write_text(json.dumps(record))
        check()
        self.assertEqual(len((self.root / "SHA256SUMS").read_text().splitlines()), 11)
        for name in ["LICENSE", "NOTICE"]:
            self.assertTrue((self.root / name).read_text().strip())
        self.assertIn(f'COMMIT="{commit}"', (self.root / "install.sh").read_text())
        bad = asset.rename(self.root / "extension-1.0.0-ubuntu-22.04-X64.tar.gz")
        self.assertRaisesRegex(ValueError, "unexpected archive", check)
        bad.rename(asset)
        for patch in [dict(commit="other"), dict(query=""), dict(total=None), dict(installer="other")]:
            evidence.write_text(json.dumps({**record, **patch}))
            self.assertRaises(ValueError, check)
        evidence.write_text(json.dumps(record))
        asset.write_bytes(b"changed")
        self.assertRaisesRegex(ValueError, "digest mismatch", check)

    def test_unrendered_installer_refuses(self):
        result = subprocess.run(["sh", ROOT / "tests/release/install.sh"], capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("template", result.stderr)

    def copy(self):
        """A repository holding only the files that state a version."""
        root = self.root / "repo"
        paths = {"LICENSE", "mcp/LICENSE", "mcp/PYPI.md", "examples/py/LICENSE", "tests/release/install.sh",
                 *version.CHANGELOGS.values()}
        for track in version.CHANGELOGS:
            paths |= {file for file, _, _ in version.places(track, version.current(track))}
        paths |= {str(p.relative_to(ROOT)) for p in ROOT.glob("*/*/Cargo.toml")}
        for path in paths:
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(ROOT / path, root / path)
        # Start each changelog from a known state, whatever has been released.
        for path in version.CHANGELOGS.values():
            (root / path).write_text("# Changelog\n\n## Unreleased\n\n- A [change](docs/a.md)\n")
        return root

    def test_prepare_moves_every_version_and_requests_one_release(self):
        root = self.copy()

        def git(*args):
            return subprocess.check_output(
                ["git", "-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", *args],
                cwd=root, text=True).strip()

        def commit():
            git("add", "-A")
            git("commit", "-qm", "change")
            return git("rev-parse", "HEAD")

        git("init", "-q")
        start = commit()
        for track in version.CHANGELOGS:
            self.assertIsNone(version.requested(track, start, root))
        old = version.current("native", root)
        new = version.prepare("native", "minor", root)
        self.assertEqual(new, version.bumped(old, "minor"))
        lock = (root / "Cargo.lock").read_text()
        for name in version.packages(root):
            self.assertIn(f'name = "{name}"\nversion = "{new}"\n', lock)
        # Nothing but the workspace's own entries moved.
        restored = re.sub(rf'^version = "{re.escape(new)}"$', f'version = "{old}"', lock, flags=re.M)
        self.assertEqual(restored, re.sub(rf'^version = "{re.escape(new)}"$', f'version = "{old}"',
                                          (ROOT / "Cargo.lock").read_text(), flags=re.M))
        released = commit()
        self.assertEqual(version.requested("native", start, root), (new, f"- A [change](https://github.com/johnymontana/spatially-relate/blob/v{new}/docs/a.md)"))
        self.assertIsNone(version.requested("python", start, root))
        self.assertIsNone(version.requested("native", released, root))
        # Notes for the next release request nothing, and a release needs notes.
        with self.assertRaisesRegex(SystemExit, "Add release notes"):
            version.prepare("native", "patch", root)
        with self.assertRaisesRegex(SystemExit, "first release"):
            path = root / "CHANGELOG.md"
            path.write_text(path.read_text().replace("## Unreleased\n", "## Unreleased\n\n- Next\n", 1))
            version.prepare("native", "initial", root)
        self.assertIsNone(version.requested("native", released, root))
        self.assertEqual(version.prepare("python", "initial", root), version.current("python", root))
        self.assertRaises(SystemExit, version.requested, "native", "", root)

    def test_check_finds_a_version_left_behind(self):
        root = self.copy()
        version.check(root)
        path = root / "mcp/pyproject.toml"
        path.write_text(path.read_text().replace(f'version = "{version.current("native")}"', 'version = "9.9.9"', 1))
        with self.assertRaisesRegex(SystemExit, "mcp/pyproject.toml"):
            version.check(root)


if __name__ == "__main__":
    unittest.main()
