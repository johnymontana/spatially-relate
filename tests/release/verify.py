"""Assemble checksums only for a complete, matching set of rehearsal artifacts."""

import argparse
import hashlib
import json
from pathlib import Path

from rehearse import PLATFORMS, ROOT, require


def verify(root, name, version, commit):
    checksums = []
    expected = {f"{name}-{version}-{platform}.tar.gz" for platform in PLATFORMS.values()}
    require({p.name for p in root.glob("*.tar.gz")} == expected, "missing or unexpected archive")
    for target, suffix in sorted(PLATFORMS.items()):
        filename = f"{name}-{version}-{suffix}.tar.gz"
        require((root / (suffix + ".log")).stat().st_size > 0, f"missing installation log for {suffix}")
        data = json.loads((root / (filename + ".json")).read_bytes())
        require(data["target"] == target and data["commit"] == commit and data["archive"] == filename
                and data["tool"] == version and data["host"] == "1.7.0", "mismatched rehearsal record")
        require(data["query"] and isinstance(data["total"], int), "missing query result")
        digest = hashlib.sha256((root / filename).read_bytes()).hexdigest()
        require(digest == data["sha256"], f"digest mismatch for {filename}")
        checksums.append(f"{digest}  {filename}\n")
    for source in (ROOT / "LICENSE", ROOT / "browser/NOTICE"):
        data = source.read_bytes()
        (root / source.name).write_bytes(data)
        checksums.append(f"{hashlib.sha256(data).hexdigest()}  {source.name}\n")
    (root / "SHA256SUMS").write_text("".join(checksums), encoding="ascii")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("name")
    parser.add_argument("version")
    parser.add_argument("commit")
    verify(**vars(parser.parse_args()))
