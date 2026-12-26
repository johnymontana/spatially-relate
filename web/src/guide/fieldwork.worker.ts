// Run each notebook's small experiment once. Only the chosen scene loads its WASM.
import { openSpatial, type RoutePoint, type RunSummary } from "../../../browser/index.js";
import { openRaster } from "../../../browser/raster.js";
import relateWasm from "@relate/relate-wasm/relate_bg.wasm?url";
import spatialWasm from "../../../browser/generated/relate_geo_web_bg.wasm?url";
import rasterWasm from "../../../browser/generated/relate_geo_raster_bg.wasm?url";

async function sample(base: string, name: string) {
  const response = await fetch(new URL(name, base));
  if (!response.ok) throw Error(`Cannot load ${name} (HTTP ${response.status})`);
  return response;
}

function checked(run: RunSummary) {
  if (run.status !== "complete" || run.skipped) throw Error(run.message);
}

async function prepareRoadside(store: Awaited<ReturnType<typeof openSpatial>>, base: string) {
  const limits = { maxTransferBytes: 8 * 1024 ** 2, maxFeatures: 10000 };
  let sourceRun = "";
  let uploadBytes = 0;
  for (const [name, command, flags] of [
    ["sections.geojson", "geo-import", { label: "Section", key: "section" }],
    ["buildings.parquet", "overture-to-graph", { theme: "buildings" }],
  ] as const) {
    const file = new File([await (await sample(base, "roadside/" + name)).blob()], name);
    const plan = await store.plan(command, flags, file, { limits });
    const options = { limits, plan };
    // Keep each upload paired with its command-specific flags.
    const result = command === "geo-import"
      ? await store.run("geo-import", flags, file, options)
      : await store.run("overture-to-graph", flags, file, options);
    checked(result);
    if (command === "overture-to-graph") sourceRun = result.run;
    uploadBytes += plan.uploadBytes;
  }
  const radius = 100;
  async function join(type: string, geometry: boolean) {
    const result = await store.run("geo-enrich", {
      from: "Section", to: "Building", predicate: "dwithin", geometry,
      "distance-m": radius, type, props: ["distanceM"],
    });
    checked(result);
    const page = await store.featurePage({ label: "Building", join: { from: "Section", type } });
    if (page.next) throw Error("Unexpected second page of buildings");
    return { page, run: result.run };
  }
  const { page: walls, run: joinRun } = await join("NEAR", true);
  return { radius, walls, join, uploadBytes, sourceRun, joinRun };
}

async function roadside(base: string) {
  const store = await openSpatial({ relateWasm, spatialWasm });
  try {
    const { walls, join, radius, uploadBytes } = await prepareRoadside(store, base);
    const { page: points } = await join("NEAR_POINT", false);
    const sections = await store.featurePage({ label: "Section" });
    const { rows } = await store.query("MATCH (n) WHERE n.loc IS NOT NULL RETURN n.key AS key, n.loc AS loc");
    const centres: Record<string, RoutePoint> = {};
    for (const row of rows) {
      const loc = row.loc as { longitude: number; latitude: number };
      centres[String(row.key)] = [loc.longitude, loc.latitude];
    }
    const roads = sections.keys.map((_, i) => {
      // Each of the two sections is a single, two-point line.
      const [x, y, u, v] = sections.coordinates.slice(4 * i, 4 * i + 4);
      return [[x, y], [u, v]] as const;
    });
    const corridor = store.corridor({
      frame: "WGS84", geometry: { type: "MultiLineString", coordinates: roads },
    }, radius);
    return { kind: "roadside", roads, centres, corridor, radius, walls, points, uploadBytes } as const;
  } finally {
    await store.close();
  }
}

async function detour(base: string) {
  const store = await openSpatial({ relateWasm, spatialWasm });
  try {
    const { sourceRun, joinRun } = await prepareRoadside(store, base);
    const statement = async (name: string) =>
      store.query(await (await sample(base, "routing/" + name + ".cypher")).text());
    await statement("network");
    await statement("staging");
    const { rows } = await statement("inspections");
    const keys = rows.map(row => String(row.building));
    const stage = String(rows[0]?.stage);
    if (keys.join(",") !== "long,shared" || !rows.every(row => row.stage === "b")) {
      throw Error("Expected two inspections staged at b");
    }
    const shift = await (await sample(base, "routing/shift.json")).json();
    const roundTrip = ["a", stage, "a"];
    const { track, maxJumpM } = await (await sample(base, "routing/match-track.json")).json();
    const router = await store.router({ profile: "drive", "snap-mode": "edge" });
    try {
      const choices = await router.alternatives(["a", stage], { count: 3, maxOverlap: 0.8, budget: 32 });
      if (!choices.ok || choices.routes.length !== 2) throw Error("Expected two routes through the fork");
      const match = await router.matchTrack(track, { maxJumpM });
      const baseline = router.waypoints(roundTrip);
      if (!baseline.ok) throw Error(baseline.reason);
      router.close(shift.at[0], shift.at[1]);
      const outbound = router.waypoints(["a", stage]);
      const back = router.waypoints(roundTrip);
      if (!outbound.ok) throw Error(outbound.reason);
      if (back.ok || back.leg !== 1 || back.reason !== "unreachable") throw Error("Expected a blocked return");
      router.reopen();
      const reset = router.waypoints(roundTrip);
      if (!reset.ok || reset.lengthM !== baseline.lengthM) throw Error("Reset failed");
      return { kind: "detour", routes: choices.routes, outbound, back, reset, match, maxJumpM,
        keys, sourceRun, joinRun, closure: String(shift.closure), pack: String(shift.pack) } as const;
    } finally {
      router.free();
    }
  } finally {
    await store.close();
  }
}

async function sightline() {
  // The valley, missing shoulder reading and known bridge deck from notebook 23.
  const frame = "valley", datum = "local-benchmark";
  const width = 61, height = 21;
  const data = Float64Array.from({ length: width * height }, (_, i) => {
    const x = i % width, y = 10 - Math.floor(i / width);
    const depth = Math.max(0, Math.min(1, (12 - Math.abs(x - 30)) / 9));
    return 10 - (6 - 0.1 * y) * depth;
  });
  const valid = new Uint8Array(data.length).fill(1);
  valid[8 * width + 29] = 0;
  const ground = await openRaster({
    frame, datum, width, height, source: "synthetic", layer: "terrain", kind: "ground",
    units: "m", pixel: "center", affine: [1, 0, 0, 0, -1, 10],
  }, { data, valid }, { rasterWasm });
  const profile = await ground.profile({ frame, line: [[0, 0], [60, 0]], stepM: 1 });
  const observers = Array.from({ length: 31 }, (_, i) => ({
    stationM: i * 2, deck: [i * 2, 0, 10] as const, eyeHeightM: 1.5, headingDeg: 90, fovDeg: 90, rangeM: 60,
  }));
  const screen = { id: "screen", geom: "POLYGON((43 3,45 3,45 7,43 7,43 3))", baseM: 10, topM: 13, certain: true };
  async function view(present: boolean) {
    const result = await ground.visibility({
      frame, datum, observers, obstacles: present ? [screen] : [], completeObstacles: true,
      targets: [{ id: "sign", points: [[54, 6, 11.5]] }], maxGapM: 2, toleranceM: 0.01, maxRays: observers.length,
    });
    if (!result.complete) throw Error("Incomplete visibility analysis");
    return result.rows;
  }
  const clear = await view(false);
  const gaps = new Map(clear.filter(row => row.reason === "terrainGap").map(row => [row.stationM, row]));
  const screened = (await view(true)).map(row => gaps.get(row.stationM) ?? row);
  return { kind: "sightline", terrain: profile.values, screened, clear } as const;
}

// Load the two graph modules only when the reader requests the CSV.
async function visit(base: string) {
  const graph = await openSpatial({ relateWasm, spatialWasm });
  try {
    const frame = "valley", datum = "local-benchmark";
    await graph.query(await (await sample(base, "routing/valley.cypher")).text());
    const file = new File([await (await sample(base, "routing/valley.csv")).blob()], "valley.csv");
    checked(await graph.run("geo-import", {
      label: "Visit", key: "id", frame, "lon-column": "x", "lat-column": "y",
    }, file));
    const { rows } = await graph.query(
      "MATCH (v:Visit) RETURN v.key AS id, v.loc.x AS x, v.loc.y AS y, v.grade AS grade, v.deckM AS deck, v.waterM AS water"
    );
    if (rows.length !== 1 || rows[0].id !== "V1") throw Error("Expected one valley visit");
    const { x, y, grade, deck, water } = rows[0];
    const router = await graph.router({ profile: "drive" });
    try {
      const trip = router.waypoints(["west", "east"]);
      if (!trip.ok || trip.geometry.type !== "LineString") throw Error("Missing eastbound route");
      const segmentIds = trip.legs[0].segments.map(s => s.key);
      const line = { frame: trip.frame, geometry: trip.geometry, segmentIds, levels: [1, 1] };
      const [projection] = graph.project(line, [{ at: [Number(x), Number(y)], level: Number(grade) }], 0.1);
      if (projection.status !== "unique") throw Error("Uncertain deck position");
      const hit = projection.candidates[0];
      const geom = "LINESTRING(" + trip.geometry.coordinates.map(p => p.join(" ")).join(",") + ")";
      const visits = graph.overlay({
        routes: [{ id: "road", frame, geom }],
        targets: [{ id: "creek", frame, geom: "LINESTRING(30 -10,30 10)" }],
        toleranceM: 0.01, clip: true,
      });
      const cross = visits[0];
      if (visits.length !== 1 || cross.kind !== "crossing" || cross.startM !== hit.distanceM ||
          cross.segment !== hit.edge || hit.segmentId !== "deck/0/f") throw Error("Visit off crossing");
      const interval = { startM: cross.startM, endM: cross.endM };
      const review = graph.assessCrossing({
        pair: [cross.route, cross.target], occurrence: cross.occurrence,
        atM: hit.distanceM, lengthM: trip.lengthM, toleranceM: 0.1,
        assertions: [
          { ...interval, id: "deck", subject: "road", source: "inventory", method: "surface-from-height",
            structure: "bridge", elevation: { datum, metres: Number(deck) } },
          { ...interval, id: "water", subject: "creek", source: "gauge", method: "survey",
            context: "water", elevation: { datum, metres: Number(water) } },
        ],
      });
      if (review.pair.join() !== "creek,road" || review.vertical !== "secondAbove" ||
          review.topology !== "unknown") throw Error("Unexpected assessment");
      const fields = { ...interval, part: cross.part, occurrence: cross.occurrence,
        segment: hit.segmentId, edgeFraction: hit.edgeFraction, datum, direction: "east",
        first: review.pair[0], second: review.pair[1], vertical: review.vertical, topology: review.topology };
      await graph.query(`MATCH (v:Visit {key:'V1'}) SET v.startM=$startM, v.endM=$endM,
        v.part=$part, v.occurrence=$occurrence, v.segment=$segment, v.edgeFraction=$edgeFraction,
        v.datum=$datum, v.direction=$direction, v.first=$first, v.second=$second,
        v.vertical=$vertical, v.topology=$topology`, fields);
      const csv = await graph.run("geo-export", { label: "Visit", format: "csv",
        props: ["frame", "grade", "deckM", "waterM", ...Object.keys(fields)] });
      checked(csv);
      if (csv.out.trim().split("\n").length !== 2) throw Error("Expected one exported visit");
      return { csv: csv.out };
    } finally {
      router.free();
    }
  } finally {
    await graph.close();
  }
}

const experiments = { roadside, detour, sightline };
export type Scene = keyof typeof experiments;
export type Experiment = Awaited<ReturnType<(typeof experiments)[Scene]>>;

self.onmessage = async ({ data }: MessageEvent<{ scene: Scene | "visit"; base: string }>) => {
  try {
    self.postMessage(data.scene === "visit" ? await visit(data.base) : await experiments[data.scene](data.base));
  } catch (error) {
    self.postMessage({ error: error instanceof Error ? error.message : String(error) });
  }
};
