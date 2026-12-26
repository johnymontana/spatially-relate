# @johnymontana/spatially-relate changelog

## Unreleased

- Add the optional local geometry worker, proximity intervals, footprint partitioning and reusable exclusion tiles.
- Support bounded OSM XML extracts and an opt-in Transportation audit.

- Add the optional analysis subpath for directed visits, profiles, observations, itineraries and reviewed revision transfers.

- Report operation-wide window totals, share validated ranges and compiled modules across workers, and preview private GPX and GeoJSON parts before opening a graph.

- Preserve visibility observer identities. Plan raster blocks, check registration and sample numeric Terrarium tiles.

- Mask private source references in new run records. Preserve the original source separately for continuation. Existing history remains private.

- Add read-only `store.deriveGeometry` for metric buffers, polygon union, clipping, subtraction and display simplification.

- Page structured inspection and import rejections, optionally validate geometry and summarize rejected rows across browser windows.
- Add `coveredBy`, the exact inverse of `covers`, and export the `EnrichPredicate` type. The default edge runs from the covered feature to its container.
- Align geographic joins and full-geometry distance at ±180°. Support wrapping enrichment windows and cut crossing shapes on GeoJSON export.
- Keep qualifying symmetric self-join pairs across filters, bounding boxes and source windows, even when only the larger key can start the match.

## 0.4.0 - 2026-12-25

- Run nine spatial commands in the browser with TypeScript declarations, in-memory stores and persistent OPFS stores.
- Import local files and regional Overture data, join features by location and query results with Cypher.
- Explore routes and road closures, inspect crossing evidence and load the optional raster module for terrain analysis.
- Use the spatial graph convention 0.4 with Relate WASM 1.7.0. Reimport existing stores to populate the new evidence.
