/** The page: the dataset switcher and replay loader, the tour panel, the
 * Cypher console and the map. All store work happens in the dedicated
 * worker (see worker.ts / client.ts); the map renders query results that
 * carry convention geometry (see geo.ts). */

import { StoreClient, type Envelope } from "./client";
import { envelopeToFeatures } from "./geo";
import { createMap, setFeatures, fitToFeatures } from "./map";
import { STORES, storeById } from "./registry";
import { TOURS, toursFor, tourById, type Tour } from "./tours";

const storeSelectEl = document.getElementById("store-select") as HTMLSelectElement;
const storeBlurbEl = document.getElementById("store-blurb")!;
const statusEl = document.getElementById("status")!;
const loadRowEl = document.getElementById("load-row")!;
const loadProgressEl = document.getElementById("load-progress") as HTMLProgressElement;
const loadLabelEl = document.getElementById("load-label")!;
const tourListEl = document.getElementById("tour-list")!;
const tourViewEl = document.getElementById("tour-view")!;
const tourTitleEl = document.getElementById("tour-title")!;
const tourSummaryEl = document.getElementById("tour-summary")!;
const tourStepsEl = document.getElementById("tour-steps")!;
const stepViewEl = document.getElementById("step-view")!;
const stepTitleEl = document.getElementById("step-title")!;
const stepProseEl = document.getElementById("step-prose")!;
const stepQueryEl = document.getElementById("step-query")!;
const consoleInput = document.getElementById("console-input") as HTMLTextAreaElement;
const consoleRunEl = document.getElementById("console-run") as HTMLButtonElement;
const consoleStatsEl = document.getElementById("console-stats")!;
const consoleResultsEl = document.getElementById("console-results")!;

const client = new StoreClient();
const map = createMap(document.getElementById("map")!, [-122.6785, 45.519], 15);

let currentStore: string | null = null;

/** Small debug handle the smoke tests (test/*.spec.ts) assert on. */
const app = {
  stores: STORES.map((s) => s.id),
  tours: TOURS,
  currentStore: null as string | null,
  featureCount: 0,
  query: (cypher: string) => client.query(cypher),
  selectStore: (id: string) => selectStore(id),
  runTourStep: (tourId: string, step: number) => runTourStep(tourId, step),
};
(window as unknown as { __app: typeof app }).__app = app;

function setStatus(text: string, kind: "" | "ready" | "error" = ""): void {
  statusEl.textContent = text;
  statusEl.className = kind;
}

function setProgress(done: number, total: number): void {
  loadRowEl.hidden = false;
  loadProgressEl.max = total;
  loadProgressEl.value = done;
  loadLabelEl.textContent = `${done} / ${total} statements`;
}

function hideProgress(): void {
  loadRowEl.hidden = true;
}

client.onProgress = (_store, done, total) => setProgress(done, total);

// --- The dataset switcher and the replay loader ---------------------------

/** The overview query paints the map right after a store loads. */
const OVERVIEW_QUERY =
  "MATCH (n) WHERE n.geom IS NOT NULL OR n.loc IS NOT NULL RETURN n LIMIT 2000";

async function selectStore(id: string): Promise<void> {
  const spec = storeById(id);
  if (!spec) return;
  storeSelectEl.value = id;
  storeBlurbEl.textContent = spec.blurb;
  consoleRunEl.disabled = true;
  currentStore = null;
  app.currentStore = null;
  setFeatures(map, { type: "FeatureCollection", features: [] });
  app.featureCount = 0;
  renderTours(id);
  map.jumpTo({ center: spec.center, zoom: spec.zoom });
  setStatus(`opening ${id}…`);
  try {
    const opened = await client.open(id);
    if (!opened.loaded) {
      setStatus(`loading ${id}…`);
      setProgress(0, 1);
      // The page fetches the script (its URL is relative to the app root);
      // the worker replays it. Generated scripts come from
      // examples/tools/build_data.sh; only fixtures.cypher is committed.
      // Static hosts' SPA fallback answers a missing script with index.html
      // (200), so an HTML body means "not built" too.
      const resp = await fetch(`stores/${id}.cypher`);
      const script = resp.ok ? await resp.text() : "";
      if (!resp.ok || script.trimStart().startsWith("<")) {
        hideProgress();
        setStatus(
          `the ${id} replay script is not built — run ` +
            `examples/tools/build_data.sh ${id} (see examples/tools/README.md)`,
          "error",
        );
        return;
      }
      const result = await client.replay(id, script);
      setStatus(
        `${id}: replayed ${result.statements} statements (${result.nodes} nodes)`,
        "ready",
      );
    } else {
      setStatus(`${id}: ${opened.nodes} nodes (persisted store)`, "ready");
    }
    hideProgress();
    currentStore = id;
    app.currentStore = id;
    consoleRunEl.disabled = false;
    // Paint the store's overview on the map; the console is the user's.
    const overview = await runToMap(OVERVIEW_QUERY);
    if (!overview.error) {
      consoleStatsEl.textContent = `${app.featureCount} features on the map`;
    }
  } catch (e) {
    hideProgress();
    setStatus(`${id} failed: ${e instanceof Error ? e.message : e}`, "error");
  }
}

for (const spec of STORES) {
  const option = document.createElement("option");
  option.value = spec.id;
  option.textContent = spec.title;
  storeSelectEl.appendChild(option);
}
storeSelectEl.addEventListener("change", () => void selectStore(storeSelectEl.value));

// --- The map --------------------------------------------------------------

/** Run a query and put its geometry-bearing rows on the map; returns the
 * envelope for the console table. */
async function runToMap(cypher: string): Promise<Envelope> {
  const { envelope } = await client.query(cypher);
  if (!envelope.error) {
    const fc = envelopeToFeatures(envelope);
    setFeatures(map, fc);
    app.featureCount = fc.features.length;
    if (fc.features.length > 0) fitToFeatures(map, fc);
  }
  return envelope;
}

// --- The tours ------------------------------------------------------------

let activeTour: Tour | null = null;
let activeStep = -1;

function renderTours(store: string): void {
  activeTour = null;
  activeStep = -1;
  tourViewEl.hidden = true;
  stepViewEl.hidden = true;
  tourListEl.textContent = "";
  const tours = toursFor(store);
  if (tours.length === 0) {
    tourListEl.textContent = "no tours for this store yet";
    return;
  }
  for (const tour of tours) {
    const button = document.createElement("button");
    button.textContent = tour.title;
    button.className = "tour-button";
    button.addEventListener("click", () => showTour(tour.id));
    tourListEl.appendChild(button);
  }
}

function showTour(tourId: string): void {
  const tour = tourById(tourId);
  if (!tour) return;
  activeTour = tour;
  activeStep = -1;
  tourViewEl.hidden = false;
  stepViewEl.hidden = true;
  tourTitleEl.textContent = tour.title;
  tourSummaryEl.textContent = tour.summary;
  tourStepsEl.textContent = "";
  tour.steps.forEach((step, i) => {
    const li = document.createElement("li");
    const button = document.createElement("button");
    button.textContent = step.title;
    button.addEventListener("click", () => void runTourStep(tour.id, i));
    li.appendChild(button);
    tourStepsEl.appendChild(li);
  });
}

/** Run one tour step: show its prose and query, and execute the query —
 * results land in the console table and on the map. Returns the envelope. */
async function runTourStep(tourId: string, step: number): Promise<Envelope | null> {
  const tour = tourById(tourId);
  if (!tour || !tour.steps[step]) return null;
  if (currentStore !== tour.store) await selectStore(tour.store);
  if (currentStore !== tour.store) return null; // the store failed to load
  if (activeTour !== tour) showTour(tourId);
  activeStep = step;
  const s = tour.steps[step];
  stepViewEl.hidden = false;
  stepTitleEl.textContent = `${step + 1}. ${s.title}`;
  stepProseEl.textContent = s.prose;
  stepQueryEl.textContent = s.query;
  consoleInput.value = s.query;
  for (const [i, li] of Array.from(tourStepsEl.children).entries()) {
    li.classList.toggle("active", i === step);
  }
  const env = await runToMap(s.query);
  renderEnvelope(env);
  return env;
}

// --- The Cypher console ----------------------------------------------------

function renderEnvelope(env: Envelope, elapsedMs?: number): void {
  consoleResultsEl.textContent = "";
  if (env.error) {
    const div = document.createElement("div");
    div.className = "error";
    div.textContent = env.error;
    consoleResultsEl.appendChild(div);
    consoleStatsEl.textContent = "";
    return;
  }
  const table = document.createElement("table");
  const head = document.createElement("tr");
  for (const c of env.columns) {
    const th = document.createElement("th");
    th.textContent = c;
    head.appendChild(th);
  }
  table.appendChild(head);
  for (const row of env.rows) {
    const tr = document.createElement("tr");
    for (const c of env.columns) {
      const td = document.createElement("td");
      const v = row[c];
      td.textContent =
        v === null || v === undefined
          ? "null"
          : typeof v === "object"
            ? JSON.stringify(v)
            : String(v);
      td.title = td.textContent;
      tr.appendChild(td);
    }
    table.appendChild(tr);
  }
  consoleResultsEl.appendChild(table);
  // Engine stats: the envelope's non-zero counters, plus the query's time.
  const parts = Object.entries(env.stats ?? {})
    .filter(([, n]) => n !== 0)
    .map(([k, n]) => `${k}: ${n}`);
  if (elapsedMs !== undefined) parts.unshift(`${elapsedMs.toFixed(1)} ms`);
  parts.push(`${env.rows.length} row${env.rows.length === 1 ? "" : "s"}`);
  consoleStatsEl.textContent = parts.join("  ·  ");
}

consoleRunEl.addEventListener("click", async () => {
  try {
    const { envelope, elapsedMs } = await client.query(consoleInput.value);
    if (!envelope.error) {
      const fc = envelopeToFeatures(envelope);
      setFeatures(map, fc);
      app.featureCount = fc.features.length;
      if (fc.features.length > 0) fitToFeatures(map, fc);
    }
    renderEnvelope(envelope, elapsedMs);
  } catch (e) {
    const div = document.createElement("div");
    div.className = "error";
    div.textContent = e instanceof Error ? e.message : String(e);
    consoleResultsEl.textContent = "";
    consoleResultsEl.appendChild(div);
  }
});

// Start on the fixtures store: the committed, offline-capable one.
map.on("load", () => {
  storeSelectEl.disabled = false;
  void selectStore("fixtures");
});
