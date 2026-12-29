# overture-to-graph

Use [`--plan --json`](../../docs/native-planning.md) for a read-only preflight.
Apply `--max-transfer-bytes`, `--max-decoded-bytes` and `--max-features`
on the actual import. See [progress and cancellation](../../docs/native-imports.md#observe-and-cancel-a-native-operation).

Imports [Overture Maps](https://overturemaps.org) GeoParquet into the shapes of
[`docs/conventions.md`](../../docs/conventions.md): selected Base layers, places, buildings, parts and divisions as
nodes with flat, queryable properties, and the transportation theme as the street network
`geo-route` routes on — the same network `osm-to-graph` writes.

```sh
relate run overture-to-graph places.parquet        --theme places         -d city.db
relate run overture-to-graph addresses.parquet     --theme addresses      -d city.db
relate run overture-to-graph buildings.parquet     --theme buildings      -d city.db
relate run overture-to-graph divisions/            --theme divisions      -d city.db
relate run overture-to-graph transportation/       --theme transportation -d city.db
relate run geo-route --mode isochrone --origin -122.6794,45.5189 --bands 400 --bands 800 -d city.db
```

Every count in a run's summary is the host's own (what was merged, and how many of those
were created); re-running anything creates nothing.

The [regional imports recipe](../../docs/recipes/regional-imports.md) includes
both CLI and JavaScript examples for choosing Base layers, resolving building
parts, selecting fields, preserving sources and auditing roads.

Use [native preflight](../../docs/native-planning.md) to inspect selected
files, projected column bytes and row bounds with `--plan --json`.
Limit execution with `--max-transfer-bytes`, `--max-decoded-bytes` and
`--max-features`. The [offline example](../../examples/plan_overture.py)
plans a transportation window and imports it into a temporary database.

## Getting the data

Overture publishes each release as GeoParquet under
`s3://overturemaps-us-west-2/release/<release>/theme=<theme>/type=<type>/part-*.parquet`.
There are two ways in, and [`docs/recipes/overture.md`](../../docs/recipes/overture.md)
walks through both.

**Straight from the bucket.** Name a release and a box; only the part inside the box is
fetched, with HTTP range requests:

```console
$ relate run overture-to-graph --theme places --release latest \
    --bbox -122.70,45.50,-122.64,45.54 -d ./pdx
merged 19690 places into :Place (19690 created) from s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/type=place/
```

`--release` takes a release id (`2026-11-18.0`) or `latest`, and needs `--bbox`: a theme is
tens to hundreds of gigabytes. Measured for that box: places 8 s, buildings 23 s,
transportation 24 s, divisions 10 s. Access is anonymous.

**A local extract.** Cut the area you need with DuckDB and import the file:

```sql
INSTALL httpfs; LOAD httpfs; SET s3_region = 'us-west-2';
COPY (
  SELECT * FROM read_parquet('s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/type=place/*.parquet')
  WHERE bbox.xmax >= -122.70 AND bbox.xmin <= -122.64 AND bbox.ymax >= 45.50 AND bbox.ymin <= 45.54
) TO 'places.parquet' (FORMAT parquet);
```

Keep every column (`SELECT *`): the `bbox` struct is what `--bbox` prunes on, and the
nested columns are where the names and addresses are.

A path is handed to the workspace's one reader (`relate_geo_io::open`) exactly as given: a
file, a directory (read recursively, in sorted order, as **one** stream), a `*`/`?` glob,
an `https://` object or an `s3://` prefix. For a release root
(`s3://overturemaps-us-west-2/release/2026-11-18.0`, which is what `--release` supplies) or
a theme directory, the missing `theme=<theme>/type=<type>/` levels are appended by name.

## Flags

| Flag | Kind | Default | Themes | Meaning |
| --- | --- | --- | --- | --- |
| `PATH_OR_URL` | positional | required unless `--release` | all | Where the theme's data is. See [Paths](#paths). Optional for `transportation` when both `--segments` and `--connectors` are given |
| `--theme` | string | required | | `base`, `places`, `addresses`, `buildings`, `divisions` or `transportation`. Anything else is an error that lists these |
| `--type` | repeatable | required for Base, otherwise `building` | base, buildings | Select `infrastructure`, `water`, `land`, `land_cover`, `land_use`, or for buildings select `building` and/or `building_part` |
| `--parts` | string | none | buildings | Path to a separate parts extract alongside a parent extract |
| `--polygon` | string | none | base, places, buildings | Exact intersection with a WGS84 GeoJSON Polygon or MultiPolygon |
| `--field` | repeatable | defaults below | base, places, buildings | Keep only [selected paths](fields.json) in addition to required geometry, identity and parent references. Incompatible with `--raw-props` |
| `--provenance` | boolean | off | base, places, buildings | Include ordered source records, feature version and resolved release if known |
| `--intervals` | boolean | off | transportation | Preserve directed evidence for each piece |
| `--bbox` | string | none | all | `minLon,minLat,maxLon,maxLat` in WGS 84. A feature is imported when its bounding box touches the box. See [Windows](#bbox-and-windows) |
| `--max-rows` | integer | `0` (all) | base, places, buildings, transportation | Import at most this many features (segments, for transportation) in this run |
| `--offset` | integer | `0` | base, places, buildings, transportation | The first feature of this run: its ordinal among the features that pass `--bbox`, in source order across all part files |
| `--raw-props` | boolean | off | base, places, buildings, divisions | Also keep the source columns the flattening leaves behind, whole. See [Raw properties](#raw-properties) |
| `--subtypes` | string | `road` | transportation | Comma-separated segment subtypes to import: `road`, `rail`, `water` (`--subtypes road,rail`) |
| `--segments` | string | none | transportation | Where the segments are, when not in `type=segment/` under the positional |
| `--connectors` | string | none | transportation | Where the connectors are, when not in `type=connector/` under the positional |
| `--segment-nodes` | boolean | off | transportation | Also write each segment as a `(:Segment)` feature node with `ENDPOINT` relationships from its connectors |
| `--simplify-m` | integer | `0` (off) | base, buildings, divisions | Simplify polygons with this tolerance in metres |
| `--max-vertices` | integer | `0` (no cap) | base, buildings, divisions | Per-feature vertex cap: simplify until under it, or skip the feature by name. See [Limits](#limits) |
| `--release` | string | none | all | Read the theme from the public Overture bucket instead of a path: a release id or `latest`. Needs `--bbox`; cannot be combined with a path, `--segments` or `--connectors` |
| `--json` | boolean | off | all | Print the run summary as one JSON object |

Booleans are bare flags: `--raw-props`, never `--raw-props true`. Values follow their flag
after a space: `--theme places`, not `--theme=places`. A value that starts with `-` is fine
after the space: `--bbox -122.70,45.50,-122.65,45.54`.

A flag given to a theme that does not read it is an error, not a no-op.

Changed since 0.1: `--release` was declared and never read; it now reads the public
bucket. `--connect-places`, also declared and never read, is removed (use `geo-route`,
below).

## Paths

| Theme | What the positional may be |
| --- | --- |
| `places` | A file, a directory of part files, or a glob. A directory that has a `type=place/` inside it (a theme directory), or `theme=places/type=place/` (a release root), is read from there |
| `addresses` | The same as `places`, with `type=address/` |
| `buildings` | The same, with `type=building/` by default. Include `--type building --type building_part` to read both directories |
| `divisions` | A directory with `type=division_area/` and/or `type=division/` inside it; or a single file, directory or glob of one of the two, told apart by its columns (areas have `division_id`, divisions have `parent_division_id`) |
| `transportation` | A directory with `type=segment/` **and** `type=connector/` inside it. Otherwise name the two with `--segments` and `--connectors` (each a file, a directory or a glob); a flag wins over the directory for its own type |

```sh
relate run overture-to-graph --theme transportation \
    --segments extract/segments.parquet --connectors extract/connectors.parquet -d city.db
```

## What is written

Every node carries the full geometry convention (`key`, `loc`, `geom`, `geomType`, `bbox`,
`srid`, and `areaM2`/`perimeterM` or `lengthM`). `key` is the feature's GERS id. A property
is written only when the source has a value for it: nothing is ever an empty string or an
empty list.

### Places → `(:Place)`

| Property | From |
| --- | --- |
| `name` | `names.primary` |
| `category` | `categories.primary`, or `taxonomy.primary` in releases that have `taxonomy` |
| `categoriesAlternate` | `categories.alternate`, or `taxonomy.alternates` (a list) |
| `categoryHierarchy` | `taxonomy.hierarchy` (a list, broadest first) |
| `basic_category` | `basic_category`, as it is |
| `address`, `locality`, `region`, `postcode`, `country` | the first of `addresses`: `freeform`, `locality`, `region`, `postcode`, `country` |
| `brand` | `brand.names.primary` |
| `website`, `phone`, `email` | the first of `websites`, `phones`, `emails` |
| `confidence` | `confidence` |
| `source` | the `dataset` of the first of `sources` |
| `operatingStatus` | `operating_status` |

### Addresses → `(:Address)`

One point per address ([ADR 0073](../../docs/adr/ADR/0073.md)). Use it to turn a typed
address into a coordinate. See the [address recipe](../../docs/recipes/addresses.md).

| Property | From |
| --- | --- |
| `number`, `street`, `unit`, `postcode`, `country` | the columns of the same name |
| `postalCity` | `postal_city` |
| `levels` | every `address_levels[].value`, largest area first, as the source orders them |
| `region` | the first level, when there are at least two |
| `locality` | the last level |
| `address` | `number`, `street` and `unit` joined by spaces, for matching one typed line |
| `source` | the `dataset` of the first of `sources` |

What a level means differs by country. In the United States the two levels are the
state and the city. `levels` keeps them all, so query it when `region` and `locality`
do not fit a country. Coverage varies by country and release. A missing address is
not evidence that a building has none.

### Buildings → `(:Building)`

`name` (`names.primary`), `source` (first `sources[].dataset`), and **every scalar column**
of the file under its camelCase name: `subtype`, `class`, `height`, `minHeight`,
`numFloors`, `numFloorsUnderground`, `minFloor`, `level`, `isUnderground`, `hasParts`,
`roofShape`, `roofMaterial`, `roofDirection`, `roofOrientation`, `roofColor`, `roofHeight`,
`facadeColor`, `facadeMaterial` (in the 2026-11-18.0 schema). `theme`, `type` and
`version` are not stored.

### Divisions → `(:Division)` and `PART_OF`

Overture publishes a division twice: `type=division` has a row per division with its
attributes, its place in the hierarchy and a label *point*; `type=division_area` has the
*polygons*, each naming its division in `division_id`. Both become **one node per
division, keyed by the division's GERS id** (never the area's), so the hierarchy lines up
and other features can be related to it.

| Property | From |
| --- | --- |
| `name`, `subtype`, `country`, `region`, `adminLevel` | either type (`names.primary`, `subtype`, `country`, `region`, `admin_level`) |
| `class`, `parentDivisionId`, `population`, `wikidata`, `source` | `type=division` (`class` is `city`, `town`, `village`, …) |
| `areaId`, `areaClass`, `isLand`, `isTerritorial` | `type=division_area`: the area's own id, its `class` (`land` or `maritime`), `is_land`, `is_territorial` |
| `stub` | `true` on a parent that the imported data names and does not contain |

- **Geometry.** The division's area, when one was imported. Where several areas share a
  division (a country's land and its territorial waters), the land one is used, and
  between two of a kind the larger; `details.areasNotChosen` counts the others. A division
  without an area keeps its label point, and a label point never replaces an area,
  whichever was imported first.
- **Hierarchy.** `(child)-[:PART_OF]->(parent)` from `parent_division_id`.
- **Stubs.** A parent that is not in the data becomes `(:Division {key, stub: true})` with
  the `name` and `subtype` that the child's `hierarchies` column gives it and no geometry.
  Each ancestor without a row of its own is linked to *its* parent from the same column,
  so `MATCH (d:Division)-[:PART_OF*]->(c:Division {subtype: 'country'})` works on an
  extract of one city. Importing the missing division later fills the stub in and clears
  the flag.
- The two types may be imported in one run (a directory with both) or in separate runs,
  in either order. With no `type=division` data there is no hierarchy, and the run says so.
- `--bbox` selects an area when its bounding box touches the box, and a division when its
  label point is inside it.

### Transportation → the street network

```cypher
(:Connector:Junction {key, loc, geom, geomType, bbox, srid})
(:Junction)-[:SEGMENT {key, sourceKey, lengthM, class, subtype, foot, bike, car, oneway,
                       maxspeedKph, name, roadSurface, roadFlags, geom, bbox}]->(:Junction)
```

This is the network contract of `docs/conventions.md`, written through the same builder
`osm-to-graph` uses, so `geo-route` needs no flags to read it (the nodes are `:Junction`
as well as `:Connector`).

- **Junctions.** A connector becomes a node when a segment this run writes ends on it or is
  cut at it. Key: the connector's GERS id.
- **Pieces.** A segment lists its connectors as linear references (`connectors[].at`, 0 to 1
  along the line). It is cut at every one, and each stretch between two consecutive
  connectors is a *piece*, numbered from 0 along the segment. The cut is made at the
  line's vertex that has the connector's coordinates (in Overture data there always is
  one: 45,129 of 45,129 in the Portland extract); only if none matches is the point
  interpolated at `at` of the line's length (`details.cuts.interpolated`).
- **Arcs.** Each piece becomes one `SEGMENT` relationship per direction that anybody may
  travel: key `<segment GERS id>/<piece>/f` in the digitised direction and `/r` against it,
  `sourceKey` the segment's id. `(a)-[:SEGMENT]->(b)` means *you can travel from a to b*,
  and `foot`, `bike`, `car` say who can. `geom` runs in the direction of travel.
- `class` is Overture's `class` (already OpenStreetMap's `highway` vocabulary) with
  `*_link` folded into its parent and `unknown` as `unclassified`; `name` is
  `names.primary`; `maxspeedKph` is the `max_speed` of the unconditional `speed_limits`
  rule that covers most of the piece (`mph` converted); `roadSurface` likewise from
  `road_surface`; `roadFlags` is every `road_flags` value that touches the piece
  (`is_bridge`, `is_tunnel`, `is_link`, …).
- **Subtypes.** Only `road` segments are imported unless `--subtypes` widens it. `rail`
  and `water` arcs are written in both directions with `foot`, `bike` and `car` all
  `false`: they are in the graph for what they are, and no street profile travels them.
- **A connector missing from the data** (an extract clipped through a long segment) cannot
  be an arc's end. The segment is cut there: the pieces on either side of the missing
  connector are not written, the rest of the segment is, and the run warns with the
  counts and the first segment and connector concerned (`details.lostPieces`,
  `details.missingConnectorRefs`). It is never fatal and never silent.

With `--segment-nodes` each segment is also written whole:

```cypher
(:Segment {key, name, class, subtype, lengthM, loc, geom, geomType, bbox, srid})
(:Connector)-[:ENDPOINT {at}]->(:Segment)
```

Nothing reads these; they are for joining features to whole roads. They are off by default
(0.1 always wrote them, doubling the data).

To attach places (or anything else) to the network, use the router's snap mode rather than
a flag here:

```sh
relate run geo-route --mode snap --snap-label Place -d city.db
# (place)-[:NEAREST_NODE {distanceM, alongM, segmentKey}]->(:Junction)
```

## Access rules

Who may use a piece, in each direction, comes from the road's `class` and the segment's
`access_restrictions`, read in two rounds — the way OpenStreetMap's access tags are, and
with the same table of class defaults `osm-to-graph` uses (`relate_geo::profile`):
motorways are for cars; `trunk` for cars and bicycles; `footway`, `pedestrian`, `steps`
for feet; `cycleway`, `path`, `track` for feet and bicycles; everything else for everyone.

**Round 1, who** — rules without a `heading`, in list order, each overriding the ones
before:

| Rule | Effect |
| --- | --- |
| `denied`, no `when` | Closed to everyone |
| `denied` + `mode` | Closed to the modes listed |
| `allowed` or `designated` + `mode` | Open to the modes listed |
| `allowed` or `designated`, no `mode` | Nothing (it does not put cars on a footway) |
| `allowed` or `designated` + `recognized` (other than `as_permitted`) | **Closed** to the public — the modes listed, or everyone. This is `access=private`: open only to the recognised few |
| `allowed` or `designated` + `using: to_farm` or `for_forestry` | Closed to the public, likewise |

**Round 2, which way** — rules with a `heading`, in list order:

| Rule | Effect |
| --- | --- |
| `denied` + `heading`, no `mode` | That direction is closed to cars and bicycles, never to feet: a one-way street. `oneway` is `true` on both arcs |
| `denied` + `heading` + `mode` | That direction is closed to the modes listed. `oneway` is set only when cars are among them |
| `allowed` or `designated` + `heading` + `mode` | Those modes get back, in that direction, whatever round 1 left them (a contraflow cycle lane). It grants nothing round 1 denied |
| `allowed` or `designated` + `heading`, no `mode` | Nothing |

So the commonest pair in a city — `denied` + `heading: backward` with `designated` +
`mode: [bicycle]` (a one-way street with a bike lane) — is one-way for cars *and*
bicycles, with a reverse arc that is `foot: true, bike: false, car: false`.

Modes: `foot` is `foot`; `bicycle` is `bike`; `motor_vehicle` and `car` are `car`;
`vehicle` is `bike` and `car`.

**Not interpreted** (the rule changes nothing; `details.accessRules` counts them):

| Rule | Why | Counted as |
| --- | --- | --- |
| Any rule with `when.during` or `when.vehicle` | Time-dependent, or for vehicles of a certain size or weight | `conditional` |
| `denied` + `using` or `recognized` | A denial for a purpose or a group, not for everyone | `conditional` |
| `allowed`/`designated` + `using: at_destination`, `to_deliver`, `as_customer` | The way stays as open as it was (as `access=destination` does in `osm-to-graph`) | `conditional` |
| A `mode` list of only `hgv`, `truck`, `bus`, `motorcycle`, `hov`, `emergency` | The three profiles do not model those vehicles: a rule about lorries neither closes a street to cars nor opens one | `otherModes` |
| A rule whose `between` is not two numbers, or whose `access_type` or `heading` is unknown | | `malformed` |

**`between`.** A rule scoped to part of the segment is applied piece by piece: a closing
rule to every piece its range overlaps, an opening rule only to a piece its range covers.
Rules that miss a piece are counted as `elsewhere` for it.

Not read at all: `prohibited_transitions` (turn restrictions), `speed_limits` scoped by
`when` (per direction, mode or time), `level_rules`, `width_rules`, `subclass`, `routes`
and `destinations`.

## Bbox and windows

`--bbox`, `--offset` and `--max-rows` mean one thing: the features that pass the bbox
test, in source order, are numbered from 0 **across all the part files of the source**, and
a run takes `--max-rows` of them starting at `--offset`. A run that stops on its limit with
more to come ends with status `window`, a `nextOffset`, and the whole command that
continues; following those commands to the end writes exactly what one unwindowed run
writes (the e2e suite pins it for places over two part files and for the network).

For `transportation` the unit is a segment (of the chosen subtypes, touching the bbox).
A windowed or bbox run first scans the segments for the connectors its window names and
reads only those, from the box the window's segments lie in; a connector outside `--bbox`
is still written when a selected segment ends on it, so every arc finds both its ends.

`divisions` takes `--bbox` and refuses `--max-rows` and `--offset`: areas are chosen and
the hierarchy is resolved over the whole input.

When the store runs out of room the run stops at a chunk boundary with status `capacity`
and the same kind of continuation. For the network a chunk is 2,000 segments (their new
junctions first, then their arcs); the continuation restarts at the first segment of the
chunk that did not land whole.

The reader prunes on the files' `bbox` covering column: row groups whose statistics miss
the box are not read (`details.reader.rowGroupsRead` against `rowGroups`), and inside a
group rows are tested before their other columns are decoded (`rowsClipped`). How much
that saves depends on the file: an Overture part file has many spatially sorted row
groups, while a small DuckDB extract is usually a single one, where only the row filter
helps (the Portland extracts below: 1 of 1 row group read, 27,759 of 31,289 connector rows
clipped before decoding).

## Raw properties

Only the properties listed above are stored by default. `--raw-props` also keeps what the
flattening leaves behind: every nested source column (and every list) whole as
`raw_<column>` — a JSON string, or a list when it is a list of plain values
(`raw_names`, `raw_addresses`, `raw_sources`, `raw_websites`, …) — and every scalar column
nothing has claimed under its camelCase name (`version`, `theme`, `type`).
`details.jsonProps` names the properties stored as JSON strings. It costs the projection:
every column is decoded.

## Measured

The genuine Overture 2026-11-18.0 extracts of downtown Portland, release build, relate
1.2.0, on a laptop that was busy with other work:

| Run | Rows merged | Wall | Peak memory |
| --- | --- | --- | --- |
| places, 19,689 features | 19,689 `:Place` | 3.5 s | 132 MB (host) |
| buildings, 13,043 | 13,043 `:Building` | 1.5 s | 227 MB (host) |
| divisions, 920 rows and 38 areas (three of them whole countries) | 932 `:Division`, 929 `PART_OF` | 1.5 s | 276 MB (host) |
| transportation, 13,087 segments and 31,289 connectors | 21,279 junctions, 62,476 `SEGMENT` | 4.9 s | 62 MB (this package), 190–430 MB (host) |
| the same with `--bbox -122.685,45.515,-122.675,45.523` (0.8 km across) | 1,857 junctions, 5,668 `SEGMENT` | 0.45 s | 65 MB (host) |

"Host" is what `/usr/bin/time -l` reports for `relate run`: the store's own memory, which
grows with what is already in it (the runs above went into one store, in that order). The
package's own peak was sampled separately for the network import; its connector table is
32 bytes a connector (1 MB here).

On that network, with no further flags, `geo-route --mode isochrone --origin
-122.6794,45.5189 --bands 400 --bands 800` reaches 758 junctions within 400 m on foot and
2,963 within 800 m (189 and 1,151 by car). 27,679 of the arcs are `car: true`, 61,848
`foot: true`, 29,989 `bike: true`; every one of the 19,689 places has a `name`.

## Limits

- **WGS 84 only.** Overture is; a file that declares another CRS is refused (use
  `geo-import`).
- **Big polygons are stored whole by default.** Overture's country polygons run to a
  couple of hundred thousand vertices (the United States is 3 MB of WKT, Canada 4.6 MB).
  They fit one write and are stored as they are. A geometry over 6 MiB of WKT cannot be
  written in one call and is skipped by name. `--simplify-m` and `--max-vertices` use the
  shared simplifier, which keeps a polygon untouched when simplifying it would make it
  invalid or move its area by more than 5 %; on country-size multipolygons that is the
  usual outcome, so `--simplify-m 100` barely shrinks them, and `--max-vertices 50000`
  spends minutes failing to meet the cap and then skips them (3.5 minutes on the Portland
  extract, with the United States and Canada skipped). Bound those with a bbox on the
  DuckDB side instead, or leave them whole.
- **Divisions are not windowed** (`--max-rows`, `--offset`), and the set of division ids
  and ancestor names of the input is held in memory: about 100 bytes a division.
- **No turn restrictions, lanes or time-dependent rules** (see
  [Access rules](#access-rules)); one speed limit per piece, for both directions.
- **Connectors not on a segment this run writes are not imported**, so a road-only import
  has no junctions for rail-only connectors, and connectors left over in an extract are
  ignored (9,212 of the 31,289 in the Portland extract are on no segment of it).
- **Addresses are matched exactly.** There is no fuzzy matching, abbreviation expansion
  or interpolation between house numbers. Normalise the typed text in your query.
- **Remote reads** go through the reader and need `--bbox`; they are not exercised by this
  package's tests.

## Tests

`cargo test -p overture-to-graph` (unit: flattening, connector splitting, each access
rule, speed limits, area choice, the hierarchy, windows, flags against the manifest, the
fixtures) and `cargo test -p e2e --test overture` (the real host over
[`fixtures/overture/`](../../fixtures/overture/README.md): true counts, attributes,
divisions and stubs, the network contract, `geo-route` on it, windows, a full store). The
fixtures are synthetic and are written by
`cargo run -p overture-to-graph --example overture-fixture -- fixtures/overture`.

## Directed road intervals

```sh
relate run overture-to-graph fixtures/overture/regional/transportation \
  --theme transportation --intervals -d roads.db
```

Each directed arc retains the existing scalar summaries and key. The optional
`sourceStart` and `sourceEnd` are ascending fractions along the original WGS84
line. The split uses the source connector references and ellipsoidal distances
to locate cuts. `sourceDirection` is `forward` or `backward`.
Parse `roadIntervals` as [RoadIntervals](../../browser/coverage.d.ts) JSON.

```json
{
  "version": 1,
  "source": [0, 0.5],
  "direction": "backward",
  "units": {"local":"fraction","source":"fraction","width":"m","level":"ordinal","speed":"source"},
  "fields": {
    "roadFlags": [
      {"local":[0.86,0.88],"applies":true,"rule":{"between":[0.06,0.07],"values":["is_bridge"]}}
    ]
  }
}
```

Each `fields` list contains the original source rules in source order, clipped
to positive overlap with the piece. Their `local` ranges increase from zero at
the start of travel to one at its end. Reversal maps `[a,b]` to `[1-b,1-a]`.
For example, 6–7% of a 1 km segment covers 10 m, or 2% of its first 500 m piece.
Use half-open ranges during accumulation, including the final endpoint only
once. A missing field has no source list. An empty list has no overlapping
rules. An invalid source range gets `local: null`.

| Field | Source column | Meaning |
| --- | --- | --- |
| `width` | `width_rules` | Edge-to-edge metres, possibly including sidewalks |
| `level` | `level_rules` | Ordinal stacking order, independent of elevation |
| `roadSurface` | `road_surface` | Reported material |
| `roadFlags` | `road_flags` | Bridge, tunnel and other physical flags |
| `access` | `access_restrictions` | Original conditions and modes |
| `speed` | `speed_limits` | Original value, unit and conditions |

`applies` checks heading only. An unrecognized heading produces null. Evaluate
remaining conditions in the consuming application. All observations survive
overlaps, in original list order. For a single display value prefer the first
matching unconditional observation and treat conflicting values as ambiguous.
The existing scalar selection and access rules still govern routing.

### Auditing omitted pieces

Use `--audit-limit 100` with Transportation or the equivalent browser flag.
The default zero avoids projecting version and prohibited_transitions for
this report. A positive limit up to 1,000 selects the first connector pairs in
source order in the current window. The report covers committed chunks only.
A reported pair retains its segment ID, available version, ordered connector
IDs, increasing source fractions, outcome, written directions (+1 forward,
−1 reverse) and up to 64 zero-based applied access-rule indices.
Check ruleCount and rulesTruncated on closed and written pieces before
interpreting applied rules. The audit never grants access or enforces an unsupported turn.

```js
const run = await store.run("overture-to-graph",
  {theme:"transportation", "audit-limit":100, intervals:true}, files)
const audit = run.details.pieceAudit
if (run.status !== "complete" || !audit || audit.truncated ||
    run.details.missingConnectorRefs || run.details.lostPieces ||
    !audit.turnColumn || Object.keys(audit.unsupportedTurns).length) {
  throw Error("Review network coverage before activation")
}
```

A closed piece is omitted by access policy. A missingReference is data loss.
Degenerate spans cannot form a road. Compare total with pieces plus closedPieces,
lostPieces and cuts.degenerate. Truncation affects entries only. Unsupported turn
counts retain up to 64 named types per window. Extra types roll into other
and untyped entries use unspecified. An absent column cannot
prove absence of restrictions. Keep source paths private by exporting only the
audit object. See the [synthetic fixture generator](../../fixtures/overture/make_audit.py).
