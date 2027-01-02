# The geometry-as-properties convention

*This is the contract users write their own Cypher against. Every package in this repository
writes it, reads it, and refuses to guess about it (plan §3.1). Changing it is a major
version of every package. The 0.4 convention adds optional Overture layers, directed
source evidence and managed assertions. Existing 0.2 and 0.3 stores remain
readable. Local frames were introduced in 0.3. Stores
written by 0.1 packages should be re-imported (ring orientation, areas, network keys and run
records all changed).*

See [the predicate matrix](../examples/site/predicates.qmd)
for coordinate precision, extent limits and examples. In current builds
`coveredBy` writes `(item)-[:COVERED_BY]->(container)` in the exact inverse
direction of `covers`. Boundary-only membership qualifies. Tolerant
polygon adjacency does not expand coverage.

See [contract 0.4 compatibility and rollback](../examples/site/compatibility.qmd) before changing a reader.

## Node properties

A node follows the convention when it has a `key` and a `loc`. Importers write the full set
below; a node made some other way with only `key` and `loc` still works everywhere a point
is enough (radius and nearest-neighbour joins, snapping, export as a point).

| Property | Type | Meaning |
| --- | --- | --- |
| `loc` | `POINT` (SRID 4326) | The representative point: the point itself; a line's midpoint by length; a polygon's centroid, or its interior point when the centroid falls outside. `POINT INDEX`, `point.distance` and `point.withinBBox` operate here |
| `geom` | `STRING` | The full geometry as WKT, lon/lat order, coordinates rounded to 7 decimals (~1 cm) |
| `geomType` | `STRING` | `Point`, `LineString`, `Polygon`, `MultiPolygon`, … |
| `bbox` | `LIST<FLOAT>` | `[west, south, east, north]` — pre-filter in Cypher without parsing WKT. For a geometry that crosses the antimeridian, west is greater than east (RFC 7946). See [the longitudes a box covers](#the-longitudes-a-box-covers) |
| `srid` | `INTEGER` | Always `4326`. The source CRS rides as metadata |
| `sourceSrid` | `INTEGER` | The source's EPSG code. Absent when the source was already 4326, undeclared, or described only by a `.prj` without a code |
| `lengthM` | `FLOAT` | Geodesic length in metres (lines) |
| `areaM2` | `FLOAT` | Geodesic area in square metres (polygons; holes subtract) |
| `perimeterM` | `FLOAT` | Geodesic perimeter in metres (polygons) |
| `h3r<res>` | `STRING` | H3 cell of `loc` at resolution `<res>`, when requested (`--h3 9`) |

Rules:

- **WGS 84, or a local frame.** A feature is in WGS 84 unless it names a frame (see
  [Local frames](#local-frames)); everything in this section describes the WGS 84 case. The
  importer reprojects on the way in (`proj4rs` + `crs-definitions`; no datum grid shifts)
  and records a non-4326 source CRS in `sourceSrid`. `point.distance` returns metres because
  everything is 4326. A coordinate outside lon ±180 / lat ±90 after reprojection is refused,
  never stored.
- **WKT only.** One encoding, a third the size of GeoJSON on the wire. Use `geo-export` when
  a web map needs GeoJSON.
- **Longitude seam.** An edge with a longitude difference of more than
  180° runs the short way, across the antimeridian. A ring from 179° to
  −179° enclosing the seam is two degrees wide. The encoder adds 360° to
  western longitudes when an edge crosses the seam, or when that gives a
  smaller span and no edge passes longitude 0. A shape that crosses both
  is cut at the widest range it leaves out. The representative point, bbox
  and `geo-enrich` pair joins use that interval. Both signs of 180°
  identify the same meridian. A split polygon's cut is internal where the
  two sides meet. Geodesic area follows the short edges.
  See [ADR 0048](adr/ADR/0048.md).
- **Features around the globe.** `geo-enrich` predicates also take
  features at least 180° wide in that interval, and read their edges the
  same way. Neither an edge along a pole nor a cut is a boundary. A cut is
  a stretch of ±180°, or of the meridian where a ring around the globe
  closes, with the feature on both sides. For a bare ring
  that circles a pole once, the join, `bbox` and `loc` use the pole on
  the smaller geodesic side measured by `areaM2`. The
  [seeded test](../crates/relate-geo/tests/polar.rs) found no disagreement
  in 100,000 extreme rings, down from 5,855 with the old midpoint rule.
  The two ambiguity checks refused 464 rings, including all 260 refused
  by the old midpoint check. See [ADR 0114](adr/ADR/0114.md).
  One edge from 180° to −180°
  that its `bbox` takes all the way around is stored as written, but a
  predicate refuses it in a feature this wide unless it follows a pole.
  Add vertices along it. Full-shape distances still need a narrower
  feature.
  See [ADR 0080](adr/ADR/0080.md).
- **One winding.** Polygon rings are stored oriented per RFC 7946 (exterior
  counter-clockwise, holes clockwise) whatever the source used, and areas are measured
  independently of winding.
- **No silent truncation.** `--simplify-m` and `--max-vertices` bound geometry size with a
  tolerance in metres; a polygon whose simplified form would be invalid or more than 5 % off
  in area is kept as it was, and a geometry that still exceeds the vertex cap is skipped
  with the feature named.
- **Reserved names.** The properties above, plus `key`, belong to the convention. A source
  column with one of those names is stored as `src_<name>` and the run warns about it.

### The longitudes a box covers

A stored `bbox` contains every vertex, every edge and the inside of its
feature. With west greater than east it runs from west across ±180° to
east. The range it leaves out, from east to west, is then a range the
feature does not cover. Space between two vertices does not count: the
edge that joins them covers it.

| Feature | Stored longitudes |
| --- | --- |
| Stays on one side of the antimeridian, or only touches it | `[west, east]` |
| Crosses it, or is cut in two at it, and does not pass longitude 0 | `[west, east]` with west greater than east when that is narrower |
| Crosses it and passes longitude 0 as well | West greater than east, leaving out the widest range not covered |
| Covers every longitude | `[-180, 180]` |

A region round a pole is written as one ring with sides along −180° and
180° and a side along the pole, and reads as written. So does a belt
with sides along both meridians, or a box of four corners. A ring that
only circles the pole (0°, 90°, 180°, −90° and back to 0°) has no inside
on a flat map. It is stored with the longitudes `[-180, 180]` and
latitudes up to the pole on the smaller geodesic side. An exact tie or
an area too small to distinguish its sign reliably keeps the earlier
midpoint choice ([ADR 0114](adr/ADR/0114.md)). A join refuses a ring
whose two sides are nearly equal by either measure. `--validate` rejects
bare rings. If a layer includes bare rings with long, steep edges, import
it again and repeat its joins. Its `bbox` and `loc` may change (#317).

Builds without #291, which include the browser package up to 0.6.0, judged
the range left out by the vertices alone. A region that circles the globe
could then have a box that misses a sliver near longitude 0, or the pole
that it encloses. Import such a layer again to correct its `bbox` and `loc`.
Other features keep their values. The compatibility guide has
[a query that lists the features to import again](../examples/site/compatibility.qmd#features-to-import-again).

## Relationship vocabulary

| Relationship | Written by | Properties |
| --- | --- | --- |
| `TOUCHES`, `INTERSECTS`, `OVERLAPS`, `CROSSES`, `WITHIN`, `CONTAINS`, `COVERS`, `COVERED_BY`, `EQUALS` | `geo-enrich --predicate` | `overlapAreaM2`, `overlapFraction`, `sharedBoundaryM` when requested |
| `NEAR` | `geo-enrich --predicate dwithin/knn` | `distanceM`, `rank` (kNN) |
| `IN_CELL` | `geo-enrich --predicate h3` | `res` |
| `ADJACENT` | H3 lattice; Delaunay/Voronoi (`geo-enrich`) | `distanceM` (mesh modes) |
| `PART_OF` | Overture divisions and building parts, GTFS parent stations | Building part links carry `source: "overture"` |
| `OWNED_BY`, `HAS_ASSESSMENT`, `HAS_SALE` | `parcel-to-graph` | see [Parcels](#parcels) |
| `SEGMENT` | `osm-to-graph`, `overture-to-graph` | see [Network](#network) |
| `NO_TURN`, `ONLY_TURN` | `osm-to-graph --turn-restrictions` | `via`, `fromWay`, `toWay`, `kind` |
| `NEXT_STOP`, `TRANSFER`, `WALK`, `AT`, `RIDE`, `WAIT` | `gtfs-to-graph` | see [Transit](#transit) |
| `NEAREST_NODE`, `NETWORK_DISTANCE`, `NEAREST_FACILITY`, `ROUTE_STEP`, `REACHABLE`, `ISOCHRONE_OF` | `geo-route` | see [Routing results](#routing-results) |

Direction means something:

- **Symmetric predicates** (`touches`, `intersects`, `overlaps`, `crosses`, `equals`,
  `dwithin`, and the mesh modes): a self-join (`--from X` with no `--to`) writes one
  relationship per unordered pair, from the lexicographically smaller key to the larger, so
  re-runs merge. Match it undirected: `(a)-[:TOUCHES]-(b)`. `--directed` writes both.
- **Asymmetric predicates** (`within`, `contains`, `covers`, `coveredBy`, `knn`): always written in the
  direction that holds. `(a)-[:WITHIN]->(b)` means a is within b, in a self-join too.

## Keys and idempotency

Every write `MERGE`s on the node's `key`, chosen in this order: the property named by
`--key`; else the source format's own feature id; else a SHA-256 of the canonical geometry
(rings oriented and rotated to a fixed start) and the feature's properties. Re-running any
package is safe and cheap. A feature the importer cannot decode or encode is skipped,
counted and named in the run's warnings; `--strict` makes the first such feature fail the
run instead.

- The format's own id is the GeoJSON feature `id`, a GeoParquet `id` or `fid` column, or a
  GeoPackage primary key. Shapefile, FlatGeobuf, GPX and CSV have none: pass `--key`.
- The content hash covers the geometry and all source properties, before any `--props`
  filter. Two features that are identical in both keep separate nodes: the later ones get
  `<hash>#2`, `#3`, … and the run warns.

## Local frames

Indoor and robotics data is surveyed in metres from an origin of its own: a floor plan, a
navigation graph, the objects in a room. Such a feature lives in a **local frame** in place
of WGS 84 (ADR 0019). A feature with no `frame` property is WGS 84, exactly as above.

| Shape | Meaning |
| --- | --- |
| `(:Frame {key, name, unit: 'm'})` | One local frame. `origin` (a WGS 84 point) and `bearingDeg` (the direction of its +y axis, clockwise from north) are present when the frame is georeferenced; neither is required |
| `frame` on a feature | The key of the frame the feature is in |
| `floor` on a feature | Its storey, when the source or `--floor` says. Geometry is 2D: a lift or a stair is a relationship between floors |

In a frame, the node properties mean:

| Property | In a frame |
| --- | --- |
| `loc` | A Cartesian `POINT` (`point({x, y})`, SRID 7203) in the frame's metres. `point.distance` is then the straight line, in metres |
| `geom` | WKT in the frame's coordinates, rounded to 3 decimals (a millimetre) |
| `bbox` | `[minX, minY, maxX, maxY]` in metres |
| `srid`, `sourceSrid` | Absent |
| `lengthM`, `areaM2`, `perimeterM` | Planar, in the frame's unit |
| `h3r<res>` | Never: H3 cells are on the globe |

Rules:

- **One space per label.** Every node of a label is in WGS 84, or every one is in the same
  frame. `geo-import` refuses an import that would mix them.
- **Spaces never mix in a spatial operation.** A network is routed in one space;
  `geo-route` refuses a network whose nodes are in more than one, and a label of features in
  another space than the network's. Relationships that are not spatial may join anything.
- **Nothing is reprojected.** `geo-import --frame <key>` stores the source's coordinates as
  they are. `--srid` and `--h3` do not go with it. `--simplify-m` and `--bbox` are read in
  the frame's metres.
- **A network in a frame has the network shape** below: nodes with `loc`, one relationship
  per direction with `lengthM`. Results written by `geo-route` on it (`RoutePath`,
  `Isochrone`) are in the same frame and name it. An `--origin` or a pairs file given as
  coordinates is read in the frame's metres. A longitude and latitude given there by
  mistake is refused when the frame is georeferenced (the other reading can be tested); on
  a frame with no georeference the two cannot be told apart, and a position outside the
  network's extent is a warning.
- **Relationships computed in a frame are measured on its plane.** `geo-enrich` reads the
  space of both labels first: in a frame every radius, tolerance, `distanceM`,
  `overlapAreaM2` and `sharedBoundaryM` is the frame's metres, and a join between two
  spaces (or `--predicate h3` in a frame) is refused before anything is written.
- **A frame leaves the store as what it is.** `geo-export` writes a framed label to CSV
  with its WKT in the frame's metres, exactly as stored. GeoJSON is WGS 84 by its
  standard: a framed label goes to GeoJSON only when its frame is georeferenced (`origin`
  and `bearingDeg`), converted on the way out; otherwise the export is refused, with the
  CSV form named. A georeferenced position is the point reached from `origin` by the
  geodesic of the same length, with the frame's +y along `bearingDeg`.
- **Every package knows frames** except the dataset importers (OSM, GTFS, Overture), which
  only write WGS 84. `geo-inspect --frame <key>` describes a file as `geo-import --frame`
  would store it.

```cypher
// Shelves within 5 m of a dock, straight-line (loc is Cartesian: metres).
MATCH (d:Dock {key: 'd1'}), (s:Shelf)
WHERE point.distance(d.loc, s.loc) < 5
RETURN s.key, round(point.distance(d.loc, s.loc), 2) AS metres

// What is in each room of the frame.
MATCH (f:Frame {key: 'warehouse'})
MATCH (r:Room {frame: f.key})<-[:WITHIN]-(w:Waypoint)
RETURN r.name, count(w) AS waypoints
```

## Property values

A property is a scalar or a list of scalars of one kind. A source value that is anything
else (a struct, a map, a list of structs, a mixed list) is stored as a JSON string, and the
run's `details.jsonProps` names those properties; `geo-import --flatten` lifts one level of
struct fields to `parent_child` properties instead. The dataset-specific importers do their
own flattening (an Overture place gets `name`, `category`, `address`, …).

## Runs, windows and capacity

Since relate v1.2.0 a `per-batch` session has no whole-run stream cap, and every package
here is `per-batch`. One run streams as much as the per-call caps (1000 rows, 8 MiB) and the
store's capacity admit. A run ends in one of these states:

| `status` | Meaning |
| --- | --- |
| `complete` | Everything the invocation asked for was written |
| `window` | A requested `--limit`/`--max-*` window finished; `nextOffset` and `continuation` say how to go on |
| `capacity` | The store ran out of room (its `--logical-graph-size-limit`); the run stopped at a chunk boundary. Raise the limit and re-run |
| `dry-run` | `--dry-run`: nothing written, nothing recorded |
| `failed` | The run failed; whatever its phases report had already committed |

Every run that writes to the store records itself as one `(:GeoImportRun)` node, and the
summary printed at the end is rendered from that same record. A dry run and the read-only
packages (`geo-inspect`, `geo-describe`, `geo-export`) store no record; their summaries say
`recorded: false`.

| Property | Meaning |
| --- | --- |
| `key` | The run id (also printed as `run: <key>`) |
| `tool`, `toolVersion`, `hostVersion` | Which package wrote it, on which relate |
| `status` | As above |
| `source`, `window` | What was read, and which window of it |
| `args` | Invocation flags and positional input as JSON, with private references masked in new records |
| `written` | Rows the host accepted across all phases |
| `nodesCreated`, `relationshipsCreated`, `propertiesSet` | The host's own counters, summed. A re-run creates nothing and still writes rows |
| `phases` | Per-phase rows and counters, as a JSON string |
| `skipped`, `warnings` | Source records skipped, and why (the first 20) |
| `nextOffset`, `continuation` | Next cursor and continuation when available. Private sources require an operator-supplied reference |
| `startedAtMs`, `elapsedMs`, `finishedAt` | Timing |
| `message` | The one-line headline |

Treat run history as private. The checkout masks recognized local paths and
credential-bearing URLs in newly stored records. A local CLI continuation may
still contain the original input so the operator can execute it. A signed
URL continuation is omitted. Recover from `nextOffset` with your own trusted
source. Do not use a stored placeholder as a filename. See the
[privacy guide](privacy.md) for migration and disclosure limits.

Every package accepts `--json`, which prints that record as one JSON object and nothing
else: the same fields in camelCase (`rowsSent` for `written`), plus `recorded`, `details`
(package-specific facts) and `starters` (the follow-up queries prose mode prints). All counts come from the host's write results, never from what the package intended
to write.

`--bbox`, `--limit` and `--offset` (or the package's own `--max-*`) partition an import; a
windowed sequence of runs equals one full run (pinned by the e2e suite).

## Network

A street network is junction nodes joined by `SEGMENT` relationships, written identically
by `osm-to-graph` and `overture-to-graph` and read by `geo-route`.

**Nodes.** `(:Junction {key, loc, geom, geomType, bbox, srid})`. Overture connectors are
`(:Connector:Junction)`, so every query and routing default works on either source.

**Arcs.** There is one `SEGMENT` relationship per direction of travel that any mode may
use: `(a:Junction)-[:SEGMENT]->(b:Junction)` means *you can travel from a to b*. A two-way
street is two relationships. A one-way street has a reverse relationship too if people may
walk against the traffic, with `car: false`.

| Property | Meaning |
| --- | --- |
| `key` | `<sourceKey>/<piece>/f` or `/r` (forward or reverse of the digitised direction) |
| `sourceKey` | The OSM way key or the Overture segment GERS id |
| `lengthM` | Geodesic length in metres |
| `class` | Road class in OpenStreetMap `highway` vocabulary (`residential`, `primary`, `footway`, `steps`, …); `*_link` folds into its parent |
| `subtype` | `road`, `rail` or `water`. Importers write `road` only unless asked |
| `foot`, `bike`, `car` | Whether that mode may use this direction |
| `oneway` | The source marked the feature one-way for vehicles |
| `maxspeedKph` | The posted limit in km/h, when known |
| `name` | The street name, when known |
| `geom`, `bbox` | The line in the direction of travel, and its bbox |
| `highway` | `osm-to-graph` only: the raw `highway` tag, beside the normalised `class` |

Optional evidence ([ADR 0037](adr/ADR/0037.md)) extends the same directed keys.
`osm-to-graph --way-tag` adds [namespaced OSM tags](../extensions/osm-to-graph/README.md#selected-way-tags)
and unambiguous measurements. `overture-to-graph --intervals` adds
`sourceStart`, `sourceEnd`, `sourceDirection` and [versioned `roadIntervals` JSON](../extensions/overture-to-graph/README.md#directed-road-intervals).
Both directions share the ascending source span. Local fractions increase
in travel order.

Keys by source: OpenStreetMap junctions and places are `n<node id>`, ways `w<way id>`, so
an arc is `w<way id>/<piece>/f`; Overture uses GERS ids throughout. `osm-to-graph` also
writes tagged nodes as `(:Place)` with their tags as properties.

`overture-to-graph` adds `roadSurface` and `roadFlags` to arcs when the source has them.
Rail and water segments are imported only on request (`--subtypes`), with `foot`, `bike`
and `car` all false, so they are in the graph and no profile routes over them.

Turn restrictions (`osm-to-graph --turn-restrictions`, experimental) are stored as
`(from:Junction)-[:NO_TURN|ONLY_TURN {key, via, fromWay, toWay, kind}]->(to:Junction)` with
key `r<relation id>`. New imports retain semicolon-separated vehicle exceptions in
`exceptModes`. [ADR 0056](adr/ADR/0056.md) describes opt-in via-node routing.
`geo-route --turns` uses a separate `route-turns/` path key built from the
revision and default key as a JSON pair. `RoutePath` reports `travelCost`,
`turnCost`, `networkRevision` and `turns`. `ROUTE_STEP` can also record
`incoming`, `outgoing`, `kind`, `roadName`, `unit`, `travelCost` and `turnCost`.
Missing exception metadata does not establish complete coverage.

A `SEGMENT` with `car: true` permits that driving direction on this model.
A `foot: true` segment permits walking. An arc alone cannot authorize a turn.

**Profiles.** `walk`, `bike` and `drive` filter on `foot`, `bike` and `car`. Travel time is
`lengthM` over the profile's speed: 5 km/h on foot (2.5 on steps), about 16 km/h by bike,
and for driving the posted limit or a default by class. The table lives in
`relate_geo::profile` and is the only one.

## Overture features

`overture-to-graph` writes these labels, all keyed by Overture's GERS ids:

| Label | Properties beyond the geometry convention |
| --- | --- |
| `Place` | `name`, `category`, `categoriesAlternate`, `basic_category`, `address`, `locality`, `region`, `postcode`, `country`, `brand`, `website`, `phone`, `email`, `confidence`, `source`, `operatingStatus` |
| `Address` | `number`, `street`, `unit`, `postcode`, `postalCity`, `country`, `levels` (administrative areas, largest first), `region` (the first level of two or more), `locality` (the last level), `address` (number, street and unit on one line), `source`. A point ([ADR 0073](adr/ADR/0073.md)) |
| `Building` | `name`, `source`, and the source's scalar columns in camelCase (`height`, `numFloors`, `class`, `subtype`, `roofShape`, …) |
| `BuildingPart` | `buildingId` references the parent GERS ID. Optional `height` and `minHeight` in metres, floor, roof and facade fields. `(part)-[:PART_OF]->(building)` only when the parent is present |
| `Infrastructure`, `Water`, `Land`, `LandCover`, `LandUse` | Selected Base types with available `class`, `subtype`, `name`, `source` and other scalar columns in camelCase |
| `Division` | `name`, `subtype`, `class`, `country`, `region`, `adminLevel`, `parentDivisionId`; from its area `areaClass`, `isLand`, `isTerritorial`. `(child)-[:PART_OF]->(parent)`. A parent outside the imported data is a stub: `stub: true`, a name, no geometry |
| `Connector`, `Junction` | The street network's nodes (both labels) |

`--raw-props` also keeps each nested source column whole as `raw_<column>`.

For places, addresses, buildings and Base, `--field` selects specific mapped properties.
`--provenance` retains `sourceId`, `sourceVersion`, `sourceRelease` when known
and ordered `sourcesJson`. The [regional recipe](recipes/regional-imports.md)
covers windows, field selection, matching parts and missing values
([ADR 0036](adr/ADR/0036.md)).

## Parcels

A parcel is one piece of land as a land or tax office records it. `parcel-to-graph` writes
these labels from files in [the parcel schema](../parcels/schema/parcel.md), which defines
each property, its unit and the key rules ([ADR 0085](adr/ADR/0085.md)).

| Label | Key | Properties beyond the geometry convention |
| --- | --- | --- |
| `Parcel` | `<country>/<jurisdiction>/<parcelId>` | `parcelId`, `country`, `region`, `jurisdiction`, `source`, `rollYear`; the groups address, use, value, tax, improvements, lot, sale, owner kind, stack and area codes |
| `Owner` | `owner/<jurisdiction>/<hash of the normalised name>` | `name`, `kind` (`individual`, `company`, `government` or `unknown`) |
| `Assessment` | `<parcel key>/<roll year>` | `year`, `landValue`, `improvementValue`, `totalValue`, `valueKind`, `valueYear`, `marketValue`, `currency`, `taxAmount`, `taxYear` |
| `Sale` | `<parcel key>/<date, month or year>` | `date`, `year`, `month`, `price`, `currency` |

| Relationship | Meaning |
| --- | --- |
| `(:Parcel)-[:OWNED_BY {rank, mailing}]->(:Owner)` | `rank` is 1 for the first owner the source names and 2 for the second |
| `(:Parcel)-[:HAS_ASSESSMENT]->(:Assessment)` | One per roll year imported |
| `(:Parcel)-[:HAS_SALE]->(:Sale)` | One per sale imported |

- **A parcel is a feature.** Its source can publish a polygon or only a point. A point
  parcel has `loc` and no `areaM2` or `perimeterM`. Owners, assessments and sales are
  records: a key and no location.
- **Parcels that share a footprint form a stack.** `stackId` names it, `stackSize` counts it
  and `stackLead` is true for one of its parcels. A parcel on its own is its own lead.
- **Values carry their meaning.** `valueKind` is `market`, `assessed`, `taxable` or
  `acquisition`, and `currency` an ISO 4217 code. Values of different kinds are not
  comparable.
- **`jurisdiction` numbers the parcel. An `area…` property says where it lies.** An owner is
  one name within one jurisdiction, so the same name elsewhere is another `Owner`.
- **Owner names and records are written on request.** `ownerKind` is a property of the parcel
  either way. An absent owner link does not say that nobody owns the parcel.
- **`--provenance` adds `retrieved` and `releaseId`.** `retrieved` is the day the source was
  read. `releaseId` is the id of the [published release](../parcels/schema/release.md) the
  parcel was imported from, such as `2027.01`. Importing the parcel again from another input
  with `--provenance` removes it. Without the flag neither property is touched.
- **The run record of a release** has `<base>/<release>` as its `source`, and its message
  credits every source of each file that a written parcel came from.

## Routing results

Everything `geo-route` writes carries how it was computed: `profile` (`walk`, `bike`,
`drive`), `weight` (`distance`, `time` or a property name) and `unit` (`m` or `s`), plus
`cost` in that unit. `distanceM` or `costS` repeats the cost under the name that matches
its unit.

| Shape | Meaning |
| --- | --- |
| `(:RoutePath {key, originKey, destKey, cost, unit, profile, weight, lengthM, geom, …})` | One computed path. Key `route/<origin>/<dest>/<profile>/<weight>` |
| `(:RoutePath)-[:ROUTE_STEP {seq}]->(:Junction)` | The path as a traversable sequence |
| `(:Isochrone {key, originKey, band, unit, profile, weight, geom, …})` | One reachability band as a polygon. Key `iso/<origin>/<profile>/<weight>/<band>` |
| `(:Junction)-[:REACHABLE {cost}]->(:Isochrone)` | Each reached junction, to the smallest band that contains it |
| `(:Isochrone)-[:ISOCHRONE_OF]->(origin)` | The feature or junction the band was computed from |
| `(feature)-[:NEAREST_NODE {distanceM}]->(:Junction)` | A feature snapped to the network |
| `(a)-[:NETWORK_DISTANCE {cost, unit, profile, weight}]->(b)` | A matrix cell |
| `(place)-[:NEAREST_FACILITY {cost, unit, profile, weight, rank}]->(facility)` | Cost of travelling from the place to the facility |

Re-running with the same origin, profile and weight replaces the earlier result rather than
adding beside it. A custom `--weight <property>` has `unit: 'custom'`. Costs run junction to
junction: the snap offsets at either end are on `NEAREST_NODE` (`distanceM` to the network,
`alongM` along the arc to the junction, `segmentKey`), not added to `cost`. A transit answer
is a `RoutePath` keyed `route/<from stop>/<to stop>/transit/<departS>` with
`profile: 'transit'`, `departS`, `arriveS`, `transfers` and a `legs` JSON string.

For pairs, [ADR 0040](adr/ADR/0040.md) adds opt-in `--snap-mode edge`.
These paths use `route-edge/<positions>/<profile>/<weight>`. The positions
are a compact JSON array in travel order. A junction contributes `[key]`
and an interior pin contributes `[segmentKey,fraction]`, measured in the
source arc's direction. The path stores `snapMode` equal to `edge`,
`networkLengthM` from prorated arc lengths and, for interior ends,
`originSegmentKey` and `originFraction` or `destSegmentKey` and `destFraction`.
`originSnapM` and `destSnapM` measure the off-road approach alone in this
mode. Costs include partial road traversal. Only real junctions receive
`ROUTE_STEP`. An entirely interior route can have no steps. A coincident
pair is a Point with zero cost.

## Transit

`gtfs-to-graph` writes one service day of a feed. Times are seconds since that day's
midnight and may exceed 86,400.

| Shape | Meaning |
| --- | --- |
| `(:Stop {key, name, code, locationType, …})` | A stop, platform or station, with the full geometry convention |
| `(:Stop)-[:PART_OF]->(:Stop)` | Platform to parent station |
| `(:Route {key, shortName, longName, type, agency})` | A GTFS route |
| `(:Trip {key, routeKey, serviceId, headsign, directionId})` | A trip running on the service day |
| `(a:Stop)-[:NEXT_STOP {key, routeKey, directionId, trips, minSeconds, medianSeconds, headwaySeconds, firstDepartsS, lastDepartsS}]->(b:Stop)` | One relationship per route, direction and consecutive stop pair, aggregated over the day's trips |
| `(a:Stop)-[:TRANSFER {distanceM, minTransferS, source}]->(b:Stop)` | A walkable interchange, one relationship per direction. `source` is `transfers.txt` or `proximity` |
| `(:Stop)-[:WALK {distanceM}]->(:Junction)` | The stop's access point on a street network (`--walk-to`) |

With `--time-expanded` the timetable itself is in the graph:

| Shape | Meaning |
| --- | --- |
| `(:StopTime {key, tripKey, stopKey, routeKey, seq, arrivesS, departsS})` | One scheduled call. Key `<tripKey>/<seq>` |
| `(:StopTime)-[:AT]->(:Stop)` | Where it calls |
| `(:StopTime)-[:RIDE {seconds}]->(:StopTime)` | Staying on the vehicle to its next call |
| `(:StopTime)-[:WAIT {seconds}]->(:StopTime)` | Waiting at the stop for the next departure there |

`geo-route --mode transit` answers earliest-arrival questions from the `StopTime` nodes and
`TRANSFER` relationships, and writes its answer as a `RoutePath` with `mode: 'transit'`.

Details worth knowing before querying:

- **One day.** Pass `--date YYYYMMDD`. Without it every trip in the feed is overlaid, and
  `trips` and `headwaySeconds` then mix all service patterns (the run warns).
- **`NEXT_STOP`.** Key `<route id>/<direction id or ->/<from>/<to>`. `headwaySeconds` is the
  median gap between consecutive departures of that relationship's own trips, null with
  fewer than two.
- **`TRANSFER`.** `minTransferS` is always present: the feed's value, 0 for a timed
  transfer, otherwise the walk at 5 km/h. A stop paired with itself appears only when the
  feed gives it a minimum change time.
- **`WAIT`.** `seconds` is departure to departure, along a chain ordered by `departsS`.
- **Frequency-based trips** are expanded; each departure's `Trip.key` is
  `<trip id>@HH:MM:SS`.
- **Windows** (`--max-trips`, `--offset`, in trips ordered by id) apply to the
  time-expanded timetable only. The rest of the graph is aggregated over the whole day and
  is written whole on every run.

## Cypher patterns

For a non-wrapping search window, a bbox pre-filter can use the two
longitude cases below. A wrapping feature intersects the window if
either of its two longitude intervals intersects it. For a wrapping
search window, query [west, 180] and [−180, east] and deduplicate
feature keys. Include both representations of 180° for a window ending
exactly on the seam. This only selects candidates. Use `geo-enrich` for
exact topology.

```cypher
MATCH (n:Building)
WHERE n.bbox[1] <= $maxLat AND n.bbox[3] >= $minLat
  AND ((n.bbox[0] <= n.bbox[2] AND n.bbox[0] <= $maxLon AND n.bbox[2] >= $minLon)
    OR (n.bbox[0] > n.bbox[2] AND (n.bbox[0] <= $maxLon OR n.bbox[2] >= $minLon)))
RETURN n.key
```

Index-backed radius query (the engine seeks the POINT INDEX on the distance bound):

```cypher
MATCH (n:Building)
WHERE point.distance(n.loc, point({longitude: -122.677, latitude: 45.519})) < 500
RETURN n
```

Materialised topology instead of a query-time spatial join:

```cypher
MATCH (b:Building)-[:WITHIN]->(z:Zoning {zone: 'CX'})
MATCH (b)-[:TOUCHES]-(other)-[:WITHIN]->(z)
RETURN b.key, count(other)
```

## Managed geographic assertions

[ADR 0044](adr/ADR/0044.md) reserves `GeoDerivation` and `GEO_ASSERTION`
for complete, explicitly owned partitions. A `GeoDerivation.key` is the JSON
array string of owner, operation and partition in that order. Its integer
`revision` starts at one. It stores a JSON `descriptor`, canonical JSON
`facts` snapshot, an array of dependency keys and a boolean `stale`.
A `GEO_ASSERTION` connects two original features. Its key includes the
scope, endpoint labels and keys, predicate and occurrence. It carries the
scope key, predicate, occurrence and JSON evidence. Multiple owners may
assert the same association independently. Use a different relationship
type for manual edits. Ordinary spatial joins keep their existing semantics.

```cypher
MATCH (a)-[r:GEO_ASSERTION]->(b), (d:GeoDerivation)
WHERE r.scope = d.key AND d.stale = false AND r.predicate = 'NEAR'
RETURN a.key, b.key, r.evidence, d.revision, d.descriptor
```

One conditional statement retracts removed assertions, upserts the changed
ones, invalidates direct dependent partitions and advances the revision.
See the [scope and retry examples](recipes/derived-evidence.md).

See [read-only explanations and repair order](recipes/derived-evidence.md#explain-a-link-and-plan-its-repair) for source, assertion and preview lookups.

## Directed access

`(:AccessPoint)-[:ACCESS]->(:AccessPoint)` is an optional, surveyed
pedestrian graph in one named frame. Each point has a unique `key`,
nonempty `kind` (for example `entrance`, `junction` or `platform`), a
`frame` and an integer `level`. Use distinct keys on distinct floors.
A shared coordinate or horizontal overlap never creates a connection.

An `ACCESS` link requires a directed `key`, a survey `source`, `kind`,
nonnegative `lengthM` and positive integer `seconds`. Only explicit
`lift`, `stairs` and `ramp` links may change level. Store boolean `walk`,
`wheelchair`, `barrier` and `stairs` and numeric `gradePct`, `curbCm`
and `widthM` when known. Omit unknown values. Use zero for a measured
flush threshold. The [access example](recipes/entrances.md) defines
the read-only policy and limits. [ADR 0058](adr/ADR/0058.md).

For optional transit in `access`, prepare one `ServiceDay` marker with
`key` in YYYYMMDD, `agency`, `revision`, `timezone` and `coverage`.
Use a fresh, single-day, single-agency store. Explicitly map platform
point keys to timetable stop keys. Temporary delays and cancellations
never modify the graph. See the [overnight example](recipes/multimodal.md#from-a-plaza-to-a-clinic-after-midnight)
and [ADR 0059](adr/ADR/0059.md).
