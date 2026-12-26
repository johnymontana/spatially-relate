"""Check downloadable Jupyter notebooks against the rendered gallery."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from zipfile import ZipFile

from bs4 import BeautifulSoup
import nbformat

ROOT = Path(__file__).resolve().parents[1]
SITE = ROOT / "examples/site/_site"


def downloads(page, block):
    links = block.select("a[download]")
    assert len(links) == 2, page
    paths = [(page.parent / link["href"]).resolve() for link in links]
    assert all(path.is_file() and path.parent == SITE / "downloads" for path in paths)
    return paths


def check():
    gallery = SITE / "gallery.html"
    tree = BeautifulSoup(gallery.read_bytes(), "html.parser")
    assert "RENDERED_REVISION" not in str(tree)
    cards = tree.select("article.nb-card")
    assert len(cards) == 23
    checked = set()
    for n, card in enumerate(cards, 1):
        assert card["id"] == f"lesson-{n:02}" and card["data-topic"]
        assert card.select_one("strong").text.endswith("?")
        facts = card.select_one(".nb-facts").get_text()
        assert "Python kernel" in facts and "min" in facts and "iB" in facts
        if preview := card.select_one("img"):
            assert preview["alt"] and (SITE / preview["src"]).is_file()
        else:
            assert card.select_one(".nb-preview").text
        page = (SITE / card.select_one("a")["href"]).resolve()
        assert page.name.startswith(f"{n:02}-")
        banner = BeautifulSoup(page.read_bytes(), "html.parser").select_one(".nb-summary")
        assert banner and banner.select_one(".nb-facts").get_text() == facts, n
        pair = downloads(page, banner)
        assert downloads(gallery, card) == pair
        clean, executed = [nbformat.read(path, as_version=4) for path in pair]
        for book in [clean, executed]:
            nbformat.validate(book)
        assert [c.source for c in clean.cells] == [c.source for c in executed.cells]
        assert "widgets" not in clean.metadata
        code = lambda book: [cell for cell in book.cells if cell.cell_type == "code"]
        assert all(not c.outputs and c.execution_count is None for c in code(clean))
        assert all(c.execution_count is not None for c in code(executed)), n
        assert any(c.outputs for c in code(executed)), n
        if n in (15, 18):
            from check_training_output import screen
            screen(json.dumps([output for cell in code(executed) for output in cell.outputs]))
        checked.update(pair)
    assert len(checked) == 46
    with TemporaryDirectory() as tmp:
        with ZipFile(SITE / "downloads/first-pair.zip") as pack:
            assert set(pack.namelist()) == {"LICENSE", "first_pair.py"}
            pack.extractall(tmp)
        subprocess.run([sys.executable, "first_pair.py"], cwd=tmp, check=True)
    print("Verified 23 previews and 46 notebooks")


def replay():
    from nbclient import NotebookClient
    os.environ["CI"] = "true"
    for number in ["01", "21", "19"]:
        path, = (SITE / "downloads").glob(f"{number}-*-clean.ipynb")
        book = nbformat.read(path, as_version=4)
        client = NotebookClient(book, timeout=300, kernel_name="python3")
        client.execute(cwd=str(ROOT / "examples/notebooks"))
        print("Restart and run all passed", path.name)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--replay", action="store_true")
    parser.add_argument("--only-replay", action="store_true")
    args = parser.parse_args()
    if not args.only_replay:
        check()
    if args.replay or args.only_replay:
        replay()
