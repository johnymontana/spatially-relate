#!/usr/bin/env python3
"""Pre-render hook for the showcase site (design D10/D16): copy the notebook
pages in.

Quarto renders files inside the project directory only, and the notebooks
live at `examples/notebooks/` — their `../data` store paths resolve
identically from here (`examples/site/../data` is the same `examples/data/`
the notebooks' own directory resolves to). The copies are gitignored; the
notebooks are executed in place at render time, not here.
"""

import os
import shutil
from pathlib import Path

SITE = os.path.dirname(os.path.abspath(__file__))
NOTEBOOKS = os.path.join(os.path.dirname(SITE), "notebooks")

dest = os.path.join(SITE, "notebooks")
shutil.rmtree(dest, ignore_errors=True)
os.mkdir(dest)
for name in sorted(os.listdir(NOTEBOOKS)):
    if name.endswith(".qmd"):
        # The site is a sibling in the checkout and the parent in the copy.
        source = (Path(NOTEBOOKS) / name).read_text(encoding="utf-8")
        (Path(dest) / name).write_text(source.replace("](../site/", "](../"), encoding="utf-8")

# Generate the search corpus from the same native manifests as the CLI.
from _reference import reference
reference()

from _catalog import cards
cards()
