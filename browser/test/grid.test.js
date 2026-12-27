import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { registration, cropGrid, planWindows, terrariumReader, openRaster } from "../raster.js";
const assets = {rasterWasm:readFileSync(new URL("../generated/relate_geo_raster_bg.wasm",import.meta.url))};
const grid = {width:9,height:9,affine:[1,0,0,0,-1,9],frame:"yard",pixel:"corner"};
const box = (a,b) => [[a,a],[b,a],[b,b],[a,b],[a,a]];
test("closed contact, holes, disjoint visits, clipped atlas and budgets", () => {
  const plan = (coordinates, options={}) => planWindows(grid,
    {type:"MultiPolygon",frame:"yard",coordinates},{blockWidth:2,blockHeight:2,...options});
  const shape = [box(0,9),box(1,8)];
  const result = plan([shape,shape,[box(12,13)]]);
  const brute = [];
  for (let row=0;row<5;row++) for (let col=0;col<5;col++)
    if (![1,2].includes(row) || ![1,2].includes(col)) brute.push(row+","+col);
  assert.deepEqual(result.windows.map(w=>w.id),brute);
  assert.equal(result.windows.at(-1).width,1);
  assert.deepEqual(plan([shape.map(r=>r.reverse())]),result);
  assert.equal(plan([[box(-3,-1)]]).atlas,null);
  assert.throws(()=>plan([shape],{maxWork:20}),/limit/);
  assert.throws(()=>plan([shape],{maxWindows:1}),/limit/);
});
test("inverse rounding at shared block edges keeps contact on either side, but not gaps", () => {
  for (const pitch of [0.1,0.125,0.35]) for (const transpose of [false,true]) {
    const band = { ...grid, width:2560, height:2560,
      affine:transpose ? [0,0.25,0,-pitch,0,50] : [0.25,0,0,0,-pitch,50] };
    const plan = (a,b) => planWindows(band, { frame:grid.frame, type:"Polygon",
      coordinates:[[[a,40],[a,30],[b,30],[b,40],[a,40]]] },
      { blockWidth:256, blockHeight:256 }).windows.map(w => w.id);
    const ids = transpose ? ["2,0","3,0"] : ["0,2","0,3"];
    assert.deepEqual(plan(192,197), ids);
    assert.deepEqual(plan(187,192), ids);
    assert.deepEqual(plan(192+1e-9,197), [ids[1]]);
    assert.deepEqual(plan(187,192-1e-9), [ids[0]]);
  }
});
test("signed rotated, rectangular and north-up controls survive cropping", () => {
  for (const affine of [grid.affine,[0,2,5,3,0,9],[2,-1,1,1,2,3]]) {
    const [a,b,c,d,e,f]=affine, parent={...grid,affine,pixel:"center"};
    const reference=[2*a+3*b+c,2*d+3*e+f], win={x:1,y:2,width:5,height:5};
    const child=cropGrid(parent,win);
    const check=(g,observed)=>registration(g,{frame:"yard",controls:[{id:"a",reference,observed}]});
    for (const delta of [-1,0,1]) {
      const r=check(parent,[2+delta,3]);
      assert.ok(r.rows[0].dx === a*delta);
      assert.deepEqual(check(child,[1+delta,1]),r);
    }
    assert.equal(check({...parent,pixel:"corner"},[2,3]).rows[0].du,0.5);
    assert.equal(check(child,null).rows[0].reason,"missing");
    assert.equal(check(child,[5,5]).rows[0].reason,"outside");
    assert.throws(()=>cropGrid(parent,win,parent),/mismatch/);
    assert.throws(()=>check({...parent,frame:"WGS84"},[1,1]),/frame/);
  }
  assert.throws(()=>cropGrid({...grid,affine:[1,1,0,1,1,0]},grid),/Singular/);
});
test("numeric terrain seam equals a monolithic band, including flat ground and gaps",async()=>{
  const band={...grid,pixel:"center",affine:[1,0,0,0,1,0],width:4,height:2,datum:"D",units:"m",
    layer:"DEM",kind:"ground",source:"test"};
  const raw=({x,...w})=>({...w,x,datum:"D",bytes:Uint8Array.from(x ?
    [128,1,128,255,128,2,0,255,128,0,0,255,128,0,0,0] :
    [127,255,0,255,128,0,0,255,128,0,0,255,128,0,0,255])});
  const reader=(read=raw,maxBytes)=>terrariumReader(band,{encoding:"terrarium",stride:4,tileSize:2,read,maxBytes});
  const samples=async pixels=>(await openRaster(band,pixels,assets)).points({frame:"yard",
    points:[[0,0],[1,0],[1.5,0],[2,0],[3,0],[1.5,1],[3,1]],method:"bilinear"});
  const actual=await samples(reader());
  assert.deepEqual([...actual.values],[-1,0,0.75,1.5,2,0,NaN]);
  assert.deepEqual(actual,await samples({data:new Float64Array([-1,0,1.5,2,0,0,0,NaN])}));
  assert.equal((await samples(reader(w=>w.x?null:raw(w)))).valid[2],0);
  const win={x:0,y:0,width:4,height:2};
  for(const patch of [{datum:"X"},{bytes:new Uint8Array(3)}])
    await assert.rejects(reader(w=>({...raw(w),...patch})).readWindow(win),/Invalid/);
  await assert.rejects(reader(assert.fail,1).readWindow(win),/limit/);
  const controller=new AbortController();
  let calls=0;
  await assert.rejects(reader(w=>{calls++;controller.abort();return raw(w)})
    .readWindow({...win,signal:controller.signal}),{name:"AbortError"});
  assert.equal(calls,1);
});
