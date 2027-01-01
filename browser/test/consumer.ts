import {review} from "./review.js";
import {projectionVisits} from "@johnymontana/spatially-relate/analysis";
// Compiled against the npm tarball and executed in a real dedicated worker.
import { type EnrichPredicate, commands, commandSpec, openSpatial, decodedRouter } from "@johnymontana/spatially-relate";
import { geoPackageLayers } from "@johnymontana/spatially-relate/bridge";
import { openZarr, sha256Verifier } from "@johnymontana/spatially-relate/zarr";
import { spatialOntology } from "@johnymontana/spatially-relate/ontology";

async function sample(path: string) {
  const res = await fetch("/fixtures/" + path);
  if (!res.ok) throw new Error(path);
  return new File([await res.blob()], path);
}

// These compile-time assertions must reject typos and flags from a
// different command even when consuming the published declarations.
async function typeChecks(store: Awaited<ReturnType<typeof openSpatial>>) {
  // @ts-expect-error Buffer requires a metric radius.
  store.deriveGeometry("buffer", { features: [] });
  // @ts-expect-error Each union member needs its own group.
  store.deriveGeometry("union", { features: [{id:"a",frame:"Lab",geom:"POINT(0 0)"}] });
  const predicate: EnrichPredicate = "coveredBy";
  store.run("geo-enrich", { from: "Item", to: "Zone", predicate });
  // @ts-expect-error Predicate names use the shared spelling.
  const badPredicate: EnrichPredicate = "covered_by";
  void badPredicate;
  // @ts-expect-error Missing the GeoJSON or other input
  store.run("geo-import", { label: "Place" });
  // @ts-expect-error Missing the CSV argument
  store.run("geo-route", { mode: "pairs" });
  // @ts-expect-error A request mode needs a JSON request
  store.run("geo-route", { mode: "match-track" });
  // @ts-expect-error Request modes do not create output files
  store.run("geo-route", { mode: "alternatives", request: "{}", out: "ignored" });
  // @ts-expect-error Supply only one origin selection
  store.run("geo-route", { mode: "isochrone", origin: "x", "origins-from": "A", bands: ["1"] });
  // @ts-expect-error Street cost cannot be used with a timetable
  store.run("geo-route", { mode: "transit", weight: "distance", "from-stop": "a", "to-stop": "b", depart: "08:00" });
  // @ts-expect-error Unknown options must not silently pass through a generic overload
  store.run("geo-route", { mode: "waypoints", request: "{}", wieght: "time" });
  const access = await store.run("geo-route", { mode: "access", request: "{}" });
  if (access.details.result.ok) access.details.result.links.map(link => link.status);
  // @ts-expect-error Access profiles belong inside the access request.
  store.run("geo-route", { mode: "access", profile: "drive", request: "{}" });
  // @ts-expect-error A route needs a supported mode
  store.run("geo-route", { mode: "path" });
  // @ts-expect-error A nearest-facility query requires facilities
  store.run("geo-route", { mode: "nearest-facility", "snap-label": "Shop" });
  // @ts-expect-error Export links or nodes, not both
  store.run("geo-export", { label: "Shop", "rel-type": "NEAR" });
  const exports = await store.run("geo-export", { label: "Shop" });
  exports.out.trim();
  const areas = await store.run("geo-route", { mode: "isochrone", origin: "a", bands: ["10"] });
  const polygon: "Polygon" | undefined = areas.out?.features[0]?.geometry.type;
  // @ts-expect-error A GeoJSON object is not a string
  areas.out?.trim();
  const alternatives = await store.run("geo-route", { mode: "alternatives", request: "{}" });
  const choices = alternatives.details.result;
  if (choices.ok) choices.routes.map(route => route.cost);
  else choices.leg.toFixed();
  const match = await store.run("geo-route", { mode: "match-track", request: "{}" });
  for (const part of match.details.result.parts) part.gaps.map(gap => gap.reason);
  const report = await store.run("geo-route", { mode: "pairs" }, "fromKey,toKey\na,b");
  switch (report.status) {
    case "complete": case "dry-run": report.details.paths.toFixed(); break;
    case "window": case "capacity": console.log(report.continuation); break;
    case "failed": console.error(report.message); break;
    default: { const exhaustive: never = report.status; return exhaustive; }
  }
  const unknown = report.details.extraMetric;
  if (typeof unknown === "number") console.log(unknown.toFixed());
  report.out?.features[0]?.properties.costS?.toFixed();
  const plan = await store.run("geo-route", { mode: "waypoints", request: '{"stops":["x","y"]}' });
  const journey = plan.details.result;
  if (journey.ok) console.log(journey.legs.map(leg => leg.geometry.type));
  else console.log(journey.reason, journey.leg, journey.stop);
  // @ts-expect-error Typo in a selected Overture path
  store.run("overture-to-graph", { theme: "places", field: ["names.prmary"] });
  // @ts-expect-error No native command with this name
  store.run("geo-exports");
  // @ts-expect-error Mode belongs to routing
  store.run("geo-import", { mode: "snap" });
  // @ts-expect-error Repeatable flags retain their CLI string values
  store.run("geo-route", { bands: [600] });
}

// Read a plane of a chunked array with the packed module. It needs no raster WASM.
async function zarrPlane() {
  const store = await openZarr(new URL("/fixtures/zarr/months.zarr", self.location.origin), { array: "tas" });
  // @ts-expect-error The store defines the grid size.
  void (() => store.slab({ select: { time: 0 }, band: { width: 1 } }));
  // @ts-expect-error Digests are text.
  void (() => sha256Verifier({ "tas/zarr.json": 1 }));
  const { band, pixels } = store.slab({ select: { time: 0 } });
  const { data } = await pixels.readWindow({ x: 11, y: 9, width: 2, height: 1 });
  return [band.width, band.height, band.units, ...data, store.usage.requests];
}

// The same cells under Zstandard and Blosc, and the decoder files that each store made the page load.
async function zarrCodecs() {
  const loaded = () => performance.getEntriesByType("resource").map(entry => new URL(entry.name).pathname)
    .flatMap(path => /\/(zstd|blosc)-[^/]*\.js$/.exec(path)?.[1] ?? []).sort();
  const out: unknown[] = [loaded()];
  for (const [version, array] of [[3, "zstd-checksum"], [2, "blosc-lz4-byte"], [2, "blosc-zlib-bit"],
    [2, "blosc-zstd-byte"]] as const) {
    // The preview server answers an unknown address with a page, so name the version.
    const store = await openZarr(new URL(`/fixtures/zarr/codecs-v${version}.zarr`, self.location.origin), { array, version });
    const { data } = await store.slab().pixels.readWindow({ x: 11, y: 9, width: 2, height: 1 });
    out.push([...data, loaded().join()]);
  }
  return out;
}

async function smoke() {
  if (typeof geoPackageLayers !== "function") throw Error("Missing bridge entry point");
  const uri = "opfs://package-smoke";
  const [store, other] = await Promise.all([openSpatial({ uri }), openSpatial()]);
  // Exercise actual packaged declarations and WASM inside the worker.
  const derived = other.deriveGeometry("clip", {
    features:[{id:"road",frame:"Lab",geom:"LINESTRING(-1 0,3 0)"}],
    masks:[{id:"mask",frame:"Lab",geom:"POLYGON((0 -1,2 -1,2 1,0 1,0 -1))"}]
  });
  if (derived.results[0].parts[0].lengthM !== 2) throw Error("Incorrect clipped length");
  const road = { frame: "Lab", geometry: { type: "LineString", coordinates: [[0,0],[1000,0]] } } as const;
  const cut = other.substring(road, 0.75, 0.25, "fraction");
  const points = other.project(road, [{ at: [250,4] }, { at: [750,-2] }], 10);
  if (projectionVisits(road,[250,4],points[0].candidates,{mode:"pick"}).active?.distanceM!==250 ||
      JSON.stringify(review())!==JSON.stringify([25,65,40,80,"within",true,30,30])) throw Error("Route analysis mismatch");
  const gap = other.substring({ frame: "Lab", geometry: { type: "MultiLineString",
    coordinates: [[[0,0],[10,0]], [[70,0],[80,0]]] } }, 8, 12);
  if (other.corridor(road, 100).frame !== "Lab" || cut.lengthM !== 500 || cut.direction !== -1 ||
      gap.parts.length !== 2 || points[0].candidates[0].offsetM !== 4 || points[1].candidates[0].offsetM !== -2) {
    throw Error("Worker line measures differ from the native fixture");
  }
  let invalid = false;
  try { other.substring(road, 0, 1001); } catch { invalid = true; }
  if (!invalid) throw Error("Accepted an invalid range");
  const buildings = await sample("downtown-buildings.geojson");
  const zoning = await sample("downtown-zoning.geojson");
  const abort = new AbortController();
  abort.abort();
  await store.run("geo-import", {label:"Building"}, buildings, {signal:abort.signal}).then(
    () => { throw Error("Cancelled import succeeded"); }, e => { if (e.name !== "AbortError") throw e; });
  const inspection = await store.run("geo-inspect", {}, buildings);
  if (!("headline" in inspection)) throw new Error("Expected a feature report");
  await store.run("geo-import", { label: "Building" }, buildings);
  await store.run("geo-import", { label: "Zone" }, zoning);
  const join = await store.run("geo-enrich", { from: "Building", to: "Zone", predicate: "within" });
  const csv = await store.run("geo-export", { label: "Building", format: "csv" });
  await store.close();

  const reopened = await openSpatial({ uri, readOnly: true });
  const graph = await reopened.query("MATCH (b:Building)-[:WITHIN]->(:Zone) RETURN count(b) AS n");
  await reopened.query("CREATE (:ReadOnlyViolation)").then(
    () => { throw new Error("Read-only OPFS store accepted a write"); },
    () => {},
  );
  const ontology = await reopened.getOntology();
  const summary = await reopened.run("geo-describe", { runs: 10 });
  await reopened.close();

  // A cancelled replacement must leave the last complete revision in OPFS.
  const managedUri = "opfs://package-partition";
  const owner = await openSpatial({uri:managedUri, ontology:false});
  const scope = {owner:"smoke", operation:"survey", partition:"east", version:"1",
    datasets:{buildings:"1"}, parameters:"reviewed", complete:true,
    fromCount:1, toCount:1, factCount:1, expectedRevision:0} as const;
  const labels = {from:"Source",to:"Target"};
  await owner.query("CREATE (:Source {key:'one'}),(:Target {key:'two'})");
  await owner.reconcile(labels, scope, [{from:"one",to:"two",predicate:"SURVEY"}]);
  const stop = new AbortController();
  await owner.reconcile(labels, {...scope,expectedRevision:1,fromCount:0,toCount:0,factCount:0}, [], {
    signal:stop.signal, onProgress:event => { if (event.phase === "decode") stop.abort(); }
  }).then(() => { throw Error("Cancelled replacement succeeded"); },
    e => { if (e.name !== "AbortError") throw e; });
  await owner.close();
  const saved = await openSpatial({uri:managedUri, readOnly:true});
  const current = await saved.query("MATCH ()-[r:GEO_ASSERTION]->() RETURN count(r) AS n");
  if (current.rows[0].n !== 1) throw Error("Cancelled replacement lost the prior revision");
  await saved.close();

  const isolated = await other.query("MATCH (n) RETURN count(n) AS n");
  // Vite serves these public files from the same origin as the worker.
  // Exercise browser fetch for both whole documents and ranged Parquet.
  const bbox = "-123,45,-122,46";
  const remote = new URL("/fixtures/downtown-buildings.geojson", self.location.origin);
  const report = await other.run("geo-inspect", { bbox }, remote);
  if (!("headline" in report)) throw new Error("Expected a URL report");
  const fetched = await other.run("geo-import", { label: "RemoteSite", bbox }, remote.href);
  const gpkg = await sample("adversarial/sites.gpkg");
  const layers = await other.layers(gpkg);
  const sites = await other.run("geo-import", { label: "Site", layer: "sites_utm" }, gpkg);
  const places = await other.run("overture-to-graph", { theme: "places" },
    await sample("overture/places/part-00000.parquet"));
  await other.run("osm-to-graph", {}, await sample("osm/contract.osm.pbf"));
  const editor = await other.router({ profile: "drive", "snap-mode": "edge" });
  try {
    const snapshot = decodedRouter(editor);
    if (snapshot.describe().snapMode !== "edge") throw Error("Wrong router snapshot");
    const abortSearch = new AbortController();
    abortSearch.abort();
    try {
      await editor.alternatives(["n1", "n3"], { signal: abortSearch.signal });
      throw Error("Unexpected search after cancellation");
    } catch (error) {
      if (!(error instanceof DOMException && error.name === "AbortError")) throw error;
    }
    const trip = editor.waypoints([[-122.6795,45.521],[-122.679,45.521],[-122.6785,45.521]]);
    if (!trip.ok || trip.legs.length !== 2 || Math.abs(trip.lengthM - 78) > 1) {
      throw Error("OSM partial street did not traverse the mandatory stop");
    }
    const forks = await editor.alternatives(["n1", "n3"], { count: 2, budget: 6 });
    if (!forks.ok || !forks.routes.length) throw Error("Expected an OSM path");
    const trace = await editor.matchTrack({ type: "LineString",
      coordinates: [[-122.6795,45.521],[-122.679,45.521],[-122.6785,45.521]] }, { radiusM: 10 });
    if (Math.abs(trace.lengthM - trip.lengthM) > 0.02) throw Error("Track and pins disagree");
  } finally { editor.free(); }
  const ranged = await other.run("overture-to-graph", { theme: "buildings", bbox },
    new URL("/fixtures/overture/buildings.parquet", self.location.origin));
  const route = await other.run("geo-route", {
    mode: "isochrone", origin: "-122.678,45.521", bands: ["150", "300"], "no-write": true,
  });
  const tables = {
    stops: "stop_id,stop_name,stop_lat,stop_lon\nS1,First,45.518,-122.677\nS2,Second,45.518,-122.678",
    routes: "route_id,route_short_name,route_type\nR1,Blue,3",
    trips: "route_id,service_id,trip_id\nR1,DAY,T1",
    stop_times: "trip_id,arrival_time,departure_time,stop_id,stop_sequence\nT1,08:00:00,08:00:00,S1,1\nT1,08:02:00,08:02:00,S2,2",
    calendar_dates: "service_id,date,exception_type\nDAY,20260112,1",
  };
  await other.run("gtfs-to-graph", { date: "20260112", "time-expanded": true },
    Object.entries(tables).map(([name, text]) => new File([text + "\n"], name + ".txt")));
  const stops = await other.query("MATCH (:StopTime)-[:AT]->(s:Stop) RETURN count(s) AS n");
  const regional = await openSpatial();
  const layersFor = (theme: string, types: string[]) => Promise.all(types.map(type =>
    sample(`overture/regional/${theme}/type=${type}/data.parquet`)));
  await regional.run("overture-to-graph", {theme:"base", type:["water","infrastructure"]},
    await layersFor("base", ["land_use","water","infrastructure"]));
  const streams = await regional.query("MATCH (w:Water {class:'stream'}) RETURN count(w) AS n");
  const walls = await regional.query("MATCH (w:Infrastructure {class:'retaining_wall'}) RETURN count(w) AS n");
  const excluded = await regional.query("MATCH (w:LandUse) RETURN count(w) AS n");
  if (streams.rows[0].n !== 1 || walls.rows[0].n !== 1 || excluded.rows[0].n !== 0) throw Error("Base selection failed");
  await regional.run("overture-to-graph", {theme:"buildings",type:["building","building_part"]},
    await layersFor("buildings",["building","building_part"]));
  const parts = await regional.query("MATCH (p:BuildingPart)-[:PART_OF]->(b:Building) RETURN p.geom AS part,b.geom AS parent");
  if (parts.rows.length !== 2 || parts.rows[0].part === parts.rows[0].parent) throw Error("Part join failed");
  await regional.run("overture-to-graph", {theme:"places",field:["names.primary","taxonomy.primary"],provenance:true},
    await sample("overture/regional/places/data.parquet"));
  const poi = (await regional.query("MATCH (p:Place) RETURN p.category AS kind, p.email AS email")).rows[0];
  if (poi.kind !== "cafe" || poi.email != null) throw Error("Field selection failed");
  await regional.run("overture-to-graph", {theme:"transportation",intervals:true},
    await layersFor("transportation",["segment","connector"]));
  const reverse = (await regional.query(
    "MATCH ()-[r:SEGMENT {key:'seg-oak/0/r'}]->() RETURN r.geom AS geom, r.roadIntervals AS evidence"
  )).rows[0];
  const evidence = JSON.parse(String(reverse.evidence));
  if (reverse.geom !== "LINESTRING(-122.679 45.521,-122.68 45.521)" ||
      evidence.units.width !== "m" || evidence.fields.speed[0].applies !== false ||
      evidence.fields.width[0].local[1] !== 0.25 || evidence.fields.roadFlags[0].local[0] !== 0.86) {
    throw Error("Directed intervals differ from CLI output");
  }
  await regional.run("osm-to-graph", {"way-tag":["surface","width"]},await sample("osm/contract.osm.pbf"));
  const audit = await regional.run("geo-describe", {"rel-type":"SEGMENT",field:["width","osm_surface"],"length-weighted":true});
  const fields = audit.details.coverage?.fields;
  if (fields?.width.known !== 4 || fields.osm_surface.known !== 6) throw Error("Road coverage failed");
  await regional.close();
  const zarr = await zarrPlane(), codecs = await zarrCodecs();
  const discovered = await other.refreshOntology({ exact: true });
  await other.close();
  return {
    commands: commands.length, positional: commandSpec("geo-import").positional,
    joined: join.relationshipsCreated, reopened: graph.rows[0].n, csv: csv.out.includes("Pioneer Tower"),
    fixture: spatialOntology("fixtures").id, profile: ontology?.id, runs: summary.details.runs,
    fetched: fetched.nodesCreated, ranged: ranged.nodesCreated, isolated: isolated.rows[0].n, layers: layers.length, sites: sites.nodesCreated,
    places: places.nodesCreated, bands: route.out?.features.length, stops: stops.rows[0].n,
    zarr, codecs, hasSite: Object.hasOwn(discovered.nodes as object, "Site"),
    hasZone: Object.hasOwn(discovered.nodes as object, "Zone"),
  };
}

smoke().then((value) => postMessage(value), (error) => postMessage({ error: String(error), stack: error.stack }));
