#!/usr/bin/env python3
"""Post-render hook: publish the site for programs that read Markdown.

Writes into `_site/`:

- a `.md` twin beside every guide and reference page, from the same source
  the HTML was rendered from;
- `llms.txt`, an index of those twins (https://llmstxt.org/);
- `llms-full.txt`, the core pages in one file;
- `robots.txt`, which names the sitemap Quarto writes when `site-url` is set.

Notebook pages are linked as HTML: their content is executed output.
"""
from pathlib import Path
import re

import yaml

SITE = Path(__file__).resolve().parent
OUT = SITE / "_site"
CONFIG = yaml.safe_load((SITE / "_quarto.yml").read_text())["website"]
URL = CONFIG["site-url"].rstrip("/") + "/"

# The pages an agent needs first, in reading order. llms-full.txt holds these.
CORE = ["reference/concepts", "reference/agent-skill", "reference/flags", "reference/conventions",
        "tasks", "predicates", "reference/source-matrix", "runtime", "troubleshooting",
        "compatibility", "reference/mcp"]
SECTIONS = {
    "Start here": ["index", "reference/concepts", "tasks", "runtime", "reference/conventions",
                   "predicates", "troubleshooting", "compatibility"],
    "For agents": ["reference/agent-skill", "reference/flags", "reference/mcp", "reference/recipe-mcp-agent"],
    "JavaScript": ["javascript", "javascript-data", "javascript-routing", "javascript-fieldwork", "offline"],
}
COMMANDS = sorted(path.parent.parent.name for path in (SITE.parents[1] / "extensions").glob("*/package/extension.json"))


def twin(path):
    """Turn one Quarto source into plain Markdown. Returns (title, description, text)."""
    source = path.read_text()
    meta = {}
    if source.startswith("---\n"):
        head, source = source[4:].split("\n---\n", 1)
        meta = yaml.safe_load(head) or {}
    # Raw HTML and executable cells are for a browser. Keep fenced examples.
    source = re.sub(r"^```\{=html\}\n.*?^```\n", "", source, flags=re.M | re.S)
    source = re.sub(r"^```\{(ojs|python)\}\n.*?^```\n", "", source, flags=re.M | re.S)
    source = re.sub(r"^:{3,}.*\n", "", source, flags=re.M)           # div fences
    source = re.sub(r"(?<=[\])`])\{[.#][^}\n]*\}", "", source)        # attributes after links, images, code
    source = re.sub(r"^(#+ .*?)\s*\{[^}\n]*\}$", r"\1", source, flags=re.M)
    source = re.sub(r"^<(label|input|p)\b.*\n", "", source, flags=re.M)
    source = re.sub(r"\]\((?!https?:)([^)\s#]*)\.qmd(#[^)\s]*)?\)", r"](\1.md\2)", source)
    title = meta.get("title") or meta.get("pagetitle") or path.stem
    body = re.sub(r"\n{3,}", "\n\n", source).strip()
    text = (body if body.startswith("# ") else f"# {title}\n\n" + body) + "\n"
    return title, meta.get("description", ""), text


def publish():
    pages = {}
    for path in [*SITE.glob("*.qmd"), *(SITE / "reference").glob("*.qmd")]:
        name = path.relative_to(SITE).with_suffix("").as_posix()
        if not (OUT / (name + ".html")).is_file():
            continue
        pages[name] = twin(path)
        (OUT / (name + ".md")).write_text(pages[name][2])
    assert all(name in pages for name in CORE), "A core page is missing from the render"

    def entry(name):
        title, description, _ = pages[name]
        return f"- [{title}]({URL}{name}.md)" + (": " + description if description else "")

    lines = [
        "# spatially-relate", "",
        "> " + CONFIG["description"] + " Compute a spatial relationship once, store it as a graph "
        "relationship, then answer questions with Cypher traversals. Ten native commands run under "
        "the Relate CLI; nine of them also run in a browser through an npm package.", "",
        "Every page listed here is plain Markdown. " + f"[llms-full.txt]({URL}llms-full.txt) holds the core pages in one file. "
        "Commands print one JSON object with `--json`. Check its `status` before acting on a result.", "",
    ]
    listed = set()
    groups = dict(SECTIONS)
    groups["Commands"] = ["reference/" + name for name in COMMANDS]
    for group in groups.values():
        listed.update(group)
    rest = sorted(set(pages) - listed, key=lambda name: pages[name][0].lower())
    groups["Recipes"] = [name for name in rest if name.startswith("reference/recipe-")]
    groups["Guides"] = [name for name in rest if name.startswith("reference/") and name not in groups["Recipes"]
                        and name != "reference/index"]
    groups["Optional"] = [name for name in rest if not name.startswith("reference/")]
    for heading, names in groups.items():
        lines += ["## " + heading, ""] + [entry(name) for name in names if name in pages] + [""]
    lines += [f"- [Notebook gallery]({URL}gallery.html): 23 executed Python notebooks",
              "- [Source repository](https://github.com/johnymontana/spatially-relate)", ""]
    (OUT / "llms.txt").write_text("\n".join(lines))
    (OUT / "llms-full.txt").write_text("\n\n---\n\n".join(pages[name][2] for name in CORE))
    (OUT / "robots.txt").write_text(f"User-agent: *\nAllow: /\n\nSitemap: {URL}sitemap.xml\n")
    print(f"Published {len(pages)} Markdown pages, llms.txt, llms-full.txt and robots.txt")


if __name__ == "__main__":
    publish()
