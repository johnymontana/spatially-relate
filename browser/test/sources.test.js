// The same assertions run independently with the real CLI and the WASM package.
// The CLI job needs only Node built-ins. It runs before npm artifacts exist.
import {test} from "node:test";
import assert from "node:assert/strict";
import {execFileSync} from "node:child_process";
import {readFileSync, writeFileSync, mkdtempSync, rmSync, readdirSync} from "node:fs";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {fileURLToPath} from "node:url";

const root = fileURLToPath(new URL("../../", import.meta.url));
const file = path => join(root, "fixtures", path);
const native = process.env.RELATE_FORMAT_RUNTIME === "native";
const load = path => new File([readFileSync(file(path))], path.split("/").pop());
const bounds = "POINT(-122.6775 45.5189)";

async function engine(t) {
  if (!native) {
    const {openSpatial} = await import("../index.js");
    const graph = await openSpatial({
      ontology:false,
      relateWasm:readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
      spatialWasm:readFileSync(new URL("../generated/relate_geo_web_bg.wasm", import.meta.url)),
    });
    t.after(() => graph.close());
    return {
      async run(command, flags, path) {
        let input;
        if (path?.endsWith(".shp"))
          input = ["shp","shx","dbf","prj"].map(ext => load(path.slice(0,-3) + ext));
        else if (path?.endsWith("/"))
          input = readdirSync(file(path)).filter(f => f.endsWith(".txt")).map(f => load(path + f));
        else if (path) input = load(path);
        return graph.run(command, flags, input);
      },
      async reload(flags, name, out) {
        return graph.run("geo-import", flags, new File([out],name));
      },
      async rows(query, params={}) {
        const result = await graph.query(query,params);
        assert.ok(!result.error, result.error);
        return result.rows;
      },
    };
  }
  const dir = mkdtempSync(join(tmpdir(),"relate-sources-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const cli = (...args) => execFileSync("relate", [...args, "-d", join(dir,"db")],
    {encoding:"utf8", stdio:"pipe"});
  return {
    async run(command, flags, path) {
      const out = command === "geo-export" ? join(dir,"out." + flags.format) : null;
      const args = Object.entries(flags).flatMap(([name, val]) =>
        val === true ? ["--" + name] : ["--" + name, String(val)]);
      const result = JSON.parse(cli("run", command, ...(path ? [file(path)] : []), ...args,
        ...(out ? ["--out", out, "--overwrite"] : []), "--json"));
      if (out) result.out = readFileSync(out,"utf8");
      return result;
    },
    async reload(flags, name, out) {
      const path = join(dir,name);
      writeFileSync(path,out);
      const args = Object.entries(flags).flatMap(([k,v]) => ["--" + k,v]);
      return JSON.parse(cli("run","geo-import",path,...args,"--json"));
    },
    async rows(query, params={}) {
      const args = Object.entries(params).flatMap(([k,v])=>["--param",k+"="+JSON.stringify(v)]);
      const raw = cli("query", "--mode", "jsonl", ...args, query).trim();
      return raw ? raw.split("\n").map(line => JSON.parse(line)) : [];
    },
  };
}

const near = (got, expected, eps = 0.01) =>
  assert.ok(Number.isFinite(got) && Math.abs(got - expected) < eps, got + " versus " + expected);

test("checked source matrix and export fidelity", async t => {
  const {run, rows, reload} = await engine(t);
  const matrix = [];
  const record = (format, example, n, outcome) =>
    matrix.push([format, example, n, outcome].join(" | "));
  async function read(format, path, label, opts, keys, outcome, skipped = 0) {
    const summary = await run("geo-import", {label, ...opts}, path);
    assert.ok(["complete","window"].includes(summary.status));
    assert.equal(summary.recorded, true);
    assert.equal(summary.skipped, skipped, path);
    assert.equal(summary.rowsSent, keys.length, path);
    // Only constant fixture labels are interpolated.
    assert.match(label, /^[A-Za-z]+$/);
    const result = await rows("MATCH (n:" + label + ") RETURN n.key AS id, n.geom AS wkt, n.srid AS crs, " +
      "n.areaM2 AS area, n.lengthM AS length, n.reading AS reading, n.sourceSrid AS source ORDER BY id");
    assert.deepEqual(result.map(r => r.id), [...keys].sort(), path);
    assert.ok(result.every(r => r.wkt && r.crs === 4326), path);
    record(format, path, result.length, outcome);
    return {result, summary};
  }
  const {result:[hole]} = await read("GeoJSON", "adversarial/square-with-hole.geojson", "Yard", {},
    ["ccw-square-cw-hole"], "Supported · hole subtracts from area");
  near(hole.area, 104199.10);
  assert.ok(hole.wkt.includes("),("));
  const {result:postal} = await read("CSV", "adversarial/leading-zero-ids.csv", "Postal", {key:"zip"},
    ["007","00501","02134","97204"], "Supported · leading zeros preserved");
  assert.equal(postal[0].wkt,"POINT(-73.0477 40.8154)");
  const {result:shp} = await read("Shapefile", "adversarial/utm10n-esri-prj.shp", "Site", {key:"site_id"},
    ["101","102","103","104","105"], "Transformed · ESRI WKT to WGS 84");
  assert.equal(shp[0].wkt, bounds);
  const {result:fgb} = await read("FlatGeobuf", "adversarial/sites.fgb", "Flat", {key:"code"},
    ["S-001","S-002","S-003","S-004","S-005"], "Supported · explicit code");
  assert.deepEqual(fgb.map(r => r.wkt),shp.map(r => r.wkt));
  const {result:gpkg} = await read("GeoPackage", "adversarial/sites.gpkg", "Package", {layer:"sites_utm"},
    ["10","20","30","40","50"], "Transformed · projected layer 32610");
  assert.deepEqual(gpkg.map(r => r.wkt),shp.map(r => r.wkt));
  assert.ok(gpkg.every(r => r.source === 32610));
  const {result:places} = await read("GeoParquet", "adversarial/places.parquet", "Pin", {limit:2},
    ["place-0000","place-0001"], "Supported · first two IDs only");
  assert.equal(places[0].wkt,"POINT(-123 45)");
  const {result:tracks} = await read("GPX", "adversarial/paused-track.gpx", "Trail", {key:"name"},
    ["Pioneer Square","Planned route","Powell's City of Books","Walk with a pause"],
    "Supported · track pause retained as two parts");
  assert.match(tracks[3].wkt,/^MULTILINESTRING.*\),\(/);
  near(tracks[3].length,222.50);
  await read("GeoJSON", "adversarial/one-bad-feature.geojson", "Salvage", {},
    ["good-1","good-2","good-3"], "Skipped · one malformed geometry", 1);
  const {result:dims} = await read("WKT CSV","geometry/dimensions.csv","Dims",{key:"name","wkt-column":"shape"},
    ["plain","xyz","measure","both","mixed","bowtie"],
    "Lossy · Z/M removed, empty skipped, self-crossing polygon accepted",1);
  assert.deepEqual(dims.map(r => r.wkt), ["POINT(7 8)","POLYGON((0 0,2 0,0 2,2 2,0 0))",
    "POINT(5 6)","GEOMETRYCOLLECTION(POINT(1 2),LINESTRING(0 0,1 1))","POINT(1 2)","POINT(3 4)"]);
  const {result:parts,summary} = await read("GeoJSON","geometry/nulls.geojson","Parts",{},["parts","zero"],
    "Lossy · multipart kept, null geometry omitted, third ordinate lost");
  assert.equal(summary.details.reader.rowsWithoutGeometry,1);
  assert.equal(parts[0].reading,null);
  assert.equal(parts[1].reading,0);
  assert.equal(parts[1].wkt,"POINT(1 2)");
  near(parts[0].area,2461814.41);
  await assert.rejects(run("geo-import",{label:"Unknown"},"adversarial/utm10n-unknown-prj.shp"), /srid/i);
  record("Shapefile","adversarial/utm10n-unknown-prj.shp",0,"Rejected · verify CRS before setting srid");
  const predicate = await run("geo-enrich",{from:"Site",to:"Package",predicate:"equals","dry-run":true});
  assert.equal(predicate.details.pairs,5);
  record("Analysis","Projected points after import",5,"Exact equals · both layers have identical stored coordinates");
  const history = async () => (await rows("MATCH (n:GeoImportRun) RETURN count(n) AS count"))[0].count;
  const before = await history();
  assert.equal(before,11); // Ten imports and the rejected CRS. The preview adds no run.
  assert.equal((await rows("MATCH (r:GeoImportRun {status:'failed'}) RETURN count(r) AS count"))[0].count,1);
  let reloads = 0;
  for (const format of ["geojson","geojsonl","csv"]) {
    const exported = await run("geo-export",{label:"Parts",format});
    assert.equal(exported.recorded,false);
    const text = exported.out.trim();
    if (format === "csv") {
      assert.match(text,/^key,geom,areaM2,perimeterM,reading,tag/);
      assert.ok(text.includes('parts,"' + parts[0].wkt + '"'));
      assert.match(text,/,,both/);
      assert.match(text,/zero,POINT\(1 2\),,,0,/);
      near(Number(text.split(')"' + ',')[1].split(",")[0]), parts[0].area);
    } else {
      const features = format === "geojson" ? JSON.parse(text).features : text.split("\n").map(s => JSON.parse(s));
      assert.deepEqual(features.map(f => f.id),["parts","zero"]);
      assert.equal(features[0].geometry.coordinates.length,2);
      assert.deepEqual(features[1].geometry.coordinates,[1,2]);
      assert.equal(features[1].properties.reading,0);
      assert.equal(features[0].properties.reading,undefined);
      near(features[0].properties.areaM2,parts[0].area);
    }
    assert.equal(await history(),before + reloads);
    // Lines require conversion to a collection before re-import.
    const content = format === "geojsonl" ? JSON.stringify({type:"FeatureCollection",
      features:text.split("\n").map(line => JSON.parse(line))}) : text;
    const label = {geojson:"JsonBack",geojsonl:"LinesBack",csv:"CsvBack"}[format];
    const csv = format === "csv";
    const loaded = await reload({label,key:"key",...(csv ? {"wkt-column":"geom"} : {})},
      csv ? "rows.csv" : "collection.geojson",content);
    assert.equal(loaded.rowsSent,2);
    const back = await rows("MATCH (n:" + label + ") RETURN n.key AS id,n.geom AS wkt,n.areaM2 AS area," +
      "n.srid AS srid,n.reading AS reading ORDER BY id");
    assert.deepEqual(back.map(r => [r.id,r.wkt,r.srid]),parts.map(r => [r.id,r.wkt,4326]));
    near(back[0].area,parts[0].area);
    assert.equal(back[1].reading,0);
    if (!csv) assert.equal(back[0].reading,null);
    reloads++;
    record("Export " + format, "Parts → " + (format === "csv" ? "WKT" : "features"), 2,
      format === "csv" ? "Lossy · null and empty fields indistinguishable" : "Supported · absent null property, numeric zero kept");
  }
  assert.equal(await history(),before + reloads);
  await run("gtfs-to-graph",{date:"20260112","time-expanded":true,"transfer-m":0},"geometry/timetable/");
  const stops = await rows("MATCH (s:Stop) RETURN s.key AS id, s.geom AS point ORDER BY id");
  assert.deepEqual(stops,[{id:"S1",point:"POINT(-122.677 45.518)"},{id:"S2",point:"POINT(-122.678 45.518)"}]);
  record("GTFS","geometry/timetable",stops.length,"Supported · stop IDs and WGS 84 positions on 2026-01-12");
  await run("osm-to-graph",{},"osm/contract.osm.pbf");
  const arcs = await rows("MATCH ()-[r:SEGMENT]->() RETURN r.key AS id,r.lengthM AS m,r.geom AS wkt ORDER BY id");
  assert.equal(arcs.length,27);
  assert.equal(new Set(arcs.map(a => a.id)).size,27);
  assert.equal(arcs[0].id,"w100/0/f");
  assert.equal(arcs[0].wkt,"LINESTRING(-122.68 45.521,-122.679 45.521,-122.678 45.521)");
  near(arcs[0].m,156.26);
  record("OSM PBF","osm/contract.osm.pbf",arcs.length,"Transformed · directed segments with distinct keys");
  const edges = await run("geo-export",{"rel-type":"SEGMENT",format:"geojson"});
  const links = JSON.parse(edges.out).features;
  assert.equal(links.length,arcs.length);
  const pair = links.find(f => f.properties.key === arcs[0].id);
  assert.ok(pair.properties.from && pair.properties.to);
  near(pair.properties.lengthM,arcs[0].m);
  record("Export edges","SEGMENT → GeoJSON",links.length,"Supported · keyed endpoints with lines");
  await run("overture-to-graph",{theme:"buildings"},"overture/buildings.parquet");
  const buildings = await rows("MATCH (n:Building) RETURN n.key AS id, n.geom AS g ORDER BY id");
  assert.deepEqual(buildings.map(r => r.id), [0,1,2,3,4,5].map(i => "bldg-0" + i));
  assert.ok(buildings.every(r => r.g.startsWith("POLYGON(")));
  record("Overture","overture/buildings.parquet",buildings.length,"Supported · synthetic building IDs and polygons");
  const doc = join(root,"docs/source-matrix.md");
  const block = ["<!-- generated -->","| Family | Fixture or operation | Output | Observed on CLI and WASM |",
    "| --- | --- | ---: | --- |", ...matrix.map(row => "| " + row + " |"), "<!-- end -->"].join("\n");
  const old = readFileSync(doc,"utf8");
  assert.match(old,/<!-- generated -->[\s\S]*<!-- end -->/);
  const next = old.replace(/<!-- generated -->[\s\S]*<!-- end -->/,block);
  if (process.env.WRITE_SOURCE_MATRIX === "1" && native) writeFileSync(doc,next);
  else assert.equal(next,old,"Refresh the source matrix after checking new outcomes on both runtimes");
});

test("portable rejection pages match the committed rows and read-only preflight", async t => {
  const {run, rows} = await engine(t);
  const input = "geometry/rejections.csv";
  const opts = {key:"name", "wkt-column":"shape", validate:true};
  const page = async offset => (await run("geo-inspect", {...opts, full:true,
    "report-limit":2, "report-offset":offset}, input)).details.rejections;
  const first = await page(0);
  assert.deepEqual(first.counts, {missing_key:1,record_decode:1,geometry_encoding:1,invalid_geometry:1});
  assert.equal(first.total,4);
  assert.deepEqual(first.entries.map(r => r.row), [2,4]);
  const second = await page(first.nextOffset);
  assert.equal(second.nextOffset,null);
  assert.deepEqual(second.entries.map(r => r.row), [5,6]);
  assert.deepEqual(await page(0), first);
  assert.ok([...first.entries, ...second.entries].every(r => r.severity === "error" && r.field && r.hint));
  assert.doesNotMatch(JSON.stringify([first,second]),/rejections\.csv|out of bounds|bowtie|POINT/);
  const whole = await run("geo-import", {...opts, label:"Accepted"}, input);
  assert.equal(whole.skipped,4);
  assert.deepEqual(whole.details.rejections.entries,[...first.entries,...second.entries]);
  assert.equal(whole.rowsSent,3);
  const accepted = await rows("MATCH (n:Accepted) RETURN n.key AS id ORDER BY id");
  assert.deepEqual(accepted.map(r => r.id), ["first","last","third"]);
  const entries = [];
  let offset = 0;
  do {
    const part = await run("geo-import", {...opts, label:"Windowed", limit:2, offset}, input);
    const page = part.details.rejections;
    assert.equal(page.total,part.skipped);
    entries.push(...page.entries);
    assert.ok(part.nextOffset == null || part.nextOffset > offset);
    offset = part.nextOffset;
  } while (offset != null);
  assert.deepEqual(entries,whole.details.rejections.entries);
  assert.deepEqual(await rows("MATCH (n:Windowed) RETURN n.key AS id ORDER BY id"),accepted);
});

test("regions that circle the globe validate and keep every longitude in their box", async t => {
  const {run, rows} = await engine(t);
  const summary = await run("geo-import", {label:"Region", key:"name", validate:true, strict:true},
    "geometry/global-regions.geojson");
  assert.equal(summary.rowsSent,10);
  assert.equal(summary.details.rejections.total,0);
  const stored = Object.fromEntries((await rows("MATCH (n:Region) RETURN n.key AS id, n.bbox AS b"))
    .map(r => [r.id,r.b]));
  assert.deepEqual(stored["south-cap"],[-180,-90,180,-66]);
  assert.deepEqual(stored["ocean-ring"],[-180,-60,180,-40]);
  assert.deepEqual(stored["north-pacific"],[132,10,-92,60]);
  assert.deepEqual(stored["across-line"],[179,-18,-179,-16]);
});

test("windowSize keeps one operation-wide page including a trailing empty window", {skip:native}, async t => {
  const {openSpatial} = await import("../index.js");
  const graph = await openSpatial({
    ontology:false,
    relateWasm:readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
    spatialWasm:readFileSync(new URL("../generated/relate_geo_web_bg.wasm", import.meta.url)),
  });
  t.after(() => graph.close());
  const flags = {key:"name","wkt-column":"shape",validate:true,"report-limit":2,"report-offset":1};
  const job = await graph.run("geo-import",flags,load("geometry/rejections.csv"),{windowSize:1});
  const execution = job.details.execution;
  assert.equal(execution.windows.at(-1).rowsSent,0);
  assert.equal(execution.windows.reduce((n,w)=>n+w.skipped,0),4);
  assert.equal(execution.skipped,4);
  assert.deepEqual(execution.rejections.entries.map(r=>r.row),[4,5]);
  assert.equal(execution.rejections.nextOffset,3);
  assert.equal(execution.rejections.complete,true);
  const {saveRejections} = await import("../../examples/conversions/rejections.mjs");
  const lines = [];
  let closed = false;
  const stream = {write:line => lines.push(JSON.parse(line)), close:() => {closed = true;}};
  assert.equal(await saveRejections(graph, load("geometry/rejections.csv"), stream, flags),4);
  assert.deepEqual(lines.map(row => row.row),[2,4,5,6]);
  assert.ok(closed);
  let aborted = false;
  await assert.rejects(saveRejections(graph, load("geometry/rejections.csv"),
    {abort:() => {aborted = true;}},flags,AbortSignal.abort()), {name:"AbortError"});
  assert.ok(aborted);
  const bad = new File(["name,shape\n" + "x,POINT(unreadable)\n".repeat(10000)],"private.csv");
  const many = await graph.run("geo-import",{...flags,"report-offset":9998},bad);
  assert.equal(many.skipped,10000);
  assert.equal(many.details.rejections.counts.record_decode,10000);
  assert.deepEqual(many.details.rejections.entries.map(r=>r.row),[9999,10000]);
  assert.equal(many.details.rejections.truncated,true);
  assert.ok(many.warnings.length <= 21);
});

test("migrate Neo4j Spatial export with namespaced IDs, lineage and direction",async t=>{
  const {prepare,migrate}=await import("../../examples/interop/neo4j/migrate.mjs");
  const read=name=>JSON.parse(readFileSync(join(root,"examples/interop/neo4j",name+".json"),"utf8"));
  const data=read("export"),expected=read("reference");
  assert.throws(()=>prepare({...data,srid:3857}),/4326/);
  assert.throws(()=>prepare({...data,axis:"latitude,longitude"}),/longitude,latitude/);
  assert.throws(()=>prepare({...data,features:[...data.features,data.features[1]]}),/Duplicate/);
  assert.throws(()=>prepare({...data,links:[...data.links,data.links[1]]}),/Duplicate/);
  assert.throws(()=>prepare({...data,links:[{from:"008",to:"007"}]}),/endpoint/);
  const host=await engine(t);
  for (let i=0;i<2;i++) assert.deepEqual(await migrate(data,host),expected);
  assert.deepEqual(await host.rows("MATCH (:Hub)-[r:SERVED_BY]->(:Asset) RETURN count(r) AS n"),[{n:0}]);
  const [region]=await host.rows("MATCH (r:Region) RETURN r.srid AS srid,r.geom AS geom");
  assert.equal(region.srid,4326);
  assert.match(region.geom,/^POLYGON/);
});
