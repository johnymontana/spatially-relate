# M0 spike findings

> **Historical.** This records the M0 spike against relate v0.16.1. The session byte budget
> it measures no longer exists: since relate v1.2.0 a `per-batch` session has no whole-run
> stream cap, and the packages stop on store capacity instead (see
> `docs/conventions.md`, "Runs, windows and capacity"). Kept for the record of what was
> verified then.

*2026-11-08, against the relate v0.16.1 release binary built from the checkout at
`/Users/lyonwj/github/relatedb/relate` (the plan's verified commit `b59d2114`; the local
checkout is one merge newer at `bc41bdc` with an identical `extensions/relate-wire` tree).*

Each plan assumption, what the spike did, and the verdict.

## 1. `point()` from `UNWIND $rows` parameters

```cypher
UNWIND $rows AS row CREATE (n:F {key: row.key})
SET n.loc = point({longitude: row.lon, latitude: row.lat}),
    n.bbox = row.bbox, n.geom = row.geom
```

with `rows=[{"key":"a","lon":-122.67,"lat":45.52,"bbox":[-122.7,45.5,-122.6,45.6],"geom":"POLYGON((0 0,1 0,1 1,0 1,0 0))"}]`
→ writes fine. **Confirmed.** `LIST<FLOAT>` bbox and string WKT properties round-trip.

## 2. The wire-JSON point form

`MATCH (n:F) RETURN n.loc` over `--mode json` returns:

```json
{"crs":"wgs-84","latitude":45.52,"longitude":-122.67,"srid":4326}
```

i.e. `relate-model/src/wire.rs`'s coordinate-key object (`srid`/`crs` marker, geographic keys
`longitude`/`latitude`; cartesian would be `x`/`y`). `relate-geo::wire::decode_point` decodes
both forms. **Confirmed** — note this differs from the *tagged* persistence codec form
(`{"_type":"point",…}`), which never appears on the MCP wire.

## 3. `id(n)` paging is stable within a run

`MATCH (n:F) WHERE id(n) > $after RETURN … ORDER BY id(n) LIMIT $n` pages correctly against a
persisted store. Used by `relate-geo-child`'s `read_page`/`read_paged`; the e2e suite pages
real stores through it. **Confirmed.** (Fallback if it ever breaks: `ORDER BY n.key` over the
range index.)

## 4. POINT INDEX, withinBBox, distance

`CREATE POINT INDEX f_loc IF NOT EXISTS FOR (n:F) ON (n.loc)` via DDL, then
`point.withinBBox(n.loc, lo, hi)` and `point.distance(...)` return correct rows.
**Confirmed.**

## 5. The mount mechanics

`relate extension check` passes both packages (manifest → spawn → initialize →
notifications/initialized → tools/list). `relate extension install --from DIR` and
`relate run <name>` work, including flag resolution: **envelope keys are the manifest's flag
names verbatim (kebab-case)**, the positional rides under its declared name (`FILE`), and
repeatable flags arrive as arrays. The first iteration of the children wrongly assumed
snake_case keys; the e2e suite now pins the kebab-case contract.

## 6. Cap behaviour

The 128 MiB session cap is child-to-host JSON-RPC bytes (relate-wire's `send` counts
`line.len() + 1` per request; the host refuses the stream past it). `relate-geo-child`
measures its own estimate from the handshake's `maxStreamBytes` with a 4 MiB headroom and
stops at a chunk boundary before the host's refusal — pinned by the contract test
`write_budgeted_stops_cleanly_at_the_cap`. `per-batch` is the commit policy of both packages;
`whole-import` was not exercised further (the plan already defaults away from it).

## 7. Numbers the budget planner assumes

Measured row sizes (this repo's fixtures): a building-polygon row with a ~110-char WKT,
4-element bbox and measures is ≈ 500 bytes serialized; a POI row ≈ 250 bytes. At those sizes
one session writes ≈ 250k such features — the plan's estimate holds. Throughput on the
release binary (M-series laptop, per-batch): the 4-feature fixture imports are dominated by
process/handshake overhead; a 50k-feature benchmark is deferred to M1's acceptance test with
the Portland extract.

## Corrections applied to the plan

- §6.1 envelope note added: envelope keys are kebab-case flag names verbatim.
- The `PolygonArea::compute` return order in `geographiclib-rs` 0.2.7 is
  `(perimeter, area, count)` — `relate-geo::measure` destructures accordingly.
- h3o 0.11's res-9 cell for (48.8584, 2.2945) is `891fb46741bffff` (pinned in tests).
- geo 0.33 deprecations: `LineInterpolatePoint` → `InterpolatableLine::point_at_ratio_from_start(&Euclidean, _)`,
  `IntersectionMatrix::is_equalstopo` → `is_equal_topo`.
