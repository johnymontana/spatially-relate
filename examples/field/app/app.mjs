import {journal} from "./journal.mjs";
import {Vault,journalKey} from "./vault.mjs";
import {schema,local,requireValid} from "./verify.mjs";
const el=id=>document.getElementById(id);
const show=(id,message)=>{el(id).textContent=message;};
const status=text=>show("status",text);
let journalUI,vault,catalog,parts,project,worker,count=0,closed=false;
const queue=new Map();
const lock=flag=>{
  for (const id of ["project","close","check","restore","save","receipt","outbox","counts"]) el(id).disabled=flag;
  for (const button of document.querySelectorAll("#actions button:not(#pause)")) button.disabled=flag;
};

function ask(op,data={}) {
  if (!worker) {
    worker=new Worker("./worker.js",{type:"module"});
    worker.onmessage=({data:{id,result,error}})=>{
      if (error) queue.get(id).reject(Error(error));
      else queue.get(id).resolve(result);
      queue.delete(id);
    };
    worker.onerror=()=>{
      for (const job of queue.values()) job.reject(Error("Worker missing. Restore the package."));
      queue.clear();
      worker.terminate();
      worker=null;
    };
  }
  return new Promise((resolve,reject)=>{
    const id=++count;
    queue.set(id,{resolve,reject});
    worker.postMessage({id,op,catalog,project,...data},data.bytes?[data.bytes]:[]);
  });
}

function draw(result) {
  show("route",result.length+" m outbound. "+(result.ok?"Return available.":
    "600 m longer. Return leg "+result.leg+" is "+result.reason+" because the bypass is one-way."));
  el("line").setAttribute("d",closed?"M60 293 300 64 540 293":"M60 293H540");
  show("road",closed?"C-01 · Closed":"Direct road");
  show("close",closed?"Reopen direct road":"Close direct road");
}

function select(refresh=true) {
  project=catalog.projects.find(p=>p.file===el("project").value);
  closed=false;
  el("close").disabled=true;
  show("close","Close direct road");
  show("visits","Run the checks for this edition.");
  show("route","Not computed");
  el("line").setAttribute("d","");
  show("road","Direct road");
  status("Check this edition before leaving coverage.");
  journalUI?.refresh(project);
  if (vault && refresh) inventory().catch(()=>show("writer","Read-only. Storage unavailable."));
  show("details",[project.source,project.date,project.crs,project.coverage,
    "Age "+Math.floor((Date.now()-Date.parse(project.date))/86400000)+" days",
    "Boundary "+project.extentM.join(", ")+" m in "+project.projection,project.marginM+" m road margin",project.fields.Asset+" assets",
    "Expires "+project.expires.slice(0,10),catalog.bytes.toLocaleString()+" payload bytes",
    project.terms,catalog.attribution].join(" · "));
}

async function check(active) {
  lock(true);
  select(false);
  status("Checking files, IDs and route…");
  try {
    requireValid(Date.parse(project.expires)>Date.now(),"Expired edition. Provision a current pack.");
    const controller=navigator.serviceWorker?.controller;
    const durable=active?.file===project.file && active.bytes instanceof ArrayBuffer;
    if (controller) {
      const missing=await new Promise((resolve,reject)=>{
        const channel=new MessageChannel();
        const timeout=setTimeout(()=>reject(Error("Cannot inspect local files. Reopen the viewer.")),8000);
        channel.port1.onmessage=event=>{clearTimeout(timeout);resolve(event.data);channel.port1.close();};
        controller.postMessage({check:[...parts.values()].filter(p=>p.required &&
          (!p.file.endsWith(".json") || !durable && p.file===project.file)).map(p=>p.file)},[channel.port2]);
      });
      requireValid(missing.length===0,"Restore these missing files from the verified package: "+missing.join(", "));
    }
    const bytes=durable?active.bytes.slice(0):await local(project.file,parts.get(project.file));
    const result=await ask("open",{bytes});
    const trip=await ask("route",{closed:false});
    requireValid(trip.ok && trip.length===result.length,"Route check failed");
    show("visits",result.visits.join(" · ")+" → gate B. "+result.frame+" · "+result.display);
    draw(trip);
    status(navigator.serviceWorker?.controller?"Ready offline · verified "+result.revision:
      "Viewer only. No offline shell. Reload on a secure origin.");
    el("close").disabled=false;
  } catch (err) { status(err.message); }
  finally {const disabled=el("close").disabled;lock(false);el("close").disabled=disabled;}
}

el("check").onclick=check;
el("project").onchange=async()=>{
  const chosen=catalog.projects.find(p=>p.file===el("project").value);
  if (chosen.project!==project.project) await vault.owner.close();
  select();
};
el("close").onclick=async()=>{
  lock(true);
  try {
    const result=await ask("route",{closed:!closed});
    closed=!closed;
    draw(result);
    lock(false);
  } catch (err) { status(err.message);lock(false);el("close").disabled=true; }
};
let pan=false;
el("pan").onclick=()=>{
  pan=!pan;
  el("drawing").setAttribute("transform",pan?"translate(18 0)":"translate(0 0)");
};
async function start() {
  catalog=JSON.parse(new TextDecoder().decode(await local("catalog.json")));
  parts=schema(catalog);
  for (const p of catalog.projects) el("project").add(new Option(p.title+" · "+p.project+" v"+p.revision,p.file));
  vault=new Vault(catalog,parts,(selected,bytes)=>ask("open",{project:selected,bytes}));
  journalUI=journal({vault,selected:()=>project,download,submit:job=>{task=task.then(job);},inventory,lock});
  if (vault.channel) vault.channel.onmessage=event=>{
    if (event.data.key===journalKey(project)) {
      journalUI.refresh(project);
      show("writer","Snapshot stale. Refresh and recheck before use.");
      el("close").disabled=true;
    }
  };
  el("project").value="warehouse1.json";
  select();
  el("check").disabled=el("project").disabled=false;
  if (navigator.serviceWorker && !navigator.serviceWorker.controller) {
    el("install").hidden=false;
    status("Review storage and coverage before installation.");
    await new Promise(resolve=>{el("install").onclick=resolve;});
    el("install").disabled=true;
    lock(true);
    status("Installing verified offline files…");
    if (navigator.storage?.estimate) {
      const estimate=await navigator.storage.estimate();
      requireValid(estimate.quota-estimate.usage>=catalog.bytes*1.3,
        "Low space. Free space before installing the offline copy.");
    }
    const reg=await navigator.serviceWorker.register("./sw.js",{scope:"./"});
    const sw=reg.installing ?? reg.waiting ?? reg.active;
    if (!navigator.serviceWorker.controller) await new Promise((resolve,reject)=>{
      const timeout=setTimeout(()=>reject(Error("Offline install expired. Check quota and required files.")),90000);
      navigator.serviceWorker.addEventListener("controllerchange",()=>{clearTimeout(timeout);resolve();},{once:true});
      sw?.addEventListener("statechange",()=>{
        if (sw.state==="redundant") {clearTimeout(timeout);reject(Error("Install failed. Verify the package before retry."));}
      });
    });
    el("install").hidden=true;
    lock(false);
    el("close").disabled=true;
    el("project").disabled=el("check").disabled=false;
    status("Installed · check your edition.");
  }
  if (parts.has("grid.pmtiles")) try {
    const grid=await local("grid.pmtiles",parts.get("grid.pmtiles"));
    const offset=Number(new DataView(grid).getBigUint64(56,true));
    const img=URL.createObjectURL(new Blob([grid.slice(offset)],{type:"image/png"}));
    document.querySelector(".map").style.backgroundImage="url("+img+")";
    show("base","Schematic · synthetic grid");
  } catch {show("base","Grid unavailable · local diagram");}
}
start().catch(err=>{
  status("Not provisioned. "+err.message);
  if (catalog && parts && project) {lock(false);el("close").disabled=true;}
});

async function inventory() {
  const p=project;
  const {state,estimate,pending,persistent}=await vault.inspect(p);
  const value=file=>file?.file??"none";
  const rows=await Promise.all([...new Set(catalog.projects.map(p=>p.project))].map(async project=>{
    const item=await vault.state({project});
    return project+" · active "+value(item.active)+" · staged "+value(item.stage);
  }));
  if (p!==project) return;
  show("inventory",rows.join(" / ")+". Selected project · previous "+value(state.previous)+
    " · checkpoint "+state.serial+" · "+pending+" pending · persistence "+(persistent?"granted":"unconfirmed")+
    ". Bytes · "+Object.entries(estimate).filter(([k])=>k!=="ok").map(([k,v])=>k+" "+Math.round(v)).join(" · "));
  show("writer",vault.owner.holds(journalKey(p))?"Writer held in this tab.":"Read-only viewer. Acquire writer to save.");
}

function download(name,text) {
  const url=URL.createObjectURL(new Blob([text],{type:"application/json"}));
  const a=document.createElement("a");
  a.href=url;
  a.download=name;
  a.click();
  setTimeout(()=>URL.revokeObjectURL(url),30000);
}

let task=Promise.resolve();
function manage(action,file) {
  const p=project;
  task=task.then(async()=>{
    if (!vault || p!==project) return;
    lock(true);
    let message="";
    let state;
    try {
      if (action==="persist") {
        message=await navigator.storage.persist?.()?"Persistence granted.":"Persistence unavailable. Back up.";
      } else if (action==="backup") {
        download(p.project+".json",await vault.backup(p));
        message="Private backup requested. Check the destination.";
      } else if (action==="claim") {
        state=await vault.claim(p);
      } else if (action==="release") {
        await ask("release");
        await vault.owner.close();
        message="Writer released.";
      } else if (action==="activate") {
        state=await vault.activate(p,()=>local(p.file,parts.get(p.file)),
          n=>show("writer","Staged "+n+" bytes"));
        message=state.stage?"Staging paused.":"Verified edition committed.";
      } else if (action==="restore") {
        requireValid(file && file.size<=8*1024**2,"Backup too large");
        state=await vault.restore(p,await file.text());
        message="Backup restored.";
      } else if (action!=="refresh") {
        const {pending}=await vault.inspect(p);
        if (["remove","prune"].includes(action) &&
          !confirm("Remove "+(action==="remove"?"project editions":"the previous edition")+"? "+pending+
            " pending records remain in the separate journal.")) return;
        state=await vault.change(p,action);
        message="Project updated.";
      }
      if (state?.active && !state.stage) {
        el("project").value=state.active.file;
        select(false);
      } else if (action==="remove") {
        await ask("release");
        select(false);
      }
      await inventory();
      await journalUI.refresh(project);
      if (message) show("writer",message+" "+el("writer").textContent);
      if (state?.active && !state.stage) await check(state.active);
    } catch (err) {
      show("writer",err instanceof SyntaxError?"Invalid backup.":err.message);
    } finally {
      const canRoute=state?.active && !state.stage && !el("close").disabled;
      lock(false);
      el("close").disabled=!canRoute;
    }
  });
}

el("actions").onclick=event=>{
  if (event.target.tagName!=="BUTTON") return;
  if (event.target.id==="pause") vault.paused=true;
  else manage(event.target.id);
};
el("restore").onchange=event=>{
  const file=event.target.files[0];
  event.target.value="";
  if (file) manage("restore",file);
};
addEventListener("pagehide",()=>{task.then(()=>vault?.owner.close());});
