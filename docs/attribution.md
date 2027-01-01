# Example sources and redistribution

Generated with `python examples/tools/credits.py --refresh`. Review this table against the actual edition before copying anything. Defaults can be overridden. The [build inventory](../examples/tools/README.md#sources-pinned) gives exact retrieval instructions. Keep checksums, acquisition dates, notices and any permissions with the exported project. A review entry is a hold on reuse pending verification.

The [software license](../LICENSE) matches Cargo and npm. It does not establish permission to redistribute the assets below. See [native release verification](native-releases.md) and the [package notice](../browser/NOTICE). Resolve dependency-specific terms against the locked artifacts before publishing. Include the [ODbL](https://opendatacommons.org/licenses/odbl/1-0/) and [CDLA](https://cdla.dev/permissive-2-0/) where applicable.

## Source terms

| Key | Credit and source | Reference revision | Cache, derivative and distribution review |
|---|---|---|---|
| fixture | [Spatially-relate synthetic inputs](https://github.com/johnymontana/spatially-relate/tree/main/fixtures) | checkout | Generated for the project. Retain software notices. Confirm separate data rights before external reuse. |
| field | [Spatially-relate fictional survey, grid and symbol](https://github.com/johnymontana/spatially-relate/tree/main/examples/field) | pinned pack digest | Generated for the project. Retain software notices. Confirm separate data rights before external reuse. |
| natural | [Made with Natural Earth](https://www.naturalearthdata.com/about/terms-of-use/) | v5.1.2 110m | Public domain. May cache, transform and redistribute. Retain credit. |
| census | [US Census Bureau TIGER/Line and Centers of Population](https://www.census.gov/geographies/mapping-files/time-series/geo/tiger-line-file.2020.html) | 2020 | US government public domain. May cache and redistribute. Credit both products and identify changes. |
| places | [Overture Maps places](https://docs.overturemaps.org/attribution/) | 2026-11-18.0 | CDLA-Permissive-2.0. Retain agreement and provider attribution with redistributed data. Verify source exceptions. |
| overture | [Overture Maps buildings and transportation](https://docs.overturemaps.org/attribution/) | 2026-11-18.0 | ODbL 1.0. Attribute © OpenStreetMap contributors and retain source and license notices. Check share-alike and database offer requirements before distributing derivatives. Check Overture source records. |
| divisions | [Overture Maps divisions](https://docs.overturemaps.org/attribution/) | 2026-11-18.0 | Review theme and underlying provider licenses. Local review only. Confirm caching, privacy and derivative rights before copying or distributing. |
| oregon | [Geofabrik Oregon · © OpenStreetMap contributors](https://download.geofabrik.de/north-america/us/oregon-260101.osm.pbf) | 2026-01-01 | ODbL 1.0. Attribute © OpenStreetMap contributors and retain source and license notices. Check share-alike and database offer requirements before distributing derivatives. |
| norcal | [Geofabrik Northern California · © OpenStreetMap contributors](https://download.geofabrik.de/north-america/us/california/norcal/norcal-260101.osm.pbf) | 2026-01-01 | ODbL 1.0. Attribute © OpenStreetMap contributors and retain source and license notices. Check share-alike and database offer requirements before distributing derivatives. |
| gtfs | [TriMet GTFS](https://developer.trimet.org/schedule/gtfs.zip) | service 20270113, see feed digest | Credit TriMet, verify current developer agreement, dates and disclaimer. Local review only. Confirm caching, privacy and derivative rights before copying or distributing. |
| parcels | [Metro RLIS public taxlots](https://rlisdiscovery.oregonmetro.gov/pages/open-database-license) | ArcGIS item 9d3c396ffad44649bc7451465aa300f0 | RLIS Open Database End User License Agreement. Credit Metro. Local review only. Confirm caching, privacy and derivative rights before copying or distributing. |
| calfire | [California Department of Forestry and Fire Protection](https://osfm.fire.ca.gov/) | SRA 2024-04-01 and LRA 2025-03-24 | Clipped fire hazard zones. Preserve disclaimer. No explicit redistribution license recorded. Local review only. Confirm caching, privacy and derivative rights before copying or distributing. |
| gps | [OpenStreetMap public GPS example](https://osmfoundation.org/wiki/Licence/Contributor_Terms) | see existing story source inventory | Individual trace terms unresolved. Attribution to contributors does not grant consent. Local review only. Confirm caching, privacy and derivative rights before copying or distributing. |
| map | [Protomaps and © OpenStreetMap contributors](https://data.source.coop/protomaps/openstreetmap/v4.pmtiles) | v4 | ODbL 1.0. Attribute © OpenStreetMap contributors and retain source and license notices. Check share-alike and database offer requirements before distributing derivatives. Remote basemap. Verify host and style terms separately before offline caching. |
| glyphs | [Protomaps hosted glyphs](https://cdn.protomaps.com/fonts/) | unversioned | Remote only. Verify each font and host agreement. Local review only. Confirm caching, privacy and derivative rights before copying or distributing. |

## Layer mapping

Relationships and rendered products inherit review of all contributing endpoints. Run records inherit the complete store. The field viewer uses the synthetic field source for every site, network, optional page and grid. Generated fixtures, including Overture-shaped GeoParquet, OSM-shaped PBF, raster, lab, transit and GIS rehearsal data in this checkout, use the fixture entry. The explorer can load the remote map and glyph sources. The field viewer uses system fonts.

| Pack | Layer or relationship | Sources |
|---|---|---|
| parcel-city | Parcel TOUCHES | fixture |
| fixtures | Building Connector Junction Division Place Poi Zone PART_OF SEGMENT WITHIN | fixture |
| warehouse | Charger Dock Frame Room Shelf StopTime Waypoint AT LANE NEAREST_NODE NEAR_CHARGER RIDE TOUCHES WITHIN | fixture |
| borders | Country TOUCHES | natural |
| districts | Tract Plan TOUCHES KEPT_GROWN KEPT_NUMBERED | census |
| conflation | OsmPoi Junction SEGMENT | oregon |
| conflation | Place | places |
| conflation | CANDIDATE SAME_AS REVIEW | oregon places |
| one-way-out | Junction SEGMENT NO_TURN ONLY_TURN | norcal |
| one-way-out | HazardZone | calfire |
| one-way-out | Pocket GATE IN_POCKET IN_ZONE | norcal calfire |
| trace | Fix Track | gps |
| trace | Junction SEGMENT NO_TURN ONLY_TURN | norcal |
| trace | RoutePath ROUTE_STEP LEG NEAREST_NODE | gps norcal |
| h3-fusion | Building | overture |
| h3-fusion | Place | places |
| h3-fusion | H3Cell ADJACENT IN_CELL | places overture |
| pdx | Building Connector Junction SEGMENT Isochrone ISOCHRONE_OF REACHABLE | overture |
| pdx | Place | places |
| pdx | Parcel | parcels |
| pdx | Division | divisions |
| pdx | PART_OF | divisions gtfs |
| pdx | WITHIN | parcels divisions |
| pdx | Route Stop StopTime Trip AT NEXT_STOP RIDE TRANSFER WAIT | gtfs |
| pdx | WALK | gtfs overture |
| pdx | IN_WALKSHED | overture places parcels |

## Parcel releases

No parcel release exists yet, and this table does not cover one. The `parcels` entry above is the taxlot layer of the `pdx` pack only. Each release will carry its own `ATTRIBUTION.md` with the credit, terms and retrieval date of every source, and each parcel file names its sources. Keep both with any copy. See the [publication policy](parcel-data-policy.md), the [licence classes](../parcels/schema/source.md#licence-classes) and the [release layout](../parcels/schema/release.md#attributionmd).

## Artwork

All previews are held for reuse review, including derived maps and identifiable traces. Verify permission with the maintainer and providers before external distribution. For illustrations confirm authorship and generation tool output terms. Keep a record for each replacement.

| File | Origin and review |
|---|---|
| `docs/design/landing-demo/desktop.svg` | Project illustration. Retain software notices and confirm artwork terms. |
| `docs/design/landing-demo/mobile.svg` | Project illustration. Retain software notices and confirm artwork terms. |
| `docs/design/landing-demo/screenshots/aura.png` | Portland demo, Overture Maps Places 2026-12-16.0, NVL and Protomaps © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright). Review [data and map terms](design/landing-demo/sources.md) and NVL permissions. |
| `docs/design/landing-demo/screenshots/home.png` | Portland demo, Overture Maps Places 2026-12-16.0, NVL and Protomaps © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright). Review [data and map terms](design/landing-demo/sources.md) and NVL permissions. |
| `docs/design/landing-demo/screenshots/network.png` | Portland demo, Overture Maps Places 2026-12-16.0, NVL and Protomaps © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright). Review [data and map terms](design/landing-demo/sources.md) and NVL permissions. |
| `docs/design/landing-demo/screenshots/spatial.png` | Portland demo, Overture Maps Places 2026-12-16.0, NVL and Protomaps © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright). Review [data and map terms](design/landing-demo/sources.md) and NVL permissions. |
| `docs/design/landing-demo/screenshots/types.png` | Portland demo, Overture Maps Places 2026-12-16.0, NVL and Protomaps © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright). Review [data and map terms](design/landing-demo/sources.md) and NVL permissions. |
| `docs/diagrams/architecture.nifdi.svg` | Project illustration. Retain software notices and confirm artwork terms. |
| `docs/diagrams/walkshed.nifdi.svg` | Project illustration. Retain software notices and confirm artwork terms. |
| `docs/diagrams/zones.nifdi.svg` | Project illustration. Retain software notices and confirm artwork terms. |
| `examples/field/app/icon.svg` | Project illustration. Retain software notices and confirm artwork terms. |
| `examples/site/art/mark.svg` | Project illustration. Retain software notices and confirm artwork terms. |
| `examples/site/art/places.svg` | Project illustration. Retain software notices and confirm artwork terms. |
| `examples/site/images/architecture.nifdi.svg` | Project illustration. Retain software notices and confirm artwork terms. |
| `examples/site/images/banner.svg` | Project illustration. Retain software notices and confirm artwork terms. |
| `examples/site/images/proximity.nifdi.svg` | Project illustration. Retain software notices and confirm artwork terms. |
| `examples/site/images/yard.svg` | Project illustration. Retain software notices and confirm artwork terms. |
| `examples/site/thumbs/01.jpg` | Notebook 01 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/02.jpg` | Notebook 02 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/03.jpg` | Notebook 03 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/04.jpg` | Notebook 04 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/05.jpg` | Notebook 05 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/06.jpg` | Notebook 06 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/07.jpg` | Notebook 07 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/08.jpg` | Notebook 08 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/09.jpg` | Notebook 09 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/10.jpg` | Notebook 10 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/11.jpg` | Notebook 11 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/12.jpg` | Notebook 12 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/13.jpg` | Notebook 13 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/14.jpg` | Notebook 14 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/15.jpg` | Notebook 15 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/16.jpg` | Notebook 16 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/17.jpg` | Notebook 17 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/18.jpg` | Notebook 18 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/19.jpg` | Notebook 19 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/20.jpg` | Notebook 20 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/21.jpg` | Notebook 21 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/22.jpg` | Notebook 22 preview. Review plotted input, map and font rights. |
| `examples/site/thumbs/23.jpg` | Notebook 23 preview. Review plotted input, map and font rights. |
| `web/public/gallery/borders.jpg` | Story preview for borders. Review underlying layers, map and font rights. |
| `web/public/gallery/conflation.jpg` | Story preview for conflation. Review underlying layers, map and font rights. |
| `web/public/gallery/districts.jpg` | Story preview for districts. Review underlying layers, map and font rights. |
| `web/public/gallery/fixtures-intro.jpg` | Story preview for fixtures. Review underlying layers, map and font rights. |
| `web/public/gallery/h3-fusion.jpg` | Story preview for h3-fusion. Review underlying layers, map and font rights. |
| `web/public/gallery/lineage.jpg` | Story preview for lineage. Review underlying layers, map and font rights. |
| `web/public/gallery/one-way-out.jpg` | Story preview for one-way-out. Review underlying layers, map and font rights. |
| `web/public/gallery/pdx-containment.jpg` | Story preview for pdx. Review underlying layers, map and font rights. |
| `web/public/gallery/pdx-cross-domain.jpg` | Story preview for pdx. Review underlying layers, map and font rights. |
| `web/public/gallery/pdx-parcels.jpg` | Story preview for pdx. Review underlying layers, map and font rights. |
| `web/public/gallery/pdx-transit.jpg` | Story preview for pdx. Review underlying layers, map and font rights. |
| `web/public/gallery/pdx-walkshed.jpg` | Story preview for pdx. Review underlying layers, map and font rights. |
| `web/public/gallery/trace.jpg` | Story preview for trace. Review underlying layers, map and font rights. |
| `web/public/gallery/warehouse.jpg` | Story preview for warehouse. Review underlying layers, map and font rights. |
| `web/public/inter.woff2` | Inter Latin variable font © The Inter Project Authors. Retain the [SIL Open Font License 1.1](../web/public/inter-LICENSE.txt). |
