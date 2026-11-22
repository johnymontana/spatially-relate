# 0013. `overture-to-graph` has no default vertex cap

- **Status:** Proposed
- **Date:** 2026-11-21
- **Implemented:** yes. Chosen during implementation; the owner has not ruled on it

## Context

`geo-import` caps a feature at 50,000 vertices by default (`--max-vertices`): it simplifies
until the feature fits, or skips it by name. The simplifier is guarded: it leaves a polygon
untouched when simplifying would make it invalid or move its area by more than 5 %.

Overture's division polygons include whole countries, at a couple of hundred thousand
vertices (the United States is 3 MB of WKT, Canada 4.6 MB). On those the guard almost
always refuses, so a cap of 50,000 spent 3.5 minutes on the Portland extract failing to
meet it and then skipped the United States and Canada, so a containment chain could not
reach the country level.

## Decision

`overture-to-graph --max-vertices` defaults to `0`, meaning no cap. Big polygons are stored
whole. The flag remains for users who want a cap.

## Consequences

- Country polygons are stored without the 3.5-minute detour, and containment chains reach
  the country level (`docs/recipes/containment.md`).
- The two importers have different defaults for the same flag name.
- Geometries of several megabytes of WKT are stored as they are; the cost of running
  `geo-enrich` predicates against them has not been measured.
- A geometry over 6 MiB of WKT still cannot be written in one call and is skipped by name.
- The underlying cost is in `enforce_vertex_cap`, which is slow on country-sized
  multipolygons. Fixing that would allow a shared default again.

To reject: set the manifest default to 50,000 and accept the slow path, or first make
`enforce_vertex_cap` give up early when the guard refuses.
