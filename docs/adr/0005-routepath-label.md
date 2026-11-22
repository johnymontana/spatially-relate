# 0005. Computed routes are `RoutePath`; `Route` stays with GTFS

- **Status:** Accepted (plan decision D4)
- **Date:** 2026-11-21
- **Implemented:** yes

## Context

`gtfs-to-graph` writes a transit line as `(:Route)`, the word GTFS itself uses.
`geo-route` wrote each computed shortest path as `(:Route)` too. In a store holding both, a
query over `Route` mixed bus lines with one-off path results.

## Decision

`Route` means a GTFS route. A path computed by `geo-route` is a `(:RoutePath)`.

## Consequences

- Transit and street results can share a store, which the multimodal recipe relies on.
- A `RoutePath` lists the nodes it passes in `nodes`, and carries `cost`, `unit`, `profile`
  and `weight` like every other routing result.
- 0.1 stores that hold computed `Route` nodes need those results recomputed.
