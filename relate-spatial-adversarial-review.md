# spatially-relate: adversarial review

*2026-11-21. Reviewed at commit `d76f9ac8`. No source file was changed; this document is the
only addition to the repository.*

## 1. Verdict

The idea is good and the small-data path works. Importing GeoJSON, CSV or a local GeoParquet
file, materialising topology with `geo-enrich`, and querying it with plain Cypher is fast and
pleasant, and the design (MERGE on stable keys, a written convention, provenance nodes,
starter queries) is the right shape for agents.

It is not yet safe to trust on real data. Run against a current Overture release, the TriMet
GTFS feed and a handful of adversarial fixtures, it produced **wrong answers with a success
message** in more than a dozen distinct ways: inverted relationships, areas the size of the
planet, summaries that report zero when 19,689 nodes were written and 1,025,620 when 545,083
were, routes on a graph that is accidentally one-way, and a "re-run to continue" promise that
makes no progress. The three network packages (`osm-to-graph`, `gtfs-to-graph`, `geo-route`)
and `overture-to-graph` are demo-grade, not "shipped".

The three questions asked, in one line each:

| Question | Answer |
| --- | --- |
| Can it fetch remote GeoParquet, for example Overture? | **No.** Every path refuses. A DuckDB extract to a local file is the working route today (verified, 4 s for Portland places) |
| What does it enable? | Graph-native spatial questions: adjacency, containment, proximity, reachability and hierarchy as traversable relationships. See §3 |
| How would an agent use it? | Through `relate run <pkg>` plus Cypher. The loop works, but the summaries an agent would trust are the least reliable part. See §6 |

## 2. How this was reviewed

- **Read:** every Rust source file (about 10,000 lines), the manifests, docs, recipes and CI.
  Three independent reviewers each took one area (kernel, format I/O, network packages); the
  session layer, `geo-import`, `geo-enrich` and `overture-to-graph` were read directly.
- **Built and ran:** `cargo build --release` and `cargo test --workspace`, then all seven
  packages installed into a scratch config against the reference host at
  `/Users/lyonwj/github/relatedb/relate/target/release/relate`.
- **Real data:**
  - Overture release `2026-11-18.0`: the genuine `type=division` part file (586 MB,
    4,714,501 rows), plus downtown-Portland extracts of places, buildings, segments,
    connectors and division areas pulled remotely with DuckDB 1.5.6.
  - TriMet GTFS (32 MB zip, 2,638,858 stop times).
- **Adversarial fixtures:** hand-written files for winding, nesting, latitude, key collisions
  and CRS.

Each finding below is tagged **RUN** (reproduced with a live run; the output is quoted) or
**READ** (traced in the code, not executed).

**Not tested:** `osm-to-graph` on a real extract. The Geofabrik download was refused to the
automated client and no PBF was available locally, so every OSM finding is READ.

## 3. What it enables

The honest positioning is in the README already: this is a *spatial graph builder*, not a
spatial query engine. What that buys, compared with PostGIS or DuckDB spatial:

| Capability | Why a graph helps | State today |
| --- | --- | --- |
| Adjacency (dual) graphs: districts, parcels, buildings | Contiguity, flood-fill, compactness and "islands" are traversals, not self-joins | Works on small data; `sharedBoundaryM` tolerances are fragile (F-23) |
| Containment hierarchies: place in neighbourhood in city in county | `PART_OF*` and `WITHIN` chains replace nested spatial joins | Works across two labels; inverted inside one label (F-01); Overture hierarchy imports no edges (F-12) |
| Proximity neighbourhoods: kNN, radius | Neighbour sets become reusable edges for clustering, conflation and recommendation | Works at low latitude and small output; wrong at high latitude (F-03); truncates silently (F-06) |
| Network reachability: isochrones, nearest facility | Walk-sheds become nodes that everything else can relate to | Works on OSM-shaped two-way graphs with distance weights; broken for Overture (F-09) and for time (F-10) |
| Multi-dataset fusion on one key space: H3 cells, GERS ids | A lattice or a stable id joins datasets that share no schema | H3 works; GERS keys work; the attributes worth joining on are dropped (F-11) |
| Transit plus street in one store | One match across layers | Layers do not connect on real feeds (F-08, F-14) |

The strongest pitch, and the one the showcase in §8 demonstrates end to end: **a geometry
result becomes a first-class node**. An isochrone is an `(:Isochrone)` with a polygon, so
"what is inside the 10-minute walk-shed" is one more `geo-enrich` call and then pure Cypher.
No other embedded tool chain makes that composition this short.

## 4. Remote GeoParquet and Overture

### 4.1 What happens today

| Invocation | Result |
| --- | --- |
| `geo-import s3://…/x.parquet` or `https://…` | `not a file: s3://…` from `extensions/geo-import/src/lib.rs:94`. The reader's own "remote not supported" message is unreachable (READ) |
| `overture-to-graph s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places --theme places` | `remote reads (…) are deferred … See docs/recipes/overture.md`. That file does not exist (RUN) |
| `--release` flag | Declared in the manifest, never read (READ) |
| A directory or glob passed to `geo-import` | `not a file` (READ) |

There is no `object_store`, HTTP or range-read code anywhere. The reader also does no
row-group pruning, no column projection and no predicate pushdown: it decodes every column
of every batch and tests the covering bbox row by row
(`crates/relate-geo-io/src/geoparquet.rs:299-352`). The `overture-to-graph` README claim of
"row-group skipping" is not true.

### 4.2 Why the documented workaround is not usable

The README says to `aws s3 cp --recursive` a theme. Sizes for release `2026-11-18.0`:

| Theme / type | Files | Size |
| --- | --- | --- |
| places / place | 16 | 12.0 GB |
| divisions / division | 1 | 0.6 GB |
| divisions / division_area | 8 | 4.6 GB |
| transportation / connector | 32 | 25.0 GB |
| transportation / segment | 128 | 72.8 GB |
| buildings / building | 512 | 277.6 GB |

For transportation that is 98 GB of download, after which the theme runner ignores `--bbox`,
`--max-rows` and `--offset` entirely and loads every connector and segment into memory, with
each WKB byte boxed as a JSON number (`theme/transportation.rs:102-225`, READ).

### 4.3 What works today (verified)

DuckDB reads the remote files with real pushdown and writes a local GeoParquet file the
reader accepts:

```sql
INSTALL httpfs; LOAD httpfs; INSTALL spatial; LOAD spatial; SET s3_region='us-west-2';
COPY (SELECT * FROM read_parquet(
        's3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/type=place/*',
        hive_partitioning=1)
      WHERE bbox.xmin BETWEEN -122.70 AND -122.64 AND bbox.ymin BETWEEN 45.50 AND 45.54)
TO 'places.parquet' (FORMAT PARQUET);
```

| Extract (downtown Portland) | Remote read time | Rows |
| --- | --- | --- |
| places | 3.9 s | 19,689 |
| buildings | 30.0 s | 13,043 |
| segments | 12.0 s | 13,087 |
| connectors | 3.8 s | 31,289 |
| division areas | 3.8 s | not counted |

Those times are the bar a native remote reader has to meet. The genuine 586 MB division file
also reads correctly from local disk: a `--bbox` scan of 4.7 M rows took 2.9 s at 65 MB RSS.

### 4.4 Recommendation

1. **Now:** write the missing `docs/recipes/overture.md` around the DuckDB extract, and fix
   F-09, F-11, F-12 and F-13 so the extract produces a useful graph.
2. **Next:** native remote reads with `object_store` and the parquet async reader. This is
   already the named deferral in `AGENTS.md` and it is pure Rust. The pieces that matter:
   - Prune row groups on the `bbox` struct's column statistics. The division file has 256
     row groups and Overture files are spatially sorted, so pruning is effective.
   - Project only the needed columns with a `ProjectionMask`.
   - Resolve `--release latest` and the part-file list from the bucket listing rather than
     making the user find paths.
   - Accept `float` as well as `double` covering fields. The current code would panic on
     float32 (`geoparquet.rs:249`, READ). This is latent: the 2026-11-18.0 file uses double.
3. **Then:** let `geo-import` take a URL or a directory too, so remote GeoParquet is a
   general capability and not an Overture special case.

## 5. Findings

Severity: **P0** returns wrong data with a success message. **P1** loses data or cannot
complete. **P2** is a missing or misdocumented capability.

### 5.1 P0: silently wrong results

| ID | Finding | Evidence |
| --- | --- | --- |
| F-01 | **Asymmetric predicates are inverted on self-joins.** Without `--directed`, every self-join writes low key to high key, including `within`, `contains` and `covers` (`geo-enrich/src/lib.rs:383-397`) | RUN: a small square inside a large one in one label produced `outer WITHIN inner` |
| F-02 | **A source property named `key` replaces the merge key**, because `SET n += row.props` runs after the `MERGE` (`statements.rs:34-35`). Every re-run then creates duplicates | RUN: three imports of a 2-feature file left 6 nodes |
| F-03 | **kNN picks candidates in degree space**, takes `k+1`, then re-ranks (`index.rs:70-76`). Longitude degrees shrink with latitude, so true neighbours never enter the candidate set | RUN: at 60°N, `--k 1` chose a point 890 m away over one 668 m away |
| F-04 | **Polygon area ignores winding.** A clockwise ring measures as the Earth's surface minus its area; a clockwise hole zeroes the polygon (`measure.rs:44-49`). RFC 7946 requires clockwise holes and shapefiles use clockwise exteriors | RUN: 1° square: CCW 1.23e10 m², CW 5.10e14 m², CCW with a standard CW hole 0.0 |
| F-05 | **`--simplify-m` passes a length as Visvalingam's area threshold** (`simplify.rs:23-29`). One metre becomes roughly 0.11 km² of tolerance. `--max-vertices` escalation uses the same path | RUN: `--simplify-m 1` on 3,000 Overture buildings cut total area from 1,225,438 to 617,539 m² |
| F-06 | **Enrich truncates at the byte budget and reports success.** `dwithin` and `knn` break out of the loop and print the full pair count; `h3` discards the write status (`geo-enrich/src/lib.rs:446,511,607,627`) | RUN: summary "wrote 1025620 :NEAR"; the store holds 545,083. No budget message, `nextOffset` null |
| F-07 | **Summaries misreport counts in both directions.** Overture places and buildings always report 0 (`stop_status` returns its input on success, `overture-to-graph/src/lib.rs:176-181`); transportation reports "0 segments"; undirected self-joins count each pair twice | RUN: "imported 0 Overture places" with 19,689 written; "0 segments" with 13,087; kNN "wrote 3" with 2 relationships |
| F-08 | **GTFS claims edges it did not write.** `TRANSFER`, `WALK`, `StopTime` and `AT` write statuses are discarded (`gtfs-to-graph/src/lib.rs:709-750`) | RUN: summary "8126 TRANSFER edges"; the store has 0 `TRANSFER` and 0 `WALK` |
| F-09 | **The Overture street graph is one-way by accident.** Each split piece is written once in digitised direction and `geo-route` treats every relationship as a one-way arc. Rail is included: `subtype` is decoded and never filtered | RUN: an isochrone from Pioneer Courthouse Square reached 2 nodes in 1,200 m. After adding reverse edges by hand: 820 in 400 m and 3,061 in 800 m. 831 tram and 529 light-rail edges are routable |
| F-10 | **`--weight time` is not implemented.** It reads a literal `time` property, finds none and builds an edgeless network (`geo-route/src/lib.rs:197-215`). `maxspeedKph` is never read | RUN: "1 bands, 1 junctions within 300", no error |
| F-11 | **Overture attributes are dropped.** The generic reader keeps only primitive columns (`geoparquet.rs:194-229`), so the `names` struct never reaches the code that flattens it (`theme.rs:31`) | RUN: 0 of 19,689 places and 0 of 816 divisions have a name. Addresses, brand, websites, taxonomy and sources are also gone |
| F-12 | **Divisions import no hierarchy and no polygons.** The code reads `parent_id`; the column is `parent_division_id`. It reads `type=division`, which holds label points; polygons are in `type=division_area`, which is never read | RUN: 816 divisions, all `Point`, 816 with `parent_division_id`, 0 `PART_OF` edges |
| F-13 | **`REACHABLE` and `ROUTE_STEP` hardcode `:Junction`** and ignore `--node-label` (`geo-route/src/cypher.rs:24-48`). `REACHABLE` also targets a bare `iso-<origin>` node, not the band polygons (`lib.rs:492` against `501`) | RUN: with `--node-label Connector`, `--reachable` wrote 0 edges and `--steps` wrote 0 steps while both runs reported success |
| F-14 | **Geographic CRSs other than 4326 are fed to proj4rs in degrees; it expects radians** (`crs.rs:35-43`). NAD83 (EPSG:4269) is the CRS of US Census TIGER files | RUN: `--srid 4269` on a Portland point was refused by the host with "latitude must be in the range [-90, 90]". Inside ±1.57° latitude it would be stored as garbage (READ) |
| F-15 | **`.prj` sniffing matches the datum before the projection** (`crs.rs:148-169`). Every `WGS_1984_UTM_*` and Esri Web Mercator file returns 4326; `NAD_1983_StatePlane_*` returns 4269. An unrecognised `.prj` is silently treated as lon/lat (`shapefile.rs:40`) | READ |
| F-16 | **`--bbox` is tested against source-CRS coordinates**, before reprojection (`geo-import/src/lib.rs:209-220`). A lon/lat bbox against a projected file imports 0 features and succeeds | READ |
| F-17 | **OSM windows produce a disconnected graph.** Junctions are computed per `--max-ways` window, so a T-intersection whose two ways fall in different windows is never split (`osm-to-graph/src/build.rs:213-230`) | READ |
| F-18 | **`oneway=-1` is written against traffic.** Geometry is reversed; endpoints are not (`osm-to-graph/src/lib.rs:386-419`) | READ |
| F-19 | **Turn restrictions are stored wrongly and never used.** Everything is typed `NO_TURN`, including mandatory turns; conditional restrictions become unconditional; `geo-route` never reads them | READ |
| F-20 | **`--key` and `--props` are ignored for most formats.** Neither reaches FlatGeobuf, GeoParquet, GeoPackage or GPX; `--props` also filters the key column out before the `--key` lookup, so the README's own example falls back to content hashes (`geo-import/src/lib.rs:164-178`, `csv_wkt.rs:171-186`) | RUN for Parquet: `--key basic_category --props confidence` kept the `id` key and every column |
| F-21 | **The content-hash key collapses distinct features** with identical geometry and is not canonical across ring rotation or winding (`model.rs:36-45`) | READ |
| F-22 | **CSV type inference corrupts identifiers.** `"02134"` becomes 2134, including when it is the key (`csv_wkt.rs:216-229`) | READ |
| F-23 | **`sharedBoundaryM` uses absolute tolerances.** Parallel walls 0.4 m apart can report a shared boundary; long shared edges with unmatched vertices can report 0 (`predicate.rs:217-218`). `touches` itself runs exact DE-9IM on independently rounded coordinates | READ |
| F-24 | **`geo-export` writes no properties except `key`**, `--props` is inert, and labels that carry only `loc` export nothing (`geo-export/src/lib.rs:130-146`) | RUN: 13,043 buildings exported with `{'key': …}` only; `--label Connector` exported 0 features |
| F-25 | **Nearest-facility costs run from the facility to the place**, the reverse of the edge written (`network.rs:150-153`); A* uses a haversine heuristic that is not a lower bound on geodesic weights, and compares metres to seconds for any custom weight | READ |

### 5.2 P1: cannot complete, or loses data

| ID | Finding | Evidence |
| --- | --- | --- |
| F-30 | **"Re-run to continue" makes no progress in `geo-enrich`.** The budget counts bytes sent, not rows created. A re-run sends the same rows from the start and stops at the same place. There is no `--offset`, `--bbox` or cursor in the manifest, despite the `AGENTS.md` rule | RUN: two consecutive runs both left exactly 545,083 relationships. The dry run says 12,112,710 pairs are needed for 300 m on 19,689 places |
| F-31 | **Printed continuation commands drop every flag but `--label` and `--offset`.** Pasting one changes the key, CRS, clip or service date for the rest of the import (`geo-import/src/lib.rs:334-338`, `gtfs-to-graph/src/lib.rs:846-850`) | RUN: the TriMet continuation was `relate run gtfs-to-graph gtfs-dl/trimet.zip --offset 1425000`, with `--walk-to` gone |
| F-32 | **Overture windows apply per file.** `--max-rows` and `--offset` are passed to each part file independently and `nextOffset` is the count from the last file only (`theme.rs:22-48`) | READ |
| F-33 | **OSM resume mixes units.** `nextOffset` adds segment rows to a way ordinal, so a continuation can skip tens of thousands of ways or loop (`osm-to-graph/src/lib.rs:337-365`) | READ |
| F-34 | **One undecodable feature aborts the import after partial commits**, with no run record, and `--offset` cannot step past it (`geo-import/src/lib.rs:215-249`) | READ |
| F-35 | **Whole-source materialisation.** Every reader except CSV builds its full result before the first write; GTFS held 2.68 GB resident for a 32 MB zip; each resumed window re-reads everything | RUN: TriMet took 221 s and 2.68 GB to write 1,425,000 of 2,585,981 `NEXT_STOP` edges in one session |
| F-36 | **The budget makes city scale a multi-session job with no driver.** One session writes roughly 250k polygon features or 0.5 to 1.4 M relationships. Each relationship row carries two 36- or 64-character keys | RUN for relationships (545,083 and 1,425,000 per session above); the polygon figure is the estimate in `docs/spike.md` |
| F-37 | **Default-true booleans cannot be turned off.** The host parses booleans as bare flags, so `--write false`, `--simplify false` and `--turn-restrictions false` are usage errors. `--out` is therefore unreachable | RUN: `--write false` gave "unexpected argument to run geo-route: false" |
| F-38 | **Re-runs accumulate stale results.** Route keys are `route-<row index>`; isochrone keys carry no weight, unit or profile; nearest-node and nearest-facility edges are never removed when the answer changes | RUN: a band-1200 isochrone from an earlier run stayed beside the new 400 and 800 bands |
| F-39 | **GTFS aborts on blank times or coordinates**, both legal in the spec (`gtfs-to-graph/src/lib.rs:199-273`) | READ |
| F-40 | **Untrusted input can panic or exhaust memory.** WKB counts are trusted before the length check; GeometryCollection recursion is unbounded; GeoPackage metadata is unwrapped (`wkb.rs:97-170`, `geopackage.rs:122`). EWKB always fails (`wkb.rs:84-91`) | READ |

### 5.3 P2: gaps and drift

| ID | Finding |
| --- | --- |
| F-50 | **Declared flags that do nothing:** `geo-import --layer-node` (RUN: no `GeoLayer` node), `overture-to-graph --release` and `--connect-places`, `osm-to-graph --tags`, `geo-export --props`, and `--bbox` on Overture transportation and on OSM ways |
| F-51 | **The transit graph is not routable by time.** `--time-expanded` writes disconnected `StopTime` nodes; `NEXT_STOP` is one edge per trip per stop pair, so the recipe's variable-length match explodes on a real feed. `frequencies.txt`, `transfers.txt`, station hierarchy and service ids are ignored |
| F-52 | **No distance between non-point geometries.** `dwithin` and `knn` use `loc` only, so "parcels within 100 m of the river" measures centroid to line midpoint |
| F-53 | **Snapping is to the nearest node, brute force**, with no maximum distance and no component check. RUN: 19,689 places to 31,289 connectors took 9.2 s |
| F-54 | **Antimeridian and poles are unhandled** in bbox, centroid, radius and mesh code. Delaunay is O(n²) and drops duplicates (`mesh.rs:30-32`) |
| F-55 | **OSM access rules are thin:** `access=private` is routable, drive one-way rules apply to walkers, POIs are tagged nodes only, `maxspeed` forms beyond `50` and `30 mph` are dropped |
| F-56 | **`--bbox=<value>` is rejected** by the host parser; only the space form works (RUN). Worth one line in every README, since western-hemisphere values start with `-` |
| F-57 | **Convention drift:** OSM and GTFS nodes carry only `loc`; `sourceSrid` is always written, contrary to the convention; `Route` is both a GTFS route and a computed path |
| F-58 | **`AGENTS.md` hard rules the code breaks:** Cypher outside `statements.rs` (three `cypher.rs` files), raw `--where` fragments spliced into statements, and "all packages accept `--bbox`/`--limit`/`--offset`" |
| F-59 | **Docs out of date:** the root README layout and the `geo-import` README still say GeoJSON and CSV only; `gtfs-to-graph` has no README; the multimodal recipe's query references an unbound `rels` and its recorded outputs do not resemble a real run (6,401 `NEXT_STOP` edges against 2,585,981 for TriMet) |

### 5.4 What held up

- Identifier quoting: every user label and type goes through `ident()`; values travel as
  parameters.
- Byte accounting: `row_bytes` matches the wire encoding, never counts an unshipped chunk,
  and the clean stop works where its result is actually checked.
- Geodesic length and perimeter, WKT rounding, H3 cells, and the bbox short-circuits in the
  predicate evaluator.
- GTFS calendar resolution, times past 24:00, zip and directory input.
- The local GeoParquet reader on a genuine Overture file: correct, 2.9 s for a clipped scan
  of 4.7 M rows.
- `relate extension check` passes for all seven packages on the reference checkout;
  `geo-import` was also checked against the installed `relate` v1.2.0 and passes.

## 6. How an agent would use it

### 6.1 The loop that works

1. `relate run <pkg> --help` for flags.
2. Import; the summary returns starter queries to run next.
3. `geo-enrich … --dry-run` to size a join before writing.
4. Enrich; query with ordinary Cypher.
5. `MATCH (r:GeoImportRun)` for provenance.

Idempotent MERGE writes are the property an agent needs most, since it will retry.

### 6.2 Where an agent goes wrong today

| Problem | Effect on an agent |
| --- | --- |
| Summaries are wrong (F-06, F-07, F-08) | The agent reads "imported 0" and retries, or reads "wrote 1,025,620" and reports a result built on 9% of the data |
| Continuation commands drop flags (F-31) | The agent pastes the printed command and corrupts the import |
| No way to inspect a file before importing | It cannot learn the CRS, feature count, columns or how many sessions the import needs |
| No way to describe the store | It cannot ask which labels follow the convention, what extent they cover or which relationship types exist |
| Free-text output only | Counts and continuation state have to be scraped from prose |
| Boolean and negative-value flag quirks (F-37, F-56) | Plausible invocations fail with usage errors |
| No skill or agent guide | The convention, the predicate vocabulary and the "precompute, then traverse" pattern have to be rediscovered each session |

### 6.3 Recommendations

1. **Make summaries true and machine-readable.** One JSON object per run: rows attempted,
   rows written, budget state, `nextOffset`, the full continuation command with every flag,
   and warnings. Derive the prose from it.
2. **Add `geo-inspect <file>`**: format, layers, CRS as detected and how, feature count,
   extent, columns with types, estimated bytes per row and sessions needed.
3. **Add `geo-describe`**: labels carrying the convention with counts and extents, the
   relationship types present with the run that wrote each, and index status.
4. **Record full arguments on `GeoImportRun`** and add a status, so a store explains itself
   and a driver can resume without the terminal history.
5. **Ship a skill** next to the existing `relate` skill: the convention, a decision table
   from question type to predicate, the Overture extract recipe, and the failure modes.
6. **Ship a session driver**: a loop that re-invokes a package until `nextOffset` is null.

## 7. Improvement plan

Ordered by how much trust each step buys.

**Step 1: stop lying (small, mostly local fixes).**
- Check every `write_budgeted` result; a discarded status should not compile (`#[must_use]`).
- Count written rows from the wire, not from the plan (F-06, F-07, F-08).
- Strip or refuse reserved property names on import, `key` first (F-02).
- Apply the undirected shortcut only to symmetric predicates (F-01).
- Normalise winding before measuring; reject non-finite and out-of-range coordinates (F-04).
- Square the simplify tolerance or switch to Douglas-Peucker (F-05).
- Convert degrees to radians for geographic sources; parse `.prj` properly and refuse what is
  not recognised (F-14, F-15). Reproject before clipping (F-16).
- Print complete continuation commands (F-31).

**Step 2: make resume real.**
- Give `geo-enrich` a cursor on the from-side recorded in the run node (F-30).
- Emit each undirected pair once, and address endpoints by node id rather than by key, which
  roughly halves relationship bytes (F-36).
- Make Overture and OSM windows global rather than per file or per window (F-17, F-32, F-33).
- Stream readers; stop decoding at the budget (F-35).

**Step 3: make the network packages agree with each other.**
- One edge contract for `SEGMENT`: direction, `oneway`, mode access and speed, written the
  same way by OSM and Overture and honoured by `geo-route` (F-09, F-18).
- Implement time weights from speed, and store unit and profile on results (F-10, F-38).
- Honour `--node-label` everywhere; attach `REACHABLE` to the band nodes (F-13).
- Keep Overture names, categories and addresses; read `division_area`; use
  `parent_division_id` (F-11, F-12).
- Export properties (F-24).

**Step 4: capability.**
- Remote GeoParquet with pruning (§4.4).
- True geometry distance for `dwithin` (F-52); snap to segment (F-53).
- A time-dependent transit router (F-51).

**Tests and CI, alongside step 1.**

| Problem | Fix |
| --- | --- |
| All 10 e2e tests fail against the current reference checkout. `relate query --mode json` now returns `{"data":[…]}` and the harness slices from the first `[` (`tests/e2e/src/lib.rs:123`) | Parse the object; pin the host version the suite targets |
| CI clones relate at `HEAD`, not the pinned revision, and the `extension-check` job never installs `relate` | Build or download one pinned host in both jobs |
| 124 unit tests pass and missed every P0 above. Fixtures are four counter-clockwise squares in Portland | Add clockwise and holed polygons, a nested self-join, a 60°N kNN case, a projected shapefile, a `key` column, and a shrunken-cap run for every package |
| No test asserts the summary against the store | For each package, compare reported counts with `MATCH … count(*)` |
| The OSM "real extract" test asserts nothing about routing | Finish it, and add an Overture extract and a GTFS feed as network-gated tests |

## 8. Showcase examples

Each is tagged with its state and the findings that block it. Only the first was run end to
end for this review; its numbers are real. The others are designs.

### 8.1 Walk-shed profile of a city centre from Overture (works with a workaround)

The question: *what is within an 800 m walk of Pioneer Courthouse Square?* It shows a
routing result becoming a node that other data relates to.

```console
# 1. Remote extract (the SQL in §4.3, once per type), then:
$ relate run overture-to-graph places.parquet    --theme places    -d ./pdx
$ relate run overture-to-graph buildings.parquet --theme buildings -d ./pdx
$ relate run overture-to-graph ./transportation  --theme transportation -d ./pdx

# 2. Workaround for F-09: add the reverse arcs
$ relate query -d ./pdx "MATCH (a:Connector)-[s:SEGMENT]->(b:Connector)
    MERGE (b)-[r:SEGMENT {key: s.key + '/r'}]->(a) SET r.lengthM = s.lengthM, r.class = s.class"

# 3. Isochrone bands in metres from a lon,lat origin
$ relate run geo-route --mode isochrone --node-label Connector \
    --origin -122.6794,45.5189 --bands 400 --bands 800 -d ./pdx
isochrone from 'a964a298-…': 2 bands, 3061 junctions within 800

# 4. Relate everything to the band polygon
$ relate run geo-enrich --from Place --to Isochrone --predicate within \
    --type IN_WALKSHED --to-where "n.band = 800" -d ./pdx
wrote 5082 :IN_WALKSHED relationships (:Place → :Isochrone)
```

```cypher
MATCH (p:Place)-[:IN_WALKSHED]->(:Isochrone {band: 800})
RETURN p.basic_category AS category, count(*) AS n ORDER BY n DESC LIMIT 6
```

| category | n |
| --- | --- |
| restaurant | 372 |
| attorney_or_law_firm | 304 |
| legal_service | 287 |
| financial_service | 273 |
| professional_service | 249 |
| fashion_and_apparel_store | 193 |

The same pattern for buildings in the 400 m band found 117, of which 101 carry a height
(mean 33 m, tallest 140 m). Import and enrich steps each took one to three seconds.

To make this a clean demo: fix F-09, F-11 (places need names) and F-07 (the three imports
currently print "imported 0").

### 8.2 The fifteen-minute-city scorecard (blocked by F-09, F-13, F-38)

One isochrone per school or transit stop, then for each residential building count the
distinct amenity categories whose walk-sheds contain it. The graph form is
`(:Building)-[:IN_WALKSHED]->(:Isochrone)<-[:WALKSHED_OF]-(:Place)`, and the score is a
two-hop aggregate. It needs isochrone keys that carry origin, unit and profile, and batch
origins from a label rather than one `--origin` per invocation.

### 8.3 Single-egress neighbourhoods for evacuation planning (not run here; expected to work on a single-window OSM import, blocked at scale by F-17)

Wildfire and flood planners ask which neighbourhoods have one road out. That is a graph
question SQL spatial handles badly: import the street graph, relate parcels to hazard zones
with `intersects`, snap parcels to junctions, then find junction sets whose only paths to
the arterial network pass through one segment. The enrich output and the network live in one
store, so "parcels in the flood zone behind a single bridge" is one query.

### 8.4 Redistricting dual graph (the fixture version works; blocked for standard files by F-04, F-14, F-15)

`geo-enrich --from Precinct --predicate touches --props sharedBoundaryM` gives the
GerryChain dual graph. Contiguity of a proposed district is a reachability check restricted
to its precincts, and compactness uses `perimeterM` and `areaM2` already on the nodes. The
natural input is Census TIGER, which is NAD83 shapefiles with clockwise rings, so this is
the example that most needs the CRS and winding fixes.

### 8.5 Administrative containment as a traversal (blocked by F-01, F-12)

*Which neighbourhood, city, county and state is this place in?* becomes
`(:Place)-[:WITHIN]->(:Division)-[:PART_OF*]->(:Division)`. Overture ships both the
hierarchy and the polygons; the importer currently takes neither.

### 8.6 Overture release diffing by GERS id (blocked by F-50)

Import two releases with a `release` property. Because keys are stable GERS ids and writes
are MERGEs, changed, added and removed features fall out of a comparison on `key`, and
`(:Place)-[:CHANGED_IN]->(:Release)` makes change itself queryable. This is a use case
unique to stable ids plus a graph; it needs `--release` to do something.

### 8.7 Conflating two POI sources (blocked by F-11, F-30)

Import an internal customer list and Overture places, run `dwithin` at 50 m between the two
labels, then score candidate pairs by name similarity in Cypher. The `NEAR` edges are the
blocking step of entity resolution. It needs place names and an enrich that can finish.

### 8.8 H3 as a fusion lattice (not run here; no defect found in this path beyond F-06)

`geo-enrich --predicate h3` puts unrelated datasets on one lattice with `IN_CELL` and
`ADJACENT`. Crime points, permits and transit stops can then be compared per cell and
smoothed over k-rings with a variable-length match, with no shared schema.

### 8.9 GPS traces against the street network (blocked by F-53)

Import GPX tracks, snap them, and answer "which streets have I never run". It needs
snap-to-segment and track segments kept separate (the reader concatenates them, so pauses
become straight lines).

### 8.10 Earliest arrival across walking and transit (blocked by F-51, F-08, F-10)

The multimodal recipe's promise. It needs ride and wait edges in the time-expanded graph, or
a RAPTOR-style mode in `geo-route`, plus `WALK` edges that are actually written.

### 8.11 An agent transcript: "where should the next clinic go?" (blocked mainly by §6.2)

The demonstration that sells the project to agent builders: an agent given only the `relate`
CLI extracts Overture for a city, builds walk-sheds around existing clinics, finds residential
buildings outside all of them, clusters those by H3 cell and proposes sites, exporting a
GeoJSON map at the end. Every step exists. What stops it being reliable is that the agent
cannot trust the summaries or inspect what it has.

## 9. Reproducing the evidence

Scratch data and stores from this review are in
`/private/tmp/claude-502/-Users-lyonwj-github-johnymontana-spatially-relate/cd8f7413-fd40-4108-af1a-f2c6c83b963c/scratchpad`
(a temporary directory; the 586 MB division file and the larger stores were deleted after
use). The Overture extracts are under `overture-pdx/` there and the adversarial fixtures
under `fx/`.

| Finding | Minimal reproduction |
| --- | --- |
| F-01 | Two nested squares in one GeoJSON, ids `a_outer` and `z_inner`; `geo-enrich --from Zone --predicate within` |
| F-02 | Add `"key": "x"` to a feature's properties; import the file three times; count nodes |
| F-03 | Origin `(0, 60)`; targets `(0.012, 60)`, `(0, 60.008)`, `(0, 59.992)`; `--predicate knn --k 1` |
| F-04 | The 1° square wound clockwise, and counter-clockwise with a clockwise hole |
| F-05 | Import any building file with and without `--simplify-m 1`; compare `sum(n.areaM2)` |
| F-06, F-30 | `geo-enrich --from Place --predicate dwithin --distance-m 300 --props distanceM` on the Portland places, twice; count `NEAR` after each |
| F-07, F-11 | `overture-to-graph places.parquet --theme places`; compare the summary with `count(n)` and `count(n.name)` |
| F-08, F-35 | `gtfs-to-graph trimet.zip --walk-to Connector`; count `TRANSFER` and `WALK` |
| F-09, F-13 | The §8.1 sequence without step 2, with `--reachable` |
| F-10 | Any isochrone with `--weight time` |
| F-12 | `overture-to-graph <dir with type=division> --theme divisions --bbox -123.5,45.0,-122.0,46.0` |
| F-14 | A one-row lon/lat CSV with `--srid 4269` |
| e2e | `cargo test -p e2e` against the reference checkout |
