import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { openRaster } from "../raster.js";

const assets = { rasterWasm: readFileSync(new URL("../generated/relate_geo_raster_bg.wasm", import.meta.url)) };
const ellipsoid = 510065621724089;
const world = "POLYGON((-180 -90,-90 -90,0 -90,90 -90,180 -90,180 0,180 90,90 90,0 90,-90 90,-180 90,-180 0,-180 -90))";
const open = (spec, value) => openRaster({ source: "model", layer: "field", kind: "continuous",
  frame: "WGS84", datum: "unknown", units: "K", pixel: "corner", ...spec },
{ data: Float32Array.from({ length: spec.width * spec.height }, (_, i) => value(i % spec.width, Math.floor(i / spec.width))) }, assets);
const zone = async (model, geometry, options = {}, limits) => (await model.zones({ frame: "WGS84",
  zones: [{ id: "zone", geometries: [geometry] }], ...options }, limits)).zones[0];

test("area weights hold for the wide columns of a zonal mean", async () => {
  // 288 - 40 sin²(lat), whose mean over the ellipsoid is 274.61886. Sampled at
  // the centres of one-degree rows, its area-weighted mean is 274.61853.
  for (const width of [1, 2, 3, 4, 360]) {
    const model = await open({ affine: [360 / width,0,-180,0,-1,90], width, height: 180 },
      (_, row) => 288 - 40 * Math.sin((89.5 - row) * Math.PI / 180) ** 2);
    const all = await zone(model, world, { weights: "area", minCoverage: 1 });
    assert.ok(Math.abs(all.values.mean - 274.61853) < 1e-5);
    assert.ok(Math.abs(all.values.mean - 274.61886) < 5e-4);
    assert.ok(all.values.std > 10 && all.values.median < all.values.max);
    assert.ok(Math.abs(all.validAreaM2 / ellipsoid - 1) < 1e-12);
    assert.equal((await zone(model, world)).validAreaM2, all.validAreaM2);
  }
});

test("cells without area return null values, never a null mean", async () => {
  // A residue of rotation has these cells measured corner to corner, a full turn apart.
  const model = await open({ affine: [0,360,-180,-10,1e-17,90], width: 18, height: 1 }, col => col);
  const all = await zone(model, world, { weights: "area" });
  assert.deepEqual([all.valid, all.coverage, all.values], [18, 0, null]);
});

test("positions on the seam, a pole and a one-cell axis read their own cell", async () => {
  const wide = await open({ affine: [360 / 2040,0,-180,0,-45,90], width: 2040, height: 4 }, (col, row) => col + 10000 * row);
  const seam = await wide.points({ frame: "WGS84", points: [[180,80],[-180,80],[0.05,-90],[0.05,-89.99999999999999]] });
  assert.deepEqual([...seam.values], [0, 0, 31020, 31020]);
  const thin = await open({ affine: [0.1,0,-0.09,0,-1,3], pixel: "center", width: 1, height: 3 }, (_, row) => row);
  assert.deepEqual([...(await thin.points({ frame: "WGS84", points: [[-0.04,3],[-0.04,1]] })).values], [0, 2]);
});

test("a missing pole row lowers coverage and each candidate is charged once", async () => {
  const cap = "POLYGON((-180 88.5,-90 88.5,0 88.5,90 88.5,180 88.5,180 90,90 90,0 90,-90 90,-180 90,-180 88.5))";
  const model = await open({ affine: [1,0,0,0,-1,89], pixel: "center", width: 360, height: 179 }, () => 5);
  const north = await zone(model, cap, { minCoverage: 0.9 });
  assert.deepEqual([north.included, north.valid, north.outside, north.coverage, north.values], [720, 360, 360, 0.5, null]);
  const region = await open({ affine: [0.1,0,200,0,-0.1,30], width: 1000, height: 600 }, () => 1);
  const all = await zone(region, "POLYGON((-160 -30,-60 -30,-60 30,-160 30,-160 -30))");
  assert.deepEqual([all.included, all.valid], [600000, 600000]);
});

test("a zone wider than the tile cache reads each tile once", async () => {
  const north = "POLYGON((-180 0,-90 0,0 0,90 0,180 0,180 80,90 80,0 80,-90 80,-180 80,-180 0))";
  const field = Float32Array.from({ length: 1440 * 721 }, (_, i) => i % 11 ? 280 + 0.1 * (i % 97) : NaN);
  const reads = [];
  const model = await openRaster({ source: "model", layer: "field", kind: "continuous", frame: "WGS84",
    datum: "unknown", units: "K", affine: [0.25,0,-180,0,-0.25,90], pixel: "center", width: 1440, height: 721 }, {
    readWindow({ x, y, width, height }) {
      reads.push(`${x},${y}`);
      return { data: Float32Array.from({ length: width * height },
        (_, i) => field[(y + Math.floor(i / width)) * 1440 + x + i % width]) };
    },
  }, assets);
  for (const weights of ["equal", "area"]) {
    const request = { frame: "WGS84", weights, percentiles: [10,90], zones: [{ id: "north", geometries: [north] }] };
    const results = [];
    for (const limits of [undefined, { cacheTiles: 1 }, { cacheTiles: 12 }]) {
      reads.length = 0;
      const { usage, zones } = await model.zones(request, limits);
      assert.deepEqual([usage.reads, reads.length, new Set(reads).size], [36, 36, 36]);
      results.push(zones);
    }
    assert.deepEqual(results[1], results[0]);
    assert.deepEqual(results[2], results[0]);
    const all = { ...request, zones: [{ id: "world", geometries: [world] }] };
    await assert.rejects(model.zones(all), /cell budget/);
    const whole = await model.zones(all, { maxCells: 1038961 });
    assert.deepEqual([whole.zones[0].included, whole.usage.reads], [1440 * 721, 72]);
  }
});

test("a profile passes over a pole", async () => {
  const model = await open({ affine: [1,0,0,0,-1,90], pixel: "center", width: 360, height: 181 }, (_, row) => 90 - row);
  const run = await model.profile({ frame: "WGS84", line: [[-60.5,85.25],[30,90],[119.5,85.25]], stepM: 5000, method: "bilinear" });
  assert.equal(run.coverage, 1);
  assert.equal(run.validMetres[0], run.lengthM);
  run.values.forEach((value, i) => assert.ok(Math.abs(value - run.y[i]) < 1e-9));
  assert.ok(Math.max(...run.values) > 89.95);
});
