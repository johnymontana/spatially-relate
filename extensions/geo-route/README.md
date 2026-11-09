# geo-route

Weighted routing the engine doesn't have, run out of process and written back as graph
structure (plan §6.6). Dijkstra/A* over the imported `SEGMENT` graph; contraction hierarchies
are a documented deferral (they switch on when a run needs many queries at once).

```
relate run geo-route --mode <pairs|isochrone|snap|matrix|nearest-facility> [flags]
```

| Flag | Default | Meaning |
| --- | --- | --- |
| `--edge-type` | `SEGMENT` | Relationship type carrying the network |
| `--node-label` | `Junction` | Junction node label |
| `--weight` | `lengthM` | Edge weight property; `time` derives seconds from `maxspeedKph`/`--speed-kph` |
| `--speed-kph` | `30` | Fallback speed for time costs |
| `--pairs` | — | CSV of `fromKey,toKey` or `fromLon,fromLat,toLon,toLat` (mode `pairs`) |
| `--origin` | — | Junction key or `lon,lat` (mode `isochrone`) |
| `--bands` | — | Repeatable band limits in weight units (mode `isochrone`) |
| `--snap-label` | — | Label of points to snap (modes `snap`, `matrix`, `nearest-facility`) |
| `--facility-label` | — | Facility label (mode `nearest-facility`) |
| `--k` | `5` | Bounded pairs for `matrix` (never all pairs) |
| `--steps` | `false` | Also write `ROUTE_STEP` edges (mode `pairs`) |
| `--reachable` | `false` | Also write `REACHABLE` edges (mode `isochrone`) |
| `--write` | `true` | `false` writes routes to `--out` as GeoJSON instead of the store |
| `--out` | — | Output path for `--write false` |

Written graph (§6.6):

```cypher
(:Route {key, fromKey, toKey, distanceM, costS, geom, bbox})-[:ROUTE_STEP {seq}]->(:Junction)
(:Isochrone {key, originKey, band, geom, bbox, nodes})
(:Place)-[:NEAREST_NODE {distanceM}]->(:Junction)
(:Place)-[:NETWORK_DISTANCE {distanceM, costS}]->(:Place)
(:Place)-[:NEAREST_FACILITY {distanceM, costS}]->(:Facility)
```
