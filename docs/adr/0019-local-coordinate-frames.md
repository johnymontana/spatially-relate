# 0019. Features may live in a local coordinate frame

- **Status:** Proposed
- **Date:** 2026-11-23
- **Implemented:** partly. The kernel, `geo-import`, `geo-route` and `geo-describe`
  implement it, the browser bridge with them, and `docs/conventions.md` (0.3) states it.
  `geo-enrich`, `geo-export`, `geo-inspect` and the browser app's map do not know frames
  yet; they are the second series.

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

## As built (2026-11-23)

The seven steps above are done, with these points settled while building them:

- A framed feature carries no `srid` and no `sourceSrid`; its `loc` is SRID 7203.
- **One space per label.** `geo-import` reads one node of the label before it writes and
  refuses an import that would mix WGS 84 with a frame, or two frames. This is stricter
  than the decision above (which only kept spaces apart in spatial operations) and is what
  keeps a label's point index and extent meaningful.
- `geo-route` takes the network's frame from its nodes. An `--origin` or a pairs file given
  as coordinates is read in the frame's metres: the two cannot be told apart by their
  numbers, so a WGS 84 origin on a framed network is not detected, only documented.
- `--simplify-m` is refused with `--frame` for now; `--bbox` works and is read in metres.
- A degenerate reach band (a single lane) is widened by half a metre in a frame, where
  WGS 84 uses about twenty.
- H3 is refused at the package (`geo-import --h3` with `--frame`), not in the kernel.
- The proof: `fixtures/warehouse/`, `tests/e2e/tests/frames.rs` (four tests against the
  real `relate` binary), a wasm bridge test, kernel unit tests, and notebook 12 on a store
  that `examples/tools/build_data.sh warehouse` builds with the packages.

## Consequences

- This changes the contract, so it is a **major version**: the convention is 0.3. It adds
  to 0.2 and changes nothing else, so a 0.2 store is a valid 0.3 store.
- Until the second series, `geo-enrich`, `geo-export` and `geo-inspect` must not be run on
  a framed label: they would read metres as degrees. The convention says so; nothing yet
  refuses it in those packages.
- The browser app cannot draw a framed layer on its map. A georeferenced frame can be
  placed through `origin` and `bearingDeg`; an unreferenced one needs a plain Cartesian
  view. Neither is built.
- Engine support is already there: Relate stores Cartesian points and `point.distance` is
  Euclidean on them, which notebook 12 relies on.
- The time-expanded transit shape (`StopTime`, `RIDE`, `AT`) needs no change to hold a
  multi-robot plan over a framed network: notebook 12 stores one and checks it for
  conflicts with a query.
