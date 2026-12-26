import {journalKey,readJournal,record,size} from "./vault.mjs";
import {assess,fence,confirmReceipt,outbox,validate} from "./evidence.mjs";
import {requireValid as guard} from "./verify.mjs";
const el=id=>document.getElementById(id);
const show=(id,value)=>{el(id).textContent=value;};
const numeric=id=>el(id).value===""?null:el(id).valueAsNumber;

export function journal({vault,selected,download,submit,inventory,lock}) {
  let draft,view;
  if (navigator.permissions) navigator.permissions.query({name:"geolocation"}).then(permission=>{
    const report=()=>show("mode","Manual entry · location permission "+permission.state+". No sensor request.");
    report();
    permission.onchange=report;
  }).catch(()=>{});

  function reset(p) {
    draft=crypto.randomUUID?.();
    view=p.file;
    el("entry").reset();
    el("asset").replaceChildren(...p.expected.visits.map(k=>new Option(k,k)));
    show("decision","Not computed");
    show("result","");
  }
  async function refresh(p) {
    try {
      if (view!==p.file) reset(p);
      const [journal,state]=await Promise.all([readJournal(p),vault.state(p)]);
      if (selected()!==p) return;
      const items=Object.values(journal.events??{}).map(validate);
      const pending=outbox(journal).events.length;
      const key=el("parent").value;
      el("parent").replaceChildren(new Option("New record",""));
      el("history").replaceChildren();
      for (const e of items) {
        const li=document.createElement("li");
        const decision=journal.decisions?.[e.event];
        const moved=e.revision!==p.revision || !p.expected.visits.includes(e.feature);
        const label=e.task+" · "+e.feature+" v"+e.revision+" · "+e.kind;
        el("parent").add(new Option(label+" · "+e.event.slice(0,8),e.event));
        li.textContent=label+" · "+e.sensor+" · "+e.event+" · "+
          (journal.acks?.[e.event]?"recipient acknowledged":"saved locally, pending")+
          (moved?" · source changed, review and relink":"")+" · "+(decision?.reasons?.join(", ")||"candidate")+
          " · "+e.position.join(", ")+" m · "+(e.note||"");
        el("history").append(li);
      }
      if (items.some(e=>e.event===key)) el("parent").value=key;
      const active=state.active?.file===p.file && vault.owner.holds(journalKey(p)) && !state.stage;
      show("journalInfo",pending+" pending · "+(items.length-pending)+" acknowledged · "+
        (active?"writer ready":"activate this edition or acquire its writer to save")+
        " · last receipt "+(journal.lastReceipt??"none"));
    } catch {
      show("journalInfo","Read-only. Cannot open the protected journal.");
    }
  }

  function observation(p) {
    const now=new Date().toISOString();
    const sensor=el("sensor").value;
    return validate({event:draft,parent:el("parent").value||null,project:p.project,revision:p.revision,
      task:el("task").value,feature:el("asset").value,featureRevision:p.revision,source:"manual",
      sensor:sensor?new Date(sensor).toISOString():now,received:now,clock:"device",
      position:[numeric("east"),numeric("north")],accuracy:numeric("accuracy"),frame:p.project+"-metres",
      level:numeric("level"),bearing:numeric("bearing"),transform:el("transform").value,
      kind:el("kind").value,note:el("note").value});
  }
  function review(e) {
    const d=assess(e);
    show("decision",d.status+" · "+(d.reasons.join(", ")||"manual confirmation required")+" · "+
      (d.candidates.join(" / ")||"no nearby candidate")+" · "+d.age.toFixed(1)+" s old · "+
      e.frame+" · "+e.transform+" · limits "+d.limits.maxAge+" s, "+d.limits.maxAccuracy+" m, "+d.limits.maxBearing+"°");
    return d;
  }
  el("walk").onclick=()=>{
    const samples=[23,19,21,17,20,14,13,19,22,24,20,25,26].map((distance,time)=>
      ({distance,time,accuracy:1,valid:true}));
    const result=fence(samples);
    show("transitions","20 m zone · 2 m margin · two consecutive fixes with 1 m accuracy. "+
      result.map(r=>r.state+" at "+r.index+" s").join(", ")+". Fictional replay only.");
  };
  el("assess").onclick=()=>{
    try {review(observation(selected()));} catch {show("decision","Check observation fields.");}
  };

  function work(action) {
    const p=selected();
    submit(async()=>{
      const disabled=el("close").disabled;
      lock(true);
      show("result","");
      try {
        guard(selected()===p,"Project changed. Review the current record.");
        const message=await action(p);
        show("result",message);
        await refresh(p);
        await inventory();
      } catch(err) {
        show("result",err instanceof SyntaxError || err instanceof DOMException?"Cannot process file or storage. Verify the journal.":err.message);
      } finally {lock(false);el("close").disabled=disabled;}
    });
  }
  async function writer(p) {
    const state=await vault.state(p);
    guard(vault.owner.holds(journalKey(p)) && state.active?.file===p.file && !state.stage && !state.migration,
      "Read-only. Activate this edition and acquire the writer.");
    guard(Date.parse(p.expires)>Date.now(),"Expired edition. Update before recording.");
  }
  el("entry").onsubmit=event=>{
    event.preventDefault();
    work(async p=>{
      await writer(p);
      const evidence=observation(p);
      const decision=review(evidence);
      await record("observations",journalKey(p),old=>{
        const parent=old.events?.[evidence.parent];
        guard(!evidence.parent || parent?.task===evidence.task,"Select an earlier observation for the same task.");
        guard(!old.events?.[draft] && Object.keys(old.events??{}).length<512,"Duplicate event or full journal.");
        const next={...old,events:{...old.events,[draft]:evidence},decisions:{...old.decisions,[draft]:decision}};
        guard(size(next)<=1024*1024,"Journal full. Back up before continuing.");
        return next;
      });
      const id=draft;
      reset(p);
      return "Saved locally · pending · "+id;
    });
  };
  el("counts").onclick=()=>work(async p=>{
    const journal=await readJournal(p);
    download("summary.json",JSON.stringify({profile:"counts-only-v1",pending:outbox(journal).events.length,
      acknowledged:Object.keys(journal.acks??{}).length,omitted:["IDs","measurements","timestamps","locations","notes"]}));
    return "Counts only. No original evidence included.";
  });
  el("outbox").onclick=()=>work(async p=>{
    const batch=outbox(await readJournal(p));
    guard(batch.events.length,"No pending observations.");
    if (!confirm("Export exact positions, notes and times to a private file? Protect it before transfer.")) return "Cancelled.";
    download("outbox.json",JSON.stringify(batch));
    return "Private export requested. Pending until receipt.";
  });
  el("receipt").onchange=event=>{
    const file=event.target.files[0];
    event.target.value="";
    if (file) work(async p=>{
      await writer(p);
      guard(file.size<=131072,"Receipt too large");
      const journal=await readJournal(p);
      const next=await confirmReceipt(journal,JSON.parse(await file.text()));
      await record("observations",journalKey(p),old=>{
        guard(old.serial===journal.serial,"Journal changed. Retry.");
        return {...next,lastReceipt:new Date().toISOString()};
      });
      return "Recipient acknowledgement applied.";
    });
  };
  return {refresh};
}
