import {test} from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {assess,fence,outbox,receive,confirmReceipt} from "../../examples/field/app/evidence.mjs";

const pack=n=>JSON.parse(readFileSync(new URL("../../examples/field/packs/warehouse"+n+".json",import.meta.url)));
const instant="2026-01-01T00:02:00Z",now=Date.parse(instant);
function event(options={}) {
  return {event:crypto.randomUUID(),project:"warehouse",parent:null,task:"C-01",feature:"long",
    featureRevision:1,revision:1,source:"simulation",sensor:instant,received:instant,clock:"exercise",
    frame:"warehouse-metres",position:[1000,0],accuracy:1,level:0,bearing:90,transform:"survey-1",
    note:"",kind:"closure",...options};
}
const batch=(...events)=>({format:1,events});

test("jitter, uncertainty and incompatible frames never silently confirm a location",()=>{
  const trace=[23,19,21,17,20,14,13,19,22,24,20,25,26].map((distance,time)=>({distance,time,accuracy:1,valid:true}));
  assert.deepEqual(fence(trace),[{index:6,state:"entered"},{index:12,state:"exited"}]);
  assert.deepEqual(fence(trace,{count:4}),[]);
  assert.equal(assess(event(),now).status,"candidate");
  for (const [reason,change] of [["competing assets",{position:[500,72]}],["level",{level:null}],
    ["level",{level:1}],["unsnapped",{bearing:270}],["accuracy",{accuracy:40}],
    ["clock",{sensor:"2026-01-01T00:02:04Z"}],["stale",{sensor:"2026-01-01T00:00:00Z"}],
    ["outside coverage",{position:[-2,0]}],["transform",{transform:"v2"}]]) {
    const result=assess(event(change),now);
    assert.equal(result.status,"review");
    assert.ok(result.reasons.includes(reason));
  }
  assert.throws(()=>assess(event({frame:"different"}),now));
});

test("lost receipts and reordered edits converge to one visible decision",async()=>{
  const a=event(),b=event({parent:a.event,kind:"correction",note:"changed"});
  const journal={events:{[a.event]:a,[b.event]:b}};
  const first=await receive({},outbox(journal),pack(1));
  const second=await receive(first.state,batch(b,a,b),pack(1));
  assert.deepEqual(second.state,first.state);
  assert.equal(second.state.facts[a.task].event,b.event);
  assert.equal((await receive({},batch(b),pack(1))).state.review[a.task].reasons[0],"missing parent");
  const ack=await confirmReceipt(journal,first.receipt);
  assert.deepEqual(outbox(await confirmReceipt(ack,first.receipt)).events,[]);
  await assert.rejects(confirmReceipt(journal,{format:1,accepted:[{event:a.event,digest:"forged"}]}));
  await assert.rejects(receive(second.state,batch({...a,note:"conflict"}),pack(1)));
});

test("review concurrent edits, tombstones and changed ownership without replaying conflicts",async()=>{
  const a=event(),b=event({parent:a.event,kind:"correction"}),c=event({parent:a.event,kind:"tombstone"});
  const other=event({task:"OTHER",feature:"shared",revision:2,featureRevision:2});
  const change=batch(c,b,a,other);
  const review=await receive({},change,pack(2),{},true);
  assert.deepEqual(review.state.review[a.task].reasons,["delete versus modify","withdrawn assignment","source changed"]);
  assert.deepEqual(review.state.repair,["OTHER"]);
  const decision={"C-01":{event:b.event,feature:"shared"}};
  const fixed=await receive(review.state,batch(),pack(2),decision);
  assert.deepEqual(fixed.state.facts.OTHER,review.state.facts.OTHER);
  const replay=await receive(fixed.state,change,pack(2));
  assert.deepEqual(replay.state,fixed.state);
  assert.deepEqual(replay.state.facts,(await receive({},batch(other,a,b,c),pack(2),decision)).state.facts);
  assert.equal(replay.state.log.length,1);
  assert.equal(replay.state.facts[a.task].feature,"shared");
  const deleted=await receive({},batch(a,c),pack(1));
  assert.deepEqual(deleted.state.facts,{});
  const held=await receive({},batch(a,event()),pack(1),{},false);
  assert.ok(held.state.review[a.task].reasons.includes("concurrent edits"));
  assert.deepEqual(held.state.repair,[]);
  assert.ok((await receive({},batch(event({feature:"absent"})),pack(1))).state.review[a.task].reasons.includes("missing asset"));
});
