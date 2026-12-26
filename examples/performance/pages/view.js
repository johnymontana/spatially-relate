import {decode,verify} from "./fixture.js";

const now = () => performance.timeOrigin + performance.now();
const heap = () => performance.memory?.usedJSHeapSize ?? null;
const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
const canvas = document.querySelector("canvas");
const ctx = canvas.getContext("2d");
let hit = [];
canvas.onclick = ({offsetX:x,offsetY:y}) => {
  const f = hit.find(([u,v])=>Math.abs(x-u)<6 && Math.abs(y-v)<5);
  document.querySelector("output").value = f?.[2] ?? "Outside";
};
async function draw(buildings, size) {
  const scale = 780/(size/16*.002);
  ctx.clearRect(0,0,640,800);
  hit = [];
  for (const [key,height,rings] of buildings) {
    ctx.fillStyle = height == null ? "#899" : height === 0 ? "#420" : "#155";
    ctx.beginPath();
    for (const ring of rings) {
      ring.forEach(([x,y],i)=>ctx[i?"lineTo":"moveTo"](20+(x+122)*39000,790-(y-45)*scale));
      ctx.closePath();
    }
    ctx.fill("evenodd");
    const [x,y] = rings[0][0];
    hit.push([20+(x+122+.0001)*39000,790-(y-45+.0001)*scale,key]);
  }
  await frame();
  await frame();
  canvas.dispatchEvent(new MouseEvent("click",{clientX:canvas.offsetLeft+20, clientY:canvas.offsetTop+790}));
  if (document.querySelector("output").value !== "9007199254740993") throw Error("Failed map pick");
}

window.sweep = async (options) => {
  const started = now(), beforeHeap = heap();
  const worker = new Worker(new URL("./worker.js",import.meta.url), {type:"module"});
  const request = data => new Promise((resolve,reject)=>{
    worker.onerror = event=>reject(Error(event.message));
    worker.onmessage = ({data})=>data.error ? reject(Error(data.error)) : resolve(data);
    worker.postMessage(data);
  });
  try {
    const startup = await request({action:"start",options});
    const readyMs = now()-started;
    const query = await request({action:"query"});
    if (query.rows !== options.size*2) throw Error("Incomplete join");
    const sends = [];
    for (let round=0; round<options.repeats; round++) {
      const order = ["text",...options.limits];
      if ((round+options.trial)%2) order.reverse();
      for (const limit of order) {
        const format = limit==="text" ? limit : "columns";
        const start = now();
        let last=start, stallMs=0;
        const pulse = setInterval(()=>{
          const t = now();
          stallMs = Math.max(stallMs,t-last-10);
          last = t;
        },10);
        const result = await request({action:"send",format,limit});
        const received = now();
        const data = decode(result);
        const decoded = now();
        await draw(data.buildings,options.size);
        const painted = now();
        clearInterval(pulse);
        stallMs = Math.max(stallMs,painted-last-10);
        verify(options,data);
        const {sent,payload,...measured} = result;
        sends.push({...measured,limit,round,transferMs:received-sent,decodeMs:decoded-received,
          renderMs:painted-decoded,usableMs:painted-start,stallMs,heapBytes:heap()});
        if (sends.length===1) startup.firstPickMs = painted-started;
      }
    }
    const raster = await request({action:"raster"});
    const close = await request({action:"close"});
    return {beforeHeap,startup,readyMs,query,sends,raster,close,
      paint:performance.getEntriesByType("paint").map(e=>[e.name,e.startTime])};
  } finally {
    worker.terminate();
    hit = [];
    ctx.clearRect(0,0,640,800);
  }
};
