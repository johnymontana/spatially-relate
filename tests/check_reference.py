"""Validate generated navigation, reference pages and anchors in the rendered tree."""
from functools import lru_cache
import json
from pathlib import Path
from urllib.parse import unquote, urlsplit

from bs4 import BeautifulSoup

ROOT = Path(__file__).resolve().parents[1]
SITE = ROOT / "examples/site/_site"


@lru_cache(None)
def page(path):
    return BeautifulSoup(path.read_bytes(), "html.parser")


def check():
    errors = set()
    sections = ("tutorials", "how-to", "reference", "explanation")
    for path in [*(q for name in sections for q in (SITE/name).glob("*.html")), *SITE.glob("*.html")]:
        for anchor in page(path).select("main a[href], nav a[href]"):
            href = urlsplit(anchor["href"])
            if href.scheme or href.netloc:
                continue
            dest = (path.parent/unquote(href.path)).resolve() if href.path else path
            if dest.is_dir():
                dest /= "index.html"
            if not dest.is_relative_to(SITE) or not dest.is_file():
                errors.add((path.name, anchor["href"]))
            elif dest.suffix == ".html" and href.fragment and not page(dest).find(id=unquote(href.fragment)):
                errors.add((path.name, anchor["href"]))
    assert not errors, sorted(errors)
    manifests = list((ROOT / "extensions").glob("*/package/extension.json"))
    for path in manifests:
        manifest = json.loads(path.read_text())
        text = page(SITE/"reference"/(manifest["name"]+".html")).get_text()
        for flag in manifest["flags"]:
            assert "--"+flag["name"] in text, (path, flag)
    print("Verified site links and manifest options for", len(manifests), "commands")


if __name__ == "__main__":
    check()
