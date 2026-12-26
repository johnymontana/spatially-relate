// Same WGS84 grid as browser/scripts/benchmark-columns.mjs. Extra vertices
// subdivide straight sides, retaining the footprint and join cardinality.
export function features({size, subdivisions, nullable}) {
  const Building = [], Section = [];
  for (let i = 0; i < size; i++) {
    const row = Math.floor(i / 16);
    const x = -122 + i % 16 * .001, y = 45 + row * .002;
    const square = r => {
      const corners = [[x-r,y-r],[x+r,y-r],[x+r,y+r],[x-r,y+r],[x-r,y-r]];
      const points = [];
      for (let j = 0; j < 4; j++) {
        const [u,v] = corners[j], [a,b] = corners[j+1];
        for (let s = 0; s < subdivisions; s++) points.push([u+(a-u)*s/subdivisions,v+(b-v)*s/subdivisions]);
      }
      return [...points, points[0]];
    };
    const coordinates = [square(.0001)];
    if (i % 2 === 0) coordinates.push(square(.00005).reverse());
    Building.push({
      type: "Feature",
      properties: {code: String(9007199254740993n + BigInt(i)), height: nullable && i % 3 === 1 ? null : i % 21},
      geometry: {type: "Polygon", coordinates},
    });
    if (i % 16 === 0) for (const side of [-1,1]) {
      const lat = y + side * .0003;
      Section.push({type: "Feature", properties: {code: "s"+row+"/"+side},
        geometry: {type: "LineString", coordinates: [[-122.001,lat],[-121.984,lat]]}});
    }
  }
  return {Building, Section};
}

export function decode({format, payload}) {
  if (format === "text") {
    const [out,rows] = payload.map(JSON.parse);
    return {
      buildings: out.features.map(f => [f.id,f.properties.height ?? null,f.geometry.coordinates]),
      links: rows,
    };
  }
  const buildings = [], links = [];
  for (const p of payload) {
    if (p.units !== "degrees" || p.frame !== "WGS84") throw Error("Frame changed");
    for (const [i, key] of p.keys.entries()) {
      const height = p.attributes.height;
      if (p.types[i] !== 3 || p.featureOffsets[i+1]-p.featureOffsets[i] !== 1) throw Error("Expected polygon");
      const rings = [];
      for (let j = p.partOffsets[p.featureOffsets[i]]; j < p.partOffsets[p.featureOffsets[i+1]]; j++) {
        const ring = [];
        for (let t = p.ringOffsets[j]; t < p.ringOffsets[j+1]; t++)
          ring.push([p.coordinates[2*t],p.coordinates[2*t+1]]);
        rings.push(ring);
      }
      buildings.push([key,height.valid[i] ? height.values[i] : null,rings]);
    }
    p.sources.forEach((source,i) => links.push({source,target:p.keys[p.targets[i]],distanceM:p.distanceM[i]}));
  }
  return {buildings,links};
}

export function verify(options, {buildings,links}) {
  const {Building} = features(options);
  if (buildings.length !== Building.length || links.length !== 2*Building.length) throw Error("Unexpected counts");
  const expected = new Map(Building.map((b,i)=>[b.properties.code,{b,i}]));
  const required = new Set();
  for (const [key,height,rings] of buildings) {
    const entry = expected.get(key);
    if (!entry || entry.b.properties.height !== height) throw Error("Key or height changed "+key);
    expected.delete(key);
    for (const side of [-1,1]) required.add(key+" s"+Math.floor(entry.i/16)+"/"+side);
    const shapes = entry.b.geometry.coordinates;
    if (shapes.length !== rings.length) throw Error("Courtyard lost");
    rings.forEach((ring,j) => {
      if (shapes[j].length !== ring.length) throw Error("Vertex count changed");
      ring.forEach((xy,i) => {
        if (xy.length !== 2 || !xy.every((v,k)=>Math.abs(shapes[j][i][k]-v) <= 5.1e-8))
          throw Error("Position changed "+key);
      });
    });
  }
  for (const {target,source,distanceM} of links) {
    if (!required.delete(target+" "+source) || !(distanceM > 20 && distanceM < 25)) throw Error("Bad join "+source);
  }
  if (required.size || expected.size) throw Error("Incomplete page");
}
