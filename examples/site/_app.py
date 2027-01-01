#!/usr/bin/env python3
"""Post-render hook for the showcase site (design D10/D16): copy the built
app in.

The Vite app (`web/`) is built to `dist/` and embedded as `_site/app/`
static assets — after render, because Quarto's site processing drops most of a
foreign asset tree that is present in the project directory before render. The
Vite build uses relative asset URLs, so the app serves from the site's
sub-path. Builds the app first if an entry point is missing.
"""

import os
import shutil
import subprocess
import sys

SITE = os.path.dirname(os.path.abspath(__file__))
APP = os.path.join(os.path.dirname(os.path.dirname(SITE)), "web")
dist = os.path.join(APP, "dist")

entries = ("index.html", "guide.js", "fieldwork.js", "demo.html", "demo-runtime.js")
if not all(os.path.isfile(os.path.join(dist, name)) for name in entries):
    subprocess.run(["npm", "run", "build"], cwd=APP, check=True)

out = os.path.join(SITE, "_site", "app")
shutil.rmtree(out, ignore_errors=True)
try:
    shutil.copytree(dist, out)
    # Keep the guide examples usable under a Pages subpath with no CDN.
    fixtures = os.path.join(SITE, "_site", "fixtures")
    shutil.rmtree(fixtures, ignore_errors=True)
    shutil.copytree(os.path.join(APP, "..", "fixtures"), fixtures)
    # Publish only the small training inputs linked by the fieldwork guide.
    for origin, target in (
        ("roadside/public/sections.geojson", "roadside/sections.geojson"),
        ("roadside/public/buildings.parquet", "roadside/buildings.parquet"),
        ("routing/valley.csv", "routing/valley.csv"),
        ("routing/valley.cypher", "routing/valley.cypher"),
        ("routing/network.cypher", "routing/network.cypher"),
        ("routing/staging.cypher", "routing/staging.cypher"),
        ("routing/inspections.cypher", "routing/inspections.cypher"),
        ("routing/shift.json", "routing/shift.json"),
        ("routing/match-track.json", "routing/match-track.json"),
        ("terrain/native/visibility.json", "terrain/visibility.json"),
    ):
        path = os.path.join(SITE, "_site", "samples", target)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        shutil.copy2(os.path.join(os.path.dirname(SITE), origin), path)
except Exception as exc:
    print(f"copying the app bundle failed: {exc}", file=sys.stderr)
    sys.exit(1)

# Use the same Python environment that executed the notebooks.
subprocess.run([os.environ.get("QUARTO_PYTHON", sys.executable), os.path.join(SITE, "_maps.py")], check=True)
subprocess.run([os.environ.get("QUARTO_PYTHON", sys.executable), os.path.join(SITE, "_downloads.py")], check=True)
