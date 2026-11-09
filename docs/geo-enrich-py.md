# geo-enrich-py: the deferred design

*M3's optional Python package, deferred (session decision). This note is the design an
implementer needs; nothing depends on it existing.*

## Why it exists

The Rust `geo` stack covers the everyday surface but is weaker than GEOS at: validity repair
(`MakeValid`), noding/precision (`snap rounding`, `reduce precision`), coverage operations,
and it has no datum grids. `geo-enrich-py` gives GEOS/PROJ parity through Shapely 2 and
pyproj, and is the template for Python-first users extending the toolchain.

## Install contract

`--from` only (never `--github`, never the signed channel): the release layout may hold only
`extension.json` plus **one executable**, and a Python package needs dependencies. The
executable is a launcher script:

```python
#!/usr/bin/env python3
"""geo-enrich-py's launcher: venv-or-die, then run."""
import os, subprocess, sys, venv
HERE = os.path.dirname(os.path.abspath(__file__))
VENV = os.path.join(HERE, ".venv")
if not os.path.exists(os.path.join(VENV, "bin", "python")):
    venv.create(VENV, with_pip=True)
    subprocess.check_call([os.path.join(VENV, "bin", "pip"), "install", "-r",
                           os.path.join(HERE, "requirements.txt")])
subprocess.check_call([os.path.join(VENV, "bin", "python"),
                       os.path.join(HERE, "enrich.py")] + [])
```

The host speaks the envelope and JSON-RPC over the launcher's stdio, exactly as with a binary
(`relate extension check ./geo-enrich-py` validates it). `requirements.txt` pins
`shapely>=2`, `geopandas`, `pyproj`.

## Flags and modes

The same flag table as `geo-enrich`, plus:

- `--predicate make-valid`: repair geometries in place by rewriting `geom` (the one mode the
  Rust package cannot offer). Paged reads of `key` + `geom`, `shapely.make_valid`, `SET n.geom
  = row.geom` for the rows whose WKT changed; the summary reports how many were repaired.
- `--reproject EPSG:n`: rewrite `geom` reprojected to `EPSG:n` for accurate planar measures
  (areas in projected coordinates, written back as extra properties, stored geometry stays
  4326 per the convention).

Everything else (DE-9IM predicates, kNN, dwithin, H3) behaves like the Rust package; tests
differential-check Shapely results against `relate-geo`'s on the fixtures (the plan §6.2
acceptance test needs this harness anyway).

## Implementation sketch

`enrich.py` inlines the Transport contract's Python glue (the spec's §Transport, or copy the
generated glue from `relate extension init x --lang py`), then reuses the same flow as
`extensions/geo-enrich/src/lib.rs`: read the `--to` side into a GeoPandas GeoSeries,
`gpd.sjoin` for the predicate modes, kNN via `scipy` cKDTree on projected coordinates, H3 via
`h3` if present. Writes go through the same statement templates; the package's manifest
differs only in `executable: geo-enrich-py`.
