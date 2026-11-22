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

SITE = os.path.dirname(os.path.abspath(__file__))
NOTEBOOKS = os.path.join(os.path.dirname(SITE), "notebooks")

dest = os.path.join(SITE, "notebooks")
shutil.rmtree(dest, ignore_errors=True)
os.mkdir(dest)
for name in sorted(os.listdir(NOTEBOOKS)):
    if name.endswith(".qmd"):
        shutil.copy2(os.path.join(NOTEBOOKS, name), os.path.join(dest, name))
