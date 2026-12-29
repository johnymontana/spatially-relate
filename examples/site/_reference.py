"""Render checkout-specific CLI and concept references without executing snippets."""
import json
from pathlib import Path
import re
import subprocess

SITE = Path(__file__).resolve().parent
ROOT = SITE.parents[1]
FLAGS = ROOT/"skills/spatially-relate/flags.md"
WEB = "https://github.com/johnymontana/spatially-relate"
JS = {
    "geo-import": "javascript-data", "geo-enrich": "javascript-data",
    "geo-inspect": "javascript-data", "geo-describe": "javascript",
    "overture-to-graph": "javascript-data", "osm-to-graph": "javascript-data",
    "gtfs-to-graph": "javascript-data", "geo-export": "javascript-routing",
    "geo-route": "javascript-routing", "geo-analyze": "runtime",
}
CONCEPTS = (
    "concepts", "conventions", "source-matrix", "linear-routing", "regional-workflows", "rejections",
    "native-releases", "npm-releases", "browser-imports", "derivatives", "native-geometry",
    "native-routing", "native-imports", "native-planning", "native-terrain", "terrain",
    "native-cache", "benchmarks", "column-benchmark",
)
# Pages written for coding agents, published so a crawler finds them on the site.
AGENT = {"skills/spatially-relate/SKILL.md": "agent-skill", "skills/spatially-relate/flags.md": "flags",
         "mcp/README.md": "mcp"}
TITLES = {"agent-skill": "Agent skill: the loop and the rules", "flags": "Every flag of every command"}
# Reference index sections. Anything unlisted falls under Guides or Recipes.
SECTIONS = {
    "Start here": ("concepts", "conventions", "source-matrix", "regional-workflows"),
    "For agents": ("agent-skill", "flags", "mcp", "recipe-mcp-agent"),
}


def markdown(path):
    """Return a page's Markdown without YAML front matter. A skill gains its name as a title."""
    source = path.read_text().strip()
    if source.startswith("---\n"):
        source = source.split("\n---\n", 1)[1].strip()
    return source


def meanings():
    """Read each flag's meaning from the skill's flag guide, keyed by command then flag."""
    found, command = {}, None
    for line in FLAGS.read_text().splitlines():
        heading = re.match(r"## ([a-z-]+)", line)
        if heading:
            command = heading[1]
        row = re.match(r"\| (`--[^|]+) \| (.+) \|$", line)
        if command and row:
            for flag in re.findall(r"`--([a-z0-9-]+)`", row[1]):
                found.setdefault(command, {}).setdefault(flag, row[2].strip())
    return found


def reference():
    out = SITE / "reference"
    out.mkdir(exist_ok=True)
    try:
        rev = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    except (FileNotFoundError, subprocess.CalledProcessError):
        rev = "main"  # unpacked sources without git metadata
    pages = {p: "recipe-" + p.stem.lower() for p in (ROOT/"docs/recipes").glob("*.md")}
    pages.update({ROOT/"docs"/(name + ".md"): name for name in CONCEPTS})
    pages.update({ROOT/path: name for path, name in AGENT.items()})
    meaning = meanings()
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
        title, body = markdown(path).split("\n", 1)
        assert title.startswith("# "), path
        title = TITLES.get(name, title[2:].strip().replace("`", ""))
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
                     "| Option | Type | Declared default | Meaning |", "|---|---|---|---|"]
            for flag in cmd["flags"]:
                assert flag["name"] in meaning.get(name, {}), f"Describe --{flag['name']} of {name} in flags.md"
                default = json.dumps(flag["default"]) if "default" in flag else "required"
                note = meaning.get(name, {}).get(flag["name"], "").replace("|", "\\|")
                # A meaning is written beside flags.md: resolve its links from there.
                note = re.sub(r"\]\(([^)\s]+)\)", lambda m: resolve(FLAGS, m), note)
                text.append(f"| `--{flag['name']}` | {flag['kind']} | `{default}` | {note} |")
            text += [":::", ""]
        body = re.sub(r"\]\(([^)\s]+)\)", lambda m: resolve(path, m), body)
        (out / f"{name}.qmd").write_text("\n".join(text) + "\n" + body + "\n")
    titles = {name: TITLES.get(name, markdown(path).splitlines()[0][2:].strip().replace("`", ""))
              for path, name in pages.items() if name not in commands}
    groups = dict(SECTIONS)
    placed = {name for names in groups.values() for name in names}
    rest = sorted(set(titles) - placed, key=lambda name: titles[name].lower())
    groups["Guides"] = [name for name in rest if not name.startswith("recipe-")]
    groups["Recipes"] = ["recipe-readme"] + [name for name in rest
                                             if name.startswith("recipe-") and name != "recipe-readme"]
    for heading, names in groups.items():
        index += ["", "## " + heading, ""]
        index += [f"- [{titles[name]}]({name}.qmd)" for name in names]
    (out/"index.qmd").write_text("\n".join(index)+"\n")


if __name__ == "__main__":
    reference()
