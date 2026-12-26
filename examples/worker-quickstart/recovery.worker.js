import { openSpatial } from "@johnymontana/spatially-relate";
import spatialWasm from "@johnymontana/spatially-relate/spatial.wasm?url";
import relateWasm from "@relate/relate-wasm/relate_bg.wasm?url";
import { bounds, checkpoint, expectedRows } from "./checkpoints.js";

const open = () => openSpatial({ spatialWasm, relateWasm });
const label = "Asset";
const command = "geo-import";
let graph, file, rows, limits, filter, plan, controller;
let offset = 0, windows = 0, sent = 0;
const flags = () => ({ label, key: "id", strict: true, offset, limit: 2, ...filter });
const log = line => postMessage({ line });
const finish = (message, extra) => postMessage({ message, windows, sent, offset, ...extra });

async function prepare(data) {
  file = data.file;
  limits = data.limits;
  if (!/\.csv$/i.test(file.name) || file.size > 1024 * 1024) throw Error("Choose a CSV up to 1 MiB.");
  filter = data.east ? { bbox: bounds } : {};
  graph = await open();
  plan = await graph.plan(command, flags(), file, { limits });
  rows = expectedRows(await file.arrayBuffer(), data.east);
  log(file.name + " · SHA-256 " + plan.files[0].digest);
  log(plan.uploadBytes + " bytes per upload · " + rows.length + " selected · " +
      (filter.bbox ?? "all points") + " · peak heap unknown");
  finish("Planned. No writes.", { ready: true });
}

async function verify(store, count) {
  const { rows: actual } = await store.query(
    "MATCH (a:Asset) RETURN a.key AS k, a.id AS id, a.kind AS kind, " +
    "a.loc.longitude AS x, a.loc.latitude AS y ORDER BY k");
  const expected = rows.slice(0, count).sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0);
  const values = actual.map(({ k, id, kind, x, y }) => [k, id, kind, x, y]);
  if (JSON.stringify(values) !== JSON.stringify(expected)) {
    throw Error("Stored keys or properties differ. Inspect the selection and start a new plan.");
  }
  log("Checked " + actual.length + " assets · " + actual.slice(-2).map(r => r.k).join(", "));
}

async function roundTrip() {
  const result = await graph.run("geo-export", { label, format: "geojson" });
  if (checkpoint(result, 0) !== null || result.details.limitReached) throw Error("Incomplete export.");
  // The exporter includes key as both feature.id and properties.key.
  // Avoid a reserved-name warning and a new src_key on every reimport.
  const collection = JSON.parse(result.out);
  for (const { id, properties } of collection.features) {
    if (id !== properties.key || id !== properties.id) throw Error("Export key mismatch.");
    delete properties.key;
  }
  const out = JSON.stringify(collection);
  const reopened = await open();
  try {
    const run = await reopened.run(command, { label, key: "id", strict: true },
      new File([out], "checked.geojson"));
    if (checkpoint(run, 0) !== null) throw Error("Incomplete reimport.");
    await verify(reopened, rows.length);
  } finally {
    await reopened.close();
  }
  finish("Verified " + rows.length + " assets after export and reopen.", { out });
}

async function execute(action) {
  controller = new AbortController();
  const { signal } = controller;
  while (offset !== null) {
    // Offset participates in the signature. Preflight again for each new window.
    plan ??= await graph.plan(command, flags(), file, { limits, signal });
    const pending = graph.run(command, flags(), file, { limits, plan, signal });
    if (action === "queue") controller.abort();
    const run = await pending;
    const report = run.details.execution;
    sent += report.committed.rowsSent;
    log("Offset " + offset + " · " + run.status + " · committed " + report.committed.rowsSent +
        " rows · cumulative " + sent + " · skipped " + run.skipped + " · run " + run.run);
    const next = checkpoint(run, offset);
    await verify(graph, next ?? rows.length);
    offset = next;
    windows++;
    plan = null;
    if (action === "fault" && offset !== null) throw Error("Injected failure after a verified window.");
    if (offset !== null) {
      await new Promise(resolve => setTimeout(resolve, 120));
      signal.throwIfAborted();
    }
  }
  await roundTrip();
}

onmessage = async ({ data }) => {
  if (data.action === "cancel") return controller?.abort();
  try {
    if (data.action === "plan") await prepare(data);
    else if (data.action === "close") {
      await graph?.close();
      finish("Closed. The in-memory graph has been released.", { closed: true });
    } else await execute(data.action);
  } catch (error) {
    const report = error.execution;
    if (report) {
      sent += report.committed.rowsSent;
      log("Interrupted call committed " + report.committed.rowsSent + " rows · replay " +
          JSON.stringify(report.resume ?? { offset }));
    }
    const stored = graph && (await graph.query("MATCH (a:Asset) RETURN count(a) AS n")).rows[0].n;
    if (graph) log("Stored now · " + stored + " assets");
    const retry = data.action !== "plan" && data.action !== "close" && offset !== null &&
      (error.name === "AbortError" || error.message.startsWith("Injected failure"));
    finish(error.message, { ready: retry });
  } finally {
    controller = undefined;
  }
};
