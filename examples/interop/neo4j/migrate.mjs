// The input is a documented interchange schema, not a Neo4j store file.
// Validate the entire small export before asking either host to write.
const text = value => {
  if (typeof value !== "string" || !value.trim() || value !== value.trim()) {
    throw Error("Expected a nonempty string, including for IDs");
  }
  return value;
};
const ll = p => Array.isArray(p) && p.length === 2 && p.every(Number.isFinite) &&
  Math.abs(p[0]) <= 180 && Math.abs(p[1]) <= 90;
const ring = r => Array.isArray(r) && r.length >= 4 && r.every(ll) &&
  r[0][0] === r.at(-1)[0] && r[0][1] === r.at(-1)[1];

export function prepare(data) {
  if (data.srid !== 4326 || data.axis !== "longitude,latitude") throw Error("Expected EPSG:4326 longitude,latitude");
  const revision = text(data.revision);
  const id = (layer, raw) => [text(data.namespace),layer,text(raw)].map(encodeURIComponent).join("/");
  const layers = new Map(["Region","Asset","Hub"].map(layer => [layer, []]));
  const keys = new Set();
  function unique(key) {
    if (keys.has(key)) throw Error("Duplicate source ID within a layer");
    keys.add(key);
    return key;
  }
  for (const {layer,sourceId,name,geometry} of data.features) {
    if (!layers.has(layer)) throw Error("Unsupported layer");
    const c = geometry.coordinates;
    const valid = layer === "Region"
      ? geometry.type === "Polygon" && Array.isArray(c) && c.length && c.every(ring)
      : geometry.type === "Point" && ll(c);
    if (!valid) throw Error("Invalid layer geometry");
    layers.get(layer).push({type:"Feature",id:unique(id(layer,sourceId)),geometry,
      properties:{sourceId,name:text(name),namespace:data.namespace,sourceLayer:layer,revision}});
  }
  const links = data.links.map(link => {
    const a = id("Asset",link.from), b = id("Hub",link.to);
    if (!keys.has(a) || !keys.has(b)) throw Error("Missing directed endpoint");
    return {a,b,key:unique(id("SERVED_BY",link.sourceId)),sourceId:link.sourceId,
      shift:text(link.shift),revision};
  });
  if ([...layers.values()].some(rows=>!rows.length)) throw Error("Expected all three layers");
  return {layers,links};
}

export async function migrate(data, {reload,rows,run}) {
  const {layers,links} = prepare(data);
  for (const [label,features] of layers) {
    const s = await reload({label},label+".geojson",JSON.stringify({type:"FeatureCollection",features}));
    if (s.status !== "complete" || s.skipped || s.rowsSent !== features.length) throw Error("Incomplete "+label);
  }
  const result = await rows(`UNWIND $links AS link
    MATCH (a:Asset {key:link.a}) MATCH (b:Hub {key:link.b})
    MERGE (a)-[r:SERVED_BY {key:link.key}]->(b)
    SET r.shift=link.shift, r.sourceId=link.sourceId, r.revision=link.revision
    RETURN count(r) AS linked`,{links});
  if (result[0]?.linked !== links.length) throw Error("Incomplete source links");
  for (const flags of [
    {from:"Region",to:"Asset",predicate:"covers",type:"INCLUDES"},
    {from:"Asset",to:"Hub",predicate:"dwithin","distance-m":100,type:"NEAR",props:["distanceM"]}
  ]) {
    const s = await run("geo-enrich",flags);
    if (s.status !== "complete" || s.skipped) throw Error("Incomplete spatial join");
  }
  return {
    inside:await rows("MATCH (:Region)-[:INCLUDES]->(a:Asset) RETURN a.sourceId AS id ORDER BY id"),
    nearby:await rows(`MATCH (a:Asset)-[n:NEAR]->(b:Hub)
      RETURN a.sourceId AS asset,b.sourceId AS hub,round(n.distanceM) AS metres ORDER BY asset,hub`),
    traversal:await rows(`MATCH (z:Region)-[:INCLUDES]->(a:Asset)-[s:SERVED_BY]->(b:Hub)
      RETURN z.key AS region,a.key AS asset,a.name AS name,s.key AS task,s.shift AS shift,
      b.name AS hub,s.revision AS revision ORDER BY region,asset`),
    directed:await rows(`MATCH (a:Asset)-[s:SERVED_BY]->(b:Hub)
      RETURN a.sourceId AS a,b.sourceId AS b,s.shift AS shift ORDER BY a`)
  };
}
