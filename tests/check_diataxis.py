"""Check that every site page has one Diátaxis kind and sits in the matching section."""
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
SITE = ROOT / "examples/site"
sys.path.insert(0, str(SITE))

from _diataxis import KINDS, OUTSIDE, SECTIONS, entries, href, sidebars  # noqa: E402
from _reference import reference  # noqa: E402


def front(path):
    """The `diataxis:` value a page declares, or None."""
    head = path.read_text(encoding="utf-8").split("\n---\n", 1)[0]
    found = [line.split(":", 1)[1].strip() for line in head.splitlines() if line.startswith("diataxis:")]
    return found[0] if found else None


def check():
    stored = (SITE / "_sidebar.yml").read_text()  # as committed, before it is regenerated
    reference()
    commands = sorted(p.parents[1].name for p in (ROOT / "extensions").glob("*/package/extension.json"))
    listed = [entry for _, entry in entries()]
    repeated = sorted({entry for entry in listed if listed.count(entry) > 1})
    assert not repeated, f"Listed in more than one section: {repeated}"
    for section, entry in entries():
        path = SITE / href(entry, commands)
        if entry.startswith("notebooks/"):
            path = ROOT / "examples" / entry
            assert path.is_file(), entry
            continue
        assert path.is_file(), f"{entry} is listed under {section} but {path.relative_to(ROOT)} does not exist"
        assert front(path) == section, f"{path.relative_to(ROOT)} declares {front(path)!r}, listed under {section!r}"
    # Every hand-written page is placed, or is named as outside the four kinds.
    for path in SITE.glob("*.qmd"):
        assert path.name in listed or path.name in OUTSIDE, f"Place {path.name} in _diataxis.py"
    # Every generated page is placed and sits in its section's folder.
    for section in KINDS:
        for path in (SITE / section).glob("*.qmd"):
            if path.stem != "index":
                assert path.stem in listed, f"Place {section}/{path.name} in _diataxis.py"
            assert front(path) == section, path
        assert (SITE / section / "index.qmd").is_file(), section
        assert any(name for _, names in SECTIONS[section] for name in names), section
    assert stored == sidebars(commands), "Stale _sidebar.yml. Run python3 examples/site/_notebooks.py and commit it"
    assert not any(line.startswith("examples/site/_sidebar.yml") for line in (ROOT / ".gitignore").read_text().splitlines())
    print(f"Checked {len(listed)} pages in {len(KINDS)} Diátaxis sections")


if __name__ == "__main__":
    check()
