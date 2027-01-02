# Live data in the landing demo

The demo reads [Overture Maps vector tiles](https://docs.overturemaps.org/examples/overture-tiles/) for the area you draw. Portland is the starting view. Panning, entering coordinates or choosing another city uses the same loader. The map and graph have separate data sources, so a building on the background map can be absent from the graph.

## What goes into Relate

The [loader](../../../web/src/landing/ingest.ts) takes the latest release from the [Overture catalog](https://stac.overturemaps.org/catalog.json) and keeps it for the session. If the catalog is unavailable, it tries the verified release `2026-12-16.0`. The browser and live examples request byte ranges from Overture’s public S3 archive at `https://overturemaps-extras-us-west-2.s3.us-west-2.amazonaws.com/tiles/{release}/{theme}.pmtiles`. The browser reuses features already fetched for the current drawing when you change the processing settings. Stops and green spaces share one archive.

| Graph layer | Archive and tile zoom | Source features |
| --- | --- | --- |
| Place | `places`, 14 | `place` points grouped by basic category. The demo skips permanently closed places and applies the selected category filters. |
| Address | `addresses`, 14 | `address` points labelled with available house number, street and unit fields. |
| Building | `buildings`, 14 | `building` footprints. Individual building parts are excluded. |
| Stop | `base`, 13 | `infrastructure` features for bus stops, stations, railway halts, tram stops, platforms, stop positions and ferry terminals. One station may have several records. These describe locations, with no timetable or live service information. |
| GreenSpace | `base`, 13 | `land_use` polygons for parks, gardens, grass, playgrounds, dog parks, forests, nature reserves, recreation grounds and village greens. A green space can be privately owned. |
| Junction and `SEGMENT` | `transportation`, 14 | `connector` points and `segment` features of subtype `road`. Each directed edge connects adjacent references along a road. |

The Parcel layer comes from this project's [parcel release](../../parcel-catalogue.md) and not from Overture, which has no parcels. `parcel-to-graph` runs in a [worker](../../../web/src/landing/parcels-worker.ts) in the browser, reads the byte ranges of `https://parcels.spatially-relate.org` that the drawing needs and checks them against the release's manifest ([ADR 0113](../../adr/ADR/0113.md)). The release covers Wisconsin. Parcels that share a footprint, such as condominium units, appear as one, with the value and use of the stack's lead parcel. A drawing in Madison downloads 4 to 13 MB.

Coverage varies by region and release. For example, the [address guide](https://docs.overturemaps.org/guides/addresses/) lists 41 countries for December 2026, with partial coverage in several. An address can represent an entrance, a parcel or building centre, or a point on a road. It can fall outside the corresponding building. Address IDs can change between releases.

## How the drawing and sample affect results

Draw a box or polygon up to 2 km wide and 2 km tall within the Web Mercator map. Avoid the date line and poles. At high latitudes a smaller drawing may be needed to stay within the tile request limit.

The [selection test](../../../web/src/selection.ts) uses a point's coordinates, a line's middle vertex or the centre of a polygon's bounding box. For a multipolygon it uses the first polygon. A long park may overlap your drawing and still have its centre outside it. Conversely, part of a selected footprint can extend beyond the drawing.

Overture tiles use a finite coordinate grid and can simplify or clip shapes at tile edges. The loader keeps one feature per source ID. If several polygon fragments qualify, it prefers the one with the largest bounding box. Spatial predicates run on the retained geometry, so a clipped feature can change a containment, overlap or distance result. On import, Relate computes [`loc`](../../conventions.md) for a polygon from its centroid or an interior point. This can differ from the centre used to select it.

The [recipe](../../../web/src/landing/recipe.ts) limits the number of features per layer. For dense layers it spreads the sample across the drawing. For streets it visits neighbouring junctions starting near the centre to keep connections intact. Counts and relationships describe the sample. Draw a smaller area or raise the limit to inspect more detail. Live scripts fetch the same release and reapply the selection. Use **Embed records** to preserve the inputs or **Cypher** to preserve the processed graph when the source release changes. The graph overview can group those records and simplify links at low zoom. All three exports include the complete selection within the configured limits.

## What a route means

The [street importer](../../../web/src/landing/network.ts) uses shared connector IDs to establish connectivity. Two roads crossing on screen may be on different levels. Both ends of a connection must be in the sample. A curve can pass outside the drawing between those ends. If no single tile fragment contains both ends, the demo approximates that section with a straight line. Lengths are measured along the resulting geometry.

Road class, travel direction and access rules determine which edges a walker, cyclist or driver can use. Relate calculates paths and reachable areas by distance or estimated travel time on this graph. Drawing boundaries and sampling can disconnect streets or remove a shorter route. The demo omits turn restrictions, time-dependent and vehicle-size rules, and live traffic. For a trip, consult a current navigation service.

## Attribution and reuse

Data © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright), [Overture Maps Foundation](https://docs.overturemaps.org/attribution/) and the [contributors listed by theme](../../../web/src/landing/credits/providers.txt). The loader retains the Overture `sources` field where supplied. Check the providers and terms for the release you share. Retain applicable notices, including changes to geometry, fields and categories.

- The [Places theme](https://docs.overturemaps.org/attribution/#places) includes data under [CDLA Permissive 2.0](../../../web/src/landing/CDLA-Permissive-2.0.txt), Foursquare OS Places under the [Apache License 2.0](../../../web/src/landing/credits/Apache-2.0.txt), and AllThePlaces under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/). Include the applicable licence texts and the full [Foursquare NOTICE](../../../web/src/landing/credits/Foursquare-NOTICE.txt) with redistributed copies. The [published notice](https://opensource.foursquare.com/places-notice-txt/) carries the current copyright year. The provider list also preserves Overture's original Foursquare attribution.
- The [Addresses theme](https://docs.overturemaps.org/attribution/#addresses) has separate terms for each provider. The [address credits](../../../web/src/landing/credits/addresses.txt) include regional attribution and licence links from December 2026. Check the current list when the release changes.
- [Buildings](https://docs.overturemaps.org/attribution/#buildings), [Base](https://docs.overturemaps.org/attribution/#base) and [Transportation](https://docs.overturemaps.org/attribution/#transportation) are distributed under the [Open Database License 1.0](https://opendatacommons.org/licenses/odbl/1-0/). Preserve attribution and observe the share-alike and access provisions when publishing derivative databases. Additional source credits include [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) building data, City of Vancouver, Daylight and TomTom.
- Parcels carry the credits and terms of the release, which the About dialog and the copied programs repeat. The Wisconsin statewide parcels are in the public domain. The [publication policy](../../parcel-data-policy.md) lists what the data must not be used for.

## Map, search and network access

[MapLibre](https://maplibre.org/) renders the [Protomaps basemap](https://data.source.coop/protomaps/openstreetmap/v4.pmtiles) from Source Cooperative with Protomaps glyphs. It includes OpenStreetMap and [Natural Earth](https://www.naturalearthdata.com/about/terms-of-use/) data. If the vector map fails, the browser requests visible [OpenStreetMap raster tiles](https://operations.osmfoundation.org/policies/tiles/). Keep the OpenStreetMap credit visible in both views.

The graph runs in Relate WASM in the browser. Live data and map tiles require internet access. Providers can infer the viewed area from tile requests. The [location search](../../../web/src/landing/location.ts) sends submitted place names to [Nominatim](https://operations.osmfoundation.org/policies/nominatim/) and caches results in the tab. Coordinate input and city shortcuts skip geocoding. For a high-traffic deployment, review the public services' usage limits and provision suitable tile and search services.
