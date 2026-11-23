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
