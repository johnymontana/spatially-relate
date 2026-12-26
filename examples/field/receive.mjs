// Single operator, local directory. State commits before a receipt is made available.
import {openSync,writeFileSync,closeSync,fsyncSync,renameSync,mkdirSync,readFileSync,statSync,existsSync} from "node:fs";
import {join} from "node:path";
import {randomUUID} from "node:crypto";
import {receive} from "./app/evidence.mjs";
import {hash,requireValid as guard} from "./app/verify.mjs";

const [folder,edition,batchPath,decisionsPath]=process.argv.slice(2);
guard(folder && /^(city|island|warehouse|region)[12]\.json$/.test(edition) && batchPath,
  "Usage: node receive.mjs FOLDER EDITION.json OUTBOX.json [DECISIONS.json]");
const load=path=>{
  guard(statSync(path).size<=8*1024**2,"File exceeds 8 MiB");
  try {return JSON.parse(readFileSync(path,"utf8"));} catch {throw Error("Invalid JSON");}
};
const sources=process.env.FIELD_SOURCES??new URL("./packs/",import.meta.url).pathname;
const stamp=load(join(sources,"sha256.json"))[edition];
const raw=readFileSync(join(sources,edition));
guard(await hash(raw)===stamp,"Incorrect source release");
const pack=JSON.parse(raw);
const statePath=join(folder,"state.json");
mkdirSync(folder,{recursive:true,mode:0o700});
const before=existsSync(statePath)?load(statePath):{};
const {state,receipt}=await receive(before,load(batchPath),pack,decisionsPath?load(decisionsPath):{},
  process.env.FIELD_DEPENDENCIES===stamp);
function commit(path,value) {
  const tmp=join(folder,randomUUID()+".tmp");
  const fd=openSync(tmp,"wx",0o600);
  try {writeFileSync(fd,JSON.stringify(value));fsyncSync(fd);} finally {closeSync(fd);}
  renameSync(tmp,path);
}
commit(statePath,state);
commit(join(folder,"receipt.json"),receipt);
console.log("Retained",Object.keys(state.events).length,"current",Object.keys(state.facts).length,
  "review",Object.keys(state.review).length,"eligible for refresh",state.repair.length);
