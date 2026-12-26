// Shared CLI and worker replay. Never execute statements supplied by a pack.
export function check(ok,reason) {
  if (!ok) throw new Error(reason);
}
const labels = ["Junction","Building","Section","Asset","Rail","Buoy","Coast"];
const csv = rows => "id,name,wkt\n"+rows.map(row=>row.map(v=>'"'+v.replaceAll('"','""')+'"').join(",")).join("\n")+"\n";

export async function loadGraph(store,pack,{assets=true}={}) {
  const local=pack.frame==="Lab";
  check(pack.format===1 && (local ? pack.crs==="local:Lab" && !pack.origin :
    pack.frame==="WGS84" && pack.crs==="OGC:CRS84" && pack.origin?.length===2),"Coordinate reference");
  const run=async (...args)=>{
    const result=await store.run(...args);
    check(result.status==="complete" && !result.skipped,"Incomplete "+args[0]);
    return result;
  };
  const query=async (text,params={})=>{
    const result=await store.query(text,params);
    check(!result.error,"Graph query");
    return result.rows;
  };
  for (const [label,rows] of Object.entries(pack.layers)) {
    check(labels.includes(label) && rows.length<=10000 && rows.length===new Set(rows.map(r=>r[0])).size,"Layer or ID collision");
    if (label==="Asset" && !assets) continue;
    const flags={label,key:"id",...(local?{frame:"Lab"}:{})};
    const result=await run("geo-import",flags,new File([csv(rows)],label+".csv"));
    check(result.rowsSent===rows.length,"Feature count");
  }
  const roadRows=await query(`UNWIND $roads AS r MATCH (a:Junction {key:r[1]}),(b:Junction {key:r[2]})
    MERGE (a)-[s:SEGMENT {key:r[0]}]->(b) SET s.car=true,s.lengthM=r[3]
    RETURN s.key AS key`,{roads:pack.roads});
  check(roadRows.length===pack.roads.length,"Missing road endpoint");
  const report=await run("geo-enrich",{from:"Section",to:"Building",predicate:"intersects",type:"INSPECT"});
  check(report.details.pairs===pack.expected.visits.length*2,"Wrong relationship count");
  const hits=await query("MATCH (:Section)-[:INSPECT]->(b:Building) RETURN DISTINCT b.key AS id ORDER BY id");
  const visits=hits.map(r=>r.id);
  check(JSON.stringify(visits)===JSON.stringify(pack.expected.visits),"Wrong visits");
  const [{display,wkt}]=await query("MATCH (b:Building {key:'long'}) RETURN b.name AS display,b.geom AS wkt");
  check(display===pack.expected.display && wkt.startsWith("POLYGON"),"Missing footprint or language");
  if (pack.layers.Buoy) {
    const near=await run("geo-enrich",{from:"Buoy",predicate:"dwithin","distance-m":10,type:"PAIR"});
    check(near.details.pairs===1,"Date line");
  }
  const exported=await run("geo-export",{label:"Building",format:"csv"});
  check(exported.out.includes(display) && exported.out.includes("shared"),"Export mismatch");
  return {visits,display,wkt};
}

export async function routeCheck(store,pack) {
  const direct=async (stops)=>{
    const result=await store.run("geo-route",{profile:"drive",mode:"waypoints",request:JSON.stringify({stops})});
    check(!result.recorded && result.details.result.ok,"No direct route");
    return result.details.result.lengthM;
  };
  const length=await direct(["a",pack.expected.stage]);
  check(length===pack.expected.directM,"Wrong route length");
  return length;
}
