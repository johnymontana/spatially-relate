import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { openRaster } from "../raster.js";
import { terrainTiles, sha256 } from "../../examples/terrain/tiles.mjs";

const assets = { rasterWasm: readFileSync(new URL("../generated/relate_geo_raster_bg.wasm", import.meta.url)) };
const base = { side:4, resolution:1, frame:"yard", datum:"benchmark-A", units:"m", kind:"ground",
  epoch:"2025", source:"artificial-plane", revision:"v1" };
const profile = { frame:"yard",line:[[1,1.5],[6,1.5]],stepM:0.5,method:"bilinear" };

async function fixture(masked = false) {
  const spec = { ...base, tiles:{} }, store = new Map();
  for (let j=0; j<3; j++) {
    const raw = new Uint8Array(48), view = new DataView(raw.buffer);
    const id = j+",0";
    for (let i=0; i<16; i++) {
      const x = j*4+i%4, y = Math.floor(i/4);
      view.setInt16(i*3,(x+2*y)*10,true);
      raw[3*i+2] = masked && x===4 && y===1 ? 0 : 1;
    }
    store.set(id,raw);
    spec.tiles[id] = { ...base,x:4*j,y:0,bytes:48,hash:await sha256(raw) };
  }
  const options = { bbox:[1,1.5,6,1.5],resolution:1,read:id=>store.get(id),cache:new Map(),
    maxDecoded:160,maxTransfer:96 };
  return { spec,store,options };
}

async function sample(part) {
  const grid = await openRaster(part.band,part.pixels,assets);
  return part.samples(await grid.profile(profile,{ tileSize:2, cacheTiles:2, maxBytes:2048 }));
}

test("a two-tile bilinear profile matches one grid and replays offline", async () => {
  const { spec,options } = await fixture();
  const part = await terrainTiles(spec,options);
  assert.deepEqual([part.transfer,part.decoded,options.cache.size],[96,160,2]);
  const control = await openRaster(part.band,{
    data:Float32Array.from({length:32},(_,i)=>i%8+2*Math.floor(i/8)) },assets);
  const expected = await control.profile(profile);
  const samples = await sample(part);
  assert.equal(samples.length,11);
  samples.forEach((row,i) => {
    assert.ok(row.valid && Math.abs(row.elevation-expected.values[i]) < 1e-6);
    assert.ok(Math.abs(row.elevation-row.x-2*row.y) < 1e-6);
    assert.equal(row.epoch,"2025");
    assert.equal(row.method,"bilinear");
  });
  const offline = await terrainTiles(spec,{ ...options, read:()=>assert.fail("offline") });
  assert.equal(offline.transfer,0);
  assert.equal(offline.hits,2);
  assert.deepEqual(await sample(offline),samples);
});

test("missing coverage and mask holes remain unknown", async () => {
  for (const fault of ["missing","mask","inventory"]) {
    const {spec,options,store} = await fixture(fault==="mask");
    if (fault==="missing") store.delete("1,0");
    if (fault==="inventory") delete spec.tiles["1,0"];
    const part = await terrainTiles(spec,options);
    const samples = await sample(part);
    assert.equal(samples[5].elevation,null);
    assert.equal(samples[5].quality,2);
    assert.ok(samples[0].valid);
    if (fault!=="mask") assert.deepEqual(part.missing,["1,0"]);
  }
});

test("reject unsafe budgets, changed references, cache corruption and source errors", async () => {
  for (const key of ["datum","epoch","kind","frame","resolution","x"]) {
    const {spec,options} = await fixture();
    spec.tiles["1,0"][key] = "other";
    await assert.rejects(terrainTiles(spec,options),/Incompatible/);
    assert.equal(options.cache.size,0);
  }
  const {spec,options,store} = await fixture();
  await assert.rejects(terrainTiles({...spec,datum:"unknown"},options),/datum/);
  await assert.rejects(terrainTiles(spec,{...options,maxDecoded:159}),/Decoded/);
  await assert.rejects(terrainTiles(spec,{...options,maxTransfer:47}),/Transfer/);
  await assert.rejects(terrainTiles(spec,{...options,read:()=>{throw Error("private");}}),/^Error: Tile read failed$/);
  store.get("0,0")[1]++;
  await assert.rejects(terrainTiles(spec,options),/Unverified/);
  assert.equal(options.cache.size,0);
  store.get("0,0")[1]--;
  await terrainTiles(spec,options);
  options.cache.get(spec.tiles["1,0"].hash)[2]++;
  await assert.rejects(terrainTiles(spec,options),/Unverified/);
  assert.equal(options.cache.size,1);
  assert.equal((await terrainTiles(spec,options)).transfer,48);
});
