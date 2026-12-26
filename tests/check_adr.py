"""Check the decision vault with the same read-only Relate CLI that readers use."""

import json
import os
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
VAULT = ROOT / "docs/adr"


def query(statement):
    output = subprocess.check_output(
        [
            os.environ.get("RELATE_BIN", "relate"), "query", "--database", VAULT,
            "--snapshot-format", "markdown", "--read-only", "--mode", "jsonl", "--max-rows", "0", statement,
        ],
        env={**os.environ, "RELATE_MAX_OUTPUT_BYTES": "0"},
        text=True,
    )
    return [json.loads(line) for line in output.splitlines()]


def decision_index(rows):
    lines = [
        "| ID | Area | Decision | Review | Availability | Links |",
        "| --- | --- | --- | --- | --- | --- |",
    ]
    for row in sorted(rows, key=lambda r: r["note"]["name"]):
        note = row["note"]
        name = note["name"]
        review = note["status"]
        if review == "proposed":
            review += " · maintainer review pending"
        source = note["governs"][0]
        lines.append(
            f'| [{name}](ADR/{name}.md) | {note["area"].title()} | {note["title"]} | {review} | '
            f'{note["availability"]} | [Source](../../{source}) · [Evidence](ADR/{name}.md#evidence) |'
        )
    return "\n".join(lines)


def check(refresh=False):
    notes = {p.stem: p for p in (VAULT / "ADR").glob("*.md") if p.name != "index.md"}
    index = (VAULT / "README.md").read_text()
    rows = query("MATCH (a:ADR) RETURN properties(a) AS note")
    assert notes and len(rows) == len(notes), "Expected one ADR node per Markdown note"
    assert {r["note"]["name"] for r in rows} == notes.keys(), "Node IDs differ from filenames"
    before, rest = index.split("## Decision index\n\n", 1)
    _, after = rest.split("\n\n", 1)
    expected = before + "## Decision index\n\n" + decision_index(rows) + "\n\n" + after
    if refresh:
        (VAULT / "README.md").write_text(expected)
        index = expected
    assert index == expected, "Stale ADR index. Run python3 tests/check_adr.py --refresh and review the diff"
    assert sorted(re.findall(r"^\| \[(\d+)\]\(ADR/\1\.md\)", index, re.M)) == sorted(notes), "Check the decision index"

    declared = []
    for row in rows:
        note = row["note"]
        name = note["name"]
        assert re.fullmatch(r"\d{4}", name), name
        header, body = notes[name].read_text().split("---\n", 2)[1:]
        assert re.search(rf"""^name: ["']{name}["']$""", header, re.M), name
        assert note["title"] and note["area"], name
        assert body.strip().splitlines()[0] == f"# ADR {name} — {note['title']}", name
        for section in ("Context", "Decision", "Reason", "Consequences", "Evidence"):
            assert re.search(rf"^## {section}\s+[^#\s]", note["body"], re.M), (name, section)
        assert note["availability"] in ("planned", "implemented", "historical"), name
        assert note["status"] in ("accepted", "proposed", "superseded", "rejected"), name
        if note["status"] == "proposed":
            assert "decided" not in note and "decided_by" not in note, name
        else:
            assert re.fullmatch(r"\d{4}-\d\d-\d\d|not recorded", note["decided"]), name
            assert note["decided_by"] in ("maintainer", "not recorded"), name

        assert isinstance(note["governs"], list) and note["governs"], name
        for path in note["governs"]:
            assert (ROOT / path).exists(), (name, path)
        for target in re.findall(r"\[\[ADR/(.*?)\]\]", header):
            assert target in notes and target != name, (name, target)
            assert f"]({target}.md)" in body, (name, target, "missing Markdown link")
            declared.append((name, target))

    edges = query("MATCH (a:ADR)-[r]->(b:ADR) RETURN a.name AS src, type(r) AS kind, b.name AS dst")
    for edge in edges:
        assert edge["kind"] in ("DEPENDS_ON", "REFINES", "SUPERSEDES"), edge
    assert sorted((e["src"], e["dst"]) for e in edges) == sorted(declared), "Check typed links"

    for doc in [ROOT / "README.md", ROOT / "AGENTS.md", VAULT / "README.md", *notes.values()]:
        text = re.sub(r"```.*?```", "", doc.read_text(), flags=re.S)
        for link in re.findall(r"\]\(([^)\s]+)\)", text):
            if not link.startswith(("https:", "http:", "#")):
                assert (doc.parent / link.split("#")[0]).exists(), (doc, link)
    print(f"Verified {len(notes)} decisions and {len(edges)} relationships.")


if __name__ == "__main__":
    check(refresh=sys.argv[1:] == ["--refresh"])
