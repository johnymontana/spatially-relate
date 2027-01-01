"""Prepare, detect and check releases of the native extensions and the Python helper.

The browser package keeps its own script, browser/scripts/release.mjs, and the
same rule applies here: only a new dated changelog heading that reaches main
requests publication. Editing Unreleased never does.

    python3 tests/release/version.py check
    python3 tests/release/version.py prepare native minor
    python3 tests/release/version.py requested native
"""

import argparse
import datetime
import json
import os
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[2]
CHANGELOGS = {"native": "CHANGELOG.md", "python": "examples/py/CHANGELOG.md"}
HEADING = re.compile(r"\d+\.\d+\.\d+ - \d{4}-\d{2}-\d{2}")


def require(test, reason):
    if not test:
        raise SystemExit(reason)


def packages(root=ROOT):
    return sorted(p.parents[1].name for p in root.glob("extensions/*/package/extension.json"))


def current(track, root=ROOT):
    path = "Cargo.toml" if track == "native" else "examples/py/pyproject.toml"
    return re.search(r'^version = "(\d+\.\d+\.\d+)"$', (root / path).read_text(encoding="utf-8"), re.M)[1]


def changelog(text):
    """Return the title, the Unreleased notes and the released sections, newest first."""
    title, pending, *history = re.split(r"^## ", text, flags=re.M)
    require(pending.startswith("Unreleased\n"), "Expected an Unreleased section first")
    for section in history:
        header, _, notes = section.partition("\n")
        require(HEADING.fullmatch(header), f"Expected 'X.Y.Z - YYYY-MM-DD', found {header!r}")
        require(notes.strip(), f"Release notes for {header} are empty")
    return title, pending.partition("\n")[2].strip(), history


def bumped(version, bump):
    major, minor, patch = map(int, version.split("."))
    return {"patch": f"{major}.{minor}.{patch + 1}", "minor": f"{major}.{minor + 1}.0",
            "major": f"{major + 1}.0.0"}[bump]


def places(track, version, root=ROOT):
    """Every string that states the version: the path, the text and how often it occurs."""
    if track == "python":
        return [("examples/py/pyproject.toml", f'\nversion = "{version}"\n', 1),
                ("examples/site/runtime.qmd", f"Python helper {version}", 1)]
    found = [("Cargo.toml", f'\nversion = "{version}"\n', 1),
             ("crates/relate-geo-web/package.json", f'"version": "{version}"', 1),
             ("crates/relate-geo-web/package-lock.json", f'"name": "relate-geo-web",\n  "version": "{version}"', 1),
             ("crates/relate-geo-web/package-lock.json", f'"name": "relate-geo-web",\n      "version": "{version}"', 1),
             ("mcp/pyproject.toml", f'\nversion = "{version}"\n', 1),
             ("mcp/server.json", f'"version": "{version}"', 2),
             ("examples/site/runtime.qmd", f"native extensions {version}", 1),
             ("README.md", f"[![Spatial extensions {version}]", 1),
             ("README.md", f"spatial_extensions-{version}-", 1)]
    found += [(f"extensions/{name}/package/extension.json", f'"version": "{version}"', 1) for name in packages(root)]
    for path in sorted(root.glob("*/*/Cargo.toml")):
        text = path.read_text(encoding="utf-8")
        if re.search(r"^version\.workspace = true$", text, re.M):
            name = re.search(r'^name = "([^"]+)"', text, re.M)[1]
            found.append(("Cargo.lock", f'name = "{name}"\nversion = "{version}"\n', 1))
    return found


def check(root=ROOT):
    for track, path in CHANGELOGS.items():
        version = current(track, root)
        _, _, history = changelog((root / path).read_text(encoding="utf-8"))
        require(not history or history[0].split(" ")[0] == version,
                f"{path} and the {track} version {version} differ")
        for file, text, count in places(track, version, root):
            require((root / file).read_text(encoding="utf-8").count(text) == count,
                    f"{file}: expected {text.strip()!r} {count} time(s)")
    names = packages(root)
    # The host picks an asset by its "<name>-" prefix, so no name may extend another.
    clash = [(a, b) for a in names for b in names if b.startswith(a + "-")]
    require(not clash, f"Asset names would be ambiguous in one release: {clash}")
    listed = re.search(r'^PACKAGES="([^"]*)"$', (root / "tests/release/install.sh").read_text(), re.M)[1].split()
    require(sorted(listed) == names, "tests/release/install.sh lists different packages")
    for copy in ("mcp/LICENSE", "examples/py/LICENSE"):
        require((root / copy).read_bytes() == (root / "LICENSE").read_bytes(), f"{copy} differs from LICENSE")
    server = json.loads((root / "mcp/server.json").read_text())
    require(f"<!-- mcp-name: {server['name']} -->" in (root / "mcp/PYPI.md").read_text(),
            "The MCP registry needs its server name in mcp/PYPI.md")


def prepare(track, bump, root=ROOT):
    check(root)
    path = root / CHANGELOGS[track]
    title, notes, history = changelog(path.read_text(encoding="utf-8"))
    require(notes, f"Add release notes under Unreleased in {CHANGELOGS[track]} first")
    old = new = current(track, root)
    if bump == "initial":
        require(not history, "Only the first release may use the existing version")
    else:
        new = bumped(old, bump)
        for file, text, _ in places(track, old, root):
            source = (root / file).read_text(encoding="utf-8")
            (root / file).write_text(source.replace(text, text.replace(old, new)), encoding="utf-8")
    today = datetime.datetime.now(datetime.timezone.utc).date()
    release = f"{new} - {today}\n\n{notes}\n\n"
    path.write_text("## ".join([title, "Unreleased\n\n", release, *history]).rstrip() + "\n", encoding="utf-8")
    check(root)
    return new


def requested(track, before, root=ROOT):
    """The version whose heading this push introduced, with its notes, or None."""
    require(re.fullmatch(r"[0-9a-f]{40}", before or ""), "Expected the previous commit in PREVIOUS_SHA")
    _, _, history = changelog((root / CHANGELOGS[track]).read_text(encoding="utf-8"))
    if not history:
        return None
    version = history[0].split(" ")[0]
    previous = subprocess.run(["git", "show", f"{before}:{CHANGELOGS[track]}"], cwd=root,
                              capture_output=True, text=True)
    if previous.returncode:
        # The first release of a changelog is the only push that may lack one before it.
        subprocess.run(["git", "cat-file", "-e", before + "^{commit}"], cwd=root, check=True)
    if f"\n## {version} - " in previous.stdout:
        return None
    notes = history[0].partition("\n")[2].strip()
    if track == "native":
        # Links relative to the repository root do not resolve on a release page.
        notes = re.sub(r"\]\((?!https?://|#)", f"](https://github.com/johnymontana/spatially-relate/blob/v{version}/", notes)
    return version, notes


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("check")
    command = commands.add_parser("prepare")
    command.add_argument("track", choices=CHANGELOGS)
    command.add_argument("bump", choices=["patch", "minor", "major", "initial"])
    command = commands.add_parser("requested")
    command.add_argument("track", choices=CHANGELOGS)
    args = parser.parse_args()
    if args.command == "check":
        check()
        print("Release versions agree:", ", ".join(f"{track} {current(track)}" for track in CHANGELOGS))
    elif args.command == "prepare":
        print(prepare(args.track, args.bump))
    else:
        check()
        found = requested(args.track, os.environ.get("PREVIOUS_SHA"))
        if found:
            version, notes = found
            Path("notes.md").write_text(notes + "\n", encoding="utf-8")
            with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
                output.write(f"version={version}\n")
        print("Release requested:" if found else "No new release heading", found[0] if found else "")


if __name__ == "__main__":
    main()
