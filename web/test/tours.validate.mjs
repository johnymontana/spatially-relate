// Validates the committed tour definitions (src/tours.ts) against an
// in-memory `@relate/relate-wasm` store: every prebuilt query in every tour
// must execute without error (a syntax/semantic check), and queries of the
// tours pinned to a committed store (`fixtures`, `warehouse`) must return rows
// against that store's pack (public/stores/<id>/), loaded the way the worker
// loads it.
//
// Run from web/: `npm run test:tours` (needs `npm ci` first).
// Exits non-zero and lists every failing query on failure.

import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFileSync, mkdtempSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { gunzipSync } from "node:zlib";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const appRoot = new URL("..", import.meta.url).pathname;

// The relate-geo-web node-test pattern (crates/relate-geo-web/js/relate.js):
// `init()` fetches the .wasm over HTTP, so node loads it from disk instead.
const require = createRequire(`${appRoot}/`);
const relate = require("@relate/relate-wasm");
relate.initSync({
  module: new WebAssembly.Module(
    readFileSync(require.resolve("@relate/relate-wasm/relate_bg.wasm")),
  ),
});

// src/tours.ts and src/store/pack.ts are TypeScript with extensionless
// imports; bundle them with the esbuild vite already depends on, then import
// the bundles.
const city = process.env.VITE_PARCEL_CITY === "1";
const outdir = mkdtempSync(join(tmpdir(), "tours-"));
execFileSync(join(appRoot, "node_modules", ".bin", "esbuild"), [
  join(appRoot, "src", "tours.ts"),
  join(appRoot, "src", "walkshed.ts"),
  join(appRoot, "src", "store", "pack.ts"),
  join(appRoot, "src", "store", "timetable.ts"),
  `--define:import.meta.env=${JSON.stringify({ VITE_PARCEL_CITY: city ? "1" : "0" })}`,
  "--bundle",
  "--format=esm",
  `--outdir=${outdir}`,
]);
const { TOURS } = await import(pathToFileURL(join(outdir, "tours.js")).href);
const { ensurePart, namesInQuery, resolveParts } = await import(
  pathToFileURL(join(outdir, "store", "pack.js")).href
);

const { coverageText, routeNote } = await import(pathToFileURL(join(outdir, "store", "timetable.js")).href);
const coverage = { state: "partial", date: "2027-01-13", cap: 1, calls: 10, trips: 2,
  timedTrips: 1, routes: 2, timedRoutes: 1, byRoute: { "3": { trips: 1, timedTrips: 0 } } };
assert.match(coverageText(coverage), /1\/2 trips.*1\/2 routes.*cannot rule out service/);
assert.match(coverageText({ ...coverage, state: "empty" }), /Empty service day/);
assert.match(coverageText({ ...coverage, state: "interrupted" }), /Incomplete import/);
assert.match(routeNote(coverage, "3"), /no timed calls/);
assert.match(coverageText(), /unknown/);

// Execute the actual tour queries on a tiny service day. One ten-call
// trip has nine segments, two departures from the same stop and a
// terminal visit. A second path to the stop must not multiply events.
{
  const db = new relate.RelateDb();
  const rows = q => {
    const result = JSON.parse(db.execute(q, null));
    assert.ok(!result.error, result.error);
    return result.rows;
  };
  const steps = TOURS.find(t => t.id === "pdx-transit").steps;
  rows("CREATE (:Trip {key:'day', routeKey:'2', directionId:0}), " +
    "(s:Stop {key:'9301'}), (i:Isochrone {band:600, profile:'walk', weight:'time', unit:'s'}), " +
    "(s)-[:WALK]->(:Junction)-[:REACHABLE]->(i), (s)-[:WALK]->(:Junction)-[:REACHABLE]->(i)");
  const times = [28800, 28900, 29000, 29800, 30000, 31800, 31900, 32000, 32100, 32200];
  for (const [i, time] of times.entries()) {
    const key = [0, 4, 9].includes(i) ? "9301" : "S" + i;
    rows(`MERGE (s:Stop {key:'${key}'}) CREATE (:StopTime {key:'day/${i}', tripKey:'day', routeKey:'2', departsS:${time}})-[:AT]->(s)`);
    if (i) rows(`MATCH (a:StopTime {key:'day/${i - 1}'})-[:AT]->(s:Stop), (b:StopTime {key:'day/${i}'})-[:AT]->(t:Stop)
      CREATE (a)-[:RIDE]->(b), (s)-[:NEXT_STOP {trips:1}]->(t)`);
  }
  assert.equal(rows(steps[0].query)[0].scheduledTrips, 1);
  assert.equal(rows("MATCH ()-[n:NEXT_STOP]->() RETURN sum(n.trips) AS segments")[0].segments, 9);
  const boarding = steps.find(step => step.query.includes("AS scheduledDepartures")).query;
  assert.equal(rows(boarding)[0].scheduledDepartures, 2);
  assert.equal(rows(steps[3].query)[0].storedCalls, 3);
  for (const [trip, route, direction, time] of [
    ["reverse", "2", 1, 28900], ["other", "3", 0, 28900], ["end", "2", 0, 32400], ["late", "2", 0, 90000],
  ]) {
    rows(`MATCH (s:Stop {key:'9301'}) CREATE (:Trip {key:'${trip}', routeKey:'${route}', directionId:${direction}}),
      (s)<-[:AT]-(:StopTime {key:'${trip}/0', tripKey:'${trip}', routeKey:'${route}', departsS:${time}})-[:RIDE]->(:StopTime)`);
  }
  assert.equal(rows(boarding)[0].scheduledDepartures, 2);
  assert.equal(rows(boarding.replace("28800", "90000").replace("32400", "93600"))[0].scheduledDepartures, 1);
  db.free();
}

// Reach is cumulative only within one origin, travel profile and unit.
// Repeated paths to one junction must not inflate either count.
{
  const { reachState } = await import(pathToFileURL(join(outdir, "walkshed.js")).href);
  const part = { id: "r:Junction-REACHABLE-Isochrone", type: "REACHABLE", to: "Isochrone", count: 3 };
  assert.equal(reachState({ parts: [] }, new Set()), "absent");
  assert.equal(reachState({ parts: [], walkshed: { reachable: true } }, new Set()), "empty");
  assert.equal(reachState({ parts: [part] }, new Set()), "unloaded");
  assert.equal(reachState({ parts: [part] }, new Set([part.id])), "ready");
  const db = new relate.RelateDb();
  const run = query => {
    const env = JSON.parse(db.execute(query, null));
    assert.ok(!env.error, env.error);
    return env.rows;
  };
  for (const [id, origin, band, profile, unit] of [
    ["ten", "pioneer", 600, "walk", "s"], ["fifteen", "pioneer", 900, "walk", "s"],
    ["other", "park", 600, "walk", "s"], ["bike", "pioneer", 600, "bike", "s"],
    ["metres", "pioneer", 600, "walk", "m"],
  ]) {
    const weight = unit === "s" ? "time" : "distance";
    run(`CREATE (i:Isochrone {key:'${id}', originKey:'${origin}', band:${band}, profile:'${profile}', unit:'${unit}', weight:'${weight}'}),
      (j:Junction {key:'${id}'})-[:REACHABLE {unit:'${unit}', weight:'${weight}', profile:'${profile}'}]->(i)`);
  }
  run("MATCH (j:Junction {key:'ten'}), (i:Isochrone {key:'ten'}) CREATE (j)-[:REACHABLE {unit:'s',weight:'time',profile:'walk'}]->(i)");
  const bands = run(TOURS.find(t => t.id === "pdx-walkshed").steps[0].query);
  assert.deepEqual(bands.map(r => [r.origin, r.seconds, r.assignedHere, r.reachedBy]),
    [["park", 600, 1, 1], ["pioneer", 600, 1, 1], ["pioneer", 900, 1, 2]]);
  db.free();
}

// The committed stores, each loaded from its pack by the shared loader
// (src/store/pack.ts): the same statements the worker runs. Tours of a
// store that is not committed (pdx, h3-fusion) are checked for syntax
// against the fixtures store.
const COMMITTED = ["fixtures", "warehouse", "borders"];
assert.equal(TOURS.some(t => t.id === "parcel-city"), city);
if (city) COMMITTED.push("parcel-city");
const stores = new Map();
for (const id of COMMITTED) {
  const packDir = join(appRoot, "public", "stores", id);
  const manifest = JSON.parse(readFileSync(join(packDir, "manifest.json"), "utf8"));
  const db = new relate.RelateDb();
  for (const part of manifest.parts) {
    const bytes = readFileSync(join(packDir, part.file));
    const text = (part.file.endsWith(".gz") ? gunzipSync(bytes) : bytes).toString("utf8");
    await ensurePart(db, part, async function* () {
      yield text;
    });
  }
  const loaded = JSON.parse(db.execute("MATCH (n) RETURN count(n) AS n", null));
  if (loaded.rows[0].n !== manifest.nodes) {
    console.error(`the ${id} pack loaded ${loaded.rows[0].n} of ${manifest.nodes} nodes`);
    process.exit(1);
  }
  console.log(`${id} loaded: ${loaded.rows[0].n} nodes`);
  const drawable = new Set();
  for (const part of manifest.parts) {
    if (part.kind === "node") for (const label of part.labels) drawable.add(`n:${label}`);
    else if (part.drawable) drawable.add(`r:${part.type}`);
  }
  stores.set(id, { db, manifest, drawable });
}
const db = stores.get("fixtures").db;

// A tour query on a committed store must name only parts its pack has:
// the app loads what a query names, and a typo would silently load nothing.
for (const tour of TOURS.filter((t) => stores.has(t.store))) {
  const { manifest } = stores.get(tour.store);
  for (const step of tour.steps) {
    const names = namesInQuery(step.query);
    const known = resolveParts(manifest, names);
    if (names.length > 0 && known.length === 0) {
      console.error(`FAIL ${tour.id} (${step.title}): names no part of the pack: ${names}`);
      process.exit(1);
    }
  }
}

// A step's view directives: layer ids have the app's shape, and on a
// committed store every one names something the pack can draw (or a
// result layer a tool writes while the tour runs).
const LAYER_ID = /^[nr]:[A-Za-z_][A-Za-z0-9_]*$/;
const TOOLS = new Set(["morph", "day", "cube", "reach", "route", "transit", "hexagons", "run"]);
const WRITTEN = new Set(["n:Isochrone", "n:RoutePath"]);
let directed = 0;
for (const tour of TOURS) {
  const committed = stores.get(tour.store);
  for (const step of tour.steps) {
    const ids = [...(step.show ?? []), ...(step.hide ?? []), ...Object.keys(step.style ?? {})];
    for (const id of ids) {
      directed += 1;
      if (!LAYER_ID.test(id)) {
        console.error(`FAIL ${tour.id} (${step.title}): '${id}' is not a layer id (n:Label, r:TYPE)`);
        process.exit(1);
      }
      if (committed && !committed.drawable.has(id) && !WRITTEN.has(id)) {
        console.error(`FAIL ${tour.id} (${step.title}): the ${tour.store} pack draws no layer '${id}'`);
        process.exit(1);
      }
    }
    if (step.tool && !TOOLS.has(step.tool.kind)) {
      console.error(`FAIL ${tour.id} (${step.title}): unknown tool '${step.tool.kind}'`);
      process.exit(1);
    }
    if (step.view && !(step.view.center?.length === 2 && Number.isFinite(step.view.zoom))) {
      console.error(`FAIL ${tour.id} (${step.title}): a view needs a center and a zoom`);
      process.exit(1);
    }
  }
}
console.log(`${directed} layer directives checked`);

let failures = 0;
let checked = 0;
for (const tour of TOURS) {
  // A committed store's tour runs against its own store, and must find rows.
  const own = stores.get(tour.store);
  const db = (own ?? stores.get("fixtures")).db;
  for (const [i, step] of tour.steps.entries()) {
    if (step.highlight) {
      checked += 1;
      const drawn = JSON.parse(db.execute(step.highlight, null));
      if (drawn.error) {
        failures += 1;
        console.error(`FAIL ${tour.id} step ${i} highlight: ${drawn.error}`);
      }
    }
    checked += 1;
    const env = JSON.parse(db.execute(step.query, null));
    if (env.error) {
      failures += 1;
      console.error(`FAIL ${tour.id} step ${i} (${step.title}): ${env.error}`);
      continue;
    }
    if (tour.id === "parcel-city") {
      if (i === 0) assert.deepEqual(env.rows, [{ parcels: 34, footprints: 32 }]);
      if (i === 1) {
        assert.equal(env.rows.length, 3);
        assert.equal(env.rows.filter(row => row.lead).length, 1);
      }
      if (i === 2) {
        assert.equal(env.rows.length, 4);
        assert.equal(new Set(env.rows.map(row => row.neighbour)).size, 4);
        assert.ok(env.rows.every(row => row.metres > 0));
      }
    }
    if (own && env.rows.length === 0) {
      failures += 1;
      console.error(
        `FAIL ${tour.id} step ${i} (${step.title}): no rows on the ${tour.store} store`,
      );
      continue;
    }
    console.log(
      `ok   ${tour.id} step ${i} (${step.title}): ${env.rows.length} rows`,
    );
  }
}
console.log(`${checked} queries checked, ${failures} failed`);
process.exit(failures === 0 ? 0 : 1);
