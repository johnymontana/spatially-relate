// Plain data shared by the browser outbox and the local receiving workstation.
import {requireValid as guard,hash} from "./verify.mjs";
const uuid=x=>typeof x==="string" && /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(x);
const string=(x,n)=>typeof x==="string" && x.length<=n;
const stamp=x=>string(x,32)&&Number.isFinite(Date.parse(x));
const number=Number.isFinite;
const fields=["event","parent","project","revision","task","feature","featureRevision","source",
  "sensor","received","clock","position","accuracy","frame","level","bearing","transform","kind","note"];

export function validate(e) {
  guard(e && Object.keys(e).length===fields.length && fields.every(k=>Object.hasOwn(e,k)) &&
    uuid(e.event) && (e.parent===null || (uuid(e.parent) && e.parent!==e.event)) &&
    ["region","warehouse","city","island"].includes(e.project) && [1,2].includes(e.revision) &&
    /^[A-Z][A-Z0-9-]{0,47}$/.test(e.task) && string(e.task,48) && string(e.feature,48) &&
    /^[a-z][a-z0-9-]*$/.test(e.feature) && [1,2].includes(e.featureRevision) &&
    ["manual","simulation"].includes(e.source) && stamp(e.sensor) && stamp(e.received) &&
    ["device","exercise"].includes(e.clock) && e.frame===e.project+"-metres" &&
    Array.isArray(e.position) && e.position.length===2 && e.position.every(number) &&
    (e.accuracy===null || number(e.accuracy) && e.accuracy>=0) &&
    (e.bearing===null || number(e.bearing) && e.bearing>=0 && e.bearing<360) &&
    (e.level===null || Number.isInteger(e.level)) && string(e.transform,32) &&
    ["inspection","correction","closure","tombstone"].includes(e.kind) && string(e.note,256) &&
    (!["correction","tombstone"].includes(e.kind) || e.parent),"Invalid observation");
  return e;
}

export function assess(e,now=Date.now(),limits={}) {
  validate(e);
  const {maxAge=60,maxAccuracy=12,maxBearing=45}=limits;
  const age=(now-Date.parse(e.sensor))/1000;
  const [x,y]=e.position;
  const reasons=[];
  if (age<0 || Date.parse(e.sensor)>Date.parse(e.received) || Date.parse(e.received)>now) reasons.push("clock");
  if (age>maxAge) reasons.push("stale");
  if (e.accuracy===null || e.accuracy>maxAccuracy) reasons.push("accuracy");
  if (e.level!==0) reasons.push("level");
  if (e.transform!=="survey-1") reasons.push("transform");
  if (x<0 || x>1000 || y<0 || y>500) reasons.push("outside coverage");
  // Schematic coordinates use the depot as (0,0) for each separate project.
  const candidates=[["gate",1000,0,90],["north-rail",500,74,90],["south-rail",500,70,90]]
    .filter(([,u,v,b])=>Math.hypot(u-x,v-y)<=5+(e.accuracy??0) &&
      (e.bearing===null || Math.abs((e.bearing-b+540)%360-180)<=maxBearing))
    .map(([id])=>id);
  if (!candidates.length) reasons.push("unsnapped");
  if (candidates.length>1) reasons.push("competing assets");
  return {age,candidates,reasons,status:reasons.length?"review":"candidate",limits:{maxAge,maxAccuracy,maxBearing}};
}

// Include the entire accuracy disk in each test. Ambiguous fixes break a pending transition.
export function fence(samples,{radius=20,margin=2,count=2}={}) {
  guard(number(radius) && number(margin) && radius>margin && margin>=0 &&
    Number.isInteger(count) && count>0 && count<=100,"Invalid fence policy");
  let inside=false,pending=0,prior=-Infinity;
  const transitions=[];
  for (const [index,s] of samples.entries()) {
    const {distance,accuracy,time,valid}=s;
    if (!valid || !number(distance) || distance<0 || !number(accuracy) || accuracy<0 ||
        !number(time) || time<=prior) {pending=0;continue;}
    prior=time;
    const crossed=inside?distance-accuracy>radius+margin:distance+accuracy<radius-margin;
    pending=crossed?pending+1:0;
    if (pending===count) {
      inside=!inside;
      transitions.push({index,state:inside?"entered":"exited"});
      pending=0;
    }
  }
  return transitions;
}

export const fingerprint=e=>hash(new TextEncoder().encode(JSON.stringify(fields.map(k=>e[k]))));
export function outbox(journal) {
  return {format:1,events:Object.values(journal.events??{}).filter(e=>!journal.acks?.[e.event]).map(validate)};
}

export async function confirmReceipt(journal,receipt) {
  guard(receipt.format===1 && Array.isArray(receipt.accepted) && receipt.accepted.length<=512,"Invalid receipt");
  const acks={...journal.acks};
  for (const {event,digest} of receipt.accepted) {
    guard(uuid(event) && journal.events?.[event] && digest===await fingerprint(journal.events[event]),
      "Receipt does not match local evidence");
    acks[event]=digest;
  }
  return {...journal,acks};
}

// Recompute heads from lineage so receipt order and wall clocks never decide a conflict.
export async function receive(previous,batch,pack,resolutions={},dependenciesCurrent=false) {
  guard(batch.format===1 && Array.isArray(batch.events) && batch.events.length<=512 &&
    (!previous.project || previous.project===pack.project),"Wrong project or batch");
  const events={...previous.events},accepted=[];
  for (const e of batch.events) {
    validate(e);
    guard(e.project===pack.project,"Wrong project");
    const digest=await fingerprint(e);
    guard(!events[e.event] || digest===await fingerprint(events[e.event]),"Conflicting reuse of ID");
    events[e.event]=e;
    accepted.push({event:e.event,digest});
  }
  guard(Object.keys(events).length<=512,"Archive or reconcile before receiving more");
  const decisions={...previous.decisions};
  const facts={},review={},log=[...(previous.log??[])];
  const groups=new Map();
  for (const event of Object.values(events)) {
    if (!groups.has(event.task)) groups.set(event.task,[]);
    groups.get(event.task).push(event);
  }
  for (const [task,rows] of groups) {
    const ids=rows.map(e=>e.event).sort();
    const parents=new Set(rows.map(e=>e.parent).filter(Boolean));
    const heads=rows.filter(e=>!parents.has(e.event));
    const reasons=[];
    if ([...parents].some(id=>!ids.includes(id))) reasons.push("missing parent");
    if (heads.length!==1) reasons.push(rows.some(e=>e.kind==="tombstone")?"delete versus modify":"concurrent edits");
    for (const e of rows) {
      let cursor=e;
      const path=new Set();
      while (cursor) {
        guard(!path.has(cursor.event) && cursor.task===task,"Invalid edit lineage");
        path.add(cursor.event);
        cursor=events[cursor.parent];
      }
    }
    for (const e of heads) {
      if (!pack.layers.Building.some(([id])=>id===e.feature)) reasons.push("missing asset");
      if (!pack.expected.visits.includes(e.feature)) reasons.push("withdrawn assignment");
      if (e.revision!==pack.revision || e.featureRevision!==pack.revision) reasons.push("source changed");
    }
    const key=[pack.project,pack.revision,task,...ids].join("/");
    if (Object.hasOwn(resolutions,task)) {
      const {event,feature}=resolutions[task];
      guard(ids.includes(event) && pack.expected.visits.includes(feature) && pack.layers.Building.some(([id])=>id===feature),"Invalid decision");
      if (decisions[key]) guard(decisions[key].event===event && decisions[key].feature===feature,
        "Conflicting review decision");
      else {
        decisions[key]={event,feature};
        log.push({key,event,feature,revision:pack.revision});
      }
    }
    const decision=decisions[key];
    if (reasons.length && !decision) {
      review[task]={ids,reasons:[...new Set(reasons)]};
      continue;
    }
    const chosen=decision?events[decision.event]:heads[0];
    if (chosen.kind!=="tombstone") facts[task]={event:chosen.event,feature:decision?.feature??chosen.feature,
      revision:pack.revision,kind:chosen.kind};
  }
  const repair=dependenciesCurrent?Object.keys(facts).sort():[];
  return {state:{format:1,project:pack.project,revision:pack.revision,events,review,decisions,log,facts,repair},
    receipt:{format:1,accepted}};
}
