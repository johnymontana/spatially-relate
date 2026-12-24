// Compiled against the npm tarball and executed in a real dedicated worker.
import { commands, commandSpec, openSpatial } from "@johnymontana/spatially-relate";
import { spatialOntology } from "@johnymontana/spatially-relate/ontology";

async function sample(path: string) {
  const res = await fetch("/fixtures/" + path);
  if (!res.ok) throw new Error(path);
  return new File([await res.blob()], path);
}

// These compile-time assertions must reject typos and flags from a
// different command even when consuming the published declarations.
function typeChecks(store: Awaited<ReturnType<typeof openSpatial>>) {
  // @ts-expect-error No native command with this name
  store.run("geo-exports");
  // @ts-expect-error Mode belongs to routing
  store.run("geo-import", { mode: "snap" });
  // @ts-expect-error Repeatable flags retain their CLI string values
  store.run("geo-route", { bands: [600] });
}

async function smoke() {
  const uri = "opfs://package-smoke";
  const [store, other] = await Promise.all([openSpatial({ uri }), openSpatial()]);
  const buildings = await sample("downtown-buildings.geojson");
  const zoning = await sample("downtown-zoning.geojson");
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
  const discovered = await other.refreshOntology({ exact: true });
  await other.close();
  return {
    commands: commands.length, positional: commandSpec("geo-import").positional,
    joined: join.relationshipsCreated, reopened: graph.rows[0].n, csv: csv.out.includes("Pioneer Tower"),
    fixture: spatialOntology("fixtures").id, profile: ontology?.id, runs: summary.details.runs,
    fetched: fetched.nodesCreated, ranged: ranged.nodesCreated, isolated: isolated.rows[0].n, layers: layers.length, sites: sites.nodesCreated,
    places: places.nodesCreated, bands: route.out?.features.length, stops: stops.rows[0].n,
    hasSite: Object.hasOwn(discovered.nodes as object, "Site"),
    hasZone: Object.hasOwn(discovered.nodes as object, "Zone"),
  };
}

smoke().then((value) => postMessage(value), (error) => postMessage({ error: String(error), stack: error.stack }));
