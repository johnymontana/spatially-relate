// Call with a fresh store. A caller can publish that store only after this resolves.
export async function importCollection(store, files) {
  for (const label of ["Parcel","Closure","Road"]) {
    const file=files[label];
    if (!file || file.size>1048576) throw Error("Missing or oversized local GeoJSON");
    const data=JSON.parse(await file.text());
    const audit=data.audit;
    if(label!=="Road" && (!audit?.complete || audit.distinct!==data.features.length))
      throw Error("Expected a verified collection");
    const flags={label};
    const plan=await store.plan("geo-import",flags,file);
    if(plan.networkBytes || plan.uploadBytes!==file.size) throw Error("Review import plan");
    const result=await store.run("geo-import",flags,file,{plan,limits:{
      maxTransferBytes:file.size,maxDecodedBytes:1048576,maxFeatures:10}});
    if (result.status!=="complete" || result.skipped || result.rowsSent!==data.features.length)
      throw Error("Incomplete local import");
  }
  const join=await store.run("geo-enrich",{from:"Closure",to:"Road",predicate:"intersects",type:"CLOSES"});
  if (join.status!=="complete" || join.skipped) throw Error("Incomplete closure join");
  return (await store.query("MATCH (c:Closure)-[:CLOSES]->(r:Road) RETURN c.key AS closure,r.key AS road")).rows;
}
