# geo-enrich

Compute spatial relationships between two labelled sets already in the store and write them
back as graph relationships. The graph-native package — after it runs, your Cypher traverses
precomputed topology instead of recomputing geometry ([docs/conventions.md](../../docs/conventions.md)).

```
relate run geo-enrich [flags]
```

Flags (from `package/extension.json`):

| Flag | Kind | Default | Meaning |
| --- | --- | --- | --- |
| `--from` | string | required | The driving label |
| `--to` | string | `--from` | The other label |
| `--predicate` | string | required | `intersects` \| `touches` \| `within` \| `contains` \| `overlaps` \| `crosses` \| `covers` \| `equals` \| `dwithin` \| `knn` \| `h3` \| `delaunay` \| `voronoi` |
| `--type` | string | per §3.2 | Override the relationship type |
| `--distance-m` | integer | — | Radius for `dwithin` |
| `--k` | integer | `5` | Neighbours for `knn` |
| `--res` | integer | `9` | Resolution for `h3` |
| `--props` | repeatable | — | Measured properties to write: `overlapAreaM2`, `overlapFraction`, `sharedBoundaryM`, `distanceM` |
| `--directed` | boolean | `false` | Keep both directions on self-joins (default merges undirected pairs) |
| `--from-where`, `--to-where` | string | — | Extra read-only `WHERE` fragments applied to the paged reads |
| `--dry-run` | boolean | `false` | Count pairs, write nothing |

Notes:

- `dwithin` and `knn` operate on each node's `loc` (the convention guarantees one), with
  geodesic distances and R-tree candidate generation. `knn` writes `rank` (1 = nearest).
- `h3` writes `(:H3Cell {key, res})` nodes, `(feature)-[:IN_CELL {res}]->(cell)` edges, and
  `[:ADJACENT]` edges between cells present in the data.
- The `--to` set is held in child memory (an R-tree of bboxes). A few million simple
  polygons is fine; national parcel layers should partition with `--to-where` (or a bbox on
  the import side).
- `delaunay`/`voronoi` build the mesh over the from-set's `loc` points and write
  `ADJACENT {distanceM}` edges (Voronoi adjacency is the Delaunay dual; same edge set).
- Writes are `MERGE`s, so re-running is safe; an exhausted byte budget resumes by re-running.

Examples:

```console
# The county adjacency (dual) graph
$ relate run geo-enrich --from County --predicate touches --props sharedBoundaryM -d ./store

# Parcels inside flood zones, with the overlap measured
$ relate run geo-enrich --from Parcel --to FloodZone --predicate within \
    --type IN_FLOOD_ZONE --props overlapAreaM2 overlapFraction -d ./store

# Every POI's 5 nearest transit stops
$ relate run geo-enrich --from Place --to Stop --predicate knn --k 5 --props distanceM -d ./store

# The H3 lattice at resolution 9 over all buildings
$ relate run geo-enrich --from Building --predicate h3 --res 9 -d ./store
```
