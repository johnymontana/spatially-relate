// The field graph is disposable. Only verified source bytes and explicit user records persist.
import {validate,confirmReceipt} from "./evidence.mjs";
import {verify,hash,requireValid as guard} from "./verify.mjs";

export function budget(part,estimate,catalog,state,journalBytes=0) {
  const current=(state.active?.bytes.byteLength||0)+(state.previous?.bytes.byteLength||0);
  const staged=state.stage?.received||0;
  const reserve=Math.max(8*1024**2,Math.ceil((current+part.bytes+journalBytes)*0.3));
  const backup=2*(part.bytes+current+journalBytes);
  const required=part.bytes*3+journalBytes*2+reserve;
  const free=estimate.quota-estimate.usage;
  return {shell:catalog.bytes,current,staged,transfer:part.bytes,decoded:part.bytes*8,
    journal:journalBytes,backup,reserve,required,free,ok:Number.isFinite(free)&&free>=required};
}

function database(name) {
  return new Promise((resolve,reject)=>{
    const req=indexedDB.open("spatial-field-"+name,1);
    req.onupgradeneeded=()=>req.result.createObjectStore("entries");
    req.onerror=req.onblocked=()=>reject(Error("Storage version blocked. Close other tabs and retry."));
    req.onsuccess=()=>{
      const db=req.result;
      db.onversionchange=()=>db.close();
      resolve(db);
    };
  });
}

// Resolve only on transaction completion. Compare the revision in the write transaction.
export async function record(name,key,update) {
  const db=await database(name);
  try {
    return await new Promise((resolve,reject)=>{
      const tx=db.transaction("entries",update?"readwrite":"readonly",{durability:"strict"});
      const store=tx.objectStore("entries");
      const req=store.get(key);
      let result,error;
      req.onsuccess=()=>{
        try {
          const old=req.result??{version:1,serial:0};
          // Migration rehearsal. Leave a v0 record untouched until a writer verifies its graph.
          const legacy=name==="projects" && old.version===0 && old.current?.bytes instanceof ArrayBuffer;
          guard(old.version===1 || legacy,"Incompatible local format. Restore with a compatible viewer.");
          const viewed=legacy?{version:1,active:old.current,serial:old.serial,migration:true}:old;
          result=update?update(viewed):viewed;
          if (update) {
            result.serial=old.serial+1;
            store.put(result,key);
          }
        } catch(e) {error=e;tx.abort();}
      };
      tx.oncomplete=()=>resolve(result);
      tx.onabort=()=>reject(error??Error("Storage commit failed. No save confirmed. Back up and check space."));
    });
  } finally {db.close();}
}

export function ownership() {
  let held=null,release,done;
  return {
    holds:key=>key===held,
    async claim(key) {
      guard(isSecureContext && navigator.locks && globalThis.indexedDB && navigator.storage?.estimate,
        "Read-only. Web Locks, IndexedDB and secure storage are required.");
      if (held===key) return;
      await this.close();
      await new Promise((resolve,reject)=>{
        done=navigator.locks.request("spatial-field-writer:"+key,{ifAvailable:true},async lock=>{
          if (!lock) {reject(Error("Read-only. Another tab owns this project. Close it and retry."));return;}
          held=key;
          await new Promise(unlock=>{release=unlock;resolve();});
          held=null;
        }).catch(()=>reject(Error("Read-only. Writer unavailable.")));
      });
    },
    async close() {
      if (held) { release(); await done; }
    }
  };
}

const scope=project=>new URL(".",location.href).pathname+"|"+project.project;
const pause=()=>new Promise(resolve=>setTimeout(resolve,0));
const encoder=new TextEncoder();
export const size=obj=>encoder.encode(JSON.stringify(obj)).length;
export const journalKey=scope;
export const readJournal=project=>record("observations",scope(project));

export class Vault {
  constructor(catalog,parts,open) {
    this.catalog=catalog;
    this.parts=parts;
    this.open=open;
    this.owner=ownership();
    this.paused=false;
    this.channel=globalThis.BroadcastChannel?new BroadcastChannel("spatial-field-status"):null;
  }

  state(p) {return record("projects",scope(p));}
  async save(p,prior,next) {
    guard(this.owner.holds(scope(p)),"Read-only. Acquire the writer again.");
    guard(!prior.migration || next.migrated,"Acquire writer to verify the older format.");
    const result=await record("projects",scope(p),old=>{
      guard(prior.serial===old.serial,"Snapshot changed. Refresh the project.");
      return next;
    });
    this.channel?.postMessage({key:scope(p),serial:result.serial});
    return result;
  }

  async inspect(p) {
    const [state,usage,journal]=await Promise.all([this.state(p),navigator.storage.estimate(),readJournal(p)]);
    const pending=Object.values(journal.events??{}).filter(e=>!journal.acks?.[e.event]).length;
    const estimate=budget(this.parts.get(p.file),usage,this.catalog,state,size(journal));
    return {state,estimate,pending,persistent:await navigator.storage.persisted?.()};
  }

  async verifySlot(p,slot) {
    const candidate=this.catalog.projects.find(item=>item.file===slot?.file && item.project===p.project);
    guard(candidate && Date.parse(candidate.expires)>Date.now(),"Missing or expired edition. Provision current files.");
    await verify(slot.bytes,this.parts.get(candidate.file));
    const result=await this.open(candidate,slot.bytes.slice(0));
    guard(result.revision===candidate.file && result.length===candidate.expected.directM &&
      JSON.stringify(result.visits)===JSON.stringify(candidate.expected.visits),"Wrong graph evidence");
    return candidate;
  }

  async claim(p) {
    await this.owner.claim(scope(p));
    const state=await this.state(p);
    if (state.active) await this.verifySlot(p,state.active);
    if (state.migration) return this.save(p,state,{version:1,active:state.active,migrated:true});
    return state;
  }

  async activate(p,source,notify=()=>{}) {
    this.paused=false;
    await this.owner.claim(scope(p));
    const {state,estimate}=await this.inspect(p);
    guard(estimate.ok,"Low space. Back up and remove an unused edition, or use the read-only viewer.");
    const part=this.parts.get(p.file);
    if (state.active?.file===p.file) {
      await this.verifySlot(p,state.active);
      return state;
    }
    let previous=state;
    const stage=state.stage??{file:p.file,sha256:part.sha256,chunks:[],received:0};
    guard(stage.sha256===part.sha256 && stage.file===p.file,"Different staged edition. Resume or cancel it.");
    // Only a complete digest-verified source can seed durable chunks.
    const bytes=await source();
    await verify(bytes,part);
    let cursor=0;
    for (const chunk of stage.chunks) {
      guard(await hash(chunk)===await hash(bytes.slice(cursor,cursor+chunk.byteLength)),"Damaged stage. Cancel and retry.");
      cursor+=chunk.byteLength;
    }
    guard(cursor===stage.received && cursor<=part.bytes,"Checkpoint mismatch");
    for (;cursor<part.bytes;cursor+=65536) {
      const chunk=bytes.slice(cursor,cursor+65536);
      stage.chunks.push(chunk);
      stage.received+=chunk.byteLength;
      previous=await this.save(p,previous,{...previous,stage});
      notify(stage.received);
      await pause();
      if (this.paused) return previous;
    }
    const slot={file:p.file,bytes:await new Blob(stage.chunks).arrayBuffer()};
    await this.verifySlot(p,slot);
    if (this.paused) return previous;
    return this.save(p,previous,{version:1,active:slot,previous:state.active});
  }

  async change(p,action) {
    await this.owner.claim(scope(p));
    const state=await this.state(p);
    if (action==="cancel") return this.save(p,state,{...state,stage:null});
    if (action==="remove") return this.save(p,state,{version:1});
    if (action==="prune") return this.save(p,state,{...state,previous:null});
    guard(action==="rollback" && state.previous,"No rollback edition");
    await this.verifySlot(p,state.previous);
    return this.save(p,state,{version:1,active:state.previous,previous:state.active});
  }

  async backup(p) {
    const state=await this.state(p);
    guard(state.active,"Activate the project before backup.");
    const editions=[];
    for (const slot of [state.active,state.previous].filter(Boolean)) {
      await verify(slot.bytes,this.parts.get(slot.file));
      editions.push({file:slot.file,data:new TextDecoder().decode(slot.bytes)});
    }
    const payload={format:1,project:p.project,editions,journal:await readJournal(p)};
    return JSON.stringify({payload,checksum:await hash(encoder.encode(JSON.stringify(payload)))});
  }

  async restore(p,text) {
    guard(size(text)<=8*1024**2,"Backup too large");
    const {payload,checksum}=JSON.parse(text);
    guard(await hash(encoder.encode(JSON.stringify(payload)))===checksum && payload.format===1 &&
      payload.project===p.project && [1,2].includes(payload.editions.length) && payload.journal.version===1,
      "Invalid project backup");
    await this.owner.claim(scope(p));
    const {state,estimate}=await this.inspect(p);
    guard(estimate.ok && !state.active,"Restore needs space and an empty project slot. Review and remove the graph first.");
    const records=Object.entries(payload.journal.events??{});
    guard(records.length<=512 && size(payload.journal)<=1024**2 &&
      records.every(([id,e])=>validate(e).project===p.project && e.event===id),
      "Invalid journal");
    const accepted=Object.entries(payload.journal.acks??{}).map(([event,digest])=>({event,digest}));
    await confirmReceipt(payload.journal,{format:1,accepted});
    const slots=payload.editions.map(e=>({file:e.file,bytes:encoder.encode(e.data).buffer}));
    for (const slot of [...slots].reverse()) await this.verifySlot(p,slot);
    await record("observations",scope(p),old=>{
      const {serial:a,...existing}=old, {serial:b,...incoming}=payload.journal;
      guard(a===0 || JSON.stringify(existing)===JSON.stringify(incoming),
        "Existing observations differ. Reconcile them before restore.");
      return a?old:payload.journal;
    });
    return this.save(p,state,{version:1,active:slots[0],previous:slots[1]});
  }
}
