"""Render checkout-specific CLI and concept references without executing snippets."""
import json
from pathlib import Path
import re
import subprocess

SITE = Path(__file__).resolve().parent
ROOT = SITE.parents[1]
WEB = "https://github.com/johnymontana/spatially-relate"
JS = {
    "geo-import": "javascript-data", "geo-enrich": "javascript-data",
    "geo-inspect": "javascript-data", "geo-describe": "javascript",
    "overture-to-graph": "javascript-data", "osm-to-graph": "javascript-data",
    "gtfs-to-graph": "javascript-data", "geo-export": "javascript-routing",
    "geo-route": "javascript-routing", "geo-analyze": "runtime",
}
CONCEPTS = (
    "conventions", "source-matrix", "linear-routing", "regional-workflows", "rejections",
    "native-releases", "npm-releases", "browser-imports", "derivatives", "native-geometry",
    "native-routing", "native-imports", "native-planning", "native-terrain", "terrain",
    "native-cache", "benchmarks", "column-benchmark",
)


def reference():
    out = SITE / "reference"
    out.mkdir(exist_ok=True)
    try:
        rev = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    except (FileNotFoundError, subprocess.CalledProcessError):
        rev = "main"  # unpacked sources without git metadata
    pages = {p: "recipe-" + p.stem.lower() for p in (ROOT/"docs/recipes").glob("*.md")}
    pages.update({ROOT/"docs"/(name + ".md"): name for name in CONCEPTS})
    commands = {}
    for manifest in sorted((ROOT/"extensions").glob("*/package/extension.json")):
        data = json.loads(manifest.read_text())
        pages[manifest.parents[1]/"README.md"] = data["name"]
        commands[data["name"]] = data
    assert commands.keys() == JS.keys(), "Map every native command to its browser guide"

    def resolve(path, match):
        href = match[1]
        if href.startswith(("#", "/", "http:", "https:", "mailto:")):
            return match[0]
        file, sep, anchor = href.partition("#")
        target = (path.parent / file).resolve()
        if target.is_dir() and (target/"README.md") in pages:
            target /= "README.md"
        if target in pages:
            link = pages[target] + ".qmd"
        elif target.is_relative_to(SITE) and target.suffix == ".qmd":
            link = "../" + target.relative_to(SITE).as_posix()
        elif target.is_relative_to(ROOT/"examples/notebooks") and target.suffix == ".qmd":
            link = "../notebooks/" + target.name
        else:
            kind = "tree" if target.is_dir() else "blob"
            link = f"{WEB}/{kind}/{rev}/{target.relative_to(ROOT).as_posix()}"
        return "](" + link + sep + anchor + ")"

    index = [
        "---", "title: API and CLI reference", "---", "",
        "Use the manifest for flag types and the command guide for behavior. "
        "This reference describes the checkout. Compare the [runtime matrix](../runtime.qmd) "
        "and [released contract](../compatibility.qmd) before using a newer option.", "",
        "| Native guide | Browser entry | JavaScript examples |",
        "|---|---|---|",
    ]
    for path, name in pages.items():
        source = path.read_text()
        title, body = source.strip().split("\n", 1)
        assert title.startswith("# "), path
        title = title[2:].strip().replace("`", "")
        text = ["---", "title: " + json.dumps(title), "execute:", "  enabled: false", "---", "",
                f"[Reference](index.qmd) · [Source at {rev[:8]}]({WEB}/blob/{rev}/{path.relative_to(ROOT)})",
                "· [Versions and limits](../compatibility.qmd)", ""]
        if name in commands:
            cmd = commands[name]
            browser = f'`graph.run("{name}", …)`' if name != "geo-analyze" else "Typed methods only"
            guide = "../" + JS[name] + ".qmd" + ("#read-only-analysis" if name == "geo-analyze" else "")
            index.append(f"| [{name}]({name}.qmd) | {browser} | [Open guide]({guide}) |")
            text += [f"Native manifest `{cmd['version']}` · [JavaScript]({guide}) · {browser}. "
                     "Check the guide for browser-specific flags and file inputs.", "",
                     "::: {.callout-note collapse=\"true\"}", "## Manifest flags", "",
                     "Empty defaults can require input in specific modes. Check the examples below.", "",
                     "| Option | Type | Declared default |", "|---|---|---|"]
            for flag in cmd["flags"]:
                default = json.dumps(flag["default"]) if "default" in flag else "required"
                text.append(f"| `--{flag['name']}` | {flag['kind']} | `{default}` |")
            text += [":::", ""]
        body = re.sub(r"\]\(([^)\s]+)\)", lambda m: resolve(path, m), body)
        (out / f"{name}.qmd").write_text("\n".join(text) + "\n" + body + "\n")
    index += ["", "## Concepts and recipes", ""]
    for path, name in sorted(pages.items()):
        if name not in commands:
            title = path.read_text().splitlines()[0][2:].strip()
            index.append(f"- [{title}]({name}.qmd)")
    (out/"index.qmd").write_text("\n".join(index)+"\n")


if __name__ == "__main__":
    reference()
