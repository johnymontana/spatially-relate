# Fixtures

Small, hand-authored fixtures exercising every reader and the enrich modes. They are
synthetic but geographically placed in downtown Portland, Oregon (the plan's fixture city,
§11) so the coordinates are realistic and the recipes' queries return plausible answers.

| File | Contents |
| --- | --- |
| `downtown-buildings.geojson` | Four adjacent polygon "building footprints" with ids, names and floor counts |
| `downtown-zoning.geojson` | Two overlapping zoning polygons (`CX`, `RX`) that contain the buildings |
| `downtown-pois.csv` | Four POIs with `name,kind,lon,lat` (the lon/lat CSV path) |

These are original data (no licence restrictions). The plan's real-data fixtures — Portland
Metro RLIS building footprints and zoning, TriMet GTFS, OSM and Overture extracts — are
downloaded by the M1 acceptance benchmarks and are not committed here; record their licences
when they are added.
