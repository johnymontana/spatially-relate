# spatially-relate

Spatial extension packages for [Relate](https://github.com/relatedb/relate), built entirely
on the shipped extension mechanism (`relate run <name>`, MCP over stdio). No engine changes.

**What this is:** a spatial *graph builder*. It loads everyday GIS formats and open datasets,
computes spatial relationships out of process, and stores them as graph relationships, so
your Cypher traversals never compute geometry at query time. A result of a spatial
computation is itself a node: a walk-shed is an `(:Isochrone)` with a polygon that
everything else can then be related to.

**What this is not:** query-time spatial functions. The engine gives you `point()`,
`point.distance`, `point.withinBBox` and `POINT INDEX`; everything else here is precomputed.

```console
$ BB="-122.70,45.50,-122.64,45.54"                       # downtown Portland
$ relate run overture-to-graph --theme places         --release latest --bbox $BB -d ./pdx
$ relate run overture-to-graph --theme transportation --release latest --bbox $BB -d ./pdx
$ relate run geo-route --mode isochrone --origin -122.6794,45.5189 --bands 800 -d ./pdx
$ relate run geo-enrich --from Place --to Isochrone --predicate within --type IN_WALKSHED -d ./pdx
$ relate query -d ./pdx "MATCH (p:Place)-[:IN_WALKSHED]->(:Isochrone)
                         RETURN p.category, count(*) ORDER BY count(*) DESC LIMIT 10"
```

Under a minute from nothing to "what is within an 800 m walk of Pioneer Courthouse Square",
with the data read straight from the public Overture Maps bucket.
[docs/recipes](docs/recipes/README.md) has this and six other worked examples with their
recorded output.

## Packages

| Package | What it does |
| --- | --- |
| [`geo-inspect`](extensions/geo-inspect/README.md) | Describe a file before importing: format, CRS, count, extent, columns, a key recommendation, a ready-to-run import command. Read-only |
| [`geo-import`](extensions/geo-import/README.md) | GeoJSON, CSV (WKT or lon/lat), Shapefile, FlatGeobuf, GeoParquet (local or remote), GeoPackage, GPX → nodes with `loc`, WKT `geom`, `bbox`, geodesic measures, optional H3 cells |
| [`overture-to-graph`](extensions/overture-to-graph/README.md) | Overture Maps places, buildings, divisions and the street network, from the public bucket (by bounding box) or a local extract |
| [`osm-to-graph`](extensions/osm-to-graph/README.md) | An OpenStreetMap PBF extract → a street network, optionally with places |
| [`gtfs-to-graph`](extensions/gtfs-to-graph/README.md) | One service day of a GTFS feed → stops, routes, aggregated service, transfers, and optionally the full timetable |
| [`geo-enrich`](extensions/geo-enrich/README.md) | Spatial joins as relationships: DE-9IM predicates, radius, nearest neighbours, H3 lattice, Delaunay/Voronoi adjacency |
| [`geo-route`](extensions/geo-route/README.md) | Isochrones, routes, snapping, cost matrices, nearest facility, transit earliest arrival, written back as graph |
| [`geo-export`](extensions/geo-export/README.md) | Labels or relationships → GeoJSON, newline-delimited GeoJSON or CSV. Read-only |
| [`geo-describe`](extensions/geo-describe/README.md) | What a store holds and how it got there: labels, extents, relationship types, run records. Read-only |

All are version 0.3.0 and need relate 1.2.0 or newer. `geo-enrich-py` (GEOS/PROJ-grade
enrichment through Shapely) is a design only: [docs/geo-enrich-py.md](docs/geo-enrich-py.md).

## Install

```console
$ cargo build --release
$ for p in geo-inspect geo-import overture-to-graph osm-to-graph gtfs-to-graph \
           geo-enrich geo-route geo-export geo-describe; do
    mkdir -p dist/$p
    cp extensions/$p/package/extension.json target/release/$p dist/$p/
    relate extension check ./dist/$p && relate extension install $p --from ./dist/$p
  done
```

## Using it

- **Flags:** booleans are bare (`--dry-run`). Write `--flag value`, never `--flag=value`. A
  value that starts with `-`, like a western-hemisphere `--bbox`, is fine after the space.
  `relate run <package> --help` lists the flags; each package README says what they mean.
- **Every run tells the truth about itself.** The summary's counts are the database's own
  write counters. `--json` prints the summary as one object (`status`, `rowsSent`,
  `nodesCreated`, `relationshipsCreated`, `skipped`, `warnings`, `continuation`, …), and the
  same record is stored as a `(:GeoImportRun)` node.
- **Re-running is safe.** Every write is a `MERGE` on a stable `key`; a re-run reports the
  same rows merged and `0 created`.
- **A run is one session of any size.** To bound one on purpose use the package's window
  flags; the summary then prints the complete command that continues. If the store runs out
  of capacity the run stops cleanly and says so.
- **Bad records do not sink a run.** A feature that cannot be read or encoded is skipped,
  counted and named in the warnings.

## The convention

Every imported node carries `key`, `loc` (POINT, WGS 84), `geom` (WKT, 7-decimal
coordinates, rings oriented per RFC 7946), `geomType`, `bbox`, and geodesic
`lengthM`/`areaM2`/`perimeterM` where they apply. Geometry is reprojected to WGS 84 on
import — unless it is imported into a **local frame** (`geo-import --frame`), for indoor and
robotics data in metres: then it is stored as it is, on a plane, and `geo-route` routes on
it in metres. Street networks, transit and routing results have fixed shapes too.
[docs/conventions.md](docs/conventions.md) is the contract to write your own Cypher against.

## For agents

[skills/spatially-relate](skills/spatially-relate/SKILL.md) is a skill for coding agents:
the inspect → import → dry-run → enrich → query loop, a table from question to package, the
rules that prevent wrong answers, and a flag reference. Copy the directory to your agent's
skills folder (for Claude Code, `~/.claude/skills/spatially-relate/`). An agent given only
that skill and the CLI completed the walk-shed task above on a city it had not seen, with
no failed commands and numbers that matched the store.

## Repository layout

```
crates/relate-geo         the geometry kernel: convention encoder, geodesic measures,
                          predicates, spatial indexes, CRS, simplification, H3, travel
                          profiles, the street-arc builder, the routing graph
crates/relate-geo-io      format readers and writers behind one FeatureSource trait,
                          including remote GeoParquet over HTTP range requests
crates/relate-geo-child   the session layer over relate-wire: counted writes, the
                          capacity guard, paged reads, the run record, all Cypher
extensions/<package>      one executable + package/extension.json each
skills/spatially-relate   the agent skill
examples/                 the showcase: dataset build scripts, the explorer app, the notebooks and the Quarto site
fixtures/                 small original or synthetic test data
tests/e2e/                drives a real relate binary
docs/                     the convention, recipes, benchmarks
docs/adr/                 architecture decision records: what was decided and why
```

## Development

```console
$ cargo test --workspace --exclude e2e   # unit, property and integration tests (hermetic)
$ cargo build --workspace && cargo test -p e2e   # end to end against a real relate >= 1.2.0
                                                 # (RELATE_BIN, else `relate` on PATH)
$ cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings
```

`relate-wire` is pinned by git tag (`v1.2.0`), and CI installs the same relate release;
bump the two together. A nightly job runs the e2e suite against the newest relate release.
[AGENTS.md](AGENTS.md) has the rules the code keeps.

## Background

- [relate-spatial-extension-research.md](relate-spatial-extension-research.md): what is
  possible, and what engine additions would change.
- [relate-spatial-t3-implementation-plan.md](relate-spatial-t3-implementation-plan.md): the
  original design.
- [relate-spatial-adversarial-review.md](relate-spatial-adversarial-review.md) and
  [relate-spatial-remediation-plan.md](relate-spatial-remediation-plan.md): the review of
  0.1 and the plan that produced 0.2.

## Known limits

- OSM import has been exercised on synthetic PBF files only; no real extract has been run
  through it yet. Relations other than turn restrictions (multipolygons, boundaries) are
  not read.
- Turn restrictions are stored, not honoured in routing. Isochrone polygons are hulls of
  the reached junctions. Transit routing finds the earliest arrival and does not minimise
  transfers.
- No datum grid shifts (NAD27 and similar are approximate). Remote reads are anonymous
  only. GeoParquet and FlatGeobuf writers are not implemented.
- The `relate` host holds the store in memory: a whole-region transit timetable (2.6
  million calls) took it to about 6 GB.
