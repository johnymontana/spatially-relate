/** The store registry: every dataset the app can open.
 *
 * A curated store loads from a pack served at `stores/<id>/` (ADR 0016;
 * only the tiny fixtures pack is committed, the real ones are generated
 * by `examples/tools/build_data.sh`) into the OPFS database
 * `showcase-<id>`. The workspace is the visitor's own store: it starts
 * empty and holds whatever they import.
 */

export interface StoreSpec {
  /** Registry id: script path segment and OPFS name suffix. */
  id: string;
  title: string;
  /** One line on what the store holds, shown under the switcher. */
  blurb: string;
  /** Where the map starts when the store is selected. */
  center: [number, number];
  zoom: number;
  /** `curated` stores load from a replay script; the `workspace` is the
   * visitor's own. */
  kind: "curated" | "workspace";
  /** What a large pack loads when the store opens: labels, relationship
   * types or part ids. A small pack loads whole; everything else loads
   * when a story, a layer or a query asks for it. */
  initial?: string[];
  /** Loaded layers that still start hidden (dense ones that would bury
   * the rest). */
  hidden?: string[];
  /** The network the routing tools read, when it is not a street
   * network's `(:Junction)-[:SEGMENT]->` (a building's waypoints and
   * lanes). `speedMps` is the one speed a travel time is counted at,
   * where no travel profile applies. */
  network?: { nodeLabel: string; edgeType: string; speedMps?: number };
}

/** The visitor's own store. */
export const WORKSPACE = "workspace";

/** The store a first visit opens: the committed one, so it always loads. */
export const DEFAULT_STORE = "fixtures";

// The synthetic city is built locally with examples/tools/parcel_city.py.
export const parcelCityEnabled = import.meta.env?.VITE_PARCEL_CITY === "1";
const city: StoreSpec[] = [
  {
    id: "parcel-city",
    title: "Synthetic parcel city",
    blurb: "34 invented parcels across a county line, with neighbours linked by footprint.",
    center: [-87.495, 43.2025],
    zoom: 15.75,
    kind: "curated",
    hidden: ["r:TOUCHES"],
  },
];

export const STORES: StoreSpec[] = [
  ...(parcelCityEnabled ? city : []),
  {
    id: "pdx",
    title: "PDX knowledge graph",
    blurb:
      "Downtown Portland in one store: Overture places, buildings, divisions " +
      "and streets, tax parcels and a TriMet service day with a limited timetable.",
    center: [-122.67, 45.52],
    zoom: 13,
    kind: "curated",
    initial: ["Building", "Place", "Stop", "Isochrone", "Route", "GeoImportRun"],
    // Twenty thousand place points bury the rest of the first view.
    hidden: ["n:Place"],
  },
  {
    id: "h3-fusion",
    title: "H3 multi-dataset fusion",
    blurb:
      "Unrelated Overture themes compared on one hexagon lattice: the " +
      "schema-free fusion story.",
    center: [-122.67, 45.52],
    zoom: 13,
    kind: "curated",
  },
  {
    id: "fixtures",
    title: "Tiny fixtures",
    blurb:
      "The committed offline demo store: a handful of downtown buildings, " +
      "zones and POIs, built from fixtures/.",
    center: [-122.6785, 45.519],
    zoom: 15,
    kind: "curated",
    hidden: ["n:Division"],
  },
  {
    id: "borders",
    title: "Borders of the world",
    blurb:
      "Natural Earth's 177 countries and the 314 borders between them, as " +
      "relationships with the length each pair shares. Small, offline and " +
      "world-scale: on a globe, and as a graph.",
    center: [15, 25],
    zoom: 1.4,
    kind: "curated",
    hidden: ["r:TOUCHES"],
  },
  {
    id: "districts",
    title: "Drawing districts",
    blurb:
      "The 197 census tracts of Multnomah County, Oregon (2020 TIGER/Line), " +
      "the 510 boundaries they share, each tract's 2020 Census population, " +
      "and two plans of four districts stored as properties on the tracts.",
    center: [-122.375, 45.575],
    zoom: 9.05,
    kind: "curated",
    hidden: ["r:TOUCHES", "r:KEPT_GROWN", "r:KEPT_NUMBERED"],
  },
  {
    id: "conflation",
    title: "Same place, two names",
    blurb:
      "Nob Hill and the Pearl District in Portland from two sources: 818 " +
      "named OpenStreetMap points and 5,117 Overture places, the 22,696 " +
      "pairs within 50 m of each other, the 536 accepted as the same place " +
      "and the 59 left for a person.",
    center: [-122.69, 45.529],
    zoom: 13.8,
    kind: "curated",
    // The candidate pairs load when a step or a query names them; the
    // street network osm-to-graph brings with the points is not used.
    initial: ["OsmPoi", "Place", "SAME_AS", "REVIEW", "GeoImportRun"],
    hidden: ["n:Junction", "r:SEGMENT", "r:CANDIDATE"],
  },
  {
    id: "one-way-out",
    title: "One way out",
    blurb:
      "Paradise, California: the 3,517 junctions and 4,087 pieces of street a " +
      "car may use (OpenStreetMap, through osm-to-graph), CAL FIRE's fire " +
      "hazard zones, and a single-road closure study. Planning illustration only. " +
      "Do not use for evacuation.",
    center: [-121.605, 39.763],
    zoom: 11.45,
    kind: "curated",
    // Membership relationships would draw as a line from every junction to
    // its zone's or its pocket's middle.
    hidden: ["n:Junction", "n:Pocket", "r:IN_ZONE", "r:IN_POCKET", "r:GATE"],
  },
  {
    id: "trace",
    title: "A drive against the network",
    blurb:
      "One recorded drive through north Berkeley, California (an " +
      "OpenStreetMap public GPS trace): 497 fixes, each snapped to the " +
      "street network by geo-route, and the drive rebuilt as 64 routed legs.",
    center: [-122.278, 37.8835],
    zoom: 13.85,
    kind: "curated",
    hidden: ["n:Junction", "n:RoutePath", "r:NEAREST_NODE", "r:ROUTE_STEP", "r:LEG"],
  },
  {
    id: "warehouse",
    title: "A robot's building",
    blurb:
      "A synthetic warehouse in a local frame: metres from a corner of the " +
      "floor, not longitude and latitude. Rooms, shelves, a navigation " +
      "graph and a three-robot plan, drawn as a floor plan.",
    // A frame with no georeference is drawn as a plan on a blank sheet
    // (see frames.ts); the app fits to it once its extent is known.
    center: [0.00025, 0.00018],
    zoom: 18.5,
    kind: "curated",
    hidden: ["r:WITHIN", "r:NEAREST_NODE", "n:StopTime"],
    network: { nodeLabel: "Waypoint", edgeType: "LANE", speedMps: 1.2 },
  },
  {
    id: WORKSPACE,
    title: "My data",
    blurb:
      "Your own store, kept in this browser: drop a file on the map, pull " +
      "Overture for a drawn area, or import a URL.",
    center: [-122.677, 45.518],
    zoom: 13,
    kind: "workspace",
  },
];

export function storeById(id: string): StoreSpec | undefined {
  return STORES.find((s) => s.id === id);
}
