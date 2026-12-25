import assert from "node:assert/strict";

// Compare by identity. Preserve ordered coordinate, step and attribute arrays.
export function equivalent(actual, expected, path = "graph") {
  if (typeof expected === "number" && typeof actual === "number") {
    assert.ok(Math.abs(actual - expected) <= Math.max(1, Math.abs(expected)) * 1e-8,
      path + " expected " + expected + ", received " + actual);
  } else if (expected !== null && typeof expected === "object") {
    assert.ok(actual && typeof actual === "object", "missing " + path);
    assert.equal(Array.isArray(actual),Array.isArray(expected),path);
    assert.deepEqual(Object.keys(actual).sort(), Object.keys(expected).sort(), path);
    for (const key of Object.keys(expected)) equivalent(actual[key],expected[key],path+"."+key);
  } else assert.equal(actual,expected,path);
}
