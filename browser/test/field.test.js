import {test} from "node:test";
import assert from "node:assert/strict";
import {createHash} from "node:crypto";
import {readFileSync,mkdtempSync,writeFileSync,rmSync} from "node:fs";
import {execFileSync} from "node:child_process";
import {join} from "node:path";
import {tmpdir} from "node:os";
import {loadGraph,routeCheck} from "../../examples/field/graph.mjs";

const native=process.env.RELATE_FORMAT_RUNTIME==="native";
const read=name=>readFileSync(new URL("../../examples/field/packs/"+name,import.meta.url));
const files=JSON.parse(read("sha256.json"));

async function engine(t) {
  if (!native) {
    const {openSpatial}=await import("../index.js");
    const graph=await openSpatial({ontology:false,
      relateWasm:readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
      spatialWasm:readFileSync(new URL("../generated/relate_geo_web_bg.wasm",import.meta.url))});
    t.after(()=>graph.close());
    return graph;
  }
  const dir=mkdtempSync(join(tmpdir(),"field-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const cli=(...args)=>execFileSync("relate",[...args,"-d",join(dir,"db")],{encoding:"utf8"});
  return {
    async query(text,params) {
      const args=Object.entries(params).flatMap(([k,v])=>["--param",k+"="+JSON.stringify(v)]);
      const raw=cli("query","--mode","jsonl",...args,text).trim();
      return {rows:raw?raw.split("\n").map(row=>JSON.parse(row)):[]};
    },
    async run(command,flags,file) {
      const args=Object.entries(flags).flatMap(([k,v])=>["--"+k,String(v)]);
      if (file) {
        const path=join(dir,file.name);
        writeFileSync(path,await file.text());
        args.unshift(path);
      }
      const out=join(dir,"out.csv");
      if (command==="geo-export") args.push("--out",out);
      const result=JSON.parse(cli("run",command,...args,"--json"));
      if (command==="geo-export") result.out=readFileSync(out,"utf8");
      return result;
    }
  };
}

for (const [name,hash] of Object.entries(files)) test("field corpus "+name,async t=>{
  const raw=read(name);
  assert.equal(createHash("sha256").update(raw).digest("hex"),hash);
  const pack=JSON.parse(raw);
  const graph=await engine(t);
  await assert.rejects(loadGraph(graph,{...pack,crs:"other"}),/reference/);
  const damaged=structuredClone(pack);
  damaged.layers.Junction.push(damaged.layers.Junction[0]);
  await assert.rejects(loadGraph(graph,damaged),/collision/);
  const wrong=structuredClone(pack);
  wrong.expected.display="corrupted text";
  const badGraph=await engine(t);
  await assert.rejects(loadGraph(badGraph,wrong),/language/);
  const {visits}=await loadGraph(graph,pack);
  assert.deepEqual(visits,pack.revision===1?["long","shared"]:["shared"]);
  assert.equal(await routeCheck(graph,pack),1000);
});
