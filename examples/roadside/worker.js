import { openSpatial, transferList } from "@johnymontana/spatially-relate";
import relateWasm from "@relate/relate-wasm/relate_bg.wasm?url";
import spatialWasm from "@johnymontana/spatially-relate/spatial.wasm?url";

let job;
self.onmessage = async ({data}) => {
  if (data.cancel) return job?.abort();
  if (job) return;
  job = new AbortController();
  const signal = job.signal;
  let store, result;
  try {
    store = await openSpatial({ relateWasm, spatialWasm });
    const warnings = [];
    const sizes = [];
    const limits = { maxTransferBytes: 8 * 1024 * 1024, maxFeatures: 10000 };
    const check = summary => {
      warnings.push(...summary.warnings);
      if (summary.ontologyWarning) warnings.push(summary.ontologyWarning);
      if (summary.status !== "complete" || summary.skipped) throw Error(summary.message + " " + warnings.join(" "));
    };
    for (const [name, command, flags] of [
      ["sections.geojson", "geo-import", { label: "Section", key: "section" }],
      ["buildings.parquet", "overture-to-graph", { theme: "buildings" }],
    ]) {
      const response = await fetch(new URL(name, data.base), {signal});
      if (!response.ok) throw Error(name + " " + response.status);
      const source = new File([await response.blob()], name);
      const plan = await store.plan(command, flags, source, {limits, signal});
      const summary = await store.run(command, flags, source, {limits, plan, signal});
      check(summary);
      sizes.push({name, planned: plan.uploadBytes, actual: summary.details.execution.uploadBytes});
    }
    const radius = 100;
    check(await store.run("geo-enrich", {
      from: "Section", to: "Building", predicate: "dwithin", geometry: data.geometry ?? true,
      "distance-m": radius, props: ["distanceM"],
    }, undefined, {signal}));
    const {rows} = await store.query(
      "MATCH (:Section)-[r:NEAR]->(:Building) WHERE r.distanceM <= $radius RETURN count(r) AS n", {radius});
    const page = await store.featurePage({label: "Building", properties: ["name", "height"],
      join: {from: "Section", type: "NEAR"}});
    if (page.next || page.targets.length !== rows[0].n) throw Error("Incomplete associations");
    result = {page, warnings, sizes, resultBytes: transferList(page).reduce((n, b) => n+b.byteLength, 0)};
  } catch (error) {
    result = {error: String(error)};
  } finally {
    await store?.close();
    if (signal.aborted) result = {error: "Cancelled"};
    job = undefined;
  }
  postMessage(result, result.page ? transferList(result.page) : []);
};
