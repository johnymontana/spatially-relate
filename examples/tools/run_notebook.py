#!/usr/bin/env python3
"""Execute a Quarto notebook's Python cells in order, without Quarto.

A quick check that a ``.qmd`` notebook's code runs against the built
stores: every ``{python}`` cell is executed in one namespace, from the
directory the site renders them in (``examples/site``, whose ``../data``
is ``examples/data``). Output is not rendered; the first failing cell
stops the run with its traceback.

Usage: python examples/tools/run_notebook.py examples/notebooks/09-*.qmd
"""

import os
import re
import sys
import traceback

CELL = re.compile(r"^```\{python\}\n(.*?)^```", re.S | re.M)


def run(path):
    with open(path, encoding="utf-8") as f:
        cells = CELL.findall(f.read())
    namespace = {"__name__": "__main__"}
    for i, source in enumerate(cells, 1):
        try:
            exec(compile(source, f"{os.path.basename(path)}[cell {i}]", "exec"), namespace)
        except Exception:
            traceback.print_exc()
            print(f"FAIL {path}: cell {i} of {len(cells)}")
            return False
    print(f"ok   {path}: {len(cells)} cells")
    return True


def main(paths):
    here = os.path.dirname(os.path.abspath(__file__))
    notebooks = [os.path.abspath(p) for p in paths]
    os.chdir(os.path.join(os.path.dirname(here), "site"))
    os.environ.setdefault("MPLBACKEND", "Agg")
    return 0 if all([run(p) for p in notebooks]) else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
