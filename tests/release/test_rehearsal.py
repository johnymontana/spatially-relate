"""Negative controls for promotion. These tiny files never leave a temporary folder."""

import hashlib
import json
from pathlib import Path
import tempfile
import unittest

from rehearse import PLATFORMS, pack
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
        def check():
            verify(self.root, "extension", "1", "revision")

        for target, suffix in PLATFORMS.items():
            name = f"extension-1-{suffix}.tar.gz"
            (self.root / (suffix + ".log")).write_text("fixture")
            asset = self.root / name
            asset.write_bytes(b"sample")
            record = dict(target=target, archive=name, tool="1", host="1.7.0", commit="revision",
                          query="query", total=1, sha256=hashlib.sha256(b"sample").hexdigest())
            evidence = self.root / (name + ".json")
            evidence.write_text(json.dumps(record))
        check()
        self.assertEqual(len((self.root / "SHA256SUMS").read_text().splitlines()), 6)
        for name in ["LICENSE", "NOTICE"]:
            self.assertTrue((self.root / name).read_text().strip())
        bad = asset.rename(self.root / "extension-1-ubuntu-22.04-X64.tar.gz")
        self.assertRaisesRegex(ValueError, "unexpected archive", check)
        bad.rename(asset)
        for patch in [dict(commit="other"), dict(query=""), dict(total=None)]:
            evidence.write_text(json.dumps({**record, **patch}))
            self.assertRaises(ValueError, check)
        evidence.write_text(json.dumps(record))
        asset.write_bytes(b"changed")
        self.assertRaisesRegex(ValueError, "digest mismatch", check)


if __name__ == "__main__":
    unittest.main()
