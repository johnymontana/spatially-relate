"""Publish downloads only from this render's Jupyter intermediates."""
import json
import re
import shutil
import subprocess
from zipfile import ZIP_DEFLATED, ZipFile

from _catalog import SITE, LESSONS, description, files

BUILD = SITE / "_site"
OUT = BUILD / "downloads"
TOOLS = SITE.parent / "tools"
WEB = "https://johnymontana.github.io/spatially-relate/"


def export(notebook, stem):
    codes = [cell for cell in notebook["cells"] if cell["cell_type"] == "code"]
    assert codes, stem
    ran = all(cell["execution_count"] is not None for cell in codes)
    assert not any(output["output_type"] == "error" for cell in codes for output in cell["outputs"])
    for cell in notebook["cells"]:
        if cell["cell_type"] != "markdown":
            continue
        text = "".join(cell["source"])
        text = re.sub(r'^---\ntitle: "([^"]+)"\n.*?\n---\n', r"# \1\n", text, flags=re.S)
        text = re.sub(r"^:::+[^\n]*$|^```\{=html\}\n(.*?)^```$", r"\1", text, flags=re.M | re.S)

        def web_link(match):
            root = WEB if match[1] else WEB + "notebooks/"
            return "](" + root + match[2] + ".html"

        text = re.sub(r"\]\((\.\./)?([\w-]+)\.qmd", web_link, text)
        cell["source"] = text.splitlines(keepends=True)

    def write(kind):
        path = OUT / f"{stem}-{kind}.ipynb"
        path.write_text(json.dumps(notebook, ensure_ascii=False) + "\n")
        return path.name

    executed = write("executed") if ran else None
    notebook["metadata"].pop("widgets", None)
    for cell in codes:
        cell.update(execution_count=None, outputs=[], metadata={})
    return write("clean"), executed


def links(prefix, names):
    clean, executed = names
    def anchor(name, label):
        return f'<a download href="{prefix}downloads/{name}">{label}</a>'
    return " · ".join([anchor(clean, "Clean .ipynb"),
                       anchor(executed, "Executed .ipynb") if executed else "Unexecuted preview"])


def publish():
    OUT.mkdir(exist_ok=True)
    for path in TOOLS.glob("*-requirements.txt"):
        shutil.copyfile(path, OUT / path.name)
    with ZipFile(OUT / "first-pair.zip", "w", ZIP_DEFLATED) as pack:
        pack.write(TOOLS / "first_pair.py", "first_pair.py")
        pack.write(SITE.parents[1] / "browser/LICENSE", "LICENSE")
    try:
        version = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=SITE, text=True).strip()
    except (FileNotFoundError, subprocess.CalledProcessError):
        version = "main"

    gallery = BUILD / "gallery.html"
    catalogue = gallery.read_text() if gallery.exists() else ""
    catalogue = catalogue.replace("RENDERED_REVISION", version)
    for n, stem in files().items():
        page = BUILD / "notebooks" / (stem + ".html")
        source = SITE / "notebooks" / (stem + ".quarto_ipynb")
        if not page.exists() or not source.exists():
            continue
        names = export(json.loads(source.read_text()), stem)
        marker = f'<p class="nb-links" data-download="{n:02d}">'
        catalogue = catalogue.replace(marker + "</p>", marker + links("", names) + "</p>")
        item = LESSONS[n-1]
        banner = (f'<aside class="nb-summary" aria-label="Run this notebook">'
                  f'<strong>{item.question}</strong>{description(item)}'
                  f'<p>Static results · {links("../", names)} · '
                  '<a href="../gallery.html#checking-that-a-notebook-runs">Setup and terms</a></p></aside>')
        raw = page.read_text()
        if 'class="nb-summary"' not in raw:
            page.write_text(re.sub(r'(<header[^>]* id="title-block-header".*?</header>)',
                                   lambda m: m[0] + banner, raw, count=1, flags=re.S))
    if catalogue:
        gallery.write_text(catalogue)


if __name__ == "__main__":
    publish()
