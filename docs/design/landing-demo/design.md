# A map that builds a graph

## First visit

Show the answer to one question immediately. Which places in this neighbourhood are close to one another? Start with a polygon and run the same code that will handle the reader's next drawing. Keep both views on screen, with shared colours, an adjustable distance and a way to inspect an individual connection. Give the map and graph most of the first screen. Put reference material below them.

![Desktop with a completed selection](desktop.svg)

![Narrow screen while drawing](mobile.svg)

These early layout studies precede the worldwide search and layer controls. The data, timings and street patterns in the drawings are illustrative.

## Rendered examples

The [landing page](screenshots/home.png) and [Cypher export with Aura instructions](screenshots/aura.png) show the default 40 places in downtown Portland. Compare [Spatial](screenshots/spatial.png), [Network](screenshots/network.png) and [By type](screenshots/types.png) with the same polygon, a limit of 120 places and a 125 m distance threshold. Switching layouts leaves all 1,469 relationships in the database.

These captures use Overture Maps release `2026-12-16.0` and Protomaps basemaps with © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright). See [data sources and licensing](sources.md).

## Research and choices

- The [Quarto home](../../../examples/site/index.qmd) already ships the [Vite build](../../../web/README.md) at a relative URL. Give the demo a separate entry in the same build. Keep the full explorer, notebooks, gallery and Live Cypher accessible. Avoid starting the explorer's OPFS session or loading its story packs on the home page.
- The [browser bridge](../../../crates/relate-geo-web/README.md) supports both live Overture range reads and local GeoJSON. The [live tile reader](../../../web/src/landing/ingest.ts) requests only archive ranges covering the drawing. It feeds selected GeoJSON to the bridge. This bounds startup work for street data and covers address and land-use layers as well. Render Protomaps with MapLibre, sharing a north-up Web Mercator camera with the drawing overlay. Fall back to OpenStreetMap raster tiles without WebGL.
- [geo-enrich](../../../extensions/geo-enrich/README.md) offers distance, nearest neighbours, containment, H3 and mesh predicates. A distance self-join makes an immediately testable claim. Move the threshold and watch connections appear or disappear between the same points. Store the measured distance and show it on inspection. A nearest-neighbour join would connect distant points even in a sparse selection. For containment, offer a preset that pairs address points with building polygons.
- Use [NVL](https://neo4j.com/docs/nvl/current/) as in the existing graph view. Use the canvas renderer, no telemetry, distinct place colours, a legible layout and sparse text. Keep a text equivalent of the results.

## Implementation plan

1. Build a responsive home page with the split demo at the top, a small illustrated explanation of the concept and links into the existing site.
2. Load worldwide map tiles and request features for the opening polygon in Portland. Let the reader pan, draw a box by dragging or mark polygon corners and close the ring. Support cancel, reset and quick examples. Stack the two views on phones.
3. Warm both WASM modules in a dedicated worker. Filter points against the actual ring. Run geo-import on the selected GeoJSON in a fresh in-memory RelateDb, then geo-enrich with dwithin and distanceM. Read back Place nodes and NEAR relationships, including isolated places. Render counts from the store. Ignore superseded runs and release replaced stores.
4. Link selections across map, graph and detail. Explain the predicate in plain language and surface its Cypher. Provide explicit loading, empty, error and recovery states.
5. Exercise the built site at a nested path in a browser. Check both shape types, a concave area, empty results, repeated draws, changing distance, linked inspection, resizing and touch. Run the existing web checks and confirm the explorer still opens.

## Data and release notes

The search control accepts submitted place names via Nominatim or direct
latitude and longitude. City shortcuts contain coordinates only. Pan, zoom
and draw anywhere within Web Mercator. Stay within one side of the date line,
2 km per axis and three tiles per axis. Keep one Overture release per page
and reuse current-area features when changing an operation. Show the selected
and available counts and allow a larger graph in Layers. New requests cancel
prior downloads. A failed request offers retry and clears the previous graph.

Map data © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright), available under the [Open Database License 1.0](https://opendatacommons.org/licenses/odbl/1-0/). Keep the visible copyright link with the map. The Inter Latin variable font is bundled under the [SIL Open Font License](../../../web/public/inter-LICENSE.txt).

The project owner confirmed permission to use NVL in this integration.

## Layer and replay controls

Keep nearby places as the starting example. Both toolbar buttons open the same
panel over the map so people can see the graph respond while changing options.
The Example menu sets a complete combination of layers and processing. A manual
edit switches to Custom. The From and To controls govern pairwise joins. H3 and
mesh operations use From, while paths and travel areas use the street network.
See the [source notes](sources.md) for the inputs and the limits of these examples. The stop layer contains no timetable.

The [same recipe](../../../web/src/landing/recipe.ts) drives the worker and the
JavaScript and CLI examples in Show code. Live examples request the same release
and apply the same drawing, filters and limits. Embedded records preserve the
selected inputs if the archive is retired. Cypher writes the processed records
directly, with an optional step-by-step import for Aura. See the
[replay guide](../../../web/README.md#reproduce-a-selection).
 Import a polygon fragment when its
representative point is inside the selection and keep a segment when both endpoints are inside.
The map can therefore show parts of a footprint or line beyond the outline.
Automatic routing uses a central, well-connected origin and a reachable destination
chosen by hop count. Readers can select their own start and reachable end. The routing kernel optimises the path for distance or time.


| Try this | What to inspect |
| --- | --- |
| Nearest transit stops | Change the neighbour count. Each outgoing KNN relationship stores its rank and distance. |
| Addresses in buildings | Compare individual WITHIN relationships with the footprint on the map. |
| Buildings near green spaces | Toggle edge-to-edge measurement to compare it with centre distance. |
| H3 grid of places | Change resolution and inspect IN_CELL and ADJACENT relationships. |
| Street junction mesh | Compare the Delaunay or Voronoi neighbours with actual SEGMENT relationships. |
| Walking route | Choose two junctions, change travel mode or weight and inspect the ordered ROUTE_STEP relationships. |
| Five-minute walk | Compare a time budget with a distance budget. Pick the isochrone to see REACHABLE junctions. |
| Bike to a transit stop | Change the travel profile or add straight-line nearest neighbours for comparison. |

The processing controls also offer the eight topological predicates, polygon
overlap and boundary measurements, street snapping and network distance matrices.
Some combinations return no matches. For example, different point locations cannot
overlap like two polygons. The [enrichment](../../../extensions/geo-enrich/README.md)
and [routing](../../../extensions/geo-route/README.md) guides give the full semantics.

## Reading dense graphs

Use the map for exact geography. Paper keeps a little street detail, Minimal
quietens the background under busy overlays, and Night increases contrast.
The [basemap styles](../../../web/src/landing/basemap.ts) share the same camera
and marker palette. Hover a group in NVL to find all its members on the map.

The [overview](../../../web/src/landing/overview.ts) splits the longest axis
near a gap in the features. The canvas area and connection density determine
how many groups fit. Zoom reveals progressively smaller groups. Click a ring
to centre it and step to the next split. The number counts members and the
arcs show their proportions by category. The map and export always retain the
individual features.

- **Spatial** starts from north-up coordinates and separates overlapping marks.
- **Network** places connected features closer using a bounded set of springs.
- **By type** partitions by category first. With accelerated WebGL 2, NVL's
  force-directed layout uses `clusterBy`, weaker cross-group springs, and
  native outlines and halos. Uniform node colours within a group determine the halo.
  The software path packs groups into discs and draws tinted hulls beneath NVL.

Node radius reflects connection count within limits. Direction is preserved when
combining links between groups. Line weight reflects multiplicity, with priority
for routes. A spanning forest keeps connected components intact as the overview
hides redundant links. Selecting a feature lists every incident relationship.
Compare the view counts with the totals in the footer. Zoom and layout changes
do not rerun spatial queries or change those totals.
