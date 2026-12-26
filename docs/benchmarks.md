# Benchmarks

## Current controls

Start with the [reproduction protocol](../examples/performance/README.md) and
[phase timings, memory and cost curves](../examples/performance/dashboard.md).
The synthetic 0.4.0 runs include DuckDB Spatial, published Node/WASM and the
native Relate 1.7.0 host. Compare identical workloads within one environment.
Point counts alone cannot predict dense output or traversal savings.

For the field viewer, compare [offline restart and recovery results](../examples/field/QUALIFICATION.md)
with the [native gateway control](../examples/field/GATEWAY.md). These include
separate timings for load, repeated use and reopen.

## Historical release observations

Recorded 2026-11-21 on an Apple M4 Max, relate 1.2.0, release builds of the 0.2 packages.
Each number is from one or a few runs, not a statistical study; re-run before a release and
update the table. Wall time includes the `relate` host. "Before" is the 0.1 code as
measured in the adversarial review.

## Imports

| Workload | Before (0.1) | 0.2 |
| --- | --- | --- |
| Overture places, 19,689 features, local GeoParquet, `overture-to-graph` | 1–3 s, reported "imported 0", no names | 3.2 s, all named |
| Overture buildings, 13,043 polygons, local | 1–3 s | 1.5 s |
| Overture transportation, 12,888 road segments → 21,279 junctions, 62,476 arcs, local | wrote a one-way graph, reported "0 segments" | 4.6 s, package peak 62 MB |
| TriMet GTFS (32 MB zip, 2,638,858 stop times), default import | 221 s, 2.68 GB, 55 % of `NEXT_STOP` written | 3.9 s, 83 MB, complete |
| TriMet, one service day with timetable (301,834 `StopTime`) | not possible | 31–35 s, host peak 0.9 GB |
| TriMet, whole-feed timetable (2.6 M `StopTime`, 7.9 M relationships) | not possible | 341 s, package 154 MB, host peak 6.4 GB |
| Synthetic OSM grid, 300,200 ways → 360,000 junctions, 1,437,600 arcs | not measured | 146 s, package peak 78 MB |
| `geo-inspect` on the places extract | — | 0.16 s |

## Remote GeoParquet (Overture release 2026-11-18.0, box `-122.70,45.50,-122.64,45.54`)

The table records the original reader with a 75 ms round trip to the bucket
and DuckDB 1.5.6 on the same machine. It predates [release index pruning](native-imports.md).
With the index, the [live places check](../crates/relate-geo-io/tests/remote.rs)
selected one of the 16 parts for this box. The observed transfer fell to
12.5 MB across 11 requests, with the same exact count of 19,690 places.

| Type | Theme size | Time | DuckDB | Requests | Bytes fetched |
| --- | --- | --- | --- | --- | --- |
| places | 12.0 GB, 16 files | 3.4–4.4 s | 3.9 s | 26–28 | 58–64 MB |
| connectors | 25.0 GB, 32 files | 2.6 s | 3.8 s | 38 | 23.6 MB |
| segments | 72.8 GB, 128 files | 7.3–7.6 s | 12 s | 137 | 295 MB |
| buildings | 277.6 GB, 512 files | 16–18 s | 30 s | 665 | 453 MB |

File footers are nearly all of the bytes; the data for the box is 5–18 MB. End to end
through `overture-to-graph --release`: places 8 s, buildings 23 s, transportation 24 s,
divisions 10 s.

## Enrichment and routing

| Workload | Before (0.1) | 0.2 |
| --- | --- | --- |
| `dwithin` 100 m self-join on 19,689 places → 957,033 relationships | truncated at about 545,000 with a success message | 52 s, 412 MB, summary equals store |
| Places `within` one walk-shed polygon (19,690 places) | — | 2.5 s |
| Buildings `within` 202 walk-sheds → 93,038 relationships | — | 8.9 s |
| Places `within` neighbourhoods and city → 39,534 relationships | — | 11.3 s |
| Isochrone, 2 bands, 21,652-junction network | reached 2 junctions | 2.6 s, 758 / 2,963 junctions |
| 202 isochrones from a label | not possible | 2.7 s |
| Snap 20,000 places to a 31,329-junction synthetic network | 9.2 s for a similar case, nearest node | 80 ms for the snap (5.7 s whole run), nearest segment |
| Transit earliest arrival over one service day | not possible | 7.7 s (most of it reading 301,834 `StopTime` nodes) |

## Where the time goes

- Writes are bounded by the host: on large imports the package itself uses a small share of
  the CPU (11 s of 146 s on the OSM grid).
- Reading a large label back through `read_cypher` is paged; the session grows pages to
  32,768 rows because the host re-scans per page.
- Host memory follows the size of the store, not the size of a run or window.
