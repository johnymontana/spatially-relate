"""The site's Diátaxis map: which of the four kinds each page is, and where it sits.

A page is a tutorial (learn by doing), a how-to guide (finish a task), reference
(look something up) or explanation (understand why). `SECTIONS` is the one list
behind the sidebars, the section index pages and `llms.txt`. An entry is the name
of a generated page, or the path of a hand-written page relative to the site.
`tests/check_diataxis.py` fails when a page is missing or listed twice.
"""
from pathlib import Path
import json
import re

SITE = Path(__file__).resolve().parent
KINDS = {
    "tutorials": ("Tutorials", "Learn by doing. Each lesson runs on files in the repository and shows what you should see."),
    "how-to": ("How-to guides", "Finish a task. Each guide assumes you know the basics and want a result."),
    "reference": ("Reference", "Look something up: commands, flags, the stored properties and the supported inputs."),
    "explanation": ("Explanation", "Understand why the project works the way it does, and when it fits."),
}
# Pages generated from docs/*.md and the agent files that are not how-to guides.
# Commands are always reference; recipes and every other guide are how-to.
GENERATED = {
    "first-graph": "tutorials", "first-route": "tutorials",
    "concepts": "explanation", "why-relationships": "explanation", "how-it-works": "explanation",
    "decisions": "explanation", "parcel-data-policy": "explanation",
    "conventions": "reference", "source-matrix": "reference", "parcel-catalogue": "reference", "benchmarks": "reference",
    "column-benchmark": "reference", "flags": "reference", "agent-skill": "reference", "mcp": "reference",
}
SECTIONS = {
    "tutorials": [
        ("Start here", ["first-graph", "first-route"]),
        ("In the browser and in Python", ["javascript.qmd", "notebooks/01-first-queries.qmd"]),
    ],
    "how-to": [
        ("Find a task", ["tasks.qmd", "recipe-readme", "counting.qmd", "troubleshooting.qmd"]),
        ("Install and run", ["install-extensions.qmd", "read-prepared.qmd"]),
        ("Load data", [
            "recipe-overture", "recipe-regional-imports", "regional-workflows", "native-imports",
            "native-planning", "native-cache", "parcels", "recipe-addresses", "recipe-attributes",
            "recipe-neo4j-spatial", "rejections", "recipe-source-history",
        ]),
        ("Relate features", [
            "recipe-buildings-and-zoning", "recipe-containment", "recipe-conflation",
            "recipe-h3-fusion", "recipe-redistricting", "recipe-derived-evidence",
        ]),
        ("Route and reach", [
            "recipe-walkshed", "recipe-fifteen-minute-city", "recipe-multimodal", "recipe-single-egress",
            "recipe-entrances", "recipe-gps-trace", "recipe-scenarios", "linear-routing", "native-routing",
            "join-and-route.qmd",
        ]),
        ("Lines and terrain", ["terrain", "zarr-grids", "native-terrain", "native-geometry"]),
        ("In the browser", [
            "javascript-data.qmd", "javascript-routing.qmd", "javascript-fieldwork.qmd",
            "javascript-setup.qmd", "javascript-stores.qmd", "javascript-ontology.qmd",
            "javascript-visualization.qmd",
            "recipe-browser-import", "browser-imports",
        ]),
        ("Export and share", ["derivatives"]),
        ("Published parcel data", ["parcel-removal", "parcel-operations"]),
        ("With an agent", ["agents.qmd", "recipe-mcp-agent"]),
        ("Deploy and release", ["offline.qmd", "migrate-proximity-join.qmd", "native-releases", "npm-releases"]),
    ],
    "reference": [
        ("Commands", [
            "geo-inspect", "geo-import", "overture-to-graph", "osm-to-graph",
            "gtfs-to-graph", "parcel-to-graph", "geo-enrich", "geo-route", "geo-analyze", "geo-export", "geo-describe", "flags",
        ]),
        ("The stored graph", ["conventions", "predicates.qmd", "source-matrix", "parcel-catalogue"]),
        ("JavaScript", ["javascript-api.qmd"]),
        ("Versions and limits", ["runtime.qmd", "compatibility.qmd", "benchmarks", "column-benchmark"]),
        ("For agents", ["agent-skill", "mcp"]),
    ],
    "explanation": [
        ("Ideas", ["why-relationships", "concepts", "how-it-works"]),
        ("Choices", ["process-boundary.qmd", "parcel-data-policy", "decisions"]),
    ],
}
# Hand-written pages outside the four kinds: the landing page and the showcase.
OUTSIDE = {"index.qmd", "gallery.qmd", "live.qmd"}


def kind(name):
    """The section a generated page belongs to."""
    return GENERATED.get(name, "how-to")


def href(entry, commands=()):
    """The site-relative path of an entry."""
    if entry.endswith(".qmd"):
        return entry
    return f"{'reference' if entry in commands else kind(entry)}/{entry}.qmd"


def entries():
    """Every entry with its section, in sidebar order."""
    return [(section, entry) for section, groups in SECTIONS.items() for _, names in groups for entry in names]


def title(path):
    """The title a hand-written page declares in its front matter."""
    if not path.exists() and path.parent.name == "notebooks":
        path = SITE.parent/"notebooks"/path.name  # copied in by the pre-render hook
    found = re.search(r'^title:\s*"?(.*?)"?\s*$', path.read_text(encoding="utf-8"), re.M)
    assert found, path
    return found[1]


def sidebars(commands):
    """The Quarto sidebars, one per kind, as a YAML document for `metadata-files`."""
    lines = ["# Generated by _diataxis.py from SECTIONS. Do not edit.", "website:", "  sidebar:"]
    for section, groups in SECTIONS.items():
        lines += [f"    - id: {section}", f"      title: {json.dumps(KINDS[section][0])}",
                  "      style: docked", "      collapse-level: 2", "      contents:",
                  f"        - {section}/index.qmd"]
        for heading, names in groups:
            lines += [f"        - section: {json.dumps(heading)}", "          contents:"]
            lines += [f"            - {href(name, commands)}" for name in names]
    return "\n".join(lines) + "\n"
