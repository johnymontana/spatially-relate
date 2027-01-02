// Graph Spec 2.0 definitions for docs/conventions.md. Properties are optional
// unless they identify a node. Source columns, the selected options, and the
// geometry kind determine what is present on one particular feature.
const field = (type) => (description) => ({ type, description });
const text = field("STRING");
const integer = field("INTEGER");
const real = field("FLOAT");
const flag = field("BOOLEAN");
const point = field("POINT");
const strings = field("LIST<STRING>");
const key = (description) => ({ ...text(description), key: true });

const name = text("Display name supplied by the source.");
const source = text("Dataset named by the first Overture source.");
const subtype = text("Feature subtype in the source classification.");
const population = integer("Population reported by the source.");
const lengthM = real("Length in metres along the line, including intermediate vertices.");
const distanceM = real("Separation in metres.");
const rank = integer("One-based order from the origin, nearest first.");
const sharedBoundaryM = real("Length of the shared polygon boundary in metres.");
const routeKey = text("Key of the corresponding GTFS Route.");
const directionId = integer("GTFS direction identifier for this route, if supplied.");
const depart = integer("Departure in seconds after service-day midnight. Can exceed 86,400.");
const arrive = integer("Arrival in seconds after service-day midnight. Can exceed 86,400.");
const snap = real("Distance in metres from the input coordinate to the network.");
const scoring = {
  profile: text("Access and speed model used for this result, e.g. walk, bike, drive or transit."),
  weight: text("Optimized quantity. Either distance, time or a custom arc property."),
  unit: { ...text("Unit of the optimized cost."), one_of: ["m", "s", "custom"] },
  cost: real("Path cost or band limit in the indicated unit. Excludes street snap offsets."),
  costS: real("Time cost in seconds when weight is time."),
  distanceM: real("Network distance in metres when weight is distance."),
};
const originKey = text("Key of the origin feature, junction or stop.");
const count = integer("Number of network vertices or transit stops in this result.");

const bbox = field("LIST<FLOAT>")("Bounds in x, y order. West, south, east, north in WGS 84, with west > east across the antimeridian. In a local frame, minX, minY, maxX, maxY in metres.");
export const geometry = {
  key: key("Stable identity within a label. The selected key column, a source id or a canonical feature hash with a duplicate suffix where needed."),
  loc: point("Representative point for indexing and proximity. A line midpoint or a polygon centroid with an interior fallback. WGS 84 unless frame is set."),
  geom: text("Full geometry in WKT. Longitude then latitude to seven decimals, or local metres to three. Exterior polygon rings run counterclockwise."),
  geomType: text("Geometry kind, e.g. Point, LineString, Polygon or MultiPolygon."),
  bbox,
  srid: integer("4326 for WGS 84. Absent in a local frame."),
  sourceSrid: integer("Original EPSG code when known and reprojected from a different CRS."),
  lengthM,
  areaM2: real("Polygon area in square metres, excluding holes."),
  perimeterM: real("Polygon perimeter in metres."),
  frame: text("Frame.key for local Cartesian coordinates in metres, SRID 7203. A label uses only one coordinate space."),
  floor: integer("Storey within a local frame. A connection between storeys is a graph edge."),
};

const feature = (description, properties = {}) => ({
  description, properties: { ...geometry, ...properties },
});
const object = (description, id, properties) => ({
  description, properties: { key: key(id), ...properties },
});
const value = {
  landValue: real("Value of the land."), improvementValue: real("Value of the buildings."),
  totalValue: real("Value of the whole parcel. Comparable only where valueKind and currency are the same."),
  valueKind: { ...text("What the values are."), one_of: ["market", "assessed", "taxable", "acquisition"] },
  valueYear: integer("Year the values are of."), marketValue: real("Market value, when the source gives it beside another kind."),
  currency: text("ISO 4217 code of the values."),
  taxAmount: real("Tax for taxYear."), taxYear: integer("Year of the tax."),
};
/** A parcel of parcel-to-graph. Area codes are properties that start with area. */
export const parcel = {
  parcelId: text("The land or tax office's own number."), country: text("Country code: us, ca or gb."),
  region: text("State, province or nation code."), jurisdiction: text("Code of the office that numbers the parcel. An area property says where the parcel lies."),
  source: text("Id of the source of the geometry."), rollYear: integer("Year of the tax roll."),
  address: text("Site address."), number: text("House number."), street: text("Street name."), unit: text("Unit."),
  locality: text("Town or city of the address."), postcode: text("Postal code."),
  useCode: text("The source's own use code."), useDesc: text("The source's words for the use."), useClass: text("Use in the classes that all sources share."),
  ...value,
  yearBuilt: integer("Year of construction."), ownerKind: { ...text("Kind of owner."), one_of: ["individual", "company", "government", "unknown"] },
  stackId: text("Names the parcels that share one footprint."), stackSize: integer("Parcels in the stack."),
  stackLead: flag("True for one parcel of each footprint. Filter on it to count or measure land once."),
  areaCounty: text("County code where the parcel lies."), areaPlace: text("City or town code where the parcel lies."),
  retrieved: text("Day the source was read."), releaseId: text("Release the parcel was imported from."),
};
export const osm = {
  name,
  amenity: text("OpenStreetMap amenity tag."),
  shop: text("OpenStreetMap shop tag."),
  tourism: text("OpenStreetMap tourism tag."),
  leisure: text("OpenStreetMap leisure tag."),
  office: text("OpenStreetMap office tag."),
  craft: text("OpenStreetMap craft tag."),
  healthcare: text("OpenStreetMap healthcare tag."),
};
const nameNorm = text("Normalized name used for cross-source comparison.");
const gpx = {
  name, kind: text("GPX record kind, such as track or waypoint."),
  type: text("GPX feature classification."), desc: text("Description in the GPX record."),
};
const zone = { zone: text("Zoning code."), desc: text("Zoning designation in words.") };

const lineage = {
  sourceId: text("Original Overture GERS id."),
  sourceVersion: integer("Version of this source feature."),
  sourceRelease: text("Resolved Overture release when known."),
  sourcesJson: text("JSON array of all source records, preserving source order."),
};
const baseLayer = description => feature(description, {
  ...lineage, name, source, subtype, class: text("Classification supplied by Overture Base."),
});

export const nodes = {
  Infrastructure: baseLayer("Overture infrastructure, including barriers and lift stations."),
  Water: baseLayer("Water body or waterway with its original line or footprint."),
  Land: baseLayer("Natural land feature from Overture Base."),
  LandCover: baseLayer("Observed surface cover. Holes are excluded from polygon areas."),
  LandUse: baseLayer("Human use of a land area, such as a parking lot."),
  BuildingPart: feature("One component of a building. A missing parent can be loaded later.", {
    ...lineage, buildingId: text("Source building ID referenced by the part."),
    height: real("Top of the part above ground in metres."),
    minHeight: real("Base of the part above ground in metres."),
    numFloors: integer("Floor count reported for this part."),
    roofShape: text("Reported roof shape."),
    roofMaterial: text("Reported roof material."),
    facadeMaterial: text("Reported facade material."),
  }),
  Feature: feature("Default geo-import label. A caller can choose another label and retain source attributes. Reserved names gain a src_ prefix. Nested structures can be stored as JSON strings.",
    Object.fromEntries(Array.from({ length: 16 }, (_, res) => [
      "h3r" + res, text("H3 index of the WGS 84 representative point at resolution " + res + "."),
    ]))),
  Frame: object("Local Cartesian coordinate system. Georeferenced frames can be exported as WGS 84 GeoJSON.", "Identifier referenced by a feature's frame property.", {
    name, unit: { ...text("Linear unit of this frame."), one_of: ["m"] },
    origin: point("Optional WGS 84 location of the local origin."),
    bearingDeg: real("Clockwise bearing in degrees from north of the local positive y axis."),
  }),
  GeoDerivation: object("Published generation of one complete derived partition.", "JSON tuple of owner, operation and partition.", {
    revision: integer("Revision to check before replacement. Invalidations also advance this number."),
    stale: flag("A direct dependency changed since the last publication."),
    descriptor: text("Canonical JSON recording source versions, operation settings and coverage."),
    dependencies: strings("Keys of directly upstream derivations."),
    facts: text("Canonical assertion snapshot used for the next replacement diff."),
  }),
  GeoImportRun: object("Audit record for a writing command. Per-batch commits survive a later failure or capacity stop. Read-only commands and dry runs create no record.", "Unique invocation id.", {
    tool: text("Name of the spatial extension that performed the writes."),
    toolVersion: text("Spatial package version."),
    hostVersion: text("Relate host version reported by the session."),
    status: { ...text("Final state. A window can be continued and a capacity stop can retain earlier batches."), one_of: ["complete", "window", "capacity", "failed"] },
    source: text("Input name, remote release or labels used by the command."),
    window: text("Description of the portion of the source processed."),
    args: text("JSON command envelope containing the positional inputs and flags."),
    written: integer("Rows accepted by the host, including merges of existing records."),
    nodesCreated: integer("New nodes reported by the host during the run."),
    relationshipsCreated: integer("New relationships reported by the host during the run."),
    propertiesSet: integer("Property writes reported by the host."),
    phases: text("Per-phase row counts and engine write counters encoded as JSON."),
    skipped: integer("Source records skipped during decoding or processing."),
    warnings: strings("First twenty diagnostics and an overflow count if more were issued."),
    nextOffset: integer("Cursor in the input unit of this command for the next window."),
    continuation: text("Command for the following window, including the cursor and flags."),
    startedAtMs: integer("Start time in milliseconds since the Unix epoch."),
    elapsedMs: integer("Elapsed time in milliseconds."),
    finishedAt: field("ZONED DATETIME")("Completion time assigned by the database."),
    message: text("Human-readable run summary."),
  }),
  Junction: feature("A street-network vertex. OSM identifiers start with n. Overture connector nodes also have the Connector label."),
  Connector: {
    ...feature("An Overture connector identified by its GERS id. Query Junction to traverse connectors and OSM junctions uniformly."),
    labels: { implied: ["Junction"] },
  },
  Segment: feature("Optional full Overture source line before splitting at connectors. Use directed SEGMENT relationships for routing.", {
    name, subtype, class: text("Road or transport class of the source line."),
  }),
  Address: feature("An Overture address point identified by its GERS id. Matching is exact. Coverage varies by country.", {
    ...lineage, source,
    number: text("House or building number, as text."),
    street: text("Street name."),
    unit: text("Unit, suite or apartment."),
    postcode: text("Postal code."),
    postalCity: text("City used for mail when it differs from the administrative locality."),
    country: text("ISO 3166-1 alpha-2 country code."),
    levels: strings("Administrative areas from the largest to the smallest, as the source orders them."),
    region: text("First administrative level when at least two are present."),
    locality: text("Last administrative level."),
    address: text("Number, street and unit on one line."),
  }),
  Place: feature("An Overture GERS place or tagged OpenStreetMap point. OSM tag keys vary by source.", {
    ...osm, ...lineage, source, nameNorm,
    category: text("Primary Overture category."),
    categoriesAlternate: strings("Additional category identifiers."),
    categoryHierarchy: strings("Classifications along the Overture taxonomy path."),
    basic_category: text("Coarse category used for grouping places."),
    address: text("Free-form address from the first address record."),
    locality: text("City or locality of the first address."),
    region: text("Region of the first address."),
    postcode: text("Postal code of the first address."),
    country: text("Country code of the first address."),
    brand: text("Primary brand name."),
    website: text("First listed website."),
    phone: text("First listed telephone number."),
    email: text("First listed email address."),
    confidence: real("Overture confidence score for this place."),
    operatingStatus: text("Reported operating status of this establishment."),
  }),
  Building: feature("A building footprint, keyed by source id or GERS id. The fixtures combine local GeoJSON and Overture buildings.", {
    ...lineage, name, source, subtype,
    id: text("Source feature id where also retained as an attribute."),
    class: text("Building use or classification."),
    floors: integer("Storey count in the local zoning example."),
    numFloors: integer("Overture floor count above ground."),
    numFloorsUnderground: integer("Overture underground floor count."),
    height: real("Building height in metres."),
    minHeight: real("Height of the bottom of the building above the ground in metres."),
    roofShape: text("Shape of the roof."),
    hasParts: flag("Source flag for constituent parts. Inspect incoming PART_OF links for loaded parts."),
    isUnderground: flag("Whether the building is below ground."),
  }),
  Division: feature("Administrative division. A polygon takes precedence over a label point. An ancestor outside the extract may have no geometry.", {
    name, subtype, source, population,
    class: text("Source administrative classification."),
    country: text("Country code."),
    region: text("Region code."),
    adminLevel: integer("Source administrative level."),
    parentDivisionId: text("GERS id of the direct parent, followed via PART_OF."),
    areaId: text("Identifier of the selected area geometry."),
    areaClass: text("Class of the selected division area."),
    isLand: flag("Whether the selected area represents land."),
    isTerritorial: flag("Whether the selected area represents a territory."),
    wikidata: text("Wikidata identifier associated with the division."),
    stub: flag("True for an ancestor created from hierarchy metadata without its own geometry."),
  }),
  H3Cell: object("Occupied H3 cell at one resolution. Multiple labels can share a cell for cross-dataset aggregation.", "Hexadecimal H3 cell index.", {
    res: integer("H3 resolution, 0 through 15."),
  }),
  Stop: feature("GTFS stop, platform, entrance or station. The key is the feed's stop_id.", {
    name, code: text("Passenger-facing stop code."), desc: text("Stop description."),
    platformCode: text("Platform identifier visible at a station."),
    zoneId: text("Fare zone identifier."),
    locationType: integer("GTFS location_type, with 0 for a stop or platform and 1 for a station."),
    wheelchairBoarding: integer("GTFS wheelchair boarding code."),
  }),
  Route: object("A GTFS service line. Computed paths have the separate RoutePath label.", "GTFS route_id.", {
    shortName: text("Short public route name or number."),
    longName: text("Full route name."),
    type: field("ANY")("GTFS route_type. Stored as an integer when parseable, otherwise as text."),
    agency: text("Operator of the service."),
  }),
  Trip: object("A vehicle run on the selected service day. Frequency trips expand to one run per departure.", "GTFS trip_id, with @HH:MM:SS for frequency departures.", {
    routeKey, directionId, serviceId: text("Service calendar id."), headsign: text("Destination display for this run."),
  }),
  StopTime: object("One scheduled call in a time-expanded GTFS timetable.", "Trip key and stop sequence separated by a slash.", {
    routeKey, tripKey: text("Key of the Trip making this call."), stopKey: text("Key of the Stop served."),
    seq: integer("Stop sequence on the trip."), arrivesS: arrive, departsS: depart,
  }),
  Isochrone: feature("Polygon approximating a reachability band around a snapped origin. A point inside the hull can require a longer walk to its entrance.", {
    ...scoring, originKey, nodes: count, originSnapM: snap,
    junctionKey: text("Network vertex used for the shortest-path search."),
    band: real("Inclusive cost threshold, expressed in unit."),
  }),
  RoutePath: feature("Computed street or transit path. Recalculation replaces the result for the same origin, destination and routing parameters.", {
    ...scoring, originKey, originSnapM: snap, destSnapM: snap, nodes: count,
    destKey: text("Destination key."), mode: text("Transit results carry the value transit."),
    departS: depart, arriveS: arrive, transfers: integer("Number of transfers on a transit journey."),
    legs: text("Transit ride and walk segments encoded as a JSON array."),
  }),

  // Domain labels used by the curated stores.
  Zone: feature("A zoning polygon in the Portland fixture.", zone),
  Zoning: feature("A zoning polygon in the README example.", zone),
  Poi: feature("A local CSV point of interest keyed by name.", { name, kind: text("Kind of landmark or amenity.") }),
  Parcel: feature("Tax lot from Metro RLIS, reprojected to WGS 84.", {
    TLID: text("Source tax lot identifier used as key."),
    LANDUSE: text("Land use code, e.g. COM for commercial property."),
    OWNERTYPE: text("Owner classification, e.g. PRIVATE or COUNTY."),
    YEARBUILT: integer("Reported year of construction. Exclude zeros when ranking buildings by age."),
    SITEADDR: text("Street address of the tax lot."),
    ASSESSVAL: real("Assessed property value in US dollars."),
    TOTALVAL: real("Total property value in US dollars."),
  }),
  Owner: object("The name that a land record gives as an owner, within one jurisdiction. Public releases hold none.", "owner/, the jurisdiction and a hash of the normalised name.", {
    name, kind: { ...text("Kind of owner."), one_of: ["individual", "company", "government", "unknown"] },
  }),
  Assessment: object("What one roll says of a parcel.", "Parcel key and roll year.", { year: integer("Roll year."), ...value }),
  Sale: object("The last sale that the source records for a parcel.", "Parcel key and the date, month or year of the sale.", {
    date: text("Date of the sale, when the source gives the day."), year: integer("Year of the sale."),
    month: integer("Month of the sale."), price: real("Price in the unit of currency."), currency: value.currency,
  }),
  Country: feature("Natural Earth country polygon at 1:110m scale.", {
    name, population, nameLong: text("Long country name."), continent: text("Continent."), subregion: text("Geographic subregion."),
    income: text("Income grouping."), gdpMd: integer("Estimated GDP in millions of US dollars."),
  }),
  Tract: feature("Multnomah County 2020 Census tract with two district assignments.", {
    name, population, GEOID: text("TIGER/Line geographic identifier."),
    landM2: integer("Land area from the census in square metres."), waterM2: integer("Water area from the census in square metres."),
    grown: text("District obtained by spatial region growing."), numbered: text("District obtained by ordering census identifiers."),
    seed: flag("Whether this tract seeded the grown plan."),
  }),
  Plan: object("One districting strategy used to group tracts.", "Tract property storing this plan's assignments.", {
    name, property: text("Assignment property on Tract."), keeps: text("Relationship type joining tracts within one district."),
    districts: integer("Target number of districts."), method: text("How tracts are assigned."),
  }),
  OsmPoi: feature("An OpenStreetMap place separated from the Overture Place label for record linkage.", { ...osm, nameNorm }),
  HazardZone: feature("CAL FIRE hazard polygon clipped to the study area.", {
    name, zone: text("Fire hazard severity description."), fhsz: integer("Source severity code."), responsibility: text("State or local responsibility area."),
  }),
  Pocket: feature("A group of streets with a single exit in the studied driving network.", {
    name, junctions: integer("Number of junctions behind the gate."), streets: integer("Distinct named streets within the pocket."),
    deadEnds: integer("Number of degree-one junctions."), streetM: real("Total street length including the gate, in metres."),
    farthestM: real("Greatest distance to the gate via streets, in metres."), gate: text("Key of the junction at the outside end."),
    gatePiece: text("Street piece whose loss cuts off these junctions."), gateClass: text("Road class of that piece."),
    gateLon: real("Gate midpoint longitude in degrees."), gateLat: real("Gate midpoint latitude in degrees."),
  }),
  Track: feature("Trimmed recorded GPS track represented as a line.", gpx),
  Fix: feature("An individual GPX waypoint used to reconstruct the drive.", {
    ...gpx, time: text("GPX timestamp with zone."), ele: real("Elevation in metres if supplied."),
  }),
  Room: feature("Warehouse floor-plan polygon in local metres.", { name, kind: text("Use of the room.") }),
  Waypoint: feature("Warehouse robot navigation vertex.", { kind: text("Vertex role, such as an aisle."), room: text("Containing room key.") }),
  Shelf: feature("Warehouse stock location.", { sku: text("Stock-keeping unit."), units: integer("Units stored.") }),
  Dock: feature("Loading dock in the warehouse.", { name }),
  Charger: feature("Robot charging point in the warehouse.", { name }),
};

const edge = (description, properties = {}) => ({ description, properties });
const turn = {
  key: text("OpenStreetMap relation id prefixed with r."),
  via: text("Key of the intermediate junction."),
  fromWay: text("Key of the incoming way."),
  toWay: text("Key of the outgoing way."),
  kind: text("Restriction tag, e.g. no_left_turn."),
};
const overlap = {
  sharedBoundaryM, distanceM,
  overlapAreaM2: real("Area shared by the polygons in square metres."),
  overlapFraction: real("Intersection area divided by the area of the source polygon."),
};
// User-selected --type names still use these conventions.
export const spatialMeasures = { ...overlap, rank };
const nameSim = real("Similarity of the two normalized names.");
const district = text("District identifier common to both tracts.");

export const relationships = {
  OWNED_BY: edge("Parcel to an owner that its source names. An absent link does not say that nobody owns the parcel.", {
    rank: integer("1 for the first owner the source names and 2 for the second."),
    mailing: text("Mailing address of the owner for this parcel."),
  }),
  HAS_ASSESSMENT: edge("Parcel to its assessment of one roll year."),
  HAS_SALE: edge("Parcel to a sale."),
  SEGMENT: edge("One traversable direction of a street piece. Reverse travel needs its own arc. Filter on foot, bike or car for a particular mode.", {
    key: text("Source key, piece number and f or r relative to digitized direction, separated by slashes."),
    sourceKey: text("OpenStreetMap way key or Overture segment GERS id."),
    sourceStart: real("Lower fraction along the original Overture segment."),
    sourceEnd: real("Upper fraction along the original Overture segment."),
    sourceDirection: text("Travel heading relative to the digitized segment."),
    roadIntervals: text("Versioned JSON with source rules and travel-relative fractions."),
    osm_surface: text("Original OSM road surface tag."),
    osm_width: text("Original OSM width tag including units."),
    osmWidthM: real("Width in metres for an unambiguous selected OSM tag."),
    osmLayer: integer("Stacking order from the OSM layer tag."),
    osmLanes: integer("Total lanes from an integer OSM lanes tag."),
    osmForwardLanes: integer("Lanes in digitization order."),
    osmBackwardLanes: integer("Lanes against digitization order."),
    lengthM, name, bbox,
    geom: text("LineString WKT oriented from the source junction to the destination."),
    class: text("Normalized road class used to estimate speed, e.g. residential or steps."),
    subtype: text("Transport subtype. Rail and water arcs have all three street access flags false."),
    highway: text("Original OpenStreetMap highway tag."),
    foot: flag("Permitted in this direction on foot."),
    bike: flag("Permitted in this direction by bicycle."),
    car: flag("Permitted in this direction by car."),
    oneway: flag("Source marks this street as one way for vehicles."),
    maxspeedKph: real("Posted speed limit in kilometres per hour."),
    roadSurface: text("Overture road surface for this stretch."),
    roadFlags: strings("Applicable Overture flags, e.g. is_bridge."),
  }),
  ENDPOINT: edge("Connector along the optional unsplit Overture segment.", {
    at: real("Fractional position along the source line from 0 to 1."),
  }),
  NO_TURN: edge("Prohibited turn via a junction. Stored for analysis and ignored by the current router.", turn),
  ONLY_TURN: edge("Only permitted turn via a junction. Stored for analysis and ignored by the current router.", turn),
  GEO_ASSERTION: edge("One owned occurrence of derived evidence. Check the corresponding GeoDerivation before use.", {
    key: text("Identity of the assertion including its scope, endpoints, predicate and occurrence."),
    scope: text("Key of the GeoDerivation managing the assertion."),
    predicate: text("Spatial or application relation asserted by this evidence."),
    occurrence: text("Stable disambiguator for repeated observations."),
    evidence: text("JSON supporting this assertion."),
  }),
  PART_OF: edge("Building part to referenced building, administrative child to parent, or GTFS platform to parent station."),
  TOUCHES: edge("Boundaries touch. Polygon joins may use a boundary tolerance in metres.", overlap),
  WITHIN: edge("Source geometry lies within the target. Follow this direction from a building to its zone.", overlap),
  CONTAINS: edge("The source contains the target, the inverse of WITHIN.", overlap),
  COVERED_BY: edge("Every point of the source lies on or inside the target, the inverse of COVERS.", overlap),
  COVERS: edge("Every point of the target lies on or inside the source.", overlap),
  INTERSECTS: edge("The two geometries have at least one point in common.", overlap),
  CROSSES: edge("The interiors cross at lower dimension than the larger geometry.", overlap),
  OVERLAPS: edge("Same-dimensional geometries share part of their interiors and each extends beyond the other.", overlap),
  EQUALS: edge("Topologically equal geometries, independent of vertex order.", overlap),
  NEAR: edge("Within a distance threshold or among the k nearest neighbours. Rank belongs to the directed nearest-neighbour result.", { distanceM, rank }),
  IN_CELL: edge("The representative point falls in the indicated H3 cell.", { res: integer("Cell resolution.") }),
  ADJACENT: edge("Adjacent occupied H3 cells in both directions, or neighbours in a Delaunay or Voronoi mesh.", { distanceM }),
  NEAREST_NODE: edge("Snap to a network vertex for this profile. Snap offsets are excluded from network costs.", {
    profile: scoring.profile, distanceM: real("Metres from the feature to the network."),
    alongM: real("Metres along the arc to the selected vertex."),
    segmentKey: text("Key of the selected arc."),
  }),
  NETWORK_DISTANCE: edge("Directed cell in a cost matrix between snapped features.", { ...scoring, rank }),
  NEAREST_FACILITY: edge("Cost of travelling from a snapped feature to a reachable facility.", { ...scoring, rank }),
  ROUTE_STEP: edge("Visit to a network vertex or stop. Order by seq to reconstruct a path, including repeated visits.", {
    seq: integer("Zero-based position in travel order."),
  }),
  REACHABLE: edge("Junction to the smallest band containing its network cost. Combine lower bands to count all reached junctions.", scoring),
  ISOCHRONE_OF: edge("Reachability polygon to its origin feature or junction."),
  NEXT_STOP: edge("Consecutive stops aggregated by route and direction across the service day.", {
    key: text("Composite of route, direction, origin and destination stop ids."),
    routeKey, directionId, trips: integer("Number of trips serving this ordered pair."),
    minSeconds: integer("Minimum journey time in seconds."), medianSeconds: integer("Median journey time in seconds."),
    headwaySeconds: integer("Median time between departures in seconds. Absent for fewer than two departures."),
    firstDepartsS: integer("First departure in seconds after service-day midnight."),
    lastDepartsS: integer("Last departure in seconds after service-day midnight."),
  }),
  WALK: edge("Walking access from a stop to a nearby network vertex.", { distanceM }),
  TRANSFER: edge("Permitted change between stops. A feed may specify a transfer at the same stop.", {
    distanceM, minTransferS: integer("Minimum change time in seconds. Zero for timed transfers."),
    source: { ...text("How the transfer was derived."), one_of: ["transfers.txt", "proximity"] },
  }),
  AT: edge("Scheduled call to its stop or warehouse waypoint."),
  RIDE: edge("Stay on the same vehicle to the next call.", { seconds: integer("Seconds from departure until arrival at the next call.") }),
  WAIT: edge("Next scheduled departure at the same stop.", { seconds: integer("Seconds between consecutive departures.") }),
  IN_WALKSHED: edge("Geometry inside a walking isochrone hull. The entrance can be farther away than the hull suggests."),
  LANE: edge("One permitted direction of travel between warehouse waypoints.", { key: text("Ordered waypoint pair separated by >."), lengthM }),
  NEAR_CHARGER: edge("Charging station within twelve metres of the shelf in the local plane.", { distanceM }),
  KEPT_GROWN: edge("Positive shared boundary internal to one grown district.", { district, sharedBoundaryM }),
  KEPT_NUMBERED: edge("Positive shared boundary internal to one numbered district.", { district, sharedBoundaryM }),
  CANDIDATE: edge("Nearby records considered for identity matching.", { distanceM, nameSim, passes: text("Rule passed before mutual-best selection.") }),
  SAME_AS: edge("Accepted mutual-best match between OpenStreetMap and Overture.", { distanceM, nameSim, rule: text("Matching rule that accepted this pair.") }),
  REVIEW: edge("Ambiguous pair left for a person to assess.", { distanceM, nameSim, reason: text("Reason that automatic matching did not settle the pair.") }),
  IN_ZONE: edge("Junction contained in a fire hazard polygon."),
  IN_POCKET: edge("Junction cut off by closure of the pocket's exit."),
  GATE: edge("Pocket to the exterior junction of its sole exit."),
  LEG: edge("One reconstructed portion of the GPS drive.", { seq: integer("Order along the recorded track.") }),
};
