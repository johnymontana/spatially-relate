import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { openSpatial } from "../index.js";

const assets = {
  relateWasm: readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
  spatialWasm: readFileSync(new URL("../generated/relate_geo_web_bg.wasm", import.meta.url)),
};

async function open(t) {
  const store = await openSpatial(assets);
  t.after(() => store.close());
  return store;
}

const geometryExample = operation => JSON.parse(
  readFileSync(new URL("../../examples/geometry/" + operation + ".json", import.meta.url)),
);
const local = coordinates => ({ frame: "Lab", geometry: { type: "LineString", coordinates } });
async function routeRequest(store, flags, mode, request) {
  const run = await store.run("geo-route", { ...flags, mode, request: JSON.stringify(request) });
  assert.equal(run.recorded, false);
  assert.equal(run.rowsSent, 0);
  return run.details.result;
}

const network = async store => {
  const nodes = new File(["id,x,y\na,0,0\nb,1000,0\nc,500,500\nd,1500,0\ne,1600,0\n"], "points.csv");
  await store.run("geo-import", { label: "Junction", key: "id", frame: "Lab", "lon-column": "x", "lat-column": "y" }, nodes);
  await store.query(`UNWIND $roads AS road MATCH (a:Junction {key:road.a}), (b:Junction {key:road.b})
    CREATE (a)-[:SEGMENT {key:road.key, lengthM:road.m, toll:12.0, car:true}]->(b)`,
    { roads: [
      { a: "a", b: "b", key: "road/0/f", m: 1000 }, { a: "b", b: "a", key: "road/0/r", m: 1000 },
      { a: "a", b: "c", key: "up", m: 800 }, { a: "c", b: "b", key: "down", m: 800 },
      { a: "d", b: "e", key: "island", m: 100 },
    ] });
  await store.query(`MATCH (a:Junction {key:'c'}), (b:Junction {key:'d'})
    CREATE (a)-[:SEGMENT {key:'footpath', lengthM:1118.0, car:false, foot:true}]->(b)`);
};

test("metric corridor, gaps, repeated visits, reversed cuts and level hints", async t => {
  const store = await open(t);
  const { line: road, start, end, unit } = geometryExample("substring");
  const corridor = store.corridor(road, 100);
  assert.equal(corridor.frame, "Lab");
  assert.equal(corridor.type, "MultiPolygon");
  await assert.rejects(store.run("overture-to-graph", { theme: "buildings", release: "2026-12-16.0" },
    { polygon: corridor }), /WGS84|georeferenced/);
  const cut = store.substring(road, 250, 750);
  assert.deepEqual(store.substring(road, start, end, unit), cut);
  assert.equal(cut.lengthM, 500);
  assert.deepEqual(cut.parts[0].geometry.coordinates, [[250,0],[500,0],[500,0],[750,0]]);
  const gap = { frame: "Lab", geometry: { type: "MultiLineString", coordinates: [[[0,0],[10,0]], [[70,0],[80,0]]] } };
  assert.deepEqual(store.substring(gap, 12, 8).parts.map(p => p.geometry.coordinates), [[[72,0],[70,0]],[[10,0],[8,0]]]);
  assert.equal(store.corridor(gap, 5).coordinates.length, 2);
  assert.throws(() => store.substring(road, -1, 200), /measures/);
  const [sign, far] = store.project(road, [{ at: [250,4] },{ at: [0,11] }], 10);
  assert.equal(sign.candidates[0].offsetM, 4);
  assert.equal(far.status, "unmatched");
  const { line: crossing, points, radiusM } = geometryExample("project");
  const [both, top] = store.project(crossing, points, radiusM);
  assert.equal(both.status, "ambiguous");
  assert.equal(both.candidates.length, 2);
  assert.equal(top.candidates[0].segmentId, "deck");
  assert.equal(top.status, "unique");
});

test("edge router preserves the default, ordered stops and alternative search limits", async t => {
  const store = await open(t);
  await network(store);
  const flags = { profile: "drive", "max-snap-m": 20 };
  const old = await store.router(flags);
  t.after(() => old.free());
  assert.equal(JSON.parse(old.path(100,0,250,0)).properties.cost, 0);
  const edge = { ...flags, "snap-mode": "edge" };
  await assert.rejects(store.router({ ...edge, weight: "toll" }), /prorate-custom/);
  const custom = await store.router({ ...edge, weight: "toll", "prorate-custom": true });
  t.after(() => custom.free());
  assert.equal(JSON.parse(custom.path(250,0,750,0)).properties.cost, 6);
  const timed = { ...edge, weight: "time", "speed-mps": "10" };
  const router = await store.router(timed);
  t.after(() => router.free());
  const path = JSON.parse(router.path(250,4,750,0));
  assert.equal(path.properties.cost, 50);
  assert.equal(path.properties.lengthM, 500);
  assert.equal(path.properties.legs[0].from.approachM, 4);
  assert.deepEqual(path.geometry.coordinates, [[250,0],[750,0]]);
  const stops = ["a",[250,0],[250,0],"b"];
  const via = router.waypoints(stops);
  assert.deepEqual(await routeRequest(store, timed, "waypoints", { stops }), via);
  assert.equal(via.cost, 100);
  assert.equal(via.legs[1].cost, 0);
  assert.equal(via.cost, via.legs.reduce((total, leg) => total + leg.cost, 0));
  assert.equal(via.legs[1].geometry.type, "Point");
  assert.deepEqual(via.legs[0].to, via.legs[1].from);
  assert.deepEqual(via.geometry.coordinates, [[0,0],[250,0],[1000,0]]);
  assert.equal(router.waypoints(["a","c","b"]).cost,160);
  assert.deepEqual(router.waypoints(["a","b","d"]), { ok:false, leg:1, reason:"unreachable", stop:null });
  assert.equal(router.waypoints(["a",[NaN,0],"b"]).reason, "invalid-stop");
  assert.equal(router.waypoints(["a",[1500,0],"b"]).reason, "unsnapped");
  const choices = await router.alternatives(["a","b"]);
  assert.deepEqual(await routeRequest(store, timed, "alternatives", { stops: ["a","b"] }), choices);
  assert.deepEqual(choices.routes.map(c => c.cost), [100,160]);
  assert.deepEqual(await router.alternatives(["a","b"]), choices);
  assert.equal((await router.alternatives(["a","b"], { budget: 1 })).reason, "budget");
  const controller = new AbortController();
  await assert.rejects(router.alternatives(["a","b"], {
    signal: controller.signal, onProgress: () => controller.abort(),
  }), { name: "AbortError" });
  router.close(500,0);
  assert.deepEqual(await routeRequest(store, timed, "waypoints", {
    stops: ["a","b"], closed: [[500,0]],
  }), router.waypoints(["a","b"]));
  assert.equal(router.waypoints(["a","b"]).cost,160);
  assert.equal(router.waypoints(["b","a"]).reason, "unreachable");
  assert.equal((await store.query("MATCH (n:Junction) RETURN count(n) AS n")).rows[0].n,5);
});

test("track samples are private, cancellable and split at source gaps or impossible jumps", async t => {
  const store = await open(t);
  await network(store);
  const router = await store.router({ profile:"drive" });
  t.after(() => router.free());
  const restricted = await router.matchTrack(local([[900,300],[1000,250]]), { radiusM: 5 });
  assert.deepEqual(restricted.parts[0].gaps.map(g => g.reason), ["unsnapped","unsnapped"]);
  const samples = local([[100,0],[200,1],[800,1],[850,0]]);
  const match = await router.matchTrack(samples, { maxJumpM: 200 });
  assert.deepEqual(await routeRequest(store, { profile: "drive" }, "match-track", {
    track: samples, maxJumpM: 200,
  }), match);
  assert.ok(Math.abs(match.lengthM - 150) < 1e-6);
  assert.deepEqual(match.parts[0].gaps, [{ index: 2, reason:"no-plausible-transition" }]);
  assert.equal(match.parts[0].intervals[0].segments[0].key, "road/0/f");
  const controller = new AbortController();
  await assert.rejects(router.matchTrack(local([[100,0],[900,1]]), {
    signal: controller.signal, onProgress: () => controller.abort(),
  }), { name: "AbortError" });
  const other = await open(t);
  const osm = new File([readFileSync(new URL("../../fixtures/osm/contract.osm.pbf", import.meta.url))], "network.osm.pbf");
  await other.run("osm-to-graph", {}, osm);
  const geo = await other.router({ profile:"walk" });
  t.after(() => geo.free());
  const track = `<gpx version="1.1" creator="private" xmlns="http://www.topografix.com/GPX/1/1">
    <trk><name>private</name><trkseg><trkpt lat="45.521" lon="-122.678"><time>2025-06-12T03:40:00Z</time></trkpt>
    <trkpt lat="45.521" lon="-122.6778"/></trkseg><trkseg><trkpt lat="45.521" lon="-122.6776"/>
    <trkpt lat="45.521" lon="-122.6774"/></trkseg></trk></gpx>`;
  const result = await geo.matchTrack(new File([track],"track.gpx"), { radiusM: 150 });
  assert.equal(result.parts.length, 2);
  assert.deepEqual(result.parts.map(p => p.intervals.length), [1,1]);
  assert.doesNotMatch(JSON.stringify(result), /private|2025-06-12/);
});

test("a corridor clips an uploaded Base layer beyond its rectangular read window", async t => {
  const store = await open(t);
  // Walk along the south and east sides of the window. The lift at (3,3)
  // is inside the request bbox but more than 100 m from either stretch.
  const { line, radiusM } = geometryExample("corridor");
  const polygon = store.corridor(line, radiusM);
  const name = "overture/regional/base/type=infrastructure/data.parquet";
  const input = new File([readFileSync(new URL("../../fixtures/" + name, import.meta.url))], name);
  await store.run("overture-to-graph", { theme:"base", type:["infrastructure"], polygon: JSON.stringify(polygon) }, input);
  const rows = (await store.query("MATCH (i:Infrastructure) RETURN i.key AS k")).rows;
  assert.deepEqual(rows,[{ k:"wall" }]);
});

test("Overture connectors respect the drivable direction of partial one-way streets", async t => {
  const store = await open(t);
  const files = ["connector", "segment"].map(type => {
    const name = "overture/transportation/type=" + type + "/part-00000.parquet";
    return new File([readFileSync(new URL("../../fixtures/" + name, import.meta.url))], name);
  });
  await store.run("overture-to-graph", {theme:"transportation"}, files);
  const router = await store.router({profile:"drive", "snap-mode":"edge"});
  t.after(() => router.free());
  const first = [-122.67875,45.520], last = [-122.67825,45.520];
  const forward = router.waypoints([first,last]);
  assert.ok(forward.ok && Math.abs(forward.lengthM - 39) < 1);
  assert.equal(forward.legs[0].segments[0].key,"seg-first/0/f");
  const reverse = router.waypoints([last,first]);
  assert.ok(reverse.ok && reverse.lengthM > 400);
  const trace = await router.matchTrack({type:"LineString",coordinates:[last,first]}, {radiusM:5});
  assert.equal(trace.parts[0].gaps[0].reason, "no-plausible-transition");
});

test("closing one of two parallel roads keeps the other and its original cost", async t => {
  const store = await open(t);
  await network(store);
  await store.query(`MATCH (a:Junction {key:'a'})-[r:SEGMENT]->(b:Junction {key:'b'})
    SET r.name='Main'
    CREATE (a)-[:SEGMENT {key:'parallel/0/f', name:'Main', lengthM:1200.0,
      geom:'LINESTRING(0 0,500 -150,1000 0)', car:true}]->(b)`);
  const router = await store.router({ profile: "drive", "snap-mode":"edge" });
  t.after(() => router.free());
  const choices = await router.alternatives(["a","b"], { count:2, maxOverlap:0 });
  assert.deepEqual(choices.routes.map(r => r.lengthM),[1000,1200]);
  router.close(500,-150);
  assert.equal(router.waypoints(["a","b"]).cost,1000);
  const after = await router.alternatives(["a","b"], { count:4 });
  assert.deepEqual(after.routes.map(r => r.lengthM),[1000,1600]);
});

test("an outlier on one folded segment stays on the approaching side of the bend", async t => {
  const store = await open(t);
  const nodes = new File(["id,x,y\na,0,0\nb,0,10\n"], "points.csv");
  await store.run("geo-import", {
    label:"Junction", key:"id", frame:"Lab", "lon-column":"x", "lat-column":"y"
  }, nodes);
  await store.query(`MATCH (a:Junction {key:'a'}),(b:Junction {key:'b'})
    CREATE (a)-[:SEGMENT {key:'turn',lengthM:210.0,car:true,
      geom:'LINESTRING(0 0,100 0,100 10,0 10)'}]->(b)`);
  const router = await store.router({ profile:"drive" });
  t.after(() => router.free());
  const trace = local([[10,1],[40,8],[75,0],[100,4],[75,10]]);
  const match = await router.matchTrack(trace, { radiusM:12, maxJumpM:55 });
  const [part] = match.parts;
  assert.deepEqual(part.gaps, []);
  assert.equal(part.samples[1].at[1], 0);
  assert.equal(part.samples[4].at[1], 10);
  assert.ok(Math.abs(match.lengthM - 125) < 1e-6);
});

test("decoded router borrows the same snapshot without parsing typed methods twice", async t => {
  const { decodedRouter } = await import("../index.js");
  const store = await open(t);
  await network(store);
  const raw = await store.router({ profile: "drive" });
  try {
    const view = decodedRouter(raw);
    assert.deepEqual(view.describe(), JSON.parse(raw.describe()));
    assert.equal(view.describe().frame, "Lab");
    assert.deepEqual(view.path(0, 0, 1000, 0), JSON.parse(raw.path(0, 0, 1000, 0)));
    assert.deepEqual(view.isochrone(0, 0, [1200]), JSON.parse(raw.isochrone(0, 0, [1200])));
    const before = view.path(0, 0, 1000, 0);
    assert.equal(before.properties.cost, 1000);
    const closed = view.close(500, 0);
    assert.deepEqual(closed, JSON.parse(raw.closures()));
    assert.deepEqual(view.closures(), closed);
    assert.equal(view.path(0, 0, 1000, 0).properties.cost, 1600);
    assert.equal(view.path(1000, 0, 0, 0), null);
    assert.deepEqual(view.reopen().closed, []);
    assert.deepEqual(view.path(0, 0, 1000, 0), before);
    assert.equal(raw.waypoints(["a", "b", "e"]).reason, "unreachable");
    assert.equal((await raw.alternatives(["a", "b"], { count: 5 })).reason, "search-exhausted");
  } finally {
    raw.free();
  }
});

test("route reports distinguish clipped coverage, directional failure and snap offsets", async t=>{
  const store=await open(t);
  await network(store);
  const flags={profile:"drive","network-revision":"yard-v2",coverage:"clipped","max-snap-m":20};
  const router=await store.router(flags);
  t.after(()=>router.free());
  const info=JSON.parse(router.describe()).diagnostics;
  assert.equal(info.coverage,"clipped");
  assert.equal(info.turnRestrictions,"ignored");
  assert.equal(info.network.weakComponents,2);
  const ask=async (stops,mode="junction")=>(await store.run("geo-route",{
    ...flags,mode:"waypoints","snap-mode":mode,request:JSON.stringify({stops}),
  })).details;
  const ends=await ask([[100,0],[250,0]]);
  const edge=await ask([[100,0],[250,0]],"edge");
  assert.equal(ends.diagnostics.approachM,250);
  assert.equal(ends.result.cost,0);
  assert.equal(edge.diagnostics.approachM,0);
  assert.equal(edge.result.cost,150);
  assert.equal((await ask(["d","e"])).result.cost,100);
  assert.equal((await ask(["e","d"])).diagnostics.outcome,"unreachable");
  const far=await ask(["a",[2500,0]]);
  assert.equal(far.diagnostics.outsideExtent,1);
  assert.equal(far.diagnostics.unsnapped,1);
  await assert.rejects(store.router({...flags, coverage:"entire"}),/coverage/);
});

test("directed turn rules, ordered stops, alternatives and closures use the same transitions", async t=>{
  const store=await open(t);
  await store.query(readFileSync(new URL("../../examples/routing/turns.cypher",import.meta.url),"utf8"));
  const flags={profile:"drive", turns:true, "snap-mode":"edge"};
  const router=await store.router(flags);
  t.after(()=>router.free());
  const info=JSON.parse(router.describe()).diagnostics;
  assert.equal(info.turnRestrictions,"stored-via-node");
  assert.equal(info.turnCoverage.applied,2);
  const stops=["a","b","b","c"];
  const drive=router.waypoints(stops);
  assert.deepEqual(drive,await routeRequest(store,flags,"waypoints",{stops}));
  assert.equal(drive.cost,27);
  assert.equal(drive.legs[2].maneuvers[0].roadName,"River Road");
  assert.equal(JSON.parse(router.path(0,0,20,0)).properties.cost,27);
  const choices=await router.alternatives(stops);
  assert.deepEqual(choices.routes.map(r=>r.cost),[27,40,47]);
  for(const item of choices.routes) for(const leg of item.legs) {
    assert.ok(Math.abs(leg.travelCost+leg.turnCost-leg.cost) < 1e-9);
    assert.equal(leg.maneuvers.some(m=>m.incoming==="ab" && m.outgoing==="bc"),false);
  }
  assert.deepEqual(router.waypoints(["u","c"]).legs[0].maneuvers.map(m=>m.kind),
    ["depart","enter-roundabout","leave-roundabout"]);
  assert.equal(router.waypoints(["c","b","c"]).legs[1].maneuvers[0].kind,"u-turn");
  for (const profile of ["walk","bike"])
    assert.equal((await routeRequest(store,{...flags,profile},"waypoints",{stops})).cost,20);
  router.close(10,7);
  assert.equal(router.waypoints([[4,0],"b",[16,0]]).reason,"prohibited");
  assert.equal(router.waypoints(["u","c"]).reason,"prohibited");
  router.reopen();
  assert.equal(router.waypoints(["u","c"]).cost,40);
  assert.throws(()=>router.isochrone(0,0,[20]),/does not support/);
  await assert.rejects(router.matchTrack(local([[0,0],[2,0]])),/does not support/);
  const rule={from:"eb",via:"b",to:"bc",profile:"drive",unit:"m",cost:3};
  const penalized=change=>({...flags,"turn-penalties":JSON.stringify([{...rule,...change}])});
  for(const bad of [{profile:"bike"},{unit:"s"},{cost:-2},{via:"u"},{to:"absent"}])
    await assert.rejects(store.router(penalized(bad)),/penalt|turn cost/);
  for(const [cost,expected] of [[0,27],[3,30],[20,40]]) {
    const answer=await routeRequest(store,penalized({cost}),"waypoints",{stops});
    assert.equal(answer.cost,expected);
    assert.equal(answer.legs.flatMap(l=>l.maneuvers).reduce((t,m)=>t+m.turnCost+m.travelCost,0),expected);
  }
  const batch=await store.run("geo-route",{...penalized({}),mode:"pairs",steps:true,
    "network-revision":"lab-1",out:"trip.geojson"},"fromKey,toKey\na,c\n");
  assert.equal(batch.out.features[0].properties.maneuvers[2].turnCost,3);
  const {rows}=await store.query("MATCH (p:RoutePath)-[s:ROUTE_STEP]->(j:Junction) WHERE j.key='b' RETURN p.cost AS total, s.incoming AS incoming, s.turnCost AS turn");
  assert.deepEqual(rows,[{total:30,incoming:"eb",turn:3}]);
  // A rule whose only permitted exit is absent must not open up a shortcut.
  await store.query("MATCH ()-[r:ONLY_TURN]->() SET r.toWay='missing'");
  const clipped=await store.router(flags);
  t.after(()=>clipped.free());
  assert.equal(JSON.parse(clipped.describe()).diagnostics.turnCoverage.unresolved,1);
  assert.equal(clipped.waypoints(["u","c"]).reason,"prohibited");
  assert.equal(clipped.waypoints(["b","c"]).cost,10);
  // A matching-looking key prefix alone is not a way ID.
  await store.query("MATCH ()-[r:SEGMENT {key:'bd'}]->() SET r.key='missing/0/f'");
  const renamed=await routeRequest(store,flags,"waypoints",{stops:["u","c"]});
  assert.equal(renamed.reason,"prohibited");
});

test("timed fixes split impossible journeys and respect measured levels", async t=>{
  const store = await open(t);
  const file = path=>readFileSync(new URL("../../examples/routing/"+path,import.meta.url),"utf8");
  await store.query(file("parallel.cypher"));
  const flags={"any-component":true,profile:"drive"};
  const router=await store.router(flags);
  t.after(()=>router.free());
  const {track,...opts}=JSON.parse(file("timed.json"));
  const timed=await router.matchTrack(track,opts);
  assert.deepEqual(timed,await routeRequest(store,flags,"match-track",{track,...opts}));
  assert.equal(timed.scoring.calibrated,false);
  assert.doesNotMatch(JSON.stringify(timed),/105601|timesS/);
  const [part]=timed.parts;
  assert.deepEqual(part.gaps.map(g=>[g.index,g.reason]),[
    [2,"no-transition-within-time"],[3,"time-gap"],[4,"low-accuracy"],[7,"no-level-candidate"]
  ]);
  assert.deepEqual(part.intervals.map(i=>[i.start,i.end,i.segments[0].key]),[[0,1,"upper"],[5,6,"ground"]]);
  assert.equal(part.samples[0].prefixMarginM,null);
  assert.equal(part.samples[4].prefixMarginM,0);
  assert.equal(part.samples[4].reviewReason,"competing-candidates");
  assert.equal(part.samples.at(-1).segmentKey,"ground");
  const small=local([[10,4],[20,4]]);
  const precise=await router.matchTrack(small,{accuracyM:[[0.2,0.2]]});
  assert.deepEqual(precise.parts[0].gaps.map(g=>g.reason),["unsnapped","unsnapped"]);
  for(const invalid of [{timesS:[[1,1]]},{timesS:[[2,1]]},{timesS:[[1]]},{timesS:[[1,2]],maxGapS:-1},
    {timesS:[[1,2]],maxSpeedMps:0},{maxSpeedMps:12},{accuracyM:[[0,null]]},{levels:[[1,1]]},
    {accuracyM:[[Infinity,3]]},{timesS:[[1,NaN]]}]) {
    await assert.rejects(router.matchTrack(small,invalid),/timesS|accuracyM|maxGapS|levels|finite/);
  }
});

test("access reports the surveyed detour, uncertainty and vertical links",async t=>{
  const store=await open(t);
  const fixture=file=>readFileSync(new URL("../../examples/routing/"+file,import.meta.url),"utf8");
  await store.query(fixture("access.cypher"));
  const request=JSON.parse(fixture("access.json"));
  const ask=change=>routeRequest(store,{"network-revision":"survey-1"},"access",{...request,...change});
  const route=await ask({});
  assert.equal(route.status,"verified");
  assert.equal(route.seconds,50);
  assert.equal(route.lengthM,27);
  assert.deepEqual(route.links.map(l=>l.key),["north","west","elevator"]);
  assert.deepEqual(route.review.map(l=>[l.key,l.status,l.reason]),[
    ["fence","blocked","barrier"],["steps","blocked","stairs"],["unrated","unknown","missing-curb"]
  ]);
  assert.equal((await ask({profile:"walk"})).seconds,8);
  assert.equal((await ask({from:"gate"})).seconds,26);
  assert.equal((await ask({to:"gate",from:"hall"})).ok,false);
  assert.equal((await ask({maxWalkS:49})).reason,"no-eligible-path");
  const uncertain=await ask({unknown:"penalize",unknownPenaltyS:5});
  assert.equal(uncertain.seconds,37);
  assert.equal(uncertain.status,"unknown");
  assert.equal(uncertain.links[0].key,"unrated");
  assert.equal((await ask({unknown:"penalize"})).status,"verified");
  for(const [change,reason] of [["gradePct=8.5","steep"],["gradePct=-9.5","steep"],
    ["curbCm=5.0","high-curb"],["widthM=0.75","narrow"],["wheelchair=false","mode-excluded"]]) {
    await store.query("MATCH ()-[r:ACCESS {key:'north'}]->() SET r.gradePct=0.0, r.widthM=1.2, r.curbCm=0.0");
    await store.query("MATCH ()-[r:ACCESS {key:'north'}]->() SET r."+change);
    const blocked=await ask({});
    assert.equal(blocked.ok,false);
    assert.equal(blocked.review.find(l=>l.key==="north").reason,reason);
  }
  for(const bad of [{profile:"drive"},{maxWalkS:0},{unknownPenaltyS:5},{unknown:"include"}])
    await assert.rejects(ask(bad),/access|unknown|policy/);
  await store.query("MATCH ()-[r:ACCESS {key:'elevator'}]->() SET r.kind='walk'");
  await assert.rejects(ask({}),/vertical links/);
});

test("service-day access crosses midnight and replays private GTFS Realtime snapshots",async t=>{
  const store=await open(t);
  const load=name=>readFileSync(new URL("../../examples/routing/"+name,import.meta.url),"utf8");
  for (const name of ["access","overnight"]) await store.query(load(name+".cypher"));
  const {transit,...request}=JSON.parse(load("overnight.json"));
  const feed=JSON.parse(load("delay.json"));
  const ask=(realtime,change={},opts={})=>routeRequest(store,{"network-revision":"survey-1"},"access",
    {...request,...opts,transit:{...transit,...change,realtime}});
  const planned=await ask();
  assert.equal(planned.accessRevision,"survey-1");
  assert.equal(planned.service.coverage,"sampled");
  assert.equal(planned.service.freshness.reason,"absent");
  assert.equal(planned.seconds,840);
  assert.equal(planned.transfers,1);
  assert.deepEqual(planned.legs.map(l=>[l.kind,l.seconds]),[
    ["access",60],["wait",60],["ride",240],["transfer",120],["ride",300],["egress",60]
  ]);
  assert.equal(planned.legs.at(-1).arrive,"24:13:00");
  assert.equal((await ask(undefined,{wheelchair:undefined},{profile:"walk"})).legs[1].seconds,12);
  assert.equal((await ask(undefined,{wheelchair:undefined},{profile:"walk"})).seconds,420);
  assert.equal((await ask(undefined,{wheelchair:{...transit.wheelchair,transfers:[]}})).reason,"no-stored-journey");
  assert.equal((await ask(undefined,{},{maxWalkS:59})).reason,"no-boarding-access");
  assert.equal((await ask(undefined,{},{maxWalkS:119})).reason,"no-stored-journey");
  await assert.rejects(ask(undefined,{serviceDate:"20270112"}),/ServiceDay/);
  await assert.rejects(ask(undefined,{wheelchair:undefined}),/wheelchair survey/);
  const late=await ask(feed);
  const {serviceReport}=await import("../../examples/routing/service-report.mjs");
  assert.match(serviceReport(late),/snapshot age 10 s\nIn retimed, age 20 s/);
  assert.match(serviceReport(planned),/Scheduled \(absent\)/);
  assert.equal(late.seconds,1260);
  assert.equal(late.legs.at(-1).arrive,"24:20:00");
  assert.equal(late.service.freshness.ageS,10);
  assert.equal(late.service.freshness.applied[0].ageS,20);
  assert.equal(late.legs.at(-2).tripKey,"Local");
  assert.equal(late.legs.reduce((n,l)=>n+l.seconds,0),late.seconds);
  assert.deepEqual(await ask(feed),late);
  const raw=feed.feed.entity[0];
  const play=(...entity)=>ask({...feed,feed:{...feed.feed,entity}});
  const event=patch=>({id:"next",tripUpdate:{...raw.tripUpdate,...patch}});
  const cancel=event({trip:{...raw.tripUpdate.trip,scheduleRelationship:"CANCELED"},stopTimeUpdate:[]});
  assert.equal((await play(cancel)).reason,"no-stored-journey");
  const newer=event({timestamp:1799711925});
  assert.deepEqual(await play(newer,cancel),await play(cancel,newer));
  assert.equal((await play(newer,cancel)).seconds,1260);
  assert.equal((await play(raw,raw)).service.freshness.ignored.duplicate,1);
  assert.equal((await play(cancel,raw)).service.freshness.ignored.conflict,1);
  assert.equal((await play(cancel,raw)).seconds,840);
  const stop=raw.tripUpdate.stopTimeUpdate[0];
  for (const [item,why] of [
    [event({timestamp:1799711000}),"expired"],
    [event({timestamp:1799712000}),"future"],
    [event({trip:{...raw.tripUpdate.trip,tripId:"absent"}}),"unmatched"],
    [event({trip:{...raw.tripUpdate.trip,startDate:"20270112"}}),"unmatched"],
    [event({stopTimeUpdate:[{...stop,stopSequence:9}]}),"sequence-mismatch"],
    [event({stopTimeUpdate:[{...stop,stopId:"wrong"}]}),"stop-mismatch"],
    [event({stopTimeUpdate:[{...stop,arrival:{time:100,delay:60}}]}),"event-mismatch"],
    [event({stopTimeUpdate:[{...stop,arrival:{delay:-900}}]}),"invalid-chronology"]
  ]){
    const fallback=await play(item);
    assert.equal(fallback.seconds,840);
    assert.equal(fallback.service.freshness.ignored[why],1);
  }
  for (const patch of [{agency:"other"},{revision:"old"},{ttlS:8},{nowS:1799711900}]){
    const fallback=await ask({...feed,...patch});
    assert.equal(fallback.service.freshness.basis,"scheduled");
    assert.equal(fallback.seconds,840);
  }
  await assert.rejects(ask({...feed,ttlS:-2}),/TTL/);
  assert.deepEqual(await ask(),planned);
  await store.query("MATCH (b:Stop {key:'B'})-[r:TRANSFER]->(b) SET r.minTransferS=60");
  assert.equal((await ask()).legs.at(-2).tripKey,"Tight");
  await store.query("MATCH ()-[r:ACCESS {key:'exit'}]->() SET r.barrier=true");
  assert.equal((await ask()).reason,"no-egress");
});

test("bounded track preview preserves part identity, trims privately and rejects trailing damage",async()=>{
  const {readTrackParts}=await import("../index.js");
  const seg='<trkseg><trkpt lat="0" lon="0"/><trkpt lat="0" lon=".001"/></trkseg>';
  const xml='<gpx version="1.1" creator="secret"><trk><name>secret</name>'+seg+seg+'</trk><trk>'+seg+'</trk></gpx>';
  const read=(text,options={})=>readTrackParts(new File([text],"secret.gpx"),
    {spatialWasm:assets.spatialWasm,format:"gpx",...options});
  const result=await read(xml);
  assert.deepEqual(result.map(p=>p.part),[0,1,2]);
  assert.doesNotMatch(JSON.stringify(result),/secret/);
  const json=JSON.stringify({type:"FeatureCollection",features:[{type:"Feature",
    properties:{id:"secret"},geometry:{type:"MultiLineString",coordinates:result.map(p=>p.coordinates)}}]});
  assert.deepEqual(await read(json,{format:"geojson"}),result);
  const [cut]=await read(xml,{part:1,startM:10,endM:30});
  assert.ok(Math.abs(cut.offsetsM.at(-1)-20)<1e-5);
  assert.equal(cut.part,1);
  for(const limits of [{maxBytes:1},{maxPoints:5},{maxTracks:1},{maxParts:2},{part:5}])
    await assert.rejects(read(xml,limits),/Invalid track/);
  for(const bad of [xml+"<broken",xml.replace('lat="0"','lat="999"')])
    await assert.rejects(read(bad),e=>!String(e).includes("secret"));
  await assert.rejects(read(xml,{signal:AbortSignal.abort("secret")}),{name:"AbortError"});
});

test("private preview checks every GeoJSON frame and CRS before dropping metadata", async () => {
  const { readTrackParts } = await import("../index.js");
  const read = value => readTrackParts(new File([JSON.stringify(value)], "secret.geojson"),
    { spatialWasm: assets.spatialWasm, format: "geojson" });
  const line = { type: "LineString", coordinates: [[0,0],[1,0]] };
  const feature = { type: "Feature", properties: { frame: "secret", crs: "secret" }, geometry: line };
  const collection = { type: "FeatureCollection", features: [feature], frame: "WGS84" };
  const named = name => ({ type: "name", properties: { name } });
  const parts = await read(line);
  assert.ok(Math.abs(parts[0].lengthM - 111319.49) < 0.01);
  assert.deepEqual(await read({ ...collection, crs: named("urn:ogc:def:crs:OGC:1.3:CRS84"),
    features: [{ ...feature, frame: "WGS84", geometry: { ...line, crs: named("EPSG:4326") } }] }), parts);
  for (const declaration of [
    { frame: "local" }, { frame: null }, { crs: named("urn:ogc:def:crs:EPSG::3857") },
    { crs: named("secret:CRS84") }, { crs: null }, { crs: { type: "link", properties: { href: "secret" } } },
  ]) {
    const invalid = { ...line, ...declaration };
    for (const input of [invalid, { ...feature, geometry: invalid }, { ...collection, ...declaration },
      { ...collection, features: [feature, { ...feature, ...declaration }] },
      { ...collection, features: [feature, { ...feature, geometry: invalid }] }]) {
      await assert.rejects(read(input), { name: "RangeError", message: "Invalid track, limits or local module" });
    }
  }
});

test("bounded transportation diagnostics separate closures, losses, directions and unsupported turns",async t=>{
  const s=await open(t);
  const files=["segment","connector"].map(type=>{
    const path=type==="segment"?"audit.parquet":"transportation/type=connector/part-00000.parquet";
    return new File([readFileSync(new URL("../../fixtures/overture/"+path,import.meta.url))],
      "transportation/type="+type+"/data.parquet");
  });
  const load=async limit=>(await s.run("overture-to-graph",{theme:"transportation","audit-limit":limit},files)).details;
  const plain=await load(0);
  assert.equal(plain.pieceAudit,undefined);
  const details=await load(100);
  const {entries,total,truncated,unsupportedTurns}=details.pieceAudit;
  assert.equal(total,details.pieces+details.closedPieces+details.lostPieces+details.cuts.degenerate);
  assert.equal(truncated,false);
  assert.equal(unsupportedTurns.no_left_turn,1);
  assert.equal(entries[0].version,3);
  assert.equal(entries[0].outcome,"closed");
  assert.deepEqual(entries[0].rules,[0]);
  assert.equal(entries[0].ruleCount,1);
  assert.equal(entries[0].rulesTruncated,false);
  assert.deepEqual(entries[0].directions,[]);
  assert.equal(entries.at(-1).outcome,"missingReference");
  assert.ok(entries[1].directions.includes(1));
  const small=(await load(1)).pieceAudit;
  assert.deepEqual(small.entries,entries.slice(0,1));
  assert.equal(small.truncated,true);
  assert.equal(small.total,total);
  assert.equal(details.pieces,plain.pieces);
});
