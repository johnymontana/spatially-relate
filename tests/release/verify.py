"""Assemble checksums only for a complete, matching set of rehearsal artifacts."""

import argparse
import hashlib
import json
from pathlib import Path

from rehearse import PLATFORMS, ROOT, render, require
from version import packages


def verify(root, version, commit, names=None):
    names = names or packages()
    checksums = []

    def record(filename, data):
        checksums.append(f"{hashlib.sha256(data).hexdigest()}  {filename}\n")

    expected = {f"{name}-{version}-{platform}.tar.gz" for name in names for platform in PLATFORMS.values()}
    require({p.name for p in root.glob("*.tar.gz")} == expected, "missing or unexpected archive")
    installer = render(version, commit).encode()
    for target, suffix in sorted(PLATFORMS.items()):
        require((root / (suffix + ".log")).stat().st_size > 0, f"missing installation log for {suffix}")
        for name in names:
            filename = f"{name}-{version}-{suffix}.tar.gz"
            data = json.loads((root / (filename + ".json")).read_bytes())
            require(data["target"] == target and data["commit"] == commit and data["archive"] == filename
                    and data["tool"] == version and data["host"] == "1.7.0", "mismatched rehearsal record")
            require(data["query"] and isinstance(data["total"], int), "missing query result")
            require(data["installer"] == hashlib.sha256(installer).hexdigest(), f"{suffix} rehearsed another install.sh")
            archive = (root / filename).read_bytes()
            require(hashlib.sha256(archive).hexdigest() == data["sha256"], f"digest mismatch for {filename}")
            record(filename, archive)
    for filename, data in (("LICENSE", (ROOT / "LICENSE").read_bytes()),
                           ("NOTICE", (ROOT / "browser/NOTICE").read_bytes()), ("install.sh", installer)):
        (root / filename).write_bytes(data)
        record(filename, data)
    (root / "SHA256SUMS").write_text("".join(checksums), encoding="ascii")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("version")
    parser.add_argument("commit")
    verify(**vars(parser.parse_args()))
