# Recipes

## Regional map workflows

These guides use the 0.4.0 packages with Relate 1.7.0. Start with the
[regional workflow](../regional-workflows.md) for an overview or choose
the operation you need.

| Goal | Recipe | Input |
| --- | --- | --- |
| Migrate spatial layers and graph links | [Neo4j Spatial migration](neo4j-spatial.md) | Offline synthetic polygon, assets and service assignments |
| Choose layers and audit missing attributes | [Regional imports](regional-imports.md) | [Synthetic Base, building, place and street extracts](../../fixtures/overture/README.md#regional-extracts) and [OSM ways](../../fixtures/osm/README.md) |
| Preview a read, cancel or resume an import and transfer geometry | [Browser imports](../browser-imports.md) | [Roadside example](../../examples/roadside/README.md) or public release |
| Compare route costs or replace a service day | [Isolated scenarios](scenarios.md) | Two local networks and a synthetic two-day GTFS feed |
| Follow a corridor, visit mandatory stops and match a recording | [Line operations and routing](../linear-routing.md) | [Route worker](../../examples/route-worker.ts), PBF and optional GPX |
| Assess crossing evidence, cross slopes and sight lines | [Route encounters and terrain](../terrain.md) | [Local grids and example worker](../../examples/terrain/README.md) |
| Apply a change set and reconstruct an earlier decision | [Source history](source-history.md) | Ordered regional GeoJSON edits |
| Score matches and refresh reviewed facts | [Derived evidence](derived-evidence.md) | Independent labels with stable keys, plus reviewed matches or a complete spatial join |

### Compare two Overture releases

Pin two releases and repeat the [provenance import](regional-imports.md#project-just-the-fields-the-app-needs)
with the same selection and extent in separate stores. Compare by GERS key,
then inspect `sourceRelease`, `sourceVersion` and geometry for changed features.
A missing key means the feature left the selection. Confirm both reads
completed and check for movement across the boundary before treating the
feature as removed. Reimporting into one label merges newer values and can
leave older properties behind.

## Recorded runs

Unless a row specifies another version, the following numbers were recorded
on 2026-11-21 with Relate 1.2.0, the 0.2 packages and Overture release
`2026-11-18.0`. Later releases can give different counts.

| Recipe | Shows | Data | Status |
| --- | --- | --- | --- |
| [overture.md](overture.md) | Getting Overture data: straight from the public bucket, or through a DuckDB extract | Overture | Run |
| [buildings-and-zoning.md](buildings-and-zoning.md) | Import, adjacency, containment, proximity on four buildings | `fixtures/` | Run; also an e2e test |
| [walkshed.md](walkshed.md) | A routing result becomes a node everything else relates to | Overture | Run |
| [fifteen-minute-city.md](fifteen-minute-city.md) | Score every building by the amenities within a walk | Overture | Run |
| [addresses.md](addresses.md) | A typed street address becomes a coordinate, a building and a nearest place by exact match on stored address points | `fixtures/` | Run on 2026-12-29 (0.4.0 packages, Relate 1.7.0); also an e2e test |
| [attributes.md](attributes.md) | A statistics table with no geometry joins stored boundaries by key, then aggregates over a spatial relationship | `fixtures/` | Run on 2026-12-29 (0.4.0 packages, Relate 1.7.0); also an e2e test |
| [containment.md](containment.md) | Place → neighbourhood → city → county → state as a traversal | Overture | Run |
| [multimodal.md](multimodal.md) | A transit feed and a street network in one store; earliest arrival | Overture + TriMet GTFS | Run |
| [h3-fusion.md](h3-fusion.md) | Datasets with no shared schema compared on one hexagon grid | Overture | Run |
| [browser-import.md](browser-import.md) | The web app: a local file drop, then Overture over a drawn bbox | `fixtures/` + Overture | Run |
| [mcp-agent.md](mcp-agent.md) | An agent's view: the store served over MCP, four spatial questions as traversals, what the agent skill adds, places as memory anchors | The built `pdx` store | Run on 2026-11-23 by a scripted client (store built by the 0.2.0 packages; the recipe's own package runs used 0.3.0). No language model was called |
| [redistricting.md](redistricting.md) | The redistricting dual graph: a plan is a property on census tracts, contiguity a path query, compactness arithmetic over stored measures | 2020 TIGER/Line tracts and 2020 Census counts, Multnomah County, Oregon | Run on 2026-11-23 (0.3.0 packages) |
| [conflation.md](conflation.md) | Conflating two POI sources: candidates from one spatial join, matching as a query, the doubtful pairs as a relationship type | OpenStreetMap (Geofabrik Oregon, 2026-01-01) + Overture places | Run on 2026-11-23 (0.3.0 packages). No ground truth: the matches are checked against addresses and by reading |
| [single-egress.md](single-egress.md) | Single-egress neighbourhoods: a street network and hazard polygons as relationships of the same junctions; the parts of the network one closed street cuts off, and which of them are inside the hazard zone, as a query | OpenStreetMap (Geofabrik Northern California, 2026-01-01) through `osm-to-graph` + CAL FIRE Fire Hazard Severity Zones; Paradise, California | Run on 2026-11-23 (0.3.0 packages). The bridge search is a script in the build, not a package; checked by closing every street in turn and by the app's router |
| [gps-trace.md](gps-trace.md) | A GPS trace against the street network: every fix snapped to its street with how far it is, the drive rebuilt as routed legs, and where that goes wrong. Snapping and anchored routing, not map matching | An OpenStreetMap public GPS trace (north Berkeley, California) + OpenStreetMap streets (the same extract) | Run on 2026-11-23 (0.3.0 packages). One trace, a clean one |
