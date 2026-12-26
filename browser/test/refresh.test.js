import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { openSpatial } from "../index.js";
import { replay } from "../../examples/refresh/replay.mjs";

test("the two-snapshot lesson repairs only the owned partition", async () => {
  const inputs = JSON.parse(readFileSync(new URL("../../examples/refresh/snapshots.json", import.meta.url)));
  const relateWasm = readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm")));
  const spatialWasm = readFileSync(new URL("../generated/relate_geo_web_bg.wasm", import.meta.url));
  const open = () => openSpatial({ relateWasm, spatialWasm });
  const { now, old } = await replay(open, inputs, { budgets: true });
  assert.equal(old.length, 4);
  assert.deepEqual(now.map(([a, b, m, version]) => [a, b, m.toFixed(2), version]),
    [["B", "C", "33.40", "new"], ["D", "E", "77.92", "new"]]);
});
