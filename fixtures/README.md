# Fixtures

Small test data. Everything here is original or synthetic: no licensed data is committed.

| Path | Contents |
| --- | --- |
| `downtown-buildings.geojson` | Four adjacent polygon "building footprints" in downtown Portland with ids, names and floor counts |
| `downtown-building-stats.csv` | A table with no geometry keyed on the buildings' ids: three matching rows, one for a building that does not exist and one with no key |
| `gbfs/` | A synthetic GBFS `station_information` feed: four stations inside the downtown buildings and one with no position. See its README |
| `downtown-zoning.geojson` | Two overlapping zoning polygons (`CX`, `RX`) that contain the buildings |
| `downtown-pois.csv` | Four POIs with `name,kind,lon,lat` (the lon/lat CSV path) |
| `adversarial/` | Hand-made files for the cases the review found broken: clockwise rings and holes, nested squares, a `key` property, leading-zero ids, NAD83 and UTM sources with and without a readable `.prj`, an antimeridian polygon, bad WKB. See its README |
| `circumpolar.csv` | Hand-drawn regions around both poles, closed along ±180° or as a plain ring, and a belt round the globe closed on longitude 0, with neighbours and pins. The native and browser joins must give the same pairs |
| `osm/` | A synthetic OpenStreetMap PBF covering the network contract (one-way, reversed one-way, footway, private road, roundabout, turn restrictions). See its README |
| `warehouse/` | A synthetic warehouse in a local frame of metres (rooms, waypoints, shelves, and the lanes between waypoints), written by `examples/tools/make_warehouse.py`: the test bed for local frames (`tests/e2e/tests/frames.rs`) |
| `parcels/` | Synthetic parcels in the normalised schema for the US, Canada and Great Britain, and a small raw source with its source records for the parcel pipeline, and a synthetic published release, written by `parcels/make.py`. See its README |
| `zarr/` | Synthetic gridded temperatures as Zarr version 3 and version 2 stores, with one array per compressor. See its README |
| `overture/` | Synthetic Overture-shaped GeoParquet: places, buildings, a division hierarchy, a small street network. See its README |

Real data used for the recorded recipes and benchmarks (Overture Maps extracts and the
TriMet GTFS feed) is fetched at run time and never committed. If you add real data, keep it
small and record its licence beside it: Overture places are CDLA-Permissive 2.0; Overture
buildings and transportation derive from OpenStreetMap and are ODbL, as is any OSM extract.
