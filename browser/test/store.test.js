import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { commandSpec, commands, openSpatial, spatialOntology } from "../index.js";

const assets = {
  relateWasm: readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
  spatialWasm: readFileSync(new URL("../generated/relate_geo_web_bg.wasm", import.meta.url)),
};
const fixtures = new URL("../../fixtures/", import.meta.url);
const pack = new URL("../../web/public/stores/fixtures/", import.meta.url);
const file = name => new File([readFileSync(new URL(name, fixtures))], name);
const theme = (name) => readdirSync(new URL("overture/" + name, fixtures), { recursive: true })
  .filter(path => path.endsWith(".parquet")).map(path => file("overture/" + name + "/" + path));

async function open(t, options) {
  const store = await openSpatial({ ...assets, ...options });
  t.after(() => store.close());
  return store;
}

async function run(store, command, flags, input) {
  const summary = await store.run(command, flags, input);
  assert.equal(summary.ontologyWarning, undefined);
  assert.equal(summary.tool, command);
  return summary;
}

test("the public command and flag table tracks the shared manifests", () => {
  const extensions = new URL("../../extensions/", import.meta.url);
  // The native commands that browser/scripts/build.mjs leaves out.
  const native = ["geo-analyze", "parcel-to-graph"];
  assert.deepEqual([...commands].sort(), readdirSync(extensions).filter(name => !native.includes(name)).sort());
  for (const name of commands) {
    const spec = JSON.parse(readFileSync(new URL(name + "/package/extension.json", extensions)));
    const controls = ["geo-import", "osm-to-graph", "gtfs-to-graph", "overture-to-graph"].includes(name)
      ? ["plan", "max-transfer-bytes", "max-decoded-bytes", "max-features"] : [];
    assert.deepEqual(commandSpec(name).flags, spec.flags.filter(f => !controls.includes(f.name)));
    assert.equal(commandSpec(name).positional, spec.positional?.name ?? null);
  }
});

test("independent databases, ordered jobs, error recovery and lifetime", async (t) => {
  const [a, b] = await Promise.all([open(t), open(t)]);
  assert.ok((await a.getOntology()).nodes.Feature);
  const source = file("downtown-buildings.geojson");
  const [first, second] = await Promise.all([
    a.run("geo-import", { label: "Test", limit: 2 }, source),
    a.run("geo-import", { label: "Test", offset: 2 }, source),
  ]);
  assert.equal(first.nextOffset, 2);
  assert.equal(second.nodesCreated, 2);
  await assert.rejects(a.run("geo-import", { "no-index": true }, source), /unknown flag/);
  await assert.rejects(a.run("geo-import", { limit: 0.5 }, source), /integer/);
  await assert.rejects(a.run("geo-import", {}, file("osm/contract.osm.pbf")), /osm-to-graph/);
  await assert.rejects(a.run("geo-import", {}, "https://username@example.com/test"), /credentials/);
  await assert.rejects(a.run("geo-route", { mode: "pairs", pairs: "path.csv" }), /CSV/);
  await assert.rejects(a.run("geo-export", { label: "Test", where: "n.x = 1; DELETE n" }));
  assert.equal((await a.query("MATCH (n:Test) RETURN count(n) AS n")).rows[0].n, 4);
  assert.equal((await b.query("MATCH (n) RETURN count(n) AS n")).rows[0].n, 0);
  assert.equal((await a.getOntology()).nodes.Test.properties.loc.type, "POINT");
  const borrowed = await openSpatial({ db: a.db });
  await borrowed.close();
  const final = a.query("RETURN $n AS value", { n: 7 });
  await a.close();
  assert.equal((await final).rows[0].value, 7);
  await assert.rejects(a.query("RETURN 1"), /closed/);
});

test("automatic discovery never replaces the user's ontology", async (t) => {
  const store = await open(t);
  const custom = { schema: spatialOntology().schema, id: "user", version: "1" };
  await store.query("CALL db.ontology.set($doc)", { doc: JSON.stringify(custom) });
  await run(store, "geo-import", { label: "Building" }, file("downtown-buildings.geojson"));
  assert.equal((await store.refreshOntology()).id, "user");
  assert.equal((await store.getOntology()).id, "user");
  const manual = await open(t, { ontology: false });
  assert.equal(await manual.getOntology(), null);
  await manual.query("CREATE (:Box {n: 1})");
  assert.equal((await manual.refreshOntology()).nodes.Box.properties.n.type, "INTEGER");
});

// Compare exact WKT, keys, property names, points and directed relationships.
// Native and WASM floating-point geodesic measurements can differ slightly.
function equivalent(actual, expected, where) {
  if (typeof expected === "number" && typeof actual === "number") {
    assert.ok(Math.abs(expected - actual) <= Math.max(1, Math.abs(expected)) * 1e-8,
      where + ": " + actual + " vs " + expected);
  } else if (typeof expected === "object" && expected !== null) {
    assert.deepEqual(Object.keys(actual).sort(), Object.keys(expected).sort(), where);
    for (const key of Object.keys(expected)) equivalent(actual[key], expected[key], where + "." + key);
  } else assert.equal(actual, expected, where);
}

test("rebuild the native fixtures store in WASM and compare every feature and edge", async (t) => {
  const store = await open(t);
  for (const name of ["places", "buildings", "divisions", "transportation"]) {
    const input = name === "buildings" ? file("overture/buildings.parquet") : theme(name);
    await run(store, "overture-to-graph", { theme: name }, input);
  }
  const inspection = await store.run("geo-inspect", { full: true }, file("downtown-buildings.geojson"));
  assert.ok(inspection.headline);
  await run(store, "geo-import", { label: "Building" }, file("downtown-buildings.geojson"));
  await run(store, "geo-import", { label: "Zone" }, file("downtown-zoning.geojson"));
  await run(store, "geo-import", { label: "Poi", key: "name" }, file("downtown-pois.csv"));
  const join = { from: "Building", to: "Zone", predicate: "within" };
  assert.equal((await run(store, "geo-enrich", { ...join, "dry-run": true })).recorded, false);
  assert.equal((await run(store, "geo-enrich", join)).relationshipsCreated, 6);
  const exported = await run(store, "geo-export", { label: "Building", out: "buildings.geojson" });
  assert.equal(JSON.parse(exported.out).features.length, 10);
  assert.equal(exported.details.bytes, new TextEncoder().encode(exported.out).length);
  assert.equal(exported.recorded, false);
  const description = await run(store, "geo-describe", { runs: 100 });
  assert.equal(description.details.runs.length, 8);
  const manifest = JSON.parse(readFileSync(new URL("manifest.json", pack)));
  const total = async (query) => (await store.query(query + " RETURN count(*) AS n")).rows[0].n;
  assert.equal(await total("MATCH (n)"), manifest.nodes);
  assert.equal(await total("MATCH ()-[r]->()"), manifest.relationships);
  for (const part of manifest.parts) {
    const expected = readFileSync(new URL(part.file, pack), "utf8").trim().split("\n").map(JSON.parse);
    if (part.kind === "node") {
      if (part.labels.includes("GeoImportRun")) continue; // host, run IDs, times, source paths differ
      const { rows } = await store.query("MATCH (n:" + part.labels.join(":") + ") RETURN properties(n) AS p");
      const byKey = new Map(rows.map(({p}) => [p.key, p]));
      assert.equal(byKey.size, expected.length);
      for (const item of expected) {
        const node = byKey.get(item.key);
        if (node.loc) {
          assert.equal(node.loc.srid, 4326);
          node.loc = [node.loc.longitude, node.loc.latitude];
        }
        equivalent(node, item, part.id + "." + item.key);
      }
    } else {
      const { rows } = await store.query("MATCH (a:" + part.from + ")-[r:" + part.type + "]->(b:" +
        part.to + ") RETURN a.key AS a, b.key AS b, properties(r) AS p");
      const order = (a, b) => (a.a + "/" + a.b).localeCompare(b.a + "/" + b.b);
      equivalent(rows.sort(order), expected.sort(order), part.id);
    }
  }
});

test("GeoPackage layers, feature collections, shapefile sidecars and local coordinates", async (t) => {
  const store = await open(t);
  const gpkg = file("adversarial/sites.gpkg");
  assert.deepEqual((await store.layers(gpkg)).map(x => x.name), ["sites", "sites_utm"]);
  assert.equal((await run(store, "geo-import", { layer: "sites_utm", label: "Projected" }, gpkg)).nodesCreated, 5);
  const shp = ["shp", "prj", "dbf", "shx"].map(ext => file("adversarial/utm10n-esri-prj." + ext));
  assert.equal((await run(store, "geo-import", { label: "Shaped" }, shp)).nodesCreated, 5);
  for (const source of ["sites.fgb", "paused-track.gpx", "places.parquet"]) {
    const summary = await run(store, "geo-import", { limit: 2 }, file("adversarial/" + source));
    assert.ok(summary.rowsSent > 0);
  }
  const local = { name: "waypoints.csv", bytes: new TextEncoder().encode("id,x,y\nw1,2,3\nw2,8,5\n") };
  await run(store, "geo-import", { label: "Waypoint", key: "id", frame: "Lab", "lon-column": "x", "lat-column": "y" }, local);
  const csv = await run(store, "geo-export", { label: "Waypoint", format: "csv" });
  assert.match(csv.out, /POINT\(2 3\)/);
  await assert.rejects(store.run("geo-export", { label: "Waypoint", format: "geojson" }), /frame/);
});

test("street routing, multiple bands, in-memory pairs, closures and transit", async (t) => {
  const store = await open(t);
  const osm = file("osm/contract.osm.pbf");
  await run(store, "osm-to-graph", { pois: true, "turn-restrictions": true }, osm);
  const router = await store.router({ profile: "walk" });
  try {
    assert.ok(JSON.parse(router.describe()).arcs > 0);
    assert.ok(JSON.parse(router.close(-122.678, 45.521)).closed.length);
    assert.equal(JSON.parse(router.reopen()).closed.length, 0);
  } finally { router.free(); }
  const walk = await run(store, "geo-route", { mode: "isochrone", origin: "-122.678,45.521",
    bands: ["150", "300"], "no-write": true });
  assert.equal(walk.out.features.length, 2);
  assert.equal(walk.recorded, false);
  await run(store, "geo-route", { mode: "pairs", steps: true },
    "fromLon,fromLat,toLon,toLat\n-122.680,45.521,-122.676,45.521\n");
  const feed = Object.entries({
    stops: "stop_id,stop_name,stop_lat,stop_lon\nS1,First,45.518,-122.677\nS2,Second,45.518,-122.678",
    routes: "route_id,route_short_name,route_long_name,route_type\nR1,1,Blue,3",
    trips: "route_id,service_id,trip_id\nR1,WKDY,T1",
    stop_times: "trip_id,arrival_time,departure_time,stop_id,stop_sequence\nT1,08:00:00,08:00:00,S1,1\nT1,08:02:00,08:02:00,S2,2",
    calendar_dates: "service_id,date,exception_type\nWKDY,20260112,1",
  }).map(([name, content]) => new File([content + "\n"], name + ".txt"));
  assert.equal((await store.run("geo-inspect", {}, feed)).stops, 2);
  await run(store, "gtfs-to-graph", { date: "20260112", "time-expanded": true, "transfer-m": 0 }, feed);
  await run(store, "geo-route", { mode: "transit", "from-stop": "S1", "to-stop": "S2", depart: "07:59" });
  const { rows } = await store.query("MATCH (n:RoutePath {mode:'transit'}) RETURN n.arriveS AS arrival");
  assert.equal(rows[0].arrival, 8 * 3600 + 120);
});

test("strict import records the committed prefix and a retry merges it without duplicates", async (t) => {
  const store = await open(t);
  const source = file("adversarial/one-bad-feature.geojson");
  const sites = async () => (await store.query("MATCH (s:Site) RETURN s.key AS key ORDER BY key"))
    .rows.map(row => row.key);
  const audit = async () => (await store.query(
    "MATCH (r:GeoImportRun {tool: 'geo-import'}) " +
    "RETURN r.status AS status, r.written AS written, r.skipped AS skipped ORDER BY status"
  )).rows;

  await assert.rejects(store.run("geo-import", { label: "Site", strict: true }, source),
    /feature 2.*--strict/);
  assert.deepEqual(await sites(), ["good-1"]);
  const failed = { status: "failed", written: 1, skipped: 0 };
  assert.deepEqual(await audit(), [failed]);
  assert.ok((await store.refreshOntology()).nodes.Site);

  const retry = await run(store, "geo-import", { label: "Site" }, source);
  assert.equal(retry.nodesCreated, 2);
  assert.equal(retry.skipped, 1);
  assert.match(retry.warnings[0], /feature 2/);
  assert.deepEqual(await sites(), ["good-1", "good-2", "good-3"]);
  assert.deepEqual(await audit(), [{ status: "complete", written: 3, skipped: 1 }, failed]);
});

test("a metadata error after a committed import can be retried independently", async (t) => {
  const store = await open(t);
  const execute = store.db.execute.bind(store.db);
  const fault = t.mock.method(store.db, "execute", (statement, ...args) => {
    if (statement.includes("db.ontology.set")) return JSON.stringify({ error: "metadata unavailable" });
    return execute(statement, ...args);
  });
  const imported = await store.run("geo-import", { label: "Tower" }, file("downtown-buildings.geojson"));
  fault.mock.restore();
  assert.equal(imported.recorded, true);
  assert.equal(imported.nodesCreated, 4);
  assert.match(imported.ontologyWarning, /metadata unavailable/);
  assert.equal((await store.getOntology()).nodes.Tower, undefined);
  assert.ok((await store.refreshOntology()).nodes.Tower);
  assert.equal((await store.query("MATCH (t:Tower) RETURN count(t) AS n")).rows[0].n, 4);
  assert.equal((await store.query("MATCH (r:GeoImportRun) RETURN count(r) AS n")).rows[0].n, 1);
});

test("read-only stores reject data and metadata writes while permitting inspection", async (t) => {
  const store = await open(t, { readOnly: true });
  const source = file("downtown-buildings.geojson");
  await assert.rejects(store.query("CREATE (:Building)"), /read-only/i);
  await assert.rejects(store.run("geo-import", { label: "Building" }, source), /read-only/i);
  await assert.rejects(store.refreshOntology(), /read-only/i);
  assert.equal(await store.getOntology(), null);
  assert.equal((await store.query("MATCH (n) RETURN count(n) AS n")).rows[0].n, 0);
  assert.ok((await store.run("geo-inspect", {}, source)).headline);
});

test("corrupt files and duplicate upload paths leave the database usable", async (t) => {
  const store = await open(t);
  for (const [name, error] of [["bad.gpkg", /GeoPackage/], ["bad.pbf", /cannot read the in-memory extract/], ["bad.zip", /GTFS/]]) {
    await assert.rejects(store.run("geo-inspect", {}, new File(["invalid"], name)), error);
  }
  const source = file("downtown-pois.csv");
  await assert.rejects(store.run("geo-import", {}, [source, source]), /duplicate upload name/);
  assert.equal((await store.query("MATCH (n) RETURN count(n) AS n")).rows[0].n, 0);
  assert.equal((await run(store, "geo-import", { label: "Poi" }, source)).nodesCreated, 4);
});

test("filtered self-joins canonicalize only after checking both orientations", async t => {
  const graph = await open(t, { ontology: false });
  const csv = "id,lon,lat\nZ,0.0005,0\nA,0,0\nM,0.0002,0\n";
  await run(graph, "geo-import", { key: "id", label: "Site" }, new File([csv], "sites.csv"));
  const flags = { from: "Site", predicate: "dwithin", "distance-m": 100 };
  const preview = async filter => (await run(graph, "geo-enrich", {
    ...flags, ...filter, "dry-run": true,
  })).details.samplePairs;
  for (const selection of [
    {}, { "from-where": "n.key = 'A'" }, { "from-where": "n.key = 'Z'" },
    { "to-where": "n.key = 'A'" },
    { "from-where": "n.key = 'Z'", "to-where": "n.key = 'A'" },
    { "from-where": "n.key <> 'A'", "to-where": "n.key <> 'Z'" },
    { bbox: "0.0004,-0.001,0.0006,0.001" },
  ]) {
    const directed = await preview({ ...selection, directed: true });
    const expected = new Set(directed.map(pair => pair.sort().join("-")));
    const actual = await preview(selection);
    assert.deepEqual(actual.map(pair => pair.join("-")).sort(), [...expected].sort());
  }
  assert.deepEqual(await preview({ "from-where": "n.key = 'Z'", "to-where": "n.key = 'A'" }), [["A", "Z"]]);
  const query = "MATCH (a)-[:NEAR]->(b) RETURN a.key AS a, b.key AS b ORDER BY a, b";
  assert.deepEqual((await graph.query(query)).rows, []);
  const window = { ...flags, "from-where": "n.key <> 'A'", "from-limit": 1 };
  const first = await run(graph, "geo-enrich", window);
  assert.equal(first.status, "window");
  const next = { ...window, "from-cursor": first.nextOffset };
  const second = await run(graph, "geo-enrich", next);
  assert.equal(first.details.pairs + second.details.pairs, 3);
  assert.equal((await run(graph, "geo-enrich", next)).relationshipsCreated, 0);
  assert.deepEqual((await graph.query(query)).rows, [
    { a: "A", b: "M" }, { a: "A", b: "Z" }, { a: "M", b: "Z" },
  ]);
});

test("a reverse-only polygon match measures overlap from the canonical start", async t => {
  const graph = await open(t, { ontology: false });
  await graph.query("CREATE (:Zone {key:'Z', geom:'POLYGON((0 0,2 0,2 2,0 2,0 0))'}), " +
    "(:Zone {key:'A', geom:'POLYGON((0 0,1 0,1 1,0 1,0 0))'})");
  const result = await run(graph, "geo-enrich", {
    from: "Zone", predicate: "intersects", "from-where": "n.key = 'Z'", props: ["overlapFraction"],
  });
  assert.equal(result.relationshipsCreated, 1);
  const { rows } = await graph.query(
    "MATCH (a)-[r:INTERSECTS]->(b) RETURN a.key AS a, b.key AS b, r.overlapFraction AS fraction"
  );
  assert.deepEqual([rows[0].a, rows[0].b], ["A", "Z"]);
  assert.ok(Math.abs(rows[0].fraction - 1) < 1e-7);
});

test("antimeridian containment and distance agree across WKT, split GeoJSON and export", async t => {
  const graph = await open(t, { ontology: false });
  const load = (label, input) => run(graph, "geo-import", { label, key: "id" }, input);
  await load("Site", file("antimeridian.csv"));
  await load("Cut", file("antimeridian-cut.geojson"));
  const { out } = await run(graph, "geo-export", { label: "Site", format: "geojson", where: "n.key = 'zone'" });
  assert.equal(JSON.parse(out).features[0].geometry.type, "MultiPolygon");
  await load("Back", new File([out], "back.geojson"));
  const preview = async flags => (await run(graph, "geo-enrich", { ...flags, "dry-run": true })).details.samplePairs;
  const points = "n.key IN ['east','west','zero','plus','minus']";
  const zone = "n.key = 'zone'";
  const expected = ["east", "minus", "plus", "west"].map(key => [key, "zone"]);
  for (const target of ["Site", "Cut", "Back"]) {
    const within = { from: "Site", to: target, predicate: "within", "from-where": points, "to-where": zone };
    assert.deepEqual((await preview(within)).sort(), expected);
    assert.deepEqual((await preview({ ...within, bbox: "179,-1,-179,1" })).sort(), expected);
    const covers = { from: target, to: "Site", predicate: "covers", "from-where": zone, "to-where": points };
    assert.deepEqual((await preview(covers)).map(([a, b]) => [b, a]).sort(), expected);
    await run(graph, "geo-enrich", within);
    await run(graph, "geo-enrich", covers);
    const { rows } = await graph.query("MATCH (a:Site)-[:WITHIN]->(b:" + target +
      ")-[:COVERS]->(a) RETURN a.key AS a, b.key AS b ORDER BY a.key");
    assert.deepEqual(rows.map(({ a, b }) => [a, b]), expected);
  }
  for (const [a, b] of [["pin", "track"], ["track", "pin"]]) {
    const flags = { from: "Site", predicate: "dwithin", "distance-m": 100, geometry: true,
      directed: true, props: ["distanceM"], "from-where": "n.key = '" + a + "'", "to-where": "n.key = '" + b + "'" };
    assert.deepEqual(await preview({ ...flags, "distance-m": 10 }), []);
    assert.deepEqual(await preview(flags), [[a, b]]);
    await run(graph, "geo-enrich", flags);
  }
  const near = await graph.query("MATCH (a)-[r:NEAR]->(b) RETURN a.key AS a, b.key AS b, r.distanceM AS m ORDER BY a.key");
  assert.deepEqual(near.rows.map(({ a, b }) => [a, b]), [["pin", "track"], ["track", "pin"]]);
  for (const { m } of near.rows) assert.ok(Math.abs(m - 22.263898) < 0.001);
});

// The native suite expects the same pairs and lengths from this fixture.
test("circumpolar regions join their neighbours and hold the poles", async t => {
  const graph = await open(t, { ontology: false });
  await run(graph, "geo-import", { label: "Area", key: "id", strict: true }, file("circumpolar.csv"));
  const region = "n.kind = 'region'";
  const sides = { from: "Area", "to-where": region };
  await run(graph, "geo-enrich", { ...sides, "from-where": region, predicate: "touches", props: ["sharedBoundaryM"] });
  const { rows } = await graph.query(
    "MATCH (a)-[r:TOUCHES]->(b) RETURN a.key AS a, b.key AS b, r.sharedBoundaryM AS m ORDER BY a.key, b.key");
  assert.deepEqual(rows.map(({ a, b }) => a + " " + b), ["arctic siberia", "boreal siberia", "cape pacific", "cape southern",
    "east-ice southern", "east-ice west-ice", "pacific southern", "southern west-ice"]);
  for (const [i, metres] of [[3, 1435034], [5, 4032188], [6, 6969384]]) {
    assert.ok(Math.abs(rows[i].m / metres - 1) < 1e-4, JSON.stringify(rows[i]));
  }
  // The belt closes on longitude 0. The native suite measures this length, within the parity tolerance.
  assert.ok(Math.abs(rows[1].m / 7170677.748166 - 1) < 1e-8, JSON.stringify(rows[1]));
  await run(graph, "geo-enrich", { ...sides, "from-where": "n.kind <> 'region'", predicate: "within" });
  const within = await graph.query("MATCH (a)-[:WITHIN]->(b) RETURN a.key AS a, b.key AS b ORDER BY a.key");
  assert.deepEqual(within.rows.map(({ a, b }) => a + " " + b), ["cap arctic", "pin-arctic-seam arctic",
    "pin-boreal-cut boreal", "pin-boreal-seam boreal", "pin-east-ice east-ice", "pin-north-pole arctic", "pin-south-pole east-ice", "pin-southern southern",
    "pin-southern-seam southern", "pin-west-ice west-ice"]);
});

test("full geometry refuses ambiguous geographic extents and keeps local metres", async t => {
  const graph = await open(t, { ontology: false });
  await graph.query("CREATE (:Large {key:'wide', geom:'LINESTRING(-180 0,180 0)'})");
  await assert.rejects(graph.run("geo-enrich", { from: "Large", predicate: "intersects" }), /wide.*180/);
  await graph.query("MATCH (n:Large) SET n.geom = 'LINESTRING(-90 0,90 0)'");
  const far = { from: "Large", predicate: "dwithin", "distance-m": 10, geometry: true };
  await assert.rejects(graph.run("geo-enrich", far), /wide.*180/);
  await graph.query("CREATE (:Polar {key:'ice', geom:'LINESTRING(0 86,0 86.001)'}), " +
    "(:Buoy {key:'buoy', geom:'POINT(0.0001 86)'})");
  const flags = { from: "Polar", to: "Buoy", predicate: "dwithin", "distance-m": 10, geometry: true };
  await assert.rejects(graph.run("geo-enrich", flags), /ice.*buoy.*85/);
  const csv = 'id,wkt\na,"LINESTRING(180 0,180 5)"\nb,POINT(190 2)\nc,POINT(-180 2)\n';
  await run(graph, "geo-import", { label: "Indoor", frame: "Hall", key: "id" }, new File([csv], "hall.csv"));
  const local = { ...flags, from: "Indoor", to: "Indoor", "dry-run": true };
  assert.deepEqual((await run(graph, "geo-enrich", local)).details.samplePairs, [["a", "b"]]);
  await assert.rejects(graph.run("geo-enrich", { ...local, bbox: "179,-1,-179,1" }), /minX/);
});

test("OSM XML and PBF yield identical directed quay arcs and flag missing references",async t=>{
  const run=async input=>{
    const s=await open(t,{ontology:false});
    const result=await s.run("osm-to-graph",{"way-tag":["name"]},input);
    const data=await s.query("MATCH (a:Junction)-[r:SEGMENT]->(b:Junction) RETURN a.key AS a, b.key AS b, r.key AS k, properties(r) AS p ORDER BY k");
    return {rows:data.rows,cut:result.details.waysCut};
  };
  const xml=file("osm/quay.osm");
  const baseline=await run(file("osm/quay.osm.pbf"));
  assert.ok(baseline.rows.length>=5);
  assert.deepEqual(await run(xml),baseline);
  assert.equal((await run(new File([(await xml.text()).replace('ref="2"','ref="999"')],"cut.osm"))).cut,1);
});
