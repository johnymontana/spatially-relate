// Feed identical inputs to the public package methods and the installed
// command. Keep feature ordering, validity bits and offsets observable.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

export function browserAnalysis(store, interiorMetres) {
  return async (operation, request) => {
    switch (operation) {
      case "buffer": case "union": case "clip": case "difference": case "simplify":
        return store.deriveGeometry(operation, request);
      case "corridor": return store.corridor(request.line, request.radiusM);
      case "substring": return store.substring(request.line, request.start, request.end, request.unit);
      case "project": return store.project(request.line, request.points, request.radiusM);
      case "overlay": return store.overlay(request);
      case "overlay-windows": return [...store.overlayWindows(request.input, request.segments)];
      case "interior-metres": return interiorMetres(request.rows);
      case "assess-crossing": return store.assessCrossing(request);
      case "feature-page": {
        const page = await store.featurePage(request);
        // Match the native JSON encoding of owned arrays and NaN.
        return JSON.parse(JSON.stringify(page, (_, value) =>
          ArrayBuffer.isView(value) ? Array.from(value) : value));
      }
      default: throw Error("Unhandled operation " + operation);
    }
  };
}

const read = path => JSON.parse(readFileSync(path, "utf8"));

export async function analyses(run) {
  const results = {};
  for (const operation of ["corridor", "substring", "project"]) {
    results[operation] = await run(operation, read("geometry/" + operation + ".json"));
  }
  for (const op of ["buffer", "union", "clip", "difference", "simplify"]) {
    results[op] = await run(op, read("geometry/" + op + ".json"));
  }
  const site = results.buffer.results.find(v => v.id === "site");
  assert.ok(Math.abs(site.parts[0].areaM2 - Math.PI * 4) < 0.01);
  assert.deepEqual(results.union.results[0].contributors, ["a", "b", "copy", "inner", "island"]);
  const road = results.clip.results.find(v => v.id === "road");
  assert.deepEqual(road.parts.map(p => [p.startM, p.endM, p.lengthM]), [[2,6,4],[8,12,4]]);
  assert.equal(results.difference.results.find(v => v.id === "removed").emptyReason, "removed");
  assert.equal(results.simplify.results.find(v => v.id === "road").parts[0].vertices, 2);
  const yard = read("geometry/buffer.json").features.find(v => v.id === "yard");
  results.setback = await run("buffer", { radiusM: -6, features: [yard] });
  assert.equal(results.setback.results[0].emptyReason, "collapsed");
  assert.equal(results.substring.lengthM, 500);
  assert.deepEqual(results.project.map(p => p.status), ["ambiguous", "unique"]);
  const input = read("public/fixtures/terrain/overlay.json");
  results.encounters = await run("overlay", input);
  results.windows = await run("overlay-windows", {input, segments: 1});
  assert.deepEqual(results.windows.flatMap(w => w.rows), results.encounters);
  results.coverage = await run("interior-metres", {rows: results.encounters});
  assert.equal(results.coverage, 60);
  results.crossing = await run("assess-crossing", read("public/fixtures/terrain/crossing.json"));
  assert.equal(results.crossing.topology, "unknown");

  const options = {
    label: "Building", join: {from: "Street", type: "NEAR"},
    properties: ["name", "height", "missing"],
  };
  const all = await run("feature-page", options);
  assert.deepEqual(all.keys, ["long", "shared"]);
  assert.deepEqual(all.attributes.missing.valid, [0, 0]);
  const first = await run("feature-page", {...options, limit: 1});
  assert.equal(first.next, "long");
  const second = await run("feature-page", {...options, limit: 1, after: first.next});
  assert.equal(second.next, null);
  assert.deepEqual(second.ringOffsets, [0, 5, 10]);
  assert.deepEqual([...first.coordinates, ...second.coordinates], all.coordinates);
  assert.deepEqual([...first.sources, ...second.sources], all.sources);
  assert.deepEqual([...first.targets, ...second.targets.map(i => i + first.keys.length)], all.targets);
  results.pages = {all, first, second};
  return results;
}
