# Why spatial relationships are stored

spatially-relate computes a spatial relationship once and stores it as a
graph relationship. Queries then follow that relationship. This page explains
why the project works this way and what the choice costs.

## The problem

Relate can measure the distance between two points inside a query. It has no
spatial join: it cannot ask, in Cypher, which polygons contain which points
or which lines cross. Geometry is stored as text, so the database does not
index shapes.

Many spatial questions are joins. Which zone is this building in? Which
stops are within a walk of this school?

## The choice

The extensions do the geometry outside the query. `geo-enrich` reads two
sets of features, tests them with a spatial index, and writes one
relationship per match: `WITHIN`, `NEAR`, `INTERSECTS`. `geo-route` does the
same for travel: a route becomes a `RoutePath` node and a reachable area an
`Isochrone` node.

After that, a spatial question is a graph traversal:

```cypher
MATCH (b:Building)-[:WITHIN]->(z:Zone)
RETURN z.zone, max(b.floors) AS tallest
```

## What this buys

- **Spatial facts join everything else.** Containment sits beside ownership,
  schedules and assignments, and one query can follow all of them.
- **Questions are cheap to change.** The join ran once. A new aggregation or
  filter is a new query, not a new join.
- **Results can be checked.** Each writing run stores a record with the
  database's own write counts, its warnings and its status.
- **No server.** The work runs in a command-line process or a browser tab,
  against a local store.

## What it costs

- **A stored relationship is a snapshot.** If a feature moves, the
  relationship is stale until the step runs again.
- **You choose the question first.** A 100 metre `NEAR` link cannot answer a
  150 metre question. That needs another run.
- **Storage grows with matches.** A loose distance over dense data writes
  many relationships. The commands refuse or warn before a blow-up.
- **Direction is fixed at write time.** Membership runs from the contained
  feature to its container. See [concepts](concepts.md) for the rules.

## When another tool fits better

| The question | Use |
| --- | --- |
| A one-off radius filter on points | `point.distance` in Cypher |
| Set-based overlays and aggregation over whole tables | Spatial SQL such as DuckDB or PostGIS |
| Conditional turns, via-way restrictions or live traffic | A specialist router |

Stored relationships fit best when spatial facts are one part of a connected
question, and when the same join answers many queries.

See [how it works](how-it-works.md) for the moving parts and the
[decision index](adr/README.md) for the recorded choices behind them.
