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
| [redistricting.md](redistricting.md) | The redistricting dual graph: a plan is a property on census tracts, contiguity a path query, compactness arithmetic over stored measures | 2020 TIGER/Line tracts and 2020 Census counts, Multnomah County, Oregon | Run on 2026-11-23 (0.3.0 packages) |
| [conflation.md](conflation.md) | Conflating two POI sources: candidates from one spatial join, matching as a query, the doubtful pairs as a relationship type | OpenStreetMap (Geofabrik Oregon, 2026-01-01) + Overture places | Run on 2026-11-23 (0.3.0 packages). No ground truth: the matches are checked against addresses and by reading |
| [single-egress.md](single-egress.md) | Single-egress neighbourhoods: a street network and hazard polygons as relationships of the same junctions; the parts of the network one closed street cuts off, and which of them are inside the hazard zone, as a query | OpenStreetMap (Geofabrik Northern California, 2026-01-01) through `osm-to-graph` + CAL FIRE Fire Hazard Severity Zones; Paradise, California | Run on 2026-11-23 (0.3.0 packages). The bridge search is a script in the build, not a package; checked by closing every street in turn and by the app's router |
| [gps-trace.md](gps-trace.md) | A GPS trace against the street network: every fix snapped to its street with how far it is, the drive rebuilt as routed legs, and where that goes wrong. Snapping and anchored routing, not map matching | An OpenStreetMap public GPS trace (north Berkeley, California) + OpenStreetMap streets (the same extract) | Run on 2026-11-23 (0.3.0 packages). One trace, a clean one |

Patterns the packages support that have not been recorded here on real data yet:

| Pattern | How | What it needs |
| --- | --- | --- |
| Overture release diff | Import two releases into one store; `nodesCreated` on the second run is what was added | A release property on nodes to find what was removed (not written yet) |
