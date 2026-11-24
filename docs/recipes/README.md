# Recipes

Each recipe is a complete, copyable sequence with the output it produced. The numbers were
recorded on 2026-11-21 with relate 1.2.0, the 0.2 packages (release builds) and Overture
release `2026-11-18.0`; a later release will give slightly different counts.

| Recipe | Shows | Data | Status |
| --- | --- | --- | --- |
| [overture.md](overture.md) | Getting Overture data: straight from the public bucket, or through a DuckDB extract | Overture | Run |
| [buildings-and-zoning.md](buildings-and-zoning.md) | Import, adjacency, containment, proximity on four buildings | `fixtures/` | Run; also an e2e test |
| [walkshed.md](walkshed.md) | A routing result becomes a node everything else relates to | Overture | Run |
| [fifteen-minute-city.md](fifteen-minute-city.md) | Score every building by the amenities within a walk | Overture | Run |
| [containment.md](containment.md) | Place → neighbourhood → city → county → state as a traversal | Overture | Run |
| [multimodal.md](multimodal.md) | A transit feed and a street network in one store; earliest arrival | Overture + TriMet GTFS | Run |
| [h3-fusion.md](h3-fusion.md) | Datasets with no shared schema compared on one hexagon grid | Overture | Run |
| [browser-import.md](browser-import.md) | The web app: a local file drop, then Overture over a drawn bbox | `fixtures/` + Overture | Run |
| [mcp-agent.md](mcp-agent.md) | An agent's view: the store served over MCP, four spatial questions as traversals, what the agent skill adds, places as memory anchors | The built `pdx` store | Run on 2026-11-23 by a scripted client (store built by the 0.2.0 packages; the recipe's own package runs used 0.3.0). No language model was called |

Patterns the packages support that have not been recorded here on real data yet:

| Pattern | How | What it needs |
| --- | --- | --- |
| Redistricting dual graph | `geo-import` Census TIGER shapefiles (NAD83, clockwise rings: both now handled), then `geo-enrich --predicate touches --props sharedBoundaryM` | A TIGER download |
| Single-egress neighbourhoods | `osm-to-graph`, `geo-enrich --predicate intersects` against hazard zones, `geo-route --mode snap`, then a reachability query | An OSM extract (the importer has only been run on synthetic PBF files) |
| Conflating two POI sources | `geo-enrich --predicate dwithin --distance-m 50` between the two labels, then name similarity in Cypher | A second POI source |
| GPS traces against the street network | `geo-import` GPX (track segments stay separate), `geo-route --mode snap` | A GPX file |
| Overture release diff | Import two releases into one store; `nodesCreated` on the second run is what was added | A release property on nodes to find what was removed (not written yet) |
