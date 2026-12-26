# osm-to-graph

Use [`--plan --json`](../../docs/native-imports.md) for a read-only preflight.
Apply `--max-transfer-bytes`, `--max-decoded-bytes` and `--max-features`
on the actual import. See [progress and cancellation](../../docs/native-imports.md#observe-and-cancel-a-native-operation).

Imports an OpenStreetMap PBF or small current-state XML extract as the street network of
[`docs/conventions.md`](../../docs/conventions.md#network): junction nodes joined by one
`SEGMENT` relationship **per direction of travel**, each saying whether feet, bicycles and
cars may use it. `geo-route` routes on it; `overture-to-graph` writes the same shapes.

```sh
relate run osm-to-graph city.osm.pbf -d city.db
relate run osm-to-graph city.osm.pbf --network drive --pois --bbox -122.70,45.50,-122.65,45.54 -d city.db
```

## Flags

| Flag | Kind | Default | Meaning |
| --- | --- | --- | --- |
| `FILE` | positional | required | The `.osm.pbf` or `.osm` extract |
| `--network` | string | `all` | Which ways to import: `all`, `drive`, `walk` or `bike`. See [Which ways](#which-ways-are-imported) |
| `--bbox` | string | none | `minLon,minLat,maxLon,maxLat`. A way is imported if any of its nodes is inside (it is kept whole); a place if it is inside |
| `--no-simplify` | boolean | off | Make every node of a way a junction. See [Simplification](#simplification) |
| `--pois` | boolean | off | Write nodes tagged `amenity`, `shop` or `tourism` as `(:Place)` |
| `--way-tag` | repeatable | none | Keep a [selected way tag](#selected-way-tags) on every directed piece |
| `--tags` | repeatable | none | The tag keys that make a node a place, instead of the three above: `--tags historic --tags leisure`. Implies `--pois` |
| `--turn-restrictions` | boolean | off | **Experimental.** Store turn restrictions as `NO_TURN` / `ONLY_TURN` relationships. Enable `geo-route --turns` separately for supported paths |
| `--max-ways` | integer | `0` (all) | Import at most this many ways in this run |
| `--offset` | integer | `0` | The first way of this run: its ordinal among the selected ways, in file order |
| `--json` | boolean | off | Print the run summary as one JSON object |

Booleans are bare flags: `--pois`, never `--pois true`. Values follow their flag after a
space: `--network drive`, not `--network=drive`.

## What is written

```cypher
(:Junction {key, loc, geom, geomType, bbox, srid})
(:Junction)-[:SEGMENT {key, sourceKey, lengthM, class, highway, subtype, foot, bike, car,
                       oneway, maxspeedKph, name, geom, bbox}]->(:Junction)
(:Place {key, loc, geom, geomType, bbox, srid, <every tag of the node>})    // --pois, --tags
(:Junction)-[:NO_TURN|ONLY_TURN {key, via, fromWay, toWay, kind, exceptModes}]->(:Junction)   // --turn-restrictions
```

**Junctions.** Key `n<osm node id>` (`n4203951`). A junction is the end of a way, a node two
selected ways share, or a node one way passes twice. Junctions carry the full geometry
convention.

**Segments.** A way is split at every junction it passes through; each piece becomes up to
two relationships. `(a)-[:SEGMENT]->(b)` means *you can travel from a to b*:

- key `w<osm way id>/<piece>/f` for the digitised direction, `/r` for the reverse;
  `sourceKey` is `w<osm way id>`, `<piece>` counts from 0 along the way;
- `foot`, `bike`, `car`: who may use **this direction**. A direction nobody may use is not
  written. A one-way street has its reverse relationship with `car: false` when people may
  walk it;
- `geom` runs in the direction of travel and keeps every shape point; `lengthM` is geodesic;
- `class` is the `highway` value with `*_link` folded into its parent (`primary_link` is
  `primary`); `highway` is the raw value; `subtype` is always `road`;
- `oneway`: the way is one-way for vehicles (tagged, or implied by a roundabout or motorway);
- `maxspeedKph` from `maxspeed` in any of its forms (`50`, `30 mph`, `DE:urban`, `walk`, …),
  absent when the tag is absent or unreadable (`none`, `signals`); `name` from `name`.

So plain Cypher works: `(a)-[:SEGMENT {car: true}]->(b)` is a legal drive.

**Places.** Key `n<osm node id>`, a `Point` with the full geometry convention and every tag
of the node as a string property (`name`, `amenity`, `opening_hours`, `addr:street`, …). A
tag named like a convention property (`key`, `geom`, …) is stored as `src_<name>`. Places
are written by the run that starts at `--offset 0`.

**Turn restrictions** (experimental). `restriction=no_*` becomes `NO_TURN`, `only_*`
becomes `ONLY_TURN`. `(a)-[:NO_TURN {via, fromWay, toWay}]->(b)`: arriving at junction `via`
from `a` along `fromWay`, you may not leave towards `b` along `toWay` (for `ONLY_TURN`: you
must). `a` and `b` are the junctions next to `via`; `via` is a junction key, `fromWay` and
`toWay` are `sourceKey`s, `kind` is the raw `restriction` value, and the key is
`r<osm relation id>`. Rebuild older stores to preserve semicolon-separated `except`
values in `exceptModes`. See the [profile rules](../geo-route/README.md#apply-stored-turns-and-costs).
The import counts the following unsupported cases in one warning.

- conditional restrictions (`restriction:conditional`, `hour_on`, …), also when the relation
  has an unconditional value beside the condition;
- restrictions whose `via` is a way;
- vehicle-specific restrictions (`restriction:hgv`) and mode-specific overrides
- restrictions on ways outside the imported network, malformed ones, and ones whose via
  node is not at the end of both ways.

They are written by the last window of an import (the run that reaches the end of the ways),
because they need the junctions of every window.

## Which ways are imported

A way is routable when its `highway` is one of

`motorway` `trunk` `primary` `secondary` `tertiary` (and their `_link`s) `unclassified`
`residential` `living_street` `service` `road` `track` `path` `footway` `pedestrian` `steps`
`cycleway` `bridleway`

and it is not `area=yes`. `construction`, `proposed`, `platform`, `corridor`, `busway`,
`rest_area` and the like are not imported.

`--network` then selects by who may use the way once its tags are read (below):

| `--network` | Imports |
| --- | --- |
| `all` | every routable way somebody may use |
| `drive` | ways a car may use in at least one direction |
| `walk` | ways open to people on foot |
| `bike` | ways a bicycle may use in at least one direction |

The network only *selects* ways. Every arc carries all three of `foot`, `bike` and `car`,
so a `drive` import still knows which of its streets can be walked. A way nobody may use
(`access=private` with nothing else) is never imported: no arcs, and no junctions for it.

## Access rules

Per way, in this order; each step overrides the one before.

| Step | Tag | Effect |
| --- | --- | --- |
| 1 | `highway` | The class default from `relate_geo::profile::class_access`: motorways are for cars; `trunk` for cars and bicycles; `footway`, `pedestrian`, `steps` for feet; `cycleway`, `path`, `track`, `bridleway` for feet and bicycles; everything else for everyone |
| 2 | `access` | A denying value closes the way to everyone. Allowing values change nothing (they do not put cars on a footway) |
| 3 | `vehicle` | Opens or closes the way to bicycles and cars |
| 4 | `foot` | Opens or closes it to feet |
| 5 | `bicycle` | Opens or closes it to bicycles |
| 6 | `motor_vehicle`, then `motorcar` | Opens or closes it to cars |
| 7 | `oneway=yes\|true\|1` | Cars and bicycles forward only |
| | `oneway=-1\|reverse` | Cars and bicycles backward only: the `/f` arc has `car: false`, the `/r` arc `car: true` |
| | `junction=roundabout`, `highway=motorway` | One-way forward unless `oneway=no` (`motorway_link` is not implied) |
| 8 | `oneway:bicycle=no`, `cycleway=opposite*` (also `cycleway:left`, `:right`, `:both`) | Bicycles both ways (if bicycles may use the way at all) |
| | `oneway:bicycle=yes\|-1` | A one-way for bicycles only |

Allowing values: `yes`, `designated`, `permissive`, `official`. Denying values: `no`,
`private`, `agricultural`, `forestry`, `military`, `emergency`, `psv`, `bus`, `dismount`,
`use_sidepath`. Any other value (`destination`, `customers`, `delivery`, a typo) leaves the
default.

`oneway` never restricts `foot`: `access=no` + `foot=yes` is a footpath; a one-way street
can be walked against the traffic.

## Simplification

By default a way is split **only at junctions**. The nodes in between (shape points, which
only bend the line) stay inside the segment's `geom`, so the graph has far fewer nodes than
the file and the geometry loses nothing. Pieces of *different* ways that meet end to end at a
node only they share are not merged into one segment: that node is the end of two ways, so
it stays a junction.

`--no-simplify` makes every node of every selected way a junction and every pair of
consecutive nodes a segment. It never removes a junction; it adds the shape points as
junctions. Piece ordinals differ between the two modes, so do not mix them in one store.

## Windows and resuming

`--max-ways N --offset K` imports ways `K … K+N-1` of the selected ways (file order). When
more remain, the summary's `nextOffset` and `continuation` say how to go on, with every flag
repeated:

```
$ relate run osm-to-graph grid-60.osm.pbf --max-ways 755 -d grid.db
merged 1510 junctions (1510 created) and 2968 segments (2968 created) from 755 of 3020 ways,
in grid-60.osm.pbf; continue with: relate run osm-to-graph grid-60.osm.pbf --max-ways 755
--offset 755 -d <store>; run: 79841ad55668
```

Junctions are decided over **all** selected ways of the file before anything is written, so
a window never changes how a way is split: any sequence of windows writes exactly the graph
one run writes (same `Junction` keys, same `SEGMENT` keys). The cursor is a way ordinal and
nothing else. Keep `--network`, `--bbox` and `--no-simplify` the same across the windows of
one import; they decide which ways are counted.

If the store runs out of room (`status: capacity`), the run stops at a batch boundary and
`nextOffset` is the first way that did not land in full. Raise the store's size limit and
run the continuation; every write is a `MERGE`, so repeating a way is harmless.

## How it reads the file

Four passes at most, none of which holds the ways in memory:

0. with `--bbox`: the ids of the nodes inside the box;
1. every selected way: node references are counted to fix the junction set, and the
   restrictions are read;
2. nodes: coordinates for the nodes this run's ways use; places;
3. the run's ways, 2,000 at a time: junction rows, then the arcs between them.

After the first pass the importer knows which blobs hold nodes, ways and relations and
seeks straight to the ones a pass needs. Memory is the node table, 17 bytes per node of a
selected way (about twice that for a moment while it is being sorted), plus one batch of
rows. A 600 × 600 synthetic grid (1.08 million way nodes, 300,200 ways, 360,000 junctions,
1.44 million arcs) imported in 146 s with a peak resident size of 78 MB for the importer;
almost all of the time is the store writing.

## Limits

- **Ways and nodes only.** No relations other than turn restrictions: no route relations,
  no multipolygons (pedestrian squares mapped as areas are not crossed), no boundary
  relations and so no administrative areas.
- **Turn restrictions are stored, not honoured**: `geo-route` does not read them yet.
- **Places are tagged nodes.** A shop mapped as a building outline (a way) is not a place.
- **No barriers.** A gate or bollard node does not close the way through it.
- **No ferries, no railways**: only `highway=*` ways. `subtype` is always `road`.
- **No time-dependent rules**: conditional access, reversible lanes and
  `maxspeed:conditional` are ignored; `maxspeed:forward`/`:backward` are not read.
- **Clipped extracts.** A way that refers to a node the file does not hold is cut at the
  gap and the run says how many ways that happened to. An extract with complete ways avoids
  it. For the same reason a file that keeps node locations on the ways and drops the nodes
  themselves is not supported.
- **Current data only**: history files (`.osh.pbf`) are not supported.

## Tests

`cargo test -p osm-to-graph` (unit: the access table, junctions, splitting, the passes over
generated files, the fixture writer) and `cargo test -p e2e --test osm` (the real host).
The fixtures are synthetic; see [`fixtures/osm/README.md`](../../fixtures/osm/README.md).
`tests/e2e/tests/osm_real.rs` runs the same checks over an extract you supply:
`OSM_PBF=/path/to/extract.osm.pbf cargo test -p e2e --test osm_real -- --ignored`.

## Selected way tags

```sh
relate run osm-to-graph fixtures/osm/contract.osm.pbf --way-tag width \
  --way-tag lanes:forward --way-tag surface --way-tag bridge -d roads.db
```

Each repeated key selects one original way tag on every directed piece. The
browser accepts `{ "way-tag": ["width", "lanes:forward", "surface", "bridge"] }`.
This selection is independent of `--tags` and `--pois`. Missing source tags
remain absent on a fresh import. As with other additive merges, use a new
store to remove properties retained by earlier imports.

Raw property names start with `osm_`. Every UTF-8 byte outside ASCII letters
and digits becomes an underscore followed by its uppercase hexadecimal byte.
For example `lanes:forward` becomes `osm_lanes_3Aforward`, `key` becomes
`osm_key`, and `a_b` becomes `osm_a_5Fb`. See `details.wayTagProperties` for the
mapping. Directions always refer to digitization order. The `/r` arc travels
against it, so use `osmBackwardLanes` for that arc's travel-relative count.

| Raw key | Supplementary measurement |
| --- | --- |
| `width` | `osmWidthM` in metres for a positive finite number with no unit, `m`, `cm` or `ft` |
| `layer` | `osmLayer` signed integer stacking order |
| `lanes`, `lanes:forward`, `lanes:backward` | `osmLanes`, `osmForwardLanes`, `osmBackwardLanes` for nonnegative integer counts |

A malformed measurement keeps its raw string and contributes to
`details.invalidWayMeasurements`. The report includes up to twenty diagnostics
identifying the affected ways. The importer makes no material estimates and
does not use these tags to alter access or infer a junction at a crossing.

### Local XML extracts

```sh
relate run osm-to-graph fixtures/osm/quay.osm --network drive --way-tag name -d quay.db
```

```js
const result = await store.run("osm-to-graph", {network:"drive", "way-tag":["name"]}, file)
if (result.details.waysCut) throw Error("Review incomplete node references")
```

Use UTF-8 OSM 0.6 with positive unique IDs per entity type. Native paths use
the .osm or .xml suffix. Browser uploads recognize XML by content. Each extract
is limited to 8 MiB before parsing, independently of caller budgets. Use PBF
for larger regions. Changesets, histories, deleted features and DTDs are rejected.
The decoder converts entities to in-memory PBF and uses the same ordered
reference, access, junction, way window and restriction logic. Missing nodes
split affected ways. Review warnings and waysCut before relying on connectivity.
The paired synthetic quay fixtures include a one-way road split by a side
street and a roundabout whose first reference lies away from the approach.
