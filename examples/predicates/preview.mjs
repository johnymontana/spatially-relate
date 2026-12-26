// Call in a dedicated module worker. No store, URI or database option is accepted.

const predicates = new Set(["intersects", "within", "contains", "touches", "covers",
  "coveredBy", "equals", "crosses", "overlaps"]);

export async function preview(openSpatial, left, right, {
  sample = 256, predicate = "intersects", frame, key = "name", wkt = "shape",
  fromWhere, toWhere, signal, relateWasm, spatialWasm,
} = {}) {
  if (!predicates.has(predicate) || !Number.isInteger(sample) || sample < 1 || sample > 256)
    throw new RangeError("Choose a topology predicate and a sample of 1–256 per file");
  for (const file of [left, right]) {
    if (!(file instanceof File) || !/\.(csv|geojson)$/i.test(file.name))
      throw new TypeError("Select local GeoJSON or CSV files");
    if (file.size > 2 * 1024 * 1024) throw new RangeError("File exceeds 2 MiB budget");
  }
  signal?.throwIfAborted();
  const graph = await openSpatial({ontology:false, relateWasm, spatialWasm});
  const layers = [];
  try {
    for (const [label, file] of [["LeftLayer", left], ["RightLayer", right]]) {
      signal?.throwIfAborted();
      const options = {label, key, strict:true, limit:sample};
      if (frame) options.frame = frame;
      if (/\.csv$/i.test(file.name)) options["wkt-column"] = wkt;
      const run = await graph.run("geo-import", options, file, {signal});
      if (!["complete", "window"].includes(run.status) || run.skipped) throw Error(run.message);
      layers.push({bytes:file.size, rows:run.rowsSent, atLimit:run.status === "window"});
    }
    const flags = {from:"LeftLayer", to:"RightLayer", predicate, "tolerance-m":"0", "dry-run":true};
    if (fromWhere) flags["from-where"] = fromWhere;
    if (toWhere) flags["to-where"] = toWhere;
    const run = await graph.run("geo-enrich", flags, undefined, {signal});
    signal?.throwIfAborted();
    if (run.status !== "dry-run" || run.skipped) throw Error(run.message);
    const {search, fromNodes, pairs, samplePairs} = run.details;
    const possible = fromNodes * search.toNodes;
    const density = possible ? pairs / possible : 0;
    return {layers, limit:sample, predicate, ...search, fromNodes, possible, pairs,
      samplePairs, density, dense:density >= 0.25,
      scope:layers.some(row => row.atLimit) ? "loaded keys only" : "all loaded keys"};
  } finally {
    await graph.close();
  }
}
