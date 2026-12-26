import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import assert from "node:assert/strict";
import { open } from "./locked.mjs";

// Paths in the repository's fixtures/ at e90a325344c2c4d7e424b2910b79547f4c4a8671.
const manifest = readFileSync(new URL("SHA256SUMS", import.meta.url), "utf8").trim();
const files = new Map();
for (const entry of manifest.split("\n")) {
  const [digest, path] = entry.split("  ");
  const bytes = readFileSync(new URL("../../fixtures/" + path, import.meta.url));
  assert.equal(createHash("sha256").update(bytes).digest("hex"), digest, "Changed file " + path);
  files.set(path, new File([bytes], path.split("/").at(-1)));
}

function survey(parts) {
  const name = "adversarial/utm10n-esri-prj.";
  return ["shp", "shx", "dbf", "prj"].map(ext => {
    if (!parts.has(name + ext)) throw Error("Missing survey sidecar " + name + ext);
    return parts.get(name + ext);
  });
}

const fetchOnline = globalThis.fetch;
globalThis.fetch = () => { throw Error("No network in this example"); };
const graph = await open();
try {
  const overture = "overture-to-graph";
  const buildings = files.get("overture/buildings.parquet");
  const keys = async query => (await graph.query(query)).rows.map(row => row.k);
  const check = async (command, flags, source, query, expected, skipped = 0) => {
    const plan = await graph.plan(command, flags, source);
    const run = await graph.run(command, flags, source, { plan });
    assert.equal(run.status, "complete");
    assert.equal(run.skipped, skipped);
    if (skipped) assert.match(run.warnings.join(" "), /place-bad/);
    else assert.deepEqual(run.warnings, []);
    assert.deepEqual(await keys(query), expected);
    console.log(plan.uploadBytes, "bytes ·", expected, run.warnings);
    return plan;
  };
  await check("geo-import", { label: "Downtown" }, files.get("downtown-buildings.geojson"),
    "MATCH (n:Downtown) RETURN n.key AS k ORDER BY k", ["b1", "b2", "b3", "b4"]);
  await check("geo-import", { label: "Survey", key: "site_id" }, survey(files),
    "MATCH (n:Survey) RETURN n.key AS k ORDER BY k", ["101", "102", "103", "104", "105"]);
  await check(overture, { theme: "places" },
    [...files].filter(([path]) => path.startsWith("overture/places/")).map(([, file]) => file),
    "MATCH (n:Place) RETURN n.key AS k ORDER BY k", Array.from({ length: 10 }, (_, i) => "place-0" + i), 1);
  const flags = { theme: "buildings" };
  const plan = await check(overture, flags, buildings,
    "MATCH (n:Building) RETURN n.key AS k ORDER BY k", Array.from({ length: 6 }, (_, i) => "bldg-0" + i));

  async function diagnose(action, pattern) {
    await assert.rejects(action, error => {
      console.log("Expected failure ·", error.message);
      return pattern.test(error.message);
    });
  }
  const missing = new Map(files);
  missing.delete("adversarial/utm10n-esri-prj.prj");
  await diagnose(async () => survey(missing), /Missing survey sidecar/);
  const bbox = "-123,45,-122,46";
  await diagnose(() => graph.run(overture, { ...flags, bbox }, buildings, { plan }), /filters changed/);
  await diagnose(() => graph.run(overture, flags, new File(["changed"], buildings.name), { plan }),
    /schema changed/);
  await diagnose(() => graph.plan(overture, flags, buildings, { limits: { maxTransferBytes: 1 } }),
    /maxTransferBytes/);
  // Simulate a proxy ignoring a suffix request. Never contact this host.
  globalThis.fetch = async () => new Response("ignored", { status: 200 });
  await diagnose(() => graph.plan(overture, { ...flags, bbox }, "https://fixture.invalid/buildings.parquet"),
    /ignored Range/);
  const runs = (await graph.query("MATCH (r:GeoImportRun) RETURN count(r) AS n")).rows[0].n;
  assert.equal(runs, 4);
} finally {
  globalThis.fetch = fetchOnline;
  await graph.close();
}
