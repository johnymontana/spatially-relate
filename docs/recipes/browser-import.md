# Recipe: importing in the browser

`web/` is a Vite + MapLibre app that runs the packages' import pipelines in the page
(`crates/relate-geo-web` compiled to wasm), writing into a Relate store persisted in the
browser (`opfs://spatial-web-import`). Nothing is installed and no server is involved
beyond the dev server: the store, the Cypher engine and the importers all run client-side.
This recipe walks the two import paths — a local file, then Overture over a drawn bbox —
with the output they produced.

Serve the app (see `web/README.md` for the prerequisites):

```console
$ cd web && npm ci && npm run dev   # http://localhost:5199
```

## 1. A local file

Drag `fixtures/downtown-buildings.geojson` onto the map (or click the dropzone and pick
it). The status line reports:

> imported downtown-buildings.geojson: complete

and the run summary panel shows the stored `GeoImportRun` record:

```json
{
  "message": "merged 4 features into :Feature (4 created) from downtown-buildings.geojson",
  "status": "complete",
  "tool": "geo-import",
  "toolVersion": "0.2.0",
  "run": "875b87cd5461",
  "details": {
    "format": "GeoJSON",
    "label": "Feature",
    "extent": [-122.679, 45.517, -122.676, 45.52],
    "sourceCrs": "EPSG:4326",
    "reader": { "files": 1, "rowsScanned": 4, "rowsClipped": 0, "rowsWithoutGeometry": 0 }
  }
}
```

(abridged — the full record also carries the write stats, the per-phase tally and three
`starters` queries). The four buildings render on the map. This is `geo-import`'s own
pipeline over the in-memory file, so any of the eight input kinds works the same way:
`.geojson`, `.csv` (WKT), `.shp` with its sidecars from the same drop, `.fgb`, `.parquet`,
`.gpx`, `.pbf` (OSM) and `.zip` (GTFS).

## 2. Overture over a drawn bbox

Remote imports need an area. Click **Draw bbox** and drag a rectangle over downtown
Portland (or search "Portland, Oregon" under **Find a place**, which sets the bbox for
you; **Draw polygon** takes a hand-drawn ring instead). The panel shows:

> import area: bbox -122.67943119048986,45.51744756444046,-122.67556880950846,45.51955245586112

Leave the theme at `places` and the release at `latest release`, and click **Import
Overture**. The status line reports:

> imported Overture places: complete

```json
{
  "message": "merged 493 places into :Place (493 created) from theme=places (16 part files)",
  "status": "complete",
  "tool": "overture-to-graph",
  "toolVersion": "0.2.0",
  "run": "fdc663967b7d",
  "window": "theme=places offset=0 bbox=-122.67943119048986,45.51744756444046,-122.67556880950846,45.51955245586112",
  "details": {
    "theme": "places",
    "release": "2026-11-18.0",
    "outsideBbox": 0,
    "reader": {
      "requests": 27, "bytesFetched": 55216159, "footerBytes": 53623578,
      "files": 16, "filesRead": 1, "rowGroups": 6912, "rowGroupsRead": 1,
      "rowsScanned": 11818, "rowsClipped": 11325
    }
  }
}
```

`latest` resolved to release `2026-11-18.0`. What happened on the wire is the same trick
the CLI pulls ([overture.md](overture.md)): 27 HTTP range requests and 55 MB fetched out
of a 12 GB theme — 24 of those requests were the part-file footers, which told the reader
that 1 of 6912 row groups (in 1 of 16 part files) intersects the box; only that group was
fetched and decoded. Nothing is ever downloaded whole.

Rules, identical to the CLI's:

- A remote read needs an area; without one the import is refused before any request
  ("no import area — draw a bbox or polygon, or search a place" in the app, the CLI's
  one-sentence rule in the status error line).
- Access is anonymous over CORS. The public Overture bucket sends the headers a browser
  needs; a bucket that does not cannot be read from a page.
- A browser read holds its fetched ranges in memory at once (there is no per-batch release
  of column chunks), so the area is what keeps the read small — draw it tightly.
- **Import from URL** runs geo-import's pipeline against any `https://` GeoParquet or
  GeoJSON URL, passing the drawn area's bbox the same way.

## What you get

Reload the page: the store is `opfs://`-persisted, so the buildings and places are still
there and re-render from the store. The Cypher console runs anything against it —
`MATCH (p:Place) RETURN p.category AS category, count(*) AS places ORDER BY places DESC`
is one of the run's `starters` — and the export buttons download the merged store as
GeoJSON or one CSV per label.

`web/test/smoke.spec.ts` (`npm run test:smoke`) drives step 1 in a real browser, including
the reload-keeps-the-store assertion.
