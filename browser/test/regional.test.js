// The same synthetic extracts are checked with Relate CLI in tests/e2e/tests/regional.rs.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { openSpatial } from "../index.js";

const assets = {
  relateWasm: readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
  spatialWasm: readFileSync(new URL("../generated/relate_geo_web_bg.wasm", import.meta.url)),
};
const file = (path, name = path) => new File([readFileSync(new URL("../../fixtures/" + path, import.meta.url))], name);
const regional = (theme, ...types) => types.map(type => file("overture/regional/" + theme + "/type=" + type + "/data.parquet"));
const open = async t => {
  const store = await openSpatial(assets);
  t.after(() => store.close());
  return store;
};
const pkg = "overture-to-graph";

test("Base layer selection precedes file reads and windows", async t => {
  const db = await open(t);
  const skipped = new File([], "type=land/data.parquet");
  skipped.arrayBuffer = () => { throw Error("unrequested upload read"); };
  const files = [skipped, ...regional("base", "water", "infrastructure")];
  const flags = { theme: "base", type: ["water", "infrastructure"] };
  const counts = {};
  let offset = 0;
  do {
    const report = await db.run(pkg, { ...flags, offset, "max-rows": 1 }, files);
    offset = report.nextOffset;
    for (const [type, n] of Object.entries(report.details.rowsByType)) counts[type] = (counts[type] ?? 0) + n;
  } while (offset != null);
  const full = await db.run(pkg, flags, files.reverse());
  assert.equal(full.nodesCreated, 0);
  assert.deepEqual(counts, { infrastructure: 2, water: 1 });
  assert.deepEqual(full.details.rowsByType, counts);
  const forest = regional("base", "land_cover");
  const ring = (west,south,east,north) => [[west,south],[east,south],[east,north],[west,north],[west,south]];
  // Inside the clearing. The forest bbox covers it, but the polygon does not.
  const polygon = JSON.stringify({ type: "Polygon", coordinates: [ring(-122.6775,45.5225,-122.6765,45.5235)] });
  const layer = { theme: "base", type: ["land_cover"] };
  const empty = await db.run(pkg, { ...layer, polygon }, forest);
  assert.equal(empty.nodesCreated, 0);
  assert.equal(empty.details.outsidePolygon, 1);
  await db.run(pkg, layer, forest);
  const { rows } = await db.query("MATCH (n:LandCover) RETURN n.geom AS geom");
  assert.match(rows[0].geom, /\)\s*,\s*\(/);
  await assert.rejects(db.run(pkg, { theme: "places", type: ["water"] }, files.slice(0,1)), /--type/);
});

test("parts loaded before parents refresh once and preserve missing height", async t => {
  const db = await open(t);
  const buildings = regional("buildings", "building", "building_part");
  const flags = { theme: "buildings" };
  const parts = await db.run(pkg, { ...flags, type: ["building_part"] }, buildings);
  assert.equal(parts.details.orphanParts, 3);
  const parents = await db.run(pkg, flags, buildings);
  assert.equal(parents.details.orphanParts, 1);
  assert.equal(parents.relationshipsCreated, 2);
  const again = await db.run(pkg, { ...flags, type: ["building_part", "building"] }, buildings);
  assert.equal(again.relationshipsCreated, 0);
  const { rows } = await db.query("MATCH (p:BuildingPart)-[:PART_OF]->(b:Building) RETURN p.key AS part, p.minHeight AS base, b.key AS parent ORDER BY p.key");
  assert.deepEqual(rows, [{part:"porch",base:2.5,parent:"bldg-00"}, {part:"wing",base:0,parent:"bldg-00"}]);
  const audit = await db.run("geo-describe", { label: "BuildingPart", field: ["minHeight"] });
  assert.equal(audit.details.coverage.fields.minHeight.zero, 1);
  assert.equal(audit.details.coverage.fields.minHeight.absent, 1);
  const cut = await open(t);
  const clip = { ...flags, parts: "parts.parquet", bbox: "-122.67997,45.52015,-122.67992,45.52025" };
  const loaded = await cut.run(pkg, clip, [new File([buildings[0]],"parent.parquet"), new File([buildings[1]],"parts.parquet")]);
  assert.equal(loaded.relationshipsCreated, 1);
  assert.equal(loaded.nodesCreated, 2);
});

test("projected Places exclude private attributes while retaining ordered sources", async t => {
  const db = await open(t);
  const input = file("overture/regional/places/data.parquet");
  const flags = { theme:"places", field:["names.primary","taxonomy.primary","operating_status"], provenance:true };
  const report = await db.run(pkg, flags, input);
  assert.equal(report.details.unavailableFields.place.operating_status, 1);
  const { rows } = await db.query("MATCH (p:Place) RETURN properties(p) AS props");
  const props = rows[0].props;
  assert.equal(props.category, "cafe");
  assert.equal(props.sourceId, props.key);
  assert.equal(props.sourceVersion, 1);
  assert.deepEqual(JSON.parse(props.sourcesJson).map(s => s.dataset), ["A","B"]);
  for (const key of ["operatingStatus","address","phone","email","categoryHierarchy"]) assert.ok(!(key in props), key);
  const out = await db.run("geo-export", { label:"Place", format:"geojson" });
  assert.doesNotMatch(out.out + JSON.stringify(report), /@place0|1503555|Lattice St/);
  await assert.rejects(db.run(pkg, { ...flags, field:["taxonomy.unknown"] }, input), /--field/);
  await assert.rejects(db.run(pkg, { ...flags, "raw-props":true }, input), /--raw-props/);
});

test("projecting a multipart import preserves feature IDs across windows", async t => {
  const baseline = await open(t);
  const projected = await open(t);
  const inputs = ["00000","00001"].map(id => file("overture/places/part-" + id + ".parquet"));
  await baseline.run(pkg, { theme:"places", "raw-props":true }, inputs);
  let offset = 0;
  do {
    const page = await projected.run(pkg, {
      theme:"places", field:["names.primary"], "max-rows":3, offset,
    }, inputs);
    offset = page.nextOffset;
  } while (offset != null);
  const rows = async store => (await store.query("MATCH (p:Place) RETURN p.key AS id, p.geom AS geom ORDER BY p.key")).rows;
  assert.deepEqual(await rows(projected), await rows(baseline));
});

test("source evidence is directed but inferred values do not increase physical coverage", async t => {
  const db = await open(t);
  const streets = regional("transportation","segment","connector");
  await db.run(pkg, { theme:"transportation",intervals:true }, streets);
  const raw = (await db.query("MATCH ()-[r:SEGMENT {key:'seg-oak/0/r'}]->() RETURN r.roadIntervals AS data")).rows[0];
  const { fields } = JSON.parse(raw.data);
  assert.deepEqual(fields.width[0].local,[0,0.25]);
  assert.equal(fields.speed[0].applies, false);
  assert.equal(fields.speed[0].rule.when.during, "snow");
  const ways = file("osm/contract.osm.pbf");
  const flags = { "way-tag":["surface","width","lanes:forward","key"] };
  await db.run("osm-to-graph", flags, ways);
  const repeated = await db.run("osm-to-graph", flags, ways);
  assert.equal(repeated.relationshipsCreated, 0);
  const tagged = await db.query("MATCH ()-[r:SEGMENT {osm_surface:'cobblestone'}]->() RETURN r.osm_key AS raw, r.osmForwardLanes AS lanes, r.osmWidthM AS metres");
  assert.equal(tagged.rows.length, 4);
  for (const row of tagged.rows) {
    assert.equal(row.raw, "way-key");
    assert.equal(row.lanes, 2);
    assert.ok(Math.abs(row.metres - 18 * 0.3048) < 1e-10);
  }
  const audit = await db.run("geo-describe", { "rel-type":"SEGMENT", field:["width","osm_surface"], "length-weighted":true });
  assert.equal(audit.recorded, false);
  assert.equal(audit.details.coverage.fields.osm_surface.known, 6);
  assert.equal(audit.details.coverage.fields.width.known, 4);
  assert.ok(audit.details.coverage.fields.width.knownM > 0);
  await db.query("CREATE (a:A)-[:ROAD {key:'one/0/f',sourceKey:'one',lengthM:100,surface:'asphalt'}]->(b:A)");
  await db.query("CREATE (a:A)-[:ROAD {key:'other/0/f',sourceKey:'other',lengthM:900,surface:'gravel',estimated:true}]->(b:A)");
  const report = await db.run("geo-describe", { "rel-type":"ROAD", field:["surface"], "length-weighted":true,"inferred-field":"estimated" });
  const surface = report.details.coverage.fields.surface;
  assert.equal(surface.fraction, 0.5);
  assert.equal(surface.lengthFraction, 0.1);
  assert.equal(surface.inferredM,900);
});
