# Retain a join and a detour across partition edges

Run this self-check from the checkout. Use Python 3.12, DuckDB 2.0.1
and the same version of its Spatial extension, plus Relate 1.7 with current
`geo-import`, `geo-enrich` and `geo-route`. If needed, run `INSTALL spatial`
once when connected. The job disables automatic extension installation.

```sh
python -m pip install -r examples/performance/requirements.txt
python examples/interop/region/prepare.py /tmp/adjacent-regions
```

Use a new directory each time. The two committed CSVs are fictional
inputs, in UTM zone 18N, EPSG:32618 metres. The script hashes both,
loads one thread with a 256 MB DuckDB memory setting, selects business
IDs as strings and omits `private_note`. Each output is a new local
graph with three GeoJSON layers, directed arc JSON and a manifest.
Reprojection uses `always_xy` and writes WGS 84 longitude before latitude.
Keys include source and layer. Revision remains a separate property.

## Two different boundary conditions

- **Geometry**. West owns source points in [500000,500100), east in
  [500100,500200). The y interval is [5000000,5000100). Include context
  out to 12 m on all sides and evaluate `ST_DWithin` at 12 m in the
  projected CRS. Only the owner publishes a pair. Asset 001 is 1 m west
  of the seam. Its hub is 5 m east. Asset 002 sits on the seam and its
  hub is 5 m west. West considers two point pairs, east six. Each emits
  two answers. The sorted union equals the four full-source answers,
  including both cross-boundary pairs.
- **Routing**. A directed path from a to d travels 35 m north, 60 m
  east and 35 m south. Its middle leg is 25 m beyond the core. Keep arcs
  only when both endpoints are available and record cut edges. With a
  40 m routing margin the two partitions share arcs 03 and 04. Equal
  copies coalesce by directed key. Conflicting revisions or values fail.
  Recombined arc count is five, with length 130 m for the requested route.
  A separate shortest-path calculation on the uncut graph checks it.

| Routing margin | Features | Arcs | Route | Payload bytes | Preparation ms |
| --- | ---: | ---: | --- | ---: | ---: |
| 0 m | 10 | 1 | Incomplete | 2,500 | 428.7 |
| 40 m | 12 | 5 | 130 m | 3,457 | 355.8 |

One Linux x86-64 run, including loading Spatial, SQL and file generation.
Times exclude the subsequent host import and checks. Bytes exclude the
manifest and store. These two observations do not estimate throughput.
The script preflights each local file with `--plan`, limits uploads to
its size, decoding to 1 MiB and rows to 50. It checks source IDs and
revisions, runs the 12 m join, and uses the directed graph for a
`waypoints` request with `--coverage clipped`. The fixture has no near-
threshold distance differences between UTM and geographic answers.
Check boundary tolerances when changing region.

The memory setting excludes Python, projection buffers and spill files.
The example keeps the small source and comparison sets in memory.
For production, partition a pinned columnar source, bound spill space
and merge sorted outputs by key. With no full graph oracle, a path
touching a cut or a failed path in a cut component is provisional.
Widen the routing region and test against known trips. A fixed margin
cannot prove optimality in arbitrary networks.

## Apache Sedona preparation outline

This is an execution plan for Spark and [Apache Sedona](https://sedona.apache.org/).
Only the DuckDB route above has been measured.

1. Pin compatible Spark, Scala, Sedona and projection-library versions.
   Partition by edition. Record source checksums, CRS and selected
   columns. Parse as strings before geometry conversion. Preserve
   non-ASCII names, leading zeros, layer, ID and direction.
2. Create a projected tile table with core bounds and separate expanded
   rectangles. Spatially join features to all intersecting expanded
   rectangles, using the same tile key for both sides of the candidate
   join. Repartition by tile. For large tiles use a shared spatial
   partitioner and local index on the smaller side. Measure skew.
3. Apply exact `ST_DWithin` and the half-open source-owner test. For
   polygons select one stable owner by original source anchor and include
   candidates by full expanded geometry envelope. Cutting centroids
   alone can lose a long feature. Deduplicate by both endpoint keys,
   predicate and edition. Quarantine conflicts.
4. Separately replicate the routing context, endpoints and referenced
   restrictions to each tile. Keep directed parallel arcs distinct.
   Group by provider and stable directed ID. Verify every reference,
   mark cuts and record incomplete tiles before publishing. Never infer
   a reverse arc from shape alone.
5. Transform selected geometry to longitude/latitude, write per-tile
   files and a deterministic manifest, then use the same bounded import
   gate. Compare candidate counts, pair hashes and the 130 m route on
   the two fixture partitions before scaling out.
