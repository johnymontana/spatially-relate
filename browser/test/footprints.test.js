import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { footprintIndex } from "@johnymontana/spatially-relate/footprints";

const { layer, cases } = JSON.parse(readFileSync(new URL("../../terrain/footprints.json", import.meta.url)));
const { frame } = layer;
test("unsimplified projected sweeps match the native GEOS fixture", () => {
  for (const [name, q, coverage, expected, change] of cases) {
    const index = footprintIndex(layer);
    const before = index.query({ frame, ...q });
    assert(index.current(before));
    if (change) {
      index.replaceTile(...change);
      assert(!index.current(before));
    }
    const after = index.query({ frame, ...q });
    assert.equal(after.coverage, coverage, name);
    assert.equal(after.generation, change ? 1 : 0);
    assert.deepEqual(
      after.hits.map((h) => h.id),
      expected.map((e) => e[0]),
      name,
    );
    assert.deepEqual(after.ring[0], after.ring.at(-1));
    assert.equal(new Set(after.tiles).size, after.tiles.length);
    for (const [i, [id, relation, distance]] of expected.entries()) {
      const { distanceM, relation: actual, ...source } = after.hits[i];
      assert.equal(actual, relation, name);
      assert(Math.abs(distanceM - distance) <= 1e-6, name);
      assert.deepEqual(
        source,
        layer.features.find((f) => f.id === id),
      );
    }
    if (change) {
      assert(after.diagnostics.some((d) => d.includes(change[0])));
      index.replaceTile(change[0], layer.version);
      assert(!index.current(after));
      assert.equal(index.query({ frame, ...q }).coverage, "complete");
    }
  }
});

test("invalid geometry, duplicate identifiers and missing coverage stay unknown", () => {
  const query = { frame, start: [20, 40] };
  const a = layer.features[0];
  const invalid = {
    ...a,
    polygons: [
      [
        [
          [0, 0],
          [8, 8],
          [8, 0],
          [0, 8],
          [0, 0],
        ],
      ],
    ],
  };
  for (const inputs of [{ features: [invalid] }, { features: [a, a] }, { features: null }, { outline: [] }]) {
    const r = footprintIndex({ ...layer, ...inputs }).query(query);
    assert.equal(r.coverage, "unknown");
    assert(r.diagnostics.length > 0);
  }
  const index = footprintIndex(layer);
  for (const bad of [{ frame: "other" }, { driftM: -1 }, { radiusM: NaN }, { radiusM: 1e9 }]) {
    assert.throws(() => index.query({ ...query, ...bad }), RangeError);
  }
  assert.throws(() => footprintIndex({ ...layer, frame: "EPSG:4326" }), RangeError);
});

test("the index retains an independent snapshot across input and output changes", () => {
  const mutable = structuredClone(layer);
  const index = footprintIndex(mutable);
  mutable.features[0].polygons[0][0][0][1] = 900;
  const q = { frame, start: [100, 110.01] };
  const first = index.query(q);
  assert.equal(first.hits[0].polygons[0][0][0][1], 110);
  assert.throws(() => (first.hits[0].polygons[0][0][0][1] = 500));
  assert(!footprintIndex(layer).current(first));
  assert.deepEqual(index.query(q), first);
});
