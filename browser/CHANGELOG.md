# @johnymontana/spatially-relate changelog

## Unreleased

- `parcel-to-graph` imports land parcels from a [published release](https://github.com/johnymontana/spatially-relate/blob/main/docs/parcels.md), selected by area code, box or polygon. `release: "latest"` reads this project's release, which covers Wisconsin. `list-areas` lists the areas of a release, and `plan()` weighs an import before it. Nothing is written until every file has passed the checks that the native command makes. A selection over 192 MiB is refused.
- The ontology has a `parcel-to-graph` profile, and the `workspace` profile describes `Owner`, `Assessment` and `Sale`.
- `geo-enrich` joins now follow the same edge as the stored `bbox` when a bare ring encircles a pole and an edge to that pole spans more than 180° on the map. Earlier joins could take the long way around. Run affected joins again on a copy of the store without the old join results. Otherwise pairs that no longer match can remain. The stored features need no new import (#344).
- Bare rings that circle a pole once can change their stored `bbox`, `loc` and joins when long, steep edges put the smaller geodesic region around the other pole. Import affected layers again and repeat their joins. The `areaM2` value stays the same. Joins also refuse rings whose geodesic sides are nearly equal (#317).
- The `/footprints` subpath measures uncertain projected paths and discs against versioned lines and polygons. It reports all contacts and flags incomplete surveys.

- The `/bearings` subpath computes forward intersections, weighted fits,
  sighting fans and lateral errors in a shared local metre frame. No store
  or WASM initialisation is required.

## 1.0.0 - 2027-01-01

### Upgrading from 0.6.0

Recheck results near grid edges, the antimeridian and the poles. The rules for
features that circle the globe are in [ADR 0080](https://github.com/johnymontana/spatially-relate/blob/main/docs/adr/ADR/0080.md).

- Raster `zones` measure a WGS 84 cell exactly between its parallels and meridians, where they used a polygon with geodesic sides. `validAreaM2` changes by up to 0.005% at 1° and 0.13% at 5°, and area-weighted statistics follow. Grids with very wide columns, such as a zonal mean with one 360° column, now have correct areas and weights. Area-weighted `values` are `null` when the valid cells have no area, where `mean` and `std` used to be.
- Raster `zones` count centres on a pole or the ±180° meridian as outside when the grid has no row or column there, so `coverage` no longer overstates a zone that runs along either. A stored pole row is no longer lost when its step is rounded. A centre where two polygons of a zone meet end to end on the meridian or a pole is boundary. A regional grid in 0–360° longitudes is charged once per candidate centre against `maxCells`.
- Raster `zones` read each tile of a zone once, however wide the zone is and however small `cacheTiles`. A zone across more tiles than the cache holds used to read every tile again on every row, and could fail with the byte budget exceeded, as a zone across a 0.25° global grid did at the default limits. Results are the same numbers. Listing and sorting cells cost time even for missing values, and extra tile reads for later zones can now exceed a tight `maxBytes`. `bufferBytes` now counts the cells held for a zone, about 28 bytes each or 44 with area weights, where it counted 8 or 16 per valid value (#321).
- On a −180..180 global grid, bilinear samples within half a cell of ±180° now blend the two edge columns, and a position on 180° or on a pole that the grid meets is inside it (#260). Nearest raster samples at 180° read the column at −180° for every width of a full circle. A position one rounding error from the edge of a single column or row no longer reads the next row or traps the module, and positions between the last row's edge and a pole are inside the grid.
- Imports store the longitudes `[-180, 180]` in the `bbox` of a feature that circles the globe, where the box used to miss a sliver near longitude 0. Import affected layers again: [a query lists them](https://github.com/johnymontana/spatially-relate/blob/main/examples/site/compatibility.qmd#features-to-import-again) (#319). Described extents and relationship exports with a bounding box handle boxes that cross the antimeridian (#284).
- `validate: true` accepts regions with sides along ±180° or a pole and regions cut in two at the antimeridian. The `hint` of an `invalid_geometry` rejection names the broken rule. A ring that only circles a pole, without sides along ±180° and the pole, passed before and is now rejected as ambiguous. Without `validate` its `bbox` now covers the longitudes `[-180, 180]` and reaches the pole (#285). Cut ambiguous rings along the antimeridian and include the pole edges before validating.
- `geo-enrich` predicates accept features 180° wide or more, including regions around a pole, with the same results as the native command. They used to reject the whole join. A join now rejects an edge connecting 180° and −180° if its stored box spans the globe and the edge does not follow a pole. The join used to read that edge as lying on the antimeridian (#271). For a full turn add intermediate vertices. For an edge along the antimeridian give both endpoints the same sign.
- In Vite, set `worker: { format: "es" }` for a worker that imports `@johnymontana/spatially-relate/zarr`. Its decoders use dynamic imports.

### Other changes

- The raster module opens global WGS 84 grids: 0–360° longitudes, a full circle of columns and rows on the poles. Positions in −180..180 sample a 0–360° grid and the reverse, bilinear sampling and tile reads continue across the seam of a full circle, and zones match across either convention. `planWindows` and `registration` follow the same turns of longitude (#260).
- Raster `zones` take `weights: "area"` to weigh each included centre by the area of its cell, ellipsoidal in WGS 84. Coverage, mean, median and percentiles then follow area, so a mean over a longitude and latitude grid no longer leans towards the poles. Summaries add `weights`, `includedAreaM2`, `values.std` and `values.integralM2`, or `values.areaM2` per code of a class grid. The default still gives each included centre equal weight (#264).
- Raster `points` and `profile` results leave the WASM module as typed arrays. They used to be written as JSON text and rebuilt in JavaScript. The returned columns, their types and their values are the same, and 100,000 point samples return in about half the time (#265).
- Raster bands take `axes` for stacks of grids, such as time and pressure level, with numeric coordinates, units and an optional calendar name. `select` reads one slice by index, exact coordinate or nearest coordinate, and a tile reader receives the slice as `index`. The new `pointSeries` and `zoneSeries` read a run of slices in one call and return typed columns per slice. `reduce` adds the mean, minimum, maximum, sum or least squares trend with a minimum number of valid slices. Limits count every slice. Bands without axes behave as before (#262).
- `reduce` in `pointSeries` and `zoneSeries` takes up to 16 `thresholds`, each `greaterThan`, `atLeast`, `lessThan` or `atMost` a number, such as days above 35 °C. `reduced.thresholds` holds, per point or zone, how many of the `count` valid slices pass. A zone is counted by its mean in each slice, which is not the share of its area past the threshold. `statistics` may be left out when there are thresholds (#262).
- Import `openZarr` from `@johnymontana/spatially-relate/zarr` to sample an array of a Zarr store over HTTP. It returns the band and tile reader that `openRaster` takes for one plane of a regular longitude/latitude grid, and requests only the chunks a query touches. Versions 2 and 3 with `gzip`, `zlib` or no compression are supported. Supply `codecs` for other compressors, `verify` or `sha256Verifier` to check each object, and `resolve` for storage APIs. See the [guide](https://github.com/johnymontana/spatially-relate/blob/main/docs/zarr-grids.md) (#263).
- `openZarr` reads `zstd` and `blosc` arrays without a supplied decoder, which covers the defaults of zarr-python and xarray and the public CMIP6 stores on regular grids. Blosc may use `lz4`, `lz4hc`, `blosclz`, `zstd` or `zlib` inside, with byte or bit shuffle. The decoders are JavaScript files that only a store using them requests. They need no WASM, check Zstandard checksums and refuse damaged or oversized chunks by key. A decoder in `codecs` still takes precedence. See the [guide](https://github.com/johnymontana/spatially-relate/blob/main/docs/zarr-grids.md#check-what-can-be-read) (#263).
- `openZarr` refuses an array or coordinate whose metadata names Blosc's `snappy` compressor before it requests a chunk of it. Compressed chunks used to fail only after they were transferred. Chunks that Blosc had stored as plain copies, because they were very small, written at level 0 or did not shrink, used to be read, so an array of these opened before and is now refused. A `blosc` decoder in `codecs` still receives the chunks. The error for a Blosc 2 chunk now says that it is Blosc 2 (#345).

## 0.6.0 - 2026-12-27

- `readTrackParts` rejects unsupported or conflicting GeoJSON frames and coordinate systems on collections, features and geometries (#250).
- `planWindows` includes touching blocks when inverse affine rounding puts an edge just across a block boundary (#251).
- Set `includeVertices: true` in `planEdits` to check bends on both revisions. Supply `vertexFractions` per visit for a custom source distance scale (#252).
- `directedItinerary` now uses shortest paths between stops for a single route without length bounds (#253).
- Pass coordinate arrays to `/local` proximity and partition queries. Request `includeGeometry: true` for partition faces or convert shapes with `toWkt` and `fromWkt` (#254).
- Use `mode: "pick"` in `projectionVisits` to select locally closest projections on a smooth bend before applying a preferred station (#255).

## 0.5.0 - 2026-12-26

### Geometry and spatial joins

- Use `@johnymontana/spatially-relate/local` for keyed GeoJSON distance joins without opening a graph. The smaller WASM module also finds each approach along a route and partitions building footprints while preserving courtyards. Use `exclusionIndex` for repeated point, disc and swept-disc checks with level and height evidence.
- Run read-only buffers, unions, clips, differences and display simplification with `store.deriveGeometry`.
- Use the new `coveredBy` predicate for the inverse of `covers`. The default `COVERED_BY` relationship points from the covered feature to its container. TypeScript callers can import `EnrichPredicate`.
- Geographic joins and full-geometry distances now agree across the antimeridian. Enrichment accepts wrapping bounding boxes and GeoJSON export splits crossing shapes at ±180°.
- Symmetric self-joins retain eligible pairs across filters and windows, including pairs where only the larger key can start the match.

### Routing and track review

- Import `@johnymontana/spatially-relate/analysis` to distinguish repeated visits, map route measures to a custom distance axis, resolve overlapping observations, and measure sustained grades and turns.
- Compare route overlap and select diverse alternatives. Plan directed itineraries with mandatory and excluded spans on caller-approved roads. Review line correspondences, crossing offsets and proposed edit transfers between revisions before applying changes.
- Inspect network coverage, snapping, access distances and timetable diagnostics. Enable supported via-node turn restrictions and turn penalties on ordered paths. Use the `access` mode for surveyed entrance links and service-day journeys with optional trip updates.
- Preview GPX and GeoJSON parts with `readTrackParts` before opening a store. Trim by part and distance without returning file metadata. Pass time, accuracy and level hints to `router.matchTrack` to identify gaps and competing candidates.

### Imports and workers

- Import current-state OSM 0.6 XML extracts up to 8 MiB with `osm-to-graph`. Use PBF for larger extracts. Set `audit-limit` on Overture Transportation imports to review closures, missing references, applied rules and unsupported turns.
- Read operation-wide counts in `details.execution.totals` and per-window warnings and skips in `details.execution.windows`. The top-level counts still describe the final run. Page inspection and import rejections and opt into geometry validation.
- Reuse compiled WASM modules and validated byte ranges across disposable workers. `RangeCache.connect()` gives each worker a separate port to a caller-owned cache.
- New run records mask private source references. Keep the original input separately for continuation and treat existing run history as private.

### Raster and visibility

- Plan the unique raster blocks touched by a corridor, check registration against independent controls and validate crop transforms before reading pixels.
- Sample numeric Terrarium RGB or RGBA tiles across seams. Missing tiles and transparent pixels stay masked.
- Visibility results preserve the exact input `stationM` and include an absolute `observerIndex` for joining targets across pages and repeated visits.

### Upgrading from 0.4.0

- The graph convention stays at 0.4 and the package still uses `@relate/relate-wasm` 1.7.0. Deploy the JavaScript and WASM assets from the same package version and refresh offline caches.
- TypeScript now checks required inputs and narrows `geo-route` options and results by mode. Keep the mode as a literal, pass CSV input for `pairs`, and remove flags that belong to other modes. Use `decodedRouter(router)` to read snapshot results as objects instead of parsing JSON strings manually.

## 0.4.0 - 2026-12-25

- Run nine spatial commands in the browser with TypeScript declarations, in-memory stores and persistent OPFS stores.
- Import local files and regional Overture data, join features by location and query results with Cypher.
- Explore routes and road closures, inspect crossing evidence and load the optional raster module for terrain analysis.
- Use the spatial graph convention 0.4 with Relate WASM 1.7.0. Reimport existing stores to populate the new evidence.
