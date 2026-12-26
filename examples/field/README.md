# Field corpus

Use [evaluate.ipynb](evaluate.ipynb) to check whether the same inspection
rule works on a held-out island and inside a facility. These are synthetic
regression tests. They do not establish street coverage or predictive
performance. Run from the repository root with the built browser package
and local extensions installed. To replay without Python, use the two
Node commands on the checked-in [packs](packs).

```sh
node browser/test/field.test.js
RELATE_FORMAT_RUNTIME=native node browser/test/field.test.js
python -m pip install -r examples/conversions/requirements.txt 'pyproj>=3.6' jupyter
python examples/field/corpus.py --output /tmp/field-sources --large
python examples/field/gis.py /tmp/field-gis
```

Use new output directories. The [generator](corpus.py) creates every
layer, road weight, level change and service time from original fictional
constants. The six JSON files are literal test inputs for this example,
with [SHA-256 pins](packs/sha256.json). They have no provider data or
real device observations. Rebuild locally with the project example code
and retain the [Apache-2.0 notice](../../browser/LICENSE) for the package.
There is no separate grant here for third-party maps, fonts or imagery.
The place names set a language and coordinate context only.

| Site | Coordinates and context | Controls |
| --- | --- | --- |
| city | Illustrative Helsinki centre at 24.94 E, 60.17 N | Finnish and Swedish labels, parallel rails 4 m apart |
| island | Fictional coast near 179.999 E, 71 N | An ambiguous rail pair, missing names and two buoys about 7.3 m apart across the date line |
| warehouse | Local Lab frame in metres with no surveyed world tie | Gate, stairs and lift, floor transitions and step-free access |

The city and island start in local azimuthal equidistant projections
with the complete PROJ definition stored per project. Store export
coordinates in longitude, latitude order to seven decimals. The
warehouse stays in metres. The GIS replay writes six GeoPackages
and checks 34 layers, including text, IDs and geometries. GDAL warns
about the intentionally undefined warehouse CRS. Preserve its explicit
frame column. Never overlay that project on a geographic layer.

## What to verify

Every base pack has three junctions, four directed roads, two inspection
sections, three footprints including one courtyard, two rails and one
asset. Asset and rail both have ID `1`. Qualify by project, layer and ID.
The island adds two buoys and one coast line. The optional generated
region replaces the single asset with 10,000. The access rows describe
source, destination, two levels, seconds and step-free eligibility.
Check 50 seconds via lift versus 8 on stairs. The midnight service
control runs from 23:59 to 24:13 on one service day. These controls
are metadata for comparison with the [access and transit examples](../routing/overnight.json).
The roads use authored lengths including curvature, independent of
the straight-line endpoint distances.

1. Both sections intersect `long` and `shared` in revision 1.
   Inspect each building once, staging at junction `b`.
2. The only reviewed change in revision 2 moves `long` north by 35 m.
   Rebuild the affected join. Two links and one visit remain.
3. Check the outbound 1,000 m road. Removing both direct directions
   leaves `up` and `down` at 800 m each. The return leg cannot reach
   `a`. Keep this disconnected state distinct from a missing road.
4. Compare actual CSV export, spatial joins and routing in
   [the CLI and WASM test](../../browser/test/field.test.js). The test
   also injects an ID collision, an incompatible CRS and corrupted text.
   The notebook checks visits independently with Shapely. The generator
   uses pyproj for a separate ellipsoidal check across the seam.

The prepared extent includes a 100 m margin around the road exercise
in local metres. Completeness is limited to this exercise. The buoys
are independent controls. Reserve 4 KiB of input per small pack or
512 KiB per generated 10,000-asset pack and budget runtime, graph,
cache, journal and staging memory separately. Python and browser
objects can use substantially more than their serialized input.

[Build and check the disconnected viewer](OFFLINE.md) using the same
six editions or the larger regional variant.

[Rehearse the inspection and file handoff](INSPECTION.md) with a
manual check-in, an interrupted trip and a changed footprint.

Try the [bounded sensor and gateway replay](sensor/README.md) for the Hall 3 geofence.

For native devices, run the [Linux gateway qualification](GATEWAY.md).

See the [field qualification report](QUALIFICATION.md) for restart results, failure tests and physical evidence still needed.
