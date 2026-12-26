// Each caller supplies a fresh store per scenario. Keep them all open until
// the final reads to catch accidental sharing between equal endpoint keys.
const networks = [
  { dataset: "yard", revision: "r1", label: "Waypoint", edge: "LANE", middle: 3, end: 10 },
  { dataset: "plant", revision: "r2", label: "Gate", edge: "AISLE", middle: 4, end: 16 }
];

function check(actual, expected) {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw Error("Got " + JSON.stringify(actual) + ", expected " + JSON.stringify(expected));
  }
}

function seed({ label, edge, middle, end }) {
  // Static identifiers from the two fixtures above.
  return `CREATE (:Frame {key:'Floor',unit:'m'}),
    (a:${label} {key:'a',frame:'Floor',loc:point({x:0.0,y:0.0})}),
    (b:${label} {key:'b',frame:'Floor',loc:point({x:${middle}.0,y:0.0})}),
    (c:${label} {key:'c',frame:'Floor',loc:point({x:${end}.0,y:0.0})}),
    (a)-[:${edge} {key:'ab',lengthM:${middle}.0,foot:true}]->(b),
    (b)-[:${edge} {key:'bc',lengthM:${end - middle}.0,foot:true}]->(c)`;
}

async function derive(store, config) {
  const { label, edge, speed, profile, weight, band, radius, k } = config;
  const common = { "node-label": label, "edge-type": edge, "speed-mps": String(speed), profile, weight };
  const run = async (...args) => {
    const report = await store.run(...args);
    check([report.status, report.skipped], ["complete", 0]);
    if (args[0] === "geo-route" && report.details.diagnostics) {
      const d = report.details.diagnostics;
      const hull = args[1].mode === "isochrone";
      check([d.coverage, d.turnRestrictions, d.approximateHull], ["unknown", "ignored", hull]);
      const expected = ["Routing follows directed arcs.", ...(hull ? ["Isochrone hulls"] : []),
        "Network coverage is unknown."];
      check(report.warnings.length, expected.length);
      expected.forEach((prefix, i) => check(report.warnings[i].startsWith(prefix), true));
    } else {
      check(report.warnings, []);
    }
  };
  await run("geo-route", { ...common, mode: "pairs", steps: true },
    new File(["fromKey,toKey\na,c\n"], "jobs.csv"));
  await run("geo-route", { ...common, mode: "isochrone", origin: "a", bands: [String(band)], reachable: true });
  await run("geo-enrich", { from: label, predicate: "dwithin", type: "IN_RADIUS",
    "distance-m": radius, props: ["distanceM"] });
  await run("geo-enrich", { from: label, predicate: "knn", type: "CLOSEST", k });
}

async function verify(store, { middle, end, speed, band }) {
  const rows = async query => (await store.query(query)).rows.map(r => r.fact);
  check(await rows("MATCH (p:RoutePath) RETURN [p.key,p.costS,p.unit,p.lengthM] AS fact"),
    [["route/a/c/walk/time", end / speed, "s", end]]);
  check(await rows("MATCH (p:RoutePath)-[r:ROUTE_STEP]->(n) RETURN n.key AS fact ORDER BY r.seq"),
    ["a", "b", "c"]);
  check(await rows("MATCH (i:Isochrone) RETURN [i.key,i.band,i.unit] AS fact"),
    [["iso/a/walk/time/" + band, band, "s"]]);
  check(await rows("MATCH (n)-[r:REACHABLE]->(i:Isochrone) RETURN [n.key,r.cost,r.unit] AS fact ORDER BY n.key"),
    [["a", 0, "s"], ["b", middle / speed, "s"], ...(end / speed <= band ? [["c", end / speed, "s"]] : [])]);
  check(await rows("MATCH (a)-[r:IN_RADIUS]->(b) RETURN [a.key,b.key,r.distanceM,r.rank] AS fact"),
    [["a", "b", middle, null]]);
  check(await rows("MATCH (a {key:'b'})-[:IN_RADIUS]-(b) RETURN b.key AS fact"), ["a"]);
  check(await rows("MATCH (a)-[r:CLOSEST]->(b) RETURN [a.key,b.key,r.rank,r.distanceM] AS fact ORDER BY a.key"),
    [["a", "b", 1, null], ["b", "a", 1, null], ["c", "b", 1, null]]);
}

export async function scenarios(create) {
  const stores = new Map();
  const results = [];
  try {
    for (const network of networks) for (const speed of [1, 2]) {
      const config = { ...network, speed, speedUnit: "m/s", weight: "time", unit: "s",
        profile: "walk", band: 7, frame: "Floor", metric: "planar", radius: 5, radiusUnit: "m", k: 1 };
      const key = JSON.stringify(config);
      if (stores.has(key)) throw Error("Duplicate scenario");
      const store = await create(config);
      stores.set(key, store);
      await store.query(seed(config));
      for (let attempt = 0; attempt < 2; attempt++) {
        await derive(store, config);
        await verify(store, config);
      }
      results.push([config.dataset, speed, config.end / speed]);
    }
    for (const [id, store] of stores) await verify(store, JSON.parse(id));
    return results;
  } finally {
    await Promise.all([...stores.values()].map(store => store.close()));
  }
}
