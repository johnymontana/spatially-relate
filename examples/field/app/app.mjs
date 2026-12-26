import {schema,local,requireValid} from "./verify.mjs";
const el=id=>document.getElementById(id);
const show=(id,message)=>{el(id).textContent=message;};
const status=text=>show("status",text);
let catalog,parts,project,worker,count=0,closed=false;
const queue=new Map();
const lock=flag=>{for (const id of ["project","close","check"]) el(id).disabled=flag;};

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

function select() {
  project=catalog.projects.find(p=>p.file===el("project").value);
  closed=false;
  el("close").disabled=true;
  show("close","Close direct road");
  show("visits","Run the checks for this edition.");
  show("route","Not computed");
  el("line").setAttribute("d","");
  show("road","Direct road");
  status("Check this edition before leaving coverage.");
  show("details",[project.source,project.date,project.crs,project.coverage,
    project.marginM+" m road margin",project.fields.Asset+" assets",
    "Expires "+project.expires.slice(0,10),catalog.bytes.toLocaleString()+" payload bytes",
    project.terms,catalog.attribution].join(" · "));
}

async function check() {
  lock(true);
  select();
  status("Checking files, IDs and route…");
  try {
    requireValid(Date.parse(project.expires)>Date.now(),"Expired edition. Provision a current pack.");
    const controller=navigator.serviceWorker?.controller;
    if (controller) {
      const missing=await new Promise((resolve,reject)=>{
        const channel=new MessageChannel();
        const timeout=setTimeout(()=>reject(Error("Cannot inspect local files. Reopen the viewer.")),8000);
        channel.port1.onmessage=event=>{clearTimeout(timeout);resolve(event.data);channel.port1.close();};
        controller.postMessage({check:[...parts.values()].filter(p=>p.required &&
          (!p.file.endsWith(".json") || p.file===project.file)).map(p=>p.file)},[channel.port2]);
      });
      requireValid(missing.length===0,"Restore these missing files from the verified package: "+missing.join(", "));
    }
    const bytes=await local(project.file,parts.get(project.file));
    const result=await ask("open",{bytes});
    const trip=await ask("route",{closed:false});
    requireValid(trip.ok && trip.length===result.length,"Route check failed");
    show("visits",result.visits.join(" · ")+" → gate B. "+result.frame+" · "+result.display);
    draw(trip);
    status(navigator.serviceWorker?.controller?"Ready offline · verified "+result.revision:
      "Viewer only. No offline shell. Reload on a secure origin.");
    el("close").disabled=false;
  } catch (err) { status(err.message); }
  finally {el("check").disabled=el("project").disabled=false;}
}

el("check").onclick=check;
el("project").onchange=select;
el("close").onclick=async()=>{
  lock(true);
  try {
    const result=await ask("route",{closed:!closed});
    closed=!closed;
    draw(result);
    lock(false);
  } catch (err) { status(err.message);el("check").disabled=el("project").disabled=false; }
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
start().catch(err=>status("Not provisioned. "+err.message));
