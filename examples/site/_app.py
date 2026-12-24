#!/usr/bin/env python3
"""Post-render hook for the showcase site (design D10/D16): copy the built
app in.

The Vite app (`web/`) is built to `dist/` and embedded as `_site/app/`
static assets — after render, because Quarto's site processing drops most of a
foreign asset tree that is present in the project directory before render. The
Vite build uses relative asset URLs, so the app serves from the site's
sub-path. Builds the app first if `dist/` does not exist yet.
"""

import os
import shutil
import subprocess
import sys

SITE = os.path.dirname(os.path.abspath(__file__))
APP = os.path.join(os.path.dirname(os.path.dirname(SITE)), "web")
dist = os.path.join(APP, "dist")

if not os.path.isfile(os.path.join(dist, "guide.js")):
    subprocess.run(["npm", "run", "build"], cwd=APP, check=True)

out = os.path.join(SITE, "_site", "app")
shutil.rmtree(out, ignore_errors=True)
try:
    shutil.copytree(dist, out)
    # Keep the guide examples usable under a Pages subpath with no CDN.
    fixtures = os.path.join(SITE, "_site", "fixtures")
    shutil.rmtree(fixtures, ignore_errors=True)
    shutil.copytree(os.path.join(APP, "..", "fixtures"), fixtures)
except Exception as exc:
    print(f"copying the app bundle failed: {exc}", file=sys.stderr)
    sys.exit(1)
