"""Render the checkout's commands, guides, recipes and tutorials into the four Diátaxis sections."""
import json
from pathlib import Path
import re
import subprocess

from _diataxis import KINDS, SECTIONS, href, kind, sidebars, title as page_title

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
    "parcel-to-graph": "runtime",
}
# What the browser offers in place of `graph.run`, for the commands it does not run.
NATIVE_ONLY = {"geo-analyze": "Typed methods only", "parcel-to-graph": "Native only"}
CONCEPTS = (
    "concepts", "why-relationships", "how-it-works", "conventions", "source-matrix", "linear-routing", "regional-workflows", "rejections",
    "native-releases", "npm-releases", "browser-imports", "derivatives", "native-geometry",
    "native-routing", "native-imports", "native-planning", "native-terrain", "terrain", "zarr-grids",
    "native-cache", "benchmarks", "column-benchmark", "parcels",
    "parcel-data-policy", "parcel-removal", "parcel-operations", "parcel-catalogue",
)
# Pages written for coding agents, published so a crawler finds them on the site.
AGENT = {"skills/spatially-relate/SKILL.md": "agent-skill", "skills/spatially-relate/flags.md": "flags",
         "mcp/README.md": "mcp"}
# Other sources, by page name: the published decision index and the tutorials.
OTHER = {"docs/adr/README.md": "decisions", "docs/tutorials/first-graph.md": "first-graph",
         "docs/tutorials/first-route.md": "first-route"}
TITLES = {"agent-skill": "Agent skill: the loop and the rules", "flags": "Every flag of every command",
          "decisions": "Decisions and their reasons", "recipe-readme": "All recipes",
          "first-graph": "Build your first spatial graph", "first-route": "Your first route and walk-shed"}
# Pages that lived under reference/ before the sections existed keep a redirect.
NEW = {"first-graph", "first-route", "why-relationships", "how-it-works", "decisions"}


def markdown(path):
    """Return a page's Markdown without YAML front matter. A skill gains its name as a title."""
    source = path.read_text().strip()
    if source.startswith("---\n"):
        source = source.split("\n---\n", 1)[1].strip()
    return source


def plain(heading):
    """A page title from its `# ` heading. The section already says a page is a recipe or a tutorial."""
    text = heading[2:].strip().replace("`", "")
    for prefix in ("Recipe: ", "Tutorial: "):
        if text.startswith(prefix):
            text = text[len(prefix):]
            text = text[0].upper() + text[1:]
    return text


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
    for section in KINDS:
        (SITE/section).mkdir(exist_ok=True)
    try:
        rev = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    except (FileNotFoundError, subprocess.CalledProcessError):
        rev = "main"  # unpacked sources without git metadata
    pages = {p: "recipe-" + p.stem.lower() for p in (ROOT/"docs/recipes").glob("*.md")}
    pages.update({ROOT/"docs"/(name + ".md"): name for name in CONCEPTS})
    pages.update({ROOT/path: name for path, name in {**AGENT, **OTHER}.items()})
    meaning = meanings()
    commands = {}
    for manifest in sorted((ROOT/"extensions").glob("*/package/extension.json")):
        data = json.loads(manifest.read_text())
        pages[manifest.parents[1]/"README.md"] = data["name"]
        commands[data["name"]] = data
    assert commands.keys() == JS.keys(), "Map every native command to its browser guide"
    folder = {name: "reference" if name in commands else kind(name) for name in pages.values()}

    def resolve(path, match):
        href = match[1]
        if href.startswith(("#", "/", "http:", "https:", "mailto:")):
            return match[0]
        file, sep, anchor = href.partition("#")
        target = (path.parent / file).resolve()
        if target.is_dir() and (target/"README.md") in pages:
            target /= "README.md"
        if target in pages:
            link = f"../{folder[pages[target]]}/{pages[target]}.qmd"
        elif target.is_relative_to(SITE) and target.suffix in (".qmd", ".svg", ".png", ".jpg"):
            link = "../" + target.relative_to(SITE).as_posix()
        elif target.is_relative_to(ROOT/"examples/notebooks") and target.suffix == ".qmd":
            link = "../notebooks/" + target.name
        elif not target.is_relative_to(ROOT):
            return match[0]  # an example link inside a template, not a real target
        else:
            view = "tree" if target.is_dir() else "blob"
            link = f"{WEB}/{view}/{rev}/{target.relative_to(ROOT).as_posix()}"
        return "](" + link + sep + anchor + ")"

    index = [
        "---", "title: Reference", "diataxis: reference", "---", "",
        "Use the manifest for flag types and the command guide for behavior. "
        "This reference describes the checkout. Compare the [runtime matrix](../runtime.qmd) "
        "and [released contract](../compatibility.qmd) before using a newer option.", "",
        "| Native guide | Browser entry | JavaScript examples |",
        "|---|---|---|",
    ]
    for path, name in pages.items():
        title, body = markdown(path).split("\n", 1)
        assert title.startswith("# "), path
        title = TITLES.get(name, plain(title))
        section = folder[name]
        text = ["---", "title: " + json.dumps(title), "diataxis: " + section, "execute:", "  enabled: false"]
        if section != "reference" and name not in NEW:
            text += ["aliases:", f"  - /reference/{name}.html"]
        text += ["---", "",
                 f"[{KINDS[section][0]}](index.qmd) · [Source at {rev[:8]}]({WEB}/blob/{rev}/{path.relative_to(ROOT)})",
                 "· [Versions and limits](../compatibility.qmd)", ""]
        if name in commands:
            cmd = commands[name]
            browser = NATIVE_ONLY.get(name, f'`graph.run("{name}", …)`')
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
        (SITE/section/f"{name}.qmd").write_text("\n".join(text) + "\n" + body + "\n")
    titles = {name: TITLES.get(name, plain(markdown(path).splitlines()[0]))
              for path, name in pages.items()}

    def label(entry):
        return page_title(SITE/entry) if entry.endswith(".qmd") else titles[entry]

    listed = {entry for groups in SECTIONS.values() for _, names in groups for entry in names}
    missing = set(pages.values()) - listed
    assert not missing, f"Place these pages in a section of _diataxis.py: {sorted(missing)}"
    for section, groups in SECTIONS.items():
        heading, purpose = KINDS[section]
        if section == "reference":
            text = index + ["", purpose]
        else:
            text = ["---", "title: " + json.dumps(heading), "diataxis: " + section, "---", "", purpose]
        for group, names in groups:
            if section == "reference" and group == "Commands":
                text += ["", "## Every flag", "", f"- [{label('flags')}](flags.qmd)"]
                continue
            text += ["", "## " + group, ""]
            text += [f"- [{label(name)}](../{href(name, commands)})" for name in names]
        (SITE/section/"index.qmd").write_text("\n".join(text) + "\n")
    (SITE/"_sidebar.yml").write_text(sidebars(commands))


if __name__ == "__main__":
    reference()
