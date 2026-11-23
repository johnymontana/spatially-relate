# 0019. Features may live in a local coordinate frame

- **Status:** Proposed
- **Date:** 2026-11-23
- **Implemented:** partly. The shape below is defined and used by a synthetic warehouse
  (`examples/tools/make_warehouse.py`, notebook 12), written with plain Cypher. **No
  package reads or writes it yet**: `geo-import`, `geo-enrich`, `geo-route` and the browser
  app's map all assume WGS 84. The convention document is not changed by this record.

## Context

The convention is WGS 84 only, and that rule has kept every package simple: one CRS, one
set of geodesic measures. Indoor and robotics data does not fit it. A warehouse's floor
plan, a robot's navigation graph and a scene graph of the objects in a room are surveyed in
metres from a local origin; many have no meaningful longitude and latitude, and even when
a building is georeferenced the working coordinates stay local.

Two ways were on the table. One keeps the convention intact by georeferencing: place the
local origin at a real longitude and latitude and convert, since seven decimals of a degree
resolve about a centimetre. The other admits local frames to the convention. The owner
chose the second on 2026-11-23.

## Decision

A feature may be positioned in a **local frame** in place of WGS 84:

- `(:Frame {key, name, unit: 'm'})` names a frame. It may carry `origin` (a WGS 84 point)
  and `bearingDeg` (the direction of its +y axis, clockwise from north) when the frame is
  georeferenced; neither is required.
- A feature in a frame carries `frame: <the frame's key>`; its `loc` is a **Cartesian**
  point (`point({x, y})`, or with `z`) in the frame's unit, and its `geom`, when present,
  is WKT in the same coordinates. `bbox` is `[minX, minY, maxX, maxY]` in them.
- Measures keep their names and are planar in the frame's unit: `areaM2`, `lengthM`,
  `distanceM`. A feature with no `frame` is WGS 84, exactly as today.
- A relationship never joins features of two frames, or a framed feature to a WGS 84 one,
  through a spatial predicate. Non-spatial relationships between them are fine.
- A network in a frame has the street network's shape: nodes with `loc`, one relationship
  per direction with `lengthM`.

## Settled with the owner (2026-11-23), before implementation

- **Scope of the first series:** the kernel, `geo-import`, `geo-route` and `geo-describe`.
  `geo-enrich`, `geo-export` and `geo-inspect` follow in a second series; the browser app's
  view of framed data comes after that.
- **Identity:** per feature, as above: a `frame` property naming a `(:Frame)` node. One
  store may hold WGS 84 features and several frames.
- **Precision:** coordinates in a frame are stored to 3 decimals (millimetres), where WGS 84
  keeps 7 decimals of a degree.
- **Height:** geometry stays 2D. A feature's storey is a `floor` property; a lift or a stair
  is a relationship between floors. No `z`.
- **Routing cost:** `geo-route` gains `--speed-mps`, one constant speed usable in place of a
  travel profile for time-weighted routing. Distance and custom property weights are
  unchanged.
- **Export rule (for the second series):** a frame with `origin` and `bearingDeg` exports as
  WGS 84 GeoJSON by conversion; a frame without them is refused for GeoJSON and written as
  CSV with WKT in local metres.
- **Version:** the convention, the workspace and every manifest move to 0.3.0 with the
  first series. A feature with no `frame` means what it meant in 0.2.

## The first series, commit by commit

1. **Kernel: a planar path.** One `Space` value (geographic or planar) selects the maths in
   `measure` (distance, length, area, perimeter), `network` (arc lengths, the A* heuristic,
   snapping), `index` (search radius), `hull`, `simplify`, `arcs` and `wkt_io` (3-decimal
   rounding). `grid` (H3) refuses a planar input. Unit tests per function, with the
   geographic results unchanged.
2. **Statements and the wire.** Framed writes build `point({x, y})`; reads decode either
   point. A `(:Frame)` merge statement.
3. **`geo-import --frame <key>`.** No reprojection, Cartesian `loc`, planar measures, the
   `frame` and `floor` properties, the `(:Frame)` node. `--frame` with `--srid` is refused.
4. **`geo-route` in a frame.** The loader reads the network's frame and refuses a network
   that mixes frames or a WGS 84 origin on a framed network; `--speed-mps`.
5. **`geo-describe`.** Frames listed with their labels and extents in metres.
6. **The contract.** `docs/conventions.md` gains the frame rules, the hard rule in
   `AGENTS.md` is rewritten, versions move to 0.3.0, this record is marked implemented.
7. **Proof.** A committed synthetic warehouse fixture; an e2e test that imports it, routes
   on it and describes it against the real `relate` binary; the same through the wasm
   bridge; notebook 12 rebuilt on the packages in place of plain Cypher.

Checked against the engine (relate-db 1.2.0): bounding-box and radius predicates return
correct results on Cartesian points, and `point.distance` between a Cartesian and a WGS 84
point is not refused — so keeping frames apart is the packages' job, not the engine's.
Whether a point index is used for a Cartesian seek was not confirmed from the plan.

## Consequences

- This changes the contract, so it is a **major version** of the convention once
  `docs/conventions.md` adopts it. Until a package implements it, the convention document
  stays as it is and this record describes an extension used only by the example.
- What implementing it takes, package by package: `geo-import --frame <key>` (no
  reprojection, Cartesian `loc`, planar measures); `geo-enrich` and `geo-route` choosing
  planar predicates, distances and snapping when both sides share a frame, and refusing
  mixed inputs; `geo-export` writing local coordinates with the frame named;
  `geo-describe` reporting frames. The kernel's measures, indexes and arc builder each need
  a planar path beside the geodesic one.
- The browser app cannot draw a framed layer on its map today. A georeferenced frame can be
  placed through `origin` and `bearingDeg`; an unreferenced one needs a plain Cartesian
  view. Neither is built.
- Engine support is already there: Relate stores Cartesian points and `point.distance` is
  Euclidean on them, which notebook 12 relies on.
- The time-expanded transit shape (`StopTime`, `RIDE`, `AT`) needs no change to hold a
  multi-robot plan over a framed network: notebook 12 stores one and checks it for
  conflicts with a query.
