import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { openRaster, surfaceFromHeight } from "../raster.js";
import { rasterQuery } from "../generated/relate_geo_raster.js";
import { rampReader } from "../../examples/terrain/ramp-reader.mjs";

const assets = { rasterWasm: readFileSync(new URL("../generated/relate_geo_raster_bg.wasm", import.meta.url)) };
const { band, profile, zones, data, sight } = JSON.parse(readFileSync(new URL("../../fixtures/terrain/raster.json", import.meta.url)));
const grid = (spec = {}, values = data, valid) => openRaster({ ...band, ...spec },
  { data: Float64Array.from(values), valid }, assets);

test("windowed COG, north-up affine, zero and missing samples", async () => {
  const { spec, pixels } = rampReader(readFileSync(new URL("../../fixtures/terrain/ramp.tif", import.meta.url)));
  const dem = await openRaster(spec, pixels, assets);
  const points = [[7.40005,43.90005],[7.40005,43.90025],[7.40025,43.90015],[8,43.9]];
  const result = await dem.points({ frame: "WGS84", points }, { tileSize: 2, maxBytes: 96 });
  assert.deepEqual([...result.values], [0,20,NaN,NaN]);
  assert.deepEqual([...result.quality], [0,0,2,1]);
  assert.equal(result.coverage, 0.5);
  assert.deepEqual(result.resolution, [0.0001,0.0001]);
  assert.ok(result.usage.decodedBytes <= 96);
  const line = await dem.profile({ frame: "WGS84", line: points.slice(0,2), stepM: 10 });
  assert.ok(Math.abs(line.lengthM - 22.23) < 0.1);
  assert.equal(line.values.at(-1), 20);
});

test("sampling, masks, arithmetic, frame, datum and class compatibility", async () => {
  const dem = await grid({ scale: 2, offset: 3 });
  const sample = { frame: "yard", points: [[0,0],[1.5,0.5],[4,4]], method: "bilinear" };
  const result = await dem.points(sample);
  assert.deepEqual([...result.values], [3,8,27]);
  await assert.rejects(dem.points({ ...sample, frame: "WGS84" }), /frame/);
  const mask = new Uint8Array(25).fill(1);
  mask[1] = 0;
  const tops = await grid({ kind: "height" }, data, mask);
  const height = await tops.points(sample);
  const surface = surfaceFromHeight(result, height);
  assert.deepEqual([...surface.values], [3,NaN,39]);
  assert.deepEqual([...surface.valid], [1,0,1]);
  const mismatch = await grid({ datum: "unknown", kind: "height" });
  const bad = await mismatch.points(sample);
  assert.throws(() => surfaceFromHeight(result, bad), /datum/);
  const cover = await grid({ kind: "class" });
  await assert.rejects(cover.points(sample), /nearest/);
  assert.deepEqual([...(await cover.points({ ...sample, method: "nearest" })).values], [0,4,12]);
});

test("samples are transferable typed columns that tell outside from no data", async () => {
  // Cell (column, row) holds column + 1000 × row. One cell is masked and one is NaN.
  const [width, height, count] = [300, 200, 50000];
  const field = Float64Array.from({ length: width * height }, (_, i) => i % width + 1000 * Math.floor(i / width));
  const mask = new Uint8Array(field.length).fill(1);
  mask[1] = 0;
  field[2] = NaN;
  const dem = await openRaster({ ...band, width, height }, { data: field, valid: mask }, assets);
  let seed = 1;
  const next = () => (seed = (seed * 1664525 + 1013904223) >>> 0) / 2 ** 32;
  const points = [[0,0],[1,0],[2,0],[-1,0],[299.5,0],
    ...Array.from({ length: count - 5 }, () => [next() * 340 - 20, next() * 240 - 20])];
  const result = await dem.points({ frame: "yard", points });
  for (const key of ["stationM","offsetM","x","y","values"]) assert.ok(result[key] instanceof Float64Array);
  for (const key of ["valid","quality"]) assert.ok(result[key] instanceof Uint8Array);
  assert.deepEqual([result.stationM.length, result.offsetM.length], [0, 0]);
  // A real zero, a masked cell, a NaN cell and two positions off the grid.
  assert.deepEqual([...result.values.slice(0, 5)], [0, NaN, NaN, NaN, NaN]);
  assert.deepEqual([...result.valid.slice(0, 5)], [1, 0, 0, 0, 0]);
  assert.deepEqual([...result.quality.slice(0, 5)], [0, 2, 2, 1, 1]);
  let valid = 0;
  points.forEach(([x, y], i) => {
    const [col, row] = [Math.floor(x + 0.5), Math.floor(y + 0.5)];
    const inside = col >= 0 && col < width && row >= 0 && row < height;
    const quality = !inside ? 1 : row === 0 && (col === 1 || col === 2) ? 2 : 0;
    assert.equal(result.quality[i], quality);
    assert.equal(result.valid[i], quality === 0 ? 1 : 0);
    assert.ok(Object.is(result.values[i], quality === 0 ? col + 1000 * row : NaN));
    assert.ok(result.x[i] === x && result.y[i] === y);
    valid += result.valid[i];
  });
  assert.ok(valid > 30000 && valid < count - 5000);
  assert.equal(result.coverage, valid / count);

  // Each column owns its buffer, so a worker can transfer it.
  for (const key of ["x","y","values","valid","quality"]) {
    assert.equal(result[key].buffer.byteLength, result[key].byteLength);
  }
  const moved = structuredClone(result.values, { transfer: [result.values.buffer] });
  assert.deepEqual([moved.length, result.values.length], [count, 0]);
  assert.equal((await dem.points({ frame: "yard", points: [[3,1]] })).values[0], 1003);

  // An unresolved offset has no position either.
  const turn = await (await grid()).profile({ ...profile, line: [...profile.line, profile.line[0]] });
  assert.ok(turn.stationM instanceof Float64Array && turn.stationM.length === turn.values.length);
  assert.deepEqual([turn.quality[12], turn.x[12], turn.y[12], turn.values[12]], [3, NaN, NaN, NaN]);

  // No sample is written as text on the way out of the module.
  const reply = await rasterQuery(JSON.stringify(dem.band), "{}", "points",
    JSON.stringify({ frame: "yard", points: [[0,0],[-1,0]] }),
    (x, y, w, h) => x === undefined ? undefined : new Float64Array(w * h).fill(7));
  assert.deepEqual([...reply.values], [7, NaN]);
  const { result: rest } = JSON.parse(reply.text);
  assert.deepEqual([rest.values, rest.x, rest.quality, rest.coverage], [[], [], [], 0.5]);
});

test("a 0–360° global grid takes -180..180 positions and joins its seam", async () => {
  const globe = { source: "model", layer: "field", kind: "continuous", frame: "WGS84",
    datum: "unknown", units: "K", affine: [1,0,0,0,-1,90], pixel: "center", width: 360, height: 181 };
  const wave = lon => Math.cos(lon * Math.PI / 180);
  const field = Float64Array.from({ length: 360 * 181 }, (_, i) => wave(i % 360));
  const seam = (wave(359) + wave(0)) / 2;
  const model = await openRaster(globe, { data: field }, assets);
  const result = await model.points({ frame: "WGS84", method: "bilinear",
    points: [[-0.5,20],[359.5,20],[-170,0],[190,0],[180,-90],[-180,90]] });
  assert.deepEqual([...result.quality], [0,0,0,0,0,0]);
  assert.ok(Math.abs(result.values[0] - seam) < 1e-12);
  assert.equal(result.values[1], result.values[0]);
  assert.equal(result.values[2], wave(190));
  assert.deepEqual([...result.values.slice(3)], [wave(190), -1, -1]);
  const line = await model.profile({ frame: "WGS84", line: [[-1.5,10],[1.5,10]], stepM: 20000,
    method: "bilinear" });
  assert.equal(line.coverage, 1);
  const { zones: [zone] } = await model.zones({ frame: "WGS84", zones: [{ id: "greenwich",
    geometries: ["POLYGON((-3.3 40.2,4.4 40.2,4.4 44.4,-3.3 44.4,-3.3 40.2))"] }] });
  assert.deepEqual([zone.included, zone.valid, zone.outside], [32, 32, 0]);
  assert.deepEqual([zone.values.min, zone.values.max], [wave(4), wave(0)]);

  const windows = [];
  const tiles = await openRaster(globe, { readWindow({ x, y, width, height }) {
    assert.ok(x >= 0 && y >= 0 && x + width <= 360 && y + height <= 181);
    windows.push(x);
    const data = new Float64Array(width * height);
    for (let row = 0; row < height; row++) {
      data.set(field.subarray((y + row) * 360 + x, (y + row) * 360 + x + width), row * width);
    }
    return { data };
  } }, assets);
  const tiled = await tiles.points({ frame: "WGS84", method: "bilinear", points: [[-0.5,20]] },
    { tileSize: 64 });
  assert.equal(tiled.values[0], result.values[0]);
  assert.deepEqual(windows, [320, 0]);
  await assert.rejects(openRaster({ ...globe, width: 361 }, { data: field }, assets), /360/);
  await assert.rejects(openRaster({ ...globe, height: 182 }, { data: field }, assets), /pole/);
});

test("signed profiles, reversal, cusps, seams and a bounded cache", async () => {
  const dem = await grid();
  const result = await dem.profile(profile, { tileSize: 2, cacheTiles: 2 });
  assert.deepEqual([...result.values.slice(0,3)], [2,4,6]);
  assert.deepEqual(result.validMetres, [4,4,4]);
  assert.ok(result.usage.peakCacheBytes <= 64);
  const reversed = await dem.profile({ ...profile, line: [...profile.line].reverse() });
  for (const k of ["x","y","values"]) assert.deepEqual(reversed[k].reverse(), result[k]);
  const turn = { ...profile, line: [...profile.line, profile.line[0]] };
  const cusp = await dem.profile(turn);
  assert.deepEqual([...cusp.quality.slice(12,15)], [3,0,3]);
  const explicit = await dem.profile({ ...turn, tangents: Array.from({ length: 9 }, () => [1,0]) });
  assert.equal(explicit.coverage, 1);
  const diagonal = await dem.profile({ ...profile, line: [[1,1],[3,3]], offsetsM: [-0.5,0,0.5] });
  diagonal.values.forEach((v,i) => assert.ok(Math.abs(v - diagonal.x[i] - 2*diagonal.y[i]) < 1e-9));
});

test("overlapping zones, no-data, percentiles, exclusions and class counts", async () => {
  const mask = new Uint8Array(25).fill(1);
  mask[0] = 0;
  const dem = await grid({},data,mask);
  const report = await dem.zones(zones, { tileSize: 1 });
  assert.deepEqual(report.zones, (await dem.zones(zones, { tileSize: 5 })).zones);
  const [roof,tiny,edge] = report.zones;
  assert.deepEqual([roof.included,roof.valid,roof.validAreaM2,roof.coverage], [8,7,7,0.875]);
  assert.equal(roof.values.median, 4);
  assert.ok(Math.abs(roof.values.percentiles[1][1]-5.4) < 1e-9);
  assert.equal(tiny.included, 0);
  assert.equal(edge.outside, 1);
  assert.equal(edge.values, null);
  const cover = await grid({ kind: "class" });
  const classes = await cover.zones({ ...zones, percentiles: [] });
  assert.deepEqual(classes.zones[0].values.histogram, { 0:1, 1:1, 2:2, 4:2, 5:1, 6:1 });
  const high = await grid({}, data.with(12,1000));
  const excluded = structuredClone(zones);
  excluded.zones[0].exclude = ["POLYGON((1.5 1.5,2.5 1.5,2.5 2.5,1.5 2.5,1.5 1.5))"];
  assert.equal((await high.zones(zones)).zones[0].values.max, 1000);
  assert.equal((await high.zones(excluded)).zones[0].values.max, 5);
});

test("area weights give a global mean, coverage by area and weighted percentiles", async () => {
  const globe = { source: "model", layer: "field", kind: "continuous", frame: "WGS84",
    datum: "unknown", units: "K", affine: [1,0,0,0,-1,90], pixel: "corner", width: 360, height: 180 };
  // cos² of each cell's central latitude: 1/2 over the centres, about 2/3 over the surface.
  const warmth = row => Math.cos((89.5 - row) * Math.PI / 180) ** 2;
  const field = Float64Array.from({ length: 360 * 180 }, (_, i) => warmth(Math.floor(i / 360)));
  const valid = new Uint8Array(field.length).fill(1).fill(0, 0, 10 * 360);
  const world = "POLYGON((-180 -90,-90 -90,0 -90,90 -90,180 -90,180 0,180 90,90 90,0 90,-90 90,-180 90,-180 0,-180 -90))";
  const request = { frame: "WGS84", zones: [{ id: "world", geometries: [world] }] };
  const model = await openRaster(globe, { data: field }, assets);
  const { zones: [plain] } = await model.zones(request);
  const { zones: [all] } = await model.zones({ ...request, weights: "area" });
  assert.ok(Math.abs(plain.values.mean - 0.5) < 1e-12);
  assert.ok(Math.abs(all.values.mean - 2 / 3) < 2e-3);
  assert.deepEqual([all.weights, all.coverage, all.includedAreaM2], ["area", 1, all.validAreaM2]);
  assert.equal(all.values.mean, all.values.integralM2 / all.validAreaM2);
  assert.ok(Math.abs(all.validAreaM2 / 510065621724089 - 1) < 1e-9);
  assert.deepEqual(Object.keys(plain).sort(), ["bufferBytes","coverage","id","included","method",
    "outside","valid","validAreaM2","values"]);
  assert.deepEqual(Object.keys(plain.values).sort(), ["max","mean","median","min","percentiles"]);
  assert.deepEqual(plain, (await model.zones({ ...request, weights: "equal" })).zones[0]);

  // Ten rows without data north of 80°N are 5.6% of the centres and 0.8% of the area.
  const gap = await openRaster(globe, { data: field, valid }, assets);
  const strict = { ...request, minCoverage: 0.99 };
  const { zones: [counted] } = await gap.zones(strict);
  const { zones: [most] } = await gap.zones({ ...strict, weights: "area" });
  assert.deepEqual([counted.coverage, counted.values], [170 / 180, null]);
  assert.equal(most.coverage, most.validAreaM2 / most.includedAreaM2);
  assert.ok(Math.abs(most.coverage - (1 + Math.sin(80 * Math.PI / 180)) / 2) < 1e-4);
  assert.ok(most.values.std > 0);

  // Every cell of the yard grid covers 1 m², so its statistics keep their values.
  const mask = new Uint8Array(25).fill(1);
  mask[0] = 0;
  const dem = await grid({}, data, mask);
  const [roof] = (await dem.zones(zones)).zones;
  const [byArea,, edge] = (await dem.zones({ ...zones, weights: "area" })).zones;
  const { std, integralM2, ...same } = byArea.values;
  assert.deepEqual(same, roof.values);
  assert.deepEqual([integralM2, byArea.includedAreaM2, byArea.coverage], [24, 8, 0.875]);
  assert.ok(Math.abs(std - Math.sqrt(138 / 49)) < 1e-12);
  assert.deepEqual([edge.outside, edge.includedAreaM2, edge.values], [1, 2, null]);
  const cover = await grid({ kind: "class" });
  const [codes] = (await cover.zones({ ...zones, percentiles: [], weights: "area" })).zones;
  assert.deepEqual(codes.values, { histogram: { 0:1, 1:1, 2:2, 4:2, 5:1, 6:1 },
    areaM2: { 0:1, 1:1, 2:2, 4:2, 5:1, 6:1 } });
  await assert.rejects(dem.zones({ ...zones, weights: "cell" }), /unknown variant/);
});

test("approach windows, self exclusion, gaps, terrain and incomplete ray budgets", async () => {
  const plane = new Float64Array(25);
  const flat = await grid({},plane);
  const result = await flat.visibility(sight);
  assert.deepEqual(result.rows.map(r => r.state), ["blocked","blocked","outOfView","visible"]);
  assert.equal(result.rows[0].blocker, "shed");
  assert.equal(result.windows.length, 3);
  const hint = await flat.visibility({ ...sight, obstacles: [{ ...sight.obstacles[0], certain: false }] });
  assert.equal(hint.rows[0].state, "unknown");
  const self = await flat.visibility({ ...sight, obstacles: [{ ...sight.obstacles[0], owner: "hut" }], maxRays: 2 });
  assert.equal(self.rows[0].state, "visible");
  assert.equal(self.nextStation, 2);
  assert.deepEqual(self.incompleteM, [2,9]);
  assert.equal(self.complete, false);
  const rest = await flat.visibility({ ...sight, offset: 2 });
  assert.deepEqual(rest.rows, result.rows.slice(2));
  const high = await grid({},plane.with(12,5));
  const ridge = await high.visibility({ ...sight, obstacles: [] });
  assert.equal(ridge.rows[0].reason, "terrain");
  const missing = await grid({},plane.with(12,NaN));
  const gap = await missing.visibility({ ...sight, obstacles: [] });
  assert.equal(gap.rows[0].state, "unknown");
});

test("budget preflight and cooperative abort do not return partial authority", async () => {
  const controller = new AbortController();
  let calls = 0;
  const dem = await openRaster(band, { async readWindow({ width, height, signal }) {
    assert.equal(signal, controller.signal);
    calls++;
    controller.abort();
    return { data: new Uint8Array(width * height) };
  } }, assets);
  await assert.rejects(dem.profile(profile, { maxBytes: 1 }), /budget/);
  assert.equal(calls, 0);
  await assert.rejects(dem.visibility(sight, { signal: controller.signal }), { name: "AbortError" });
  assert.equal(calls, 1);
  await assert.rejects(dem.profile(profile, { signal: controller.signal }), { name: "AbortError" });
  assert.equal(calls, 1);
});

test("only complete sight-line models yield accepted-window facts", async () => {
  const { sightFacts } = await import("../../examples/terrain/review.mjs");
  const flat = await grid({}, new Float64Array(25));
  const q = { ...sight, obstacles: [], completeObstacles: true };
  const report = await flat.visibility(q);
  const visits = sightFacts("s", report);
  assert.deepEqual(visits.map(v => v.occurrence), ["0","3"]);
  const partial = await flat.visibility({ ...q, maxRays: 1 });
  assert.throws(() => sightFacts("s", partial), /Incomplete/);
  const uncertain = await flat.visibility(sight);
  assert.throws(() => sightFacts("s", uncertain), /Incomplete/);
});

test("observer identity and exact stations survive paging across targets", async () => {
  const dem = await grid();
  const observers = [900.8498630360483,900.8498630360485].map(stationM=>({...sight.observers[0],stationM}));
  const targets = [sight.targets[0],{...sight.targets[0],id:"other"}];
  const query = {...sight,observers,targets,maxRays:2};
  const first = await dem.visibility(query);
  const last = await dem.visibility({...query,offset:first.nextStation});
  assert.deepEqual([...first.rows,...last.rows].map(r=>[r.observerIndex,r.stationM]),
    observers.flatMap(({stationM},i)=>targets.map(()=>[i,stationM])));
});
