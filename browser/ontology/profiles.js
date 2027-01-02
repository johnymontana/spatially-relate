// Relationship triples identify *which* directed pairs each dataset
// supports. Labels not incident to an edge must be listed separately.
const streets = [["Junction", "SEGMENT", "Junction"]];
const overture = [
  ...streets,
  ["Connector", "SEGMENT", "Connector"],
  ["Division", "PART_OF", "Division"],
];
const transit = [
  ["Stop", "PART_OF", "Stop"],
  ["Stop", "NEXT_STOP", "Stop"],
  ["Stop", "TRANSFER", "Stop"],
  ["Stop", "WALK", "Junction"],
  ["StopTime", "AT", "Stop"],
  ["StopTime", "RIDE", "StopTime"],
  ["StopTime", "WAIT", "StopTime"],
];
const bands = [
  ["Junction", "REACHABLE", "Isochrone"],
  ["Isochrone", "ISOCHRONE_OF", "Junction"],
];
const topology = [
  "TOUCHES", "INTERSECTS", "OVERLAPS", "CROSSES", "WITHIN",
  "CONTAINS", "COVERS", "COVERED_BY", "EQUALS", "NEAR", "ADJACENT",
].map((type) => ["Feature", type, "Feature"]);
const lattice = ["H3Cell", "ADJACENT", "H3Cell"];
const profile = (name, description, labels = [], edges = []) => ({ name, description, labels, edges });

const commands = {
  "geo-inspect": profile("Inspect a source",
    "Read the schema, extent, CRS and example keys before import. The feature and frame definitions describe prospective output. Inspection leaves the database unchanged.",
    ["Feature", "Frame"]),
  "geo-import": profile("Feature import",
    "Import into Feature or a user-selected label. Repeating a key merges the feature. Use h3r0 through h3r15 for requested H3 resolutions in WGS 84.",
    ["Feature", "Frame", "GeoImportRun"]),
  "osm-to-graph": profile("OpenStreetMap",
    "OSM PBF junctions, legal directions by mode, optional tagged places and experimental turn restrictions.",
    ["Place", "GeoImportRun"], [
      ...streets,
      ["Junction", "NO_TURN", "Junction"],
      ["Junction", "ONLY_TURN", "Junction"],
    ]),
  "overture-to-graph": profile("Overture Maps",
    "Selected Base layers, places, addresses, buildings and parts, transportation and divisions. GERS ids are stable keys. Requested raw nested fields use raw_ prefixes.",
    ["Place", "Address", "Building", "Land", "LandUse", "LandCover", "Infrastructure", "Water", "GeoImportRun"],
    [...overture, ["BuildingPart", "PART_OF", "Building"], ["Connector", "ENDPOINT", "Segment"]]),
  "gtfs-to-graph": profile("GTFS service day",
    "Agency routes and trips, aggregate connections, optional walking access and a time-expanded timetable. Service-day times can continue past midnight.",
    ["Route", "Trip", "GeoImportRun"], transit),
  "parcel-to-graph": profile("Parcels",
    "Parcels of a published release. Owners, assessments and sales are written on request, and public releases name no owner.",
    ["Parcel", "GeoImportRun"], [
      ["Parcel", "OWNED_BY", "Owner"],
      ["Parcel", "HAS_ASSESSMENT", "Assessment"],
      ["Parcel", "HAS_SALE", "Sale"],
    ]),
  "geo-enrich": profile("Spatial relationships",
    "Feature stands for the chosen endpoint labels. Symmetric self-joins store one direction per pair by default. Match them undirected. Directed predicates follow the source-to-target order.",
    ["Frame", "GeoImportRun", "GeoDerivation"], [...topology, ["Feature", "GEO_ASSERTION", "Feature"], ["Feature", "IN_CELL", "H3Cell"], lattice]),
  "geo-route": profile("Network and transit routing",
    "Pairs, isochrones, snapping, matrix, nearest facility and earliest arrival. Feature and Junction stand for configurable input labels. Street costs run between snapped network vertices.",
    ["Frame", "GeoImportRun"], [
      ...streets, ...bands, ...transit,
      ["Feature", "NEAREST_NODE", "Junction"],
      ["Feature", "NETWORK_DISTANCE", "Feature"],
      ["Feature", "NEAREST_FACILITY", "Feature"],
      ["Isochrone", "ISOCHRONE_OF", "Feature"],
      ["RoutePath", "ROUTE_STEP", "Junction"],
      ["RoutePath", "ROUTE_STEP", "Stop"],
    ]),
  "geo-export": profile("Spatial export",
    "Read feature geometries or links without writing a run. GeoJSON needs WGS 84 or a georeferenced local frame. CSV preserves local WKT.",
    ["Feature", "Frame"], streets),
  "geo-describe": profile("Graph inventory",
    "Read label and relationship counts, extents, coordinate spaces and prior import runs without changing the graph.",
    ["Feature", "Frame", "GeoImportRun"], [...streets, ...topology]),
};

const stories = {
  fixtures: profile("Downtown fixtures",
    "Local buildings, zones and CSV points of interest alongside four synthetic Overture themes. Building links to Zone by containment.",
    ["Place", "Poi"], [...overture, ["Building", "WITHIN", "Zone"]]),
  pdx: profile("Downtown Portland",
    "Overture, TriMet GTFS and RLIS parcels. Walking bands around Pioneer Courthouse Square use seconds. IN_WALKSHED tests polygons while REACHABLE records actual junction costs.",
    ["Route", "Trip"], [
      ...overture, ...transit, ...bands,
      ["Place", "IN_WALKSHED", "Isochrone"],
      ["Building", "IN_WALKSHED", "Isochrone"],
      ["Parcel", "IN_WALKSHED", "Isochrone"],
      ["Parcel", "WITHIN", "Division"],
    ]),
  "pdx-raw": profile("Downtown Portland before enrichment",
    "The benchmark clone retains imported features, Overture street arcs, administrative and station hierarchies, transit schedules and walking access. It excludes geo-route and geo-enrich results and their run records.",
    ["Building", "Parcel", "Place", "Route", "Trip"], [...overture, ...transit]),
  "h3-fusion": profile("Portland H3 fusion",
    "Building footprints and places share a resolution-nine H3 lattice through their representative points.",
    [], [["Building", "IN_CELL", "H3Cell"], ["Place", "IN_CELL", "H3Cell"], lattice]),
  borders: profile("World borders",
    "Natural Earth countries linked where their polygons touch. Match TOUCHES undirected and use sharedBoundaryM to distinguish a shared line from a point.",
    [], [["Country", "TOUCHES", "Country"]]),
  districts: profile("Drawing districts",
    "Two alternative assignments of 2020 census tracts. A kept edge is a positive shared boundary in the same district of one plan.",
    ["Plan"], [
      ["Tract", "TOUCHES", "Tract"],
      ["Tract", "KEPT_GROWN", "Tract"],
      ["Tract", "KEPT_NUMBERED", "Tract"],
    ]),
  conflation: profile("Matching Portland places",
    "Compare named OpenStreetMap points to nearby Overture places, retaining candidates, accepted matches and ambiguous pairs separately.",
    [], [...streets, ...["CANDIDATE", "SAME_AS", "REVIEW"].map((t) => ["OsmPoi", t, "Place"])]),
  "one-way-out": profile("Single-exit streets",
    "Paradise, California. Each pocket lies behind a bridge in the studied street graph. CAL FIRE polygons classify junctions by fire hazard.",
    [], [...streets, ["Junction", "IN_ZONE", "HazardZone"], ["Junction", "IN_POCKET", "Pocket"], ["Pocket", "GATE", "Junction"]]),
  trace: profile("Reconstructed GPS drive",
    "Relate individual recorded fixes to the nearest drivable street in Berkeley. Follow LEG in sequence order to reconstruct the track.",
    [], [...streets, ["Fix", "NEAREST_NODE", "Junction"], ["Track", "LEG", "RoutePath"], ["RoutePath", "ROUTE_STEP", "Junction"]]),
  warehouse: profile("Warehouse robot navigation",
    "Local Cartesian metres in a single floor plan. Waypoints replace street junctions, LANE stores the network, and StopTime and RIDE encode robot schedules.",
    ["Frame"], [
      ["Waypoint", "LANE", "Waypoint"],
      ...["Waypoint", "Charger", "Shelf", "Dock"].map((label) => [label, "WITHIN", "Room"]),
      ...["Charger", "Shelf", "Dock"].map((label) => [label, "NEAREST_NODE", "Waypoint"]),
      ["Room", "TOUCHES", "Room"], ["Shelf", "NEAR_CHARGER", "Charger"],
      ["StopTime", "AT", "Waypoint"], ["StopTime", "RIDE", "StopTime"],
    ]),
};
for (const story of Object.values(stories)) story.labels.push("GeoImportRun");

function union(name, description, sources) {
  const definitions = Object.values(sources);
  return profile(name, description,
    definitions.flatMap((p) => p.labels), definitions.flatMap((p) => p.edges));
}

export const profiles = {
  ...commands, ...stories,
  workspace: union("Spatial workspace", "The ten spatial commands share a geometry convention. Feature stands for a caller-selected label.", commands),
  all: union("Spatially Relate", "Spatial command vocabulary and the example datasets. Endpoints are directed. Some relationship types join several pairs of labels.", {
    ...commands, ...stories, readme: profile("", "", [], [["Building", "WITHIN", "Zoning"]]),
  }),
};
