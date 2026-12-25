import {test} from "node:test";
import assert from "node:assert/strict";
import {equivalent} from "./compare.mjs";

test("equal counts do not hide direction or unit regressions", () => {
  const reference = {arc17:{unit:"m",geom:"LINESTRING(0 0,1 0)"}};
  for (const [field, value] of [["unit","km"],["geom","LINESTRING(1 0,0 0)"]]) {
    const copy = structuredClone(reference);
    copy.arc17[field] = value;
    assert.throws(() => equivalent(copy,reference), new RegExp("arc17." + field));
  }
});

test("ordered page vectors preserve validity and array type", () => {
  const values = {attributes:{height:{valid:[1,0], values:[0,0]}}};
  for (const valid of [[0,1], {0:1, 1:0}]) {
    const actual = structuredClone(values);
    actual.attributes.height.valid = valid;
    assert.throws(() => equivalent(actual,values), /attributes.height.valid/);
  }
});
