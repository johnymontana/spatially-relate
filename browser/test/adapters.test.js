// No WASM instantiation, database, or network calls. Invalid inputs must
// fail at the JavaScript boundary before the bridge can consume them.
import { test } from "node:test";
import assert from "node:assert/strict";
import { bytes, runCommand } from "../commands.js";
import { commandSpec, commands, openSpatial } from "../index.js";
import { execute, syncOntology } from "../metadata.js";
import { isSpatialOntology, spatialOntology } from "../ontology/index.js";

test("manifest lookups isolate nested defaults and reject inherited command names", () => {
  const spec = commandSpec("geo-import");
  spec.flags.find(flag => flag.name === "h3").default.push("9");
  spec.flags.splice(0);
  assert.deepEqual(commandSpec("geo-import").flags.find(flag => flag.name === "h3").default, []);
  assert.throws(() => commands.push("new"), TypeError);
  assert.throws(() => commandSpec("toString"), /Unknown spatial command/);
});

test("flags enforce the manifest's four types before reading any input", async () => {
  const check = flags => runCommand(null, "geo-import", flags);
  for (const [flags, expected] of [
    [null, /object/], [[], /object/], [{ label: 17 }, /--label expects string/],
    [{ limit: 2 ** 53 }, /--limit expects integer/],
    [{ strict: "false" }, /--strict expects boolean/],
    [{ h3: "9" }, /--h3 expects array of strings/],
    [{ h3: ["9", 10] }, /--h3 expects array of strings/],
    [{ h3: Array(1) }, /--h3 expects array of strings/],
  ]) await assert.rejects(check(flags), expected);

  const flags = { label: "Site", limit: 7, strict: false, h3: ["9", "10"], bbox: undefined };
  await assert.rejects(check(flags), /geo-import needs an input/);
});

test("uploads preserve a typed array's byte window and handle browser blobs", async () => {
  const buffer = Uint8Array.of(1, 2, 3, 4);
  const window = buffer.subarray(1, 3);
  for (const value of [window, new Blob([window]), new File([window], "part.csv"), buffer.buffer.slice(1, 3)]) {
    assert.deepEqual([...await bytes(value)], [2, 3]);
  }
  await assert.rejects(bytes("sites.csv"), TypeError);
  await assert.rejects(runCommand(null, "geo-import", {}, { bytes: buffer }), /file name/);
  await assert.rejects(runCommand(null, "geo-import", {}, { files: [] }), /nonempty array/);
  await assert.rejects(runCommand(null, "geo-describe", {}, new File([], "extra.csv")), /takes no input/);
  const badPairs = new File([Uint8Array.of(0xff)], "pairs.csv");
  await assert.rejects(runCommand(null, "geo-route", { mode: "pairs" }, badPairs), /utf-8/i);
});

test("remote sources reject unsupported schemes and credentials on either transportation file", async () => {
  const valid = "https://example.org/part.parquet";
  for (const url of ["file:///part.parquet", "https://user:pass@example.org/part.parquet"]) {
    await assert.rejects(runCommand(null, "geo-inspect", {}, new URL(url)), /without credentials/);
    for (const [segments, connectors] of [[url, valid], [valid, url]]) {
      await assert.rejects(runCommand(null, "overture-to-graph", {
        theme: "transportation", bbox: "-123,45,-122,46", segments, connectors,
      }), /without credentials/);
    }
  }
  await assert.rejects(runCommand(null, "overture-to-graph", { release: "latest" },
    new File([], "part.parquet")), /release or a local/);
});

test("invalid OPFS names and conflicting borrowed handles fail before initialization", async () => {
  for (const uri of ["", "opfs://", "opfs://../city", "opfs://" + "a".repeat(65), "city"]) {
    await assert.rejects(openSpatial({ uri }), /opfs:\/\/name/);
  }
  for (const options of [{ uri: "opfs://city" }, { readOnly: true }, { engineOptions: {} }]) {
    await assert.rejects(openSpatial({ db: {}, ...options }), /on the supplied RelateDb/);
  }
});

test("Cypher parameters stay separate from query text and read-only requests reach the engine", () => {
  const params = { name: "O'Brien\n\"Place\"", values: [1, null, false] };
  const query = "RETURN $name AS name";
  const db = {
    execute(statement, bindings, options) {
      assert.equal(statement, query);
      assert.deepEqual(JSON.parse(bindings), params);
      assert.deepEqual(options, { readOnly: true });
      return JSON.stringify({ rows: [{ name: params.name }], error: null });
    },
  };
  assert.deepEqual(execute(db, query, params, true).rows, [{ name: params.name }]);
  assert.throws(() => execute({ execute: () => '{"error":"bad query"}' }, query), /bad query/);
});

test("a mismatched ontology ownership marker never authorizes a metadata update", () => {
  const custom = spatialOntology("fixtures");
  custom.extensions.custom.profile = "warehouse";
  assert.equal(isSpatialOntology(custom), false);
  const db = {
    execute(statement, _, options) {
      assert.equal(statement, "CALL db.ontology.get('json')");
      assert.equal(options.readOnly, true);
      return JSON.stringify({ rows: [{ ontology: JSON.stringify(custom) }] });
    },
  };
  assert.equal(syncOntology(db, "workspace", true).id, custom.id);
});
