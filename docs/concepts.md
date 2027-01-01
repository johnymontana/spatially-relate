# Concepts and vocabulary

The idea behind this project fits in one sentence. **Compute a spatial
relationship once, store it as a graph relationship, then answer questions
with ordinary Cypher traversals.** Relate measures point distances at query
time but has no spatial join, so these packages are how shapes become
something a query can follow.

This page defines the words the other guides use. The
[convention](conventions.md) is the full contract.

## The loop

1. **Inspect** a file with `geo-inspect` or a store with `geo-describe`.
2. **Import** features as nodes with `geo-import` or a dataset importer.
3. **Enrich** by joining two labels with `geo-enrich`. Add `--dry-run` to
   count pairs before writing.
4. **Query** the stored relationships with Cypher.
5. **Route or analyze** with `geo-route` and `geo-analyze` when the question
   follows a network or needs a derived shape.
6. **Export** a result for a map with `geo-export`.

## When this approach fits

| The question | Use |
| --- | --- |
| A one-off radius filter on points | `point.distance` on `loc` in Cypher. No join needed |
| Repeated questions that follow relationships, such as assignments, containment and road direction | A stored join from `geo-enrich` |
| A result that other features relate to, such as a walk-shed | `geo-route`, then `geo-enrich` against the stored `Isochrone` |
| Set-based overlays and aggregation over whole tables | Spatial SQL such as DuckDB or PostGIS. [Exchange GeoParquet](../examples/notebooks/06-duckdb-geoparquet-interchange.qmd) |
| Conditional turns, via-way restrictions or live traffic | A specialist router |

## Vocabulary

| Word | Meaning |
| --- | --- |
| **Feature** | One source record with a geometry. It becomes one node |
| **Label** | The node type you choose at import, such as `Place` or `Building`. One label holds one coordinate space |
| **Key** | The stable identifier in the `key` property. Every write merges on it, so repeating an import updates nodes in place. Choose it with `--key`. Without one the importer uses the format's feature id, then a content hash |
| **`loc`** | The representative point of a feature. Relate's point functions and point indexes work here |
| **`geom`** | The full shape as WKT text. Joins and exports read it |
| **`bbox`** | `[west, south, east, north]`, for filtering in Cypher without parsing WKT |
| **Measures** | `lengthM`, `areaM2` and `perimeterM`, computed at import |
| **WGS 84** | The default coordinate space. Longitude then latitude, in degrees, rounded to seven decimals |
| **Frame** | A named local coordinate space in metres, for floor plans and robot maps. Import with `--frame`. Coordinates are stored as given and rounded to a millimetre. A join never mixes two spaces |
| **Predicate** | The spatial test a join applies, such as `within`, `touches` or `dwithin`. [Choose a predicate](../examples/site/predicates.qmd) |
| **Spatial join** | One `geo-enrich` run. It tests pairs of features and writes a relationship for each pair that passes |
| **Derived link** | A relationship written by a join or a route. It records what was true of the geometry at that time. Importing changed geometry does not update it. [Refresh derived links](recipes/derived-evidence.md) after a move |
| **Network** | Junction nodes joined by directed `SEGMENT` relationships with `foot`, `bike` and `car` flags. `(a)-[:SEGMENT]->(b)` means travel from a to b is possible |
| **Isochrone** | A stored node whose polygon approximates the area reachable within a distance or time. It is a hull around reached junctions |
| **Run** | One invocation of a writing command. It stores a `GeoImportRun` node holding the host's own write counts, warnings and status |
| **Status** | How a run ended. `complete`, `window`, `capacity`, `dry-run` or `failed` |
| **Window** | A deliberate part of a source, selected with `--limit`, `--offset` or a `--max-*` flag. A windowed sequence equals one full run |
| **Continuation** | The command a `window` run prints for reading the next part. Run it until the status is `complete` |
| **Capacity** | A run stopped cleanly because the store is full. Earlier batches stay committed. Raise the store limit and repeat the command |
| **Skipped** | Source records that could not be read or encoded. They are counted and named in the warnings. `--strict` makes the first one fatal |
| **Store** | The Relate database. A directory for the CLI, memory or the origin private file system in a browser |
| **Ontology** | A document describing a store's labels, keys, property types, units and relationship directions |

## The version numbers

Four numbers appear in these docs. They change independently.

| Number | Names | Where it is declared |
| --- | --- | --- |
| Relate | The database engine and CLI host from upstream | The pinned release in the [runtime matrix](../examples/site/runtime.qmd) |
| Spatial extensions | The eleven native commands in this repository | `version` in `Cargo.toml` and each `extension.json` |
| npm package | `@johnymontana/spatially-relate` for the browser | `browser/package.json` |
| Convention | The stored property contract | The first paragraph of the [convention](conventions.md) |

The [runtime matrix](../examples/site/runtime.qmd) lists the tested
combination. A recipe marked as a recorded run states the versions it was
recorded with. Its commands still apply, but its counts can differ on a
newer release.

## Direction

- An asymmetric relationship points the way it reads. `(a)-[:WITHIN]->(b)`
  means a is within b.
- A symmetric relationship from a self-join is stored once per pair. Match
  it without an arrow, as in `(a)-[:NEAR]-(b)`.
