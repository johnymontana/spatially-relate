import { attachSheet, openSheet } from "./compact";
/** The page: the store switcher and replay loader, the stories, the
 * layer panel, imports through the bridge, the inspector, the graph view
 * and the Cypher console. All store work happens in the dedicated worker
 * (store/worker.ts, through store/client.ts); the map draws the store's
 * layers and the last query's results (map.ts). */

import {
  StoreClient,
  type Envelope,
  type QueryResult,
  type RunSummary,
  type StoreLayers as StoreListing,
} from "./store/client";
import { acquireStore, takeOverStore } from "./store/lock";
import {
  PACK_FORMAT,
  namesInQuery,
  partsHeld,
  resolveParts,
  type PackManifest,
} from "./store/pack";
import {
  FIND_BY_NAME,
  INVENTORY_NODES,
  INVENTORY_RELS,
  RUNS,
  hierarchyLinks,
  hierarchyNodes,
  ident,
  neighbours,
  nodeByKey,
} from "./store/queries";
import { envelopeToFeatures } from "./geo";
import { Frames, extentOnMap, fromMap, pointOnMap, toMap, type Placement } from "./frames";
import {
  createMap,
  fitToFeatures,
  setPlans,
  setBasemapFile,
  setBasemapFlavor,
  setBasemapUrl,
  setResults,
  setSelected,
  setSelection,
  StoreLayers,
  FLAVORS,
  LAYER_COLORS,
  type Flavor,
  type MapLayer,
} from "./map";
import { setCursor } from "./cursor";
import { DeckLayers, expansionLayers, rgb, type Spoke } from "./deck";
import { Morph, type MorphInput } from "./morph";
import { Build } from "./build";
import { Hexagons } from "./hexagons";
import { Coverage, packFingerprint } from "./store/coverage";
import { coverageNotice } from "./store/timetable";
import { compareBuildings, drawBands } from "./walkshed";
import { TimeView } from "./time";
import { Agent, loadWebLlm, modelChoices, type ChatModel, type Step } from "./agent";
import { buildScale, legend, styleProps } from "./scale";
import { Sketch, showArea, type Area } from "./sketch";
import { GraphView, type GraphNode } from "./graph";
import { explore, seedsInView, seedsOf, selectedIds, type Explored } from "./explore";
import { Selection, anchor, inRing, type Ref } from "./selection";
import {
  buildTrees,
  renderIcicle,
  renderLineage,
  renderSchema,
  runOf,
  schemaOfInventory,
  schemaOfPack,
  type Run,
  type Schema,
} from "./schema";
import { geometryFromProps } from "./geo";
import { decodeView, encodeView, type SharedView } from "./share";
import { isReadOnly } from "./agent";
import { DEFAULT_STORE, STORES, WORKSPACE, storeById } from "./registry";
import { TOURS, tourById, type Tour, type TourStep } from "./tours";

/** The nine local input kinds, by file extension (the bridge's
 * `format` names). `.shx`/`.dbf`/`.prj` travel as shapefile sidecars. */
const FORMATS: Record<string, string> = {
  geojson: "geojson",
  json: "geojson",
  csv: "csv",
  shp: "shapefile",
  fgb: "flatgeobuf",
  parquet: "geoparquet",
  geoparquet: "geoparquet",
  gpkg: "geopackage",
  gpx: "gpx",
  pbf: "osm",
  zip: "gtfs",
};
const SIDECAR_EXTS = new Set(["shx", "dbf", "prj", "cpg"]);

const LAST_STORE_KEY = "spatially-relate:store";

function el<T extends HTMLElement = HTMLElement>(id: string): T {
  return document.getElementById(id) as T;
}

const storeSelectEl = el<HTMLSelectElement>("store-select");
const storeMetaEl = el("store-meta");
const storeBlurbEl = el("store-blurb");
const statusEl = el("status");
const loadRowEl = el("load-row");
const loadProgressEl = el<HTMLProgressElement>("load-progress");
const loadLabelEl = el("load-label");
const mapCoordsEl = el("map-coords");
const tourListEl = el("tour-list");
const tourViewEl = el("tour-view");
const tourTitleEl = el("tour-title");
const tourSummaryEl = el("tour-summary");
const tourStepsEl = el("tour-steps");
const stepViewEl = el("step-view");
const stepTitleEl = el("step-title");
const stepProseEl = el("step-prose");
const stepQueryEl = el("step-query");
const stepPrevEl = el<HTMLButtonElement>("step-prev");
const stepNextEl = el<HTMLButtonElement>("step-next");
const layerListEl = el("layer-list");
const relListEl = el("rel-list");
const summaryEl = el("summary");
const dropzoneEl = el("dropzone");
const fileInput = el<HTMLInputElement>("file-input");
const areaLabelEl = el("area-label");
const inspectorEl = el("inspector");
const consoleInput = el<HTMLTextAreaElement>("console-input");
const consoleRunEl = el<HTMLButtonElement>("console-run");
const consoleStatsEl = el("console-stats");
const consoleResultsEl = el("console-results");
const graphToggleEl = el("graph-toggle");
const graphViewEl = el("graph-view");
const storeLockEl = el("store-lock");
const storeTakeOverEl = el<HTMLButtonElement>("store-take-over");
const flavorEl = el<HTMLSelectElement>("basemap-flavor");

const client = new StoreClient();
const map = createMap(el("map"));
const layers = new StoreLayers(map);
const sketch = new Sketch(map);
const timeView = new TimeView({
  coverage: () => manifest?.timetable,
  client,
  map,
  deck: () => deck,
  status: (text, kind) => setStatus(text, kind),
  fail: (what, e) => fail(what, e),
  ensureLoaded: (names) => ensureLoaded(names),
});
const build = new Build({
  client,
  map,
  deck: () => deck,
  status: (text, kind) => setStatus(text, kind),
  fail: (what, e) => fail(what, e),
  ensureLoaded: (names) => ensureLoaded(names),
  landed: (what, summary) => landed(what, summary, "wrote"),
  nodeLabels: () =>
    layers
      .list()
      .filter((l) => l.kind === "node")
      .map((l) => l.name),
  network: () => (currentStore ? storeById(currentStore)?.network : undefined),
  features: (label) => layers.features(`n:${label}`),
});

const hexagons = new Hexagons({
  client,
  map,
  deck: () => deck,
  status: (text, kind) => setStatus(text, kind),
  fail: (what, e) => fail(what, e),
  ensureLoaded: (names) => ensureLoaded(names),
  landed: (what, summary) => landed(what, summary, "wrote"),
  nodeLabels: () =>
    layers
      .list()
      .filter((l) => l.kind === "node")
      .map((l) => l.name),
});

/** The deck.gl overlay and the morph over it: there once the map's style
 * has loaded. */
let deck: DeckLayers | null = null;
let morph: Morph | null = null;

let currentStore: string | null = null;
/** Bumped on every store switch, so a slow read for the store that was
 * left cannot land on the one now open. */
let generation = 0;

/** Small debug handle the browser tests (test/*.spec.ts) assert on. */
const app = {
  map,
  stores: STORES.map((s) => s.id),
  tours: TOURS,
  currentStore: null as string | null,
  /** Node features the store's loaded layers put on the map. */
  featureCount: 0,
  /** Features the last query (or tour step) put on the map. */
  resultCount: 0,
  lastSummary: null as unknown,
  graphNodeCount: 0,
  graphNodeLabels: [] as string[],
  /** Arcs fanned out from the inspected node to its located neighbours. */
  spokeCount: 0,
  /** The morph's graph (zero until it is built). */
  morph: () => morph?.size ?? { nodes: 0, edges: 0 },
  query: (cypher: string) => runQuery(cypher),
  selectStore: (id: string) => selectStore(id),
  runTourStep: (tourId: string, step: number) => runTourStep(tourId, step),
  setArea: (next: Area | null) => setArea(next),
  layers: () => layers.list(),
  renderedCount: () => layers.renderedCount(),
  showTab: (name: string) => showTab(name),
  inspect: (label: string, key: string) => openInspector(label, key),
  client,
  /** The Ask tab, for tests: plug a model in, ask, read the schema. */
  agent: {
    use: (model: ChatModel) => useModel(model),
    ask: (question: string) => ask(question),
    schema: () => schemaText(),
  },
  /** Trips in the timetable the Time tab has read. */
  tripCount: () => timeView.tripCount,
  /** The Time tab, for tests. */
  time: timeView,
  /** The open store's local frames, each with where it is drawn. */
  frames: [] as Placement[],
  /** True while the store is drawn as floor plans, with no basemap. */
  planMode: false,
  /** The Build tab, for tests. */
  build,
  hexagons,
  /** The shared selection: read it, replace it, or select what a
   * polygon (map coordinates) holds. */
  selection: () => selection.list(),
  select: (refs: Ref[]) => selection.set(refs),
  selectWithin: (ring: number[][]) => selectWithin(ring),
  /** The graph view's nodes with where the view has them. */
  graphPositions: () => graphView?.positions() ?? [],
  /** The schema graph's data, the run records read, the run soloed, and
   * the hierarchy the icicle drew. */
  schema: { nodes: [], edges: [] } as Schema,
  runs: [] as Run[],
  soloRun: null as string | null,
  containment: null as { label: string; nodes: number; roots: number } | null,
  /** Whether the map is on a globe. */
  globe: false,
  /** The step of the open story that is active (-1: none). */
  tourStep: -1,
  /** The search box: find names, read the hits. */
  find: (text: string) => find(text),
  hits: () => hits,
  /** The link to what is on screen, and whether a link's view was applied. */
  shareUrl: () => shareUrl(),
  sharedApplied: false,
  graphFrom: null as string | null,
  graphPinned: false,
  graphRelCount: 0,
};
(window as unknown as { __app: typeof app }).__app = app;

function setStatus(text: string, kind: "" | "ready" | "error" = ""): void {
  statusEl.textContent = text;
  statusEl.className = kind;
}

function fail(what: string, e: unknown): void {
  setStatus(`${what} failed: ${e instanceof Error ? e.message : e}`, "error");
}

function setProgress(part: string, done: number, total: number): void {
  loadRowEl.hidden = false;
  loadProgressEl.max = total;
  loadProgressEl.value = done;
  loadLabelEl.textContent = `${part.slice(2)} · ${done.toLocaleString()} / ${total.toLocaleString()} rows`;
}

client.onProgress = (part, done, total, store) => {
  if (store === storeSelectEl.value && coverage?.loading.has(part)) setProgress(part, done, total);
};

// --- Local frames ------------------------------------------------------------

/** The open store's local frames and where each is drawn (`frames.ts`):
 * the worker hands over features already placed; these are for what the
 * page itself places (a query's results, the pointer's readout). */
let frames = new Frames();
/** True while the store is drawn as floor plans alone: no basemap, since
 * the spot the plans sit at means nothing. */
let planMode = false;

/** Re-read the store's frames and redraw the plans' grids. */
async function refreshFrames(): Promise<void> {
  const mine = generation;
  const found = await client.frames();
  if (mine !== generation) return;
  frames = new Frames(found.frames);
  const plans = found.frames.filter((p) => !p.placed);
  planMode = plans.length > 0 && !found.wgs84;
  setPlans(map, plans, planMode);
  document.body.classList.toggle("plan", planMode);
  app.frames = found.frames;
  app.planMode = planMode;
  updateMapCoords();
}

/** How far the map may zoom when fitting: a floor is tens of metres. */
function fitZoom(): number {
  return frames.list().length > 0 ? 21 : 16;
}

/** The status bar's readout: the viewport's centre, or — over a local
 * frame — the position in the frame's own metres. */
function updateMapCoords(at?: { lng: number; lat: number }): void {
  const c = at ?? map.getCenter();
  const frame = frames.at(c.lng, c.lat);
  const zoom = `z ${map.getZoom().toFixed(2)}`;
  if (frame) {
    const [x, y] = fromMap(frame, c.lng, c.lat);
    mapCoordsEl.textContent = `x ${x.toFixed(2)} m, y ${y.toFixed(2)} m · frame ${frame.key} · ${zoom}`;
    return;
  }
  mapCoordsEl.textContent = `${c.lat.toFixed(5)}, ${c.lng.toFixed(5)} · ${zoom}`;
}
map.on("move", () => updateMapCoords());
updateMapCoords();

// --- The panel's tabs -------------------------------------------------------

const tabEls = Array.from(document.querySelectorAll<HTMLButtonElement>(".tabs button"));
const paneEls = Array.from(document.querySelectorAll<HTMLElement>(".pane"));

function showTab(name: string): void {
  openSheet(name);
  for (const tab of tabEls) {
    tab.tabIndex = tab.dataset.tab === name ? 0 : -1;
    tab.setAttribute("aria-selected", String(tab.dataset.tab === name));
  }
  for (const pane of paneEls) pane.hidden = pane.dataset.pane !== name;
}
for (const tab of tabEls) {
  tab.addEventListener("click", () => showTab(tab.dataset.tab!));
}

attachSheet(() => map.resize(), () => {
  const visible = layers.visibleFeatures();
  const spec = currentStore && storeById(currentStore);
  if (visible.length) fitToFeatures(map, visible, fitZoom());
  else if (spec) map.jumpTo({center: spec.center, zoom: spec.zoom});
});

// --- The store switcher and the pack loader ----------------------------------
//
// A curated store is a pack (store/pack.ts): a manifest and one part per
// label set and relationship pattern, loaded on demand. Opening the store
// loads what its first view needs; a story step, a layer switched on or a
// statement in the console loads the parts it names.

for (const spec of STORES) {
  const option = document.createElement("option");
  option.value = spec.id;
  option.textContent = spec.title;
  storeSelectEl.appendChild(option);
}
storeSelectEl.addEventListener("change", () => void selectStore(storeSelectEl.value));

/** A pack this small loads whole when its store opens. */
const SMALL_PACK_BYTES = 1_500_000;

/** The open store's pack (null for the workspace), where its files are,
 * and which of its parts this session knows the store to hold. */
let manifest: PackManifest | null = null;
let packBase = "";
let loadedParts = new Set<string>();

const loadAllEl = el<HTMLButtonElement>("load-all");

/** Fetch a curated store's manifest; null when the pack is not built.
 * Static hosts answer a missing file with the app's own index.html
 * (200), so an HTML body means "not built" too. */
async function fetchManifest(id: string): Promise<PackManifest | null> {
  const reply = await fetch(`stores/${id}/manifest.json`);
  if (!reply.ok) return null;
  const text = await reply.text();
  if (text.trimStart().startsWith("<")) return null;
  const found = JSON.parse(text) as PackManifest;
  if (found.format !== PACK_FORMAT) {
    throw new Error(
      `the ${id} pack is format ${found.format}; this app reads format ${PACK_FORMAT}`,
    );
  }
  return found;
}

const packInfo = el<HTMLButtonElement>("pack-info");
const inspector = el<HTMLDialogElement>("pack-inspector");
let coverage: Coverage | null = null;
let queue: Promise<void> = Promise.resolve();

function coverageKey(c: Coverage) {
  return "spatially-relate:load-state:" + c.pack.store;
}

function rememberCoverage(c: Coverage) {
  localStorage.setItem(coverageKey(c), JSON.stringify({
    revision: packFingerprint(c.pack), failed: [...c.failed], modified: c.modified,
  }));
}

const storage = el<HTMLDialogElement>("storage-info");
const resetSample = el<HTMLButtonElement>("reset-sample");
el("storage").onclick = () => {
  el("storage-description").textContent = coverage
    ? `Sample · ${coverage.pack.store} · OPFS · revision ${coverage.pack.revision ?? "unknown (legacy pack)"}. ` +
      coverage.scope + ". Reset or a changed pack revision replaces this sample, including local edits. Your project is separate."
    : "Project · OPFS · local edits, no published revision. Queries see your stored project. Sample resets never delete this database.";
  resetSample.hidden = !coverage;
  storage.showModal();
};
resetSample.onclick = async () => {
  const sample = currentStore;
  if (!sample || !coverage || sample !== coverage.pack.store || storeById(sample)?.kind !== "curated") return;
  if (!confirm(`Replace the ${sample} sample and discard your edits to it? Your project will be kept.`)) return;
  storage.close();
  const mine = generation;
  try {
    const key = coverageKey(coverage);
    await client.reset(sample);
    localStorage.removeItem(key);
    if (mine === generation) await selectStore(sample);
  } catch (error) {
    fail("resetting sample", error);
  }
};

function showCoverage() {
  packInfo.hidden = !coverage;
  if (!coverage) return;
  packInfo.textContent = "Coverage " + coverage.loaded.size + "/" + coverage.pack.parts.length;
  storeMetaEl.textContent = coverage.nodes.toLocaleString() + " nodes";
  const rest = coverage.rest;
  loadAllEl.hidden = !rest.length;
  loadAllEl.disabled = !currentStore || coverage.loading.size > 0;
  loadAllEl.textContent = "Load remaining " + rest.length + " parts";
  if (inspector.open) coverage.draw(el("pack-summary"));
}

packInfo.onclick = () => {
  inspector.showModal();
  showCoverage();
};

function updateStoreMeta(nodes: number) {
  storeMetaEl.textContent = nodes.toLocaleString() + " nodes";
  if (coverage) coverage.nodes = nodes;
  showCoverage();
}

/** Count actual rows on reopen, failure and after a full load. Preserve
 * partial batches in totals without crediting an incomplete part. */
async function reconcile(c: Coverage) {
  const [nodes, rels] = await Promise.all([client.rows(INVENTORY_NODES), client.rows(INVENTORY_RELS)]);
  if (coverage !== c) return;
  c.nodes = nodes.reduce((n, row) => n + Number(row.n), 0);
  c.relationships = rels.reduce((n, row) => n + Number(row.n), 0);
  // After a console edit, reloading an intentionally removed part could
  // duplicate or erase local changes. Keep the user's selection and mark it.
  if (!c.modified) c.loaded.clear();
  for (const id of partsHeld(c.pack, nodes as never, rels as never)) {
    if (!c.failed.has(id)) c.loaded.add(id);
  }
  showCoverage();
}

/** Serialize overlapping requests so two UI actions cannot append the
 * same part. The active snapshot owns both the queue and the counters. */
async function ensureLoaded(names: Iterable<string>, store = currentStore): Promise<number> {
  const c = coverage;
  if (!c || !store) return 0;
  const requested = resolveParts(c.pack, names);
  const task = queue.then(async () => {
    if (coverage !== c) return 0;
    const parts = requested.filter(p => !c.loaded.has(p.id));
    if (!parts.length) return 0;
    let added = 0;
    for (const p of parts) c.loading.add(p.id);
    showCoverage();
    try {
      for (const p of parts) {
        if (coverage !== c) return 0;
        setStatus("Loading " + p.id + "…");
        try {
          const result = await client.loadParts(store, packBase, [p]);
          if (coverage !== c) return 0;
          if (c.failed.delete(p.id)) rememberCoverage(c);
          c.loaded.add(p.id);
          c.nodes = result.nodes;
          c.relationships = result.relationships;
          added += result.loaded.length;
        } catch (error) {
          if (coverage !== c) return 0;
          c.failed.add(p.id);
          rememberCoverage(c);
          await reconcile(c);
          throw new Error("Could not load " + p.id + ". Check the connection and retry. " + String(error));
        } finally {
          c.loading.delete(p.id);
        }
        showCoverage();
      }
      if (!c.rest.length) await reconcile(c);
      return added;
    } finally {
      c.loading.clear();
      if (coverage === c) {
        loadRowEl.hidden = true;
        showCoverage();
      }
    }
  });
  queue = task.then(() => {}, () => {});
  return task;
}

loadAllEl.addEventListener("click", async () => {
  const c = coverage;
  if (!c || !currentStore) return;
  loadAllEl.disabled = true;
  try {
    await ensureLoaded(c.pack.parts.map(p => p.id));
    if (coverage === c) setStatus(c.scope, "ready");
  } catch (e) {
    if (coverage === c) fail("loading the store", e);
  } finally {
    if (coverage === c) showCoverage();
  }
});

async function selectStore(id: string): Promise<void> {
  const spec = storeById(id);
  if (!spec) return;
  const mine = ++generation;
  storage.close();
  el<HTMLButtonElement>("storage").disabled = true;
  storeSelectEl.value = id;
  storeBlurbEl.textContent = spec.blurb;
  el("credits").hidden = true;
  el("credit-list").replaceChildren();
  storeMetaEl.textContent = "";
  loadAllEl.hidden = true;
  consoleRunEl.disabled = true;
  currentStore = null;
  app.currentStore = null;
  manifest = null;
  coverage = null;
  queue = Promise.resolve();
  packInfo.hidden = true;
  inspector.close();
  loadRowEl.hidden = true;
  consoleResultsEl.replaceChildren();
  consoleStatsEl.textContent = "";
  el("time-coverage").replaceChildren();
  loadedParts = new Set();
  closeGraphView();
  closeInspector();
  closeMorph();
  selection.clear();
  soloRun = null;
  beforeSolo = null;
  runs = [];
  schema = { nodes: [], edges: [] };
  lineageEl.textContent = "";
  icicleEl.textContent = "";
  layers.clear();
  frames = new Frames();
  planMode = false;
  setPlans(map, [], false);
  document.body.classList.remove("plan");
  app.frames = [];
  app.planMode = false;
  openStyles.clear();
  build.reset();
  hexagons.reset();
  timeView.reset();
  renderLayerLists();
  paintResults(null);
  app.featureCount = 0;
  renderTours(id);
  planFitted = false;
  map.jumpTo({ center: spec.center, zoom: spec.zoom });
  setStatus(`opening ${spec.title}…`);
  try {
    const opened = await client.open(id);
    if (mine !== generation) return;
    let nodes = opened.nodes;
    let how = "store: opfs://spatial-web-import";
    if (spec.kind === "curated") {
      const found = await fetchManifest(id);
      if (mine !== generation) return;
      if (found === null) {
        setStatus(
          `the ${id} pack is not built — run examples/tools/build_data.sh ${id} ` +
            "(see examples/tools/README.md)",
          "error",
        );
        return;
      }
      // What is in the browser came from another build of the pack (or
      // from before packs): start clean.
      const fingerprintKey = `spatially-relate:pack:${id}`;
      if (opened.loaded && localStorage.getItem(fingerprintKey) !== packFingerprint(found)) {
        setStatus(`the ${id} pack changed — reloading it…`);
        await client.reset(id);
        if (mine !== generation) return;
      }
      localStorage.setItem(fingerprintKey, packFingerprint(found));
      manifest = found;
      const credits = found.credits;
      const list = el("credit-list");
      el("credits").hidden = false;
      list.textContent = credits?.review ?? "Credits missing from this build. Check source rights before reuse.";
      if (credits) {
        for (const [key, record] of Object.entries(credits.sources)) {
          const p = document.createElement("p");
          const layers = Object.keys(credits.layers).filter(k => credits.layers[k].includes(key));
          p.textContent = [record.provider, record.revision, layers.join(", "), record.terms, record.source].join(" · ");
          list.append(p);
        }
      }
      const base = document.createElement("p");
      base.textContent = "Online basemap and glyphs · Protomaps · © OpenStreetMap contributors, ODbL 1.0 · Verify tile and font terms separately.";
      list.append(base);
      coverage = new Coverage(found);
      const saved = localStorage.getItem(coverageKey(coverage));
      if (saved) {
        const state = JSON.parse(saved);
        if (state.revision === packFingerprint(found)) {
          coverage.modified = opened.loaded && state.modified;
          for (const name of state.failed) coverage.failed.add(name);
        }
      }
      loadedParts = coverage.loaded;
      showCoverage();
      if (found.timetable || id === "pdx") {
        el("time-coverage").append(coverageNotice(found.timetable));
      }
      packBase = new URL(`stores/${id}/`, document.baseURI).href;
      // A reopened store: which parts did earlier visits load?
      if (opened.loaded) await reconcile(coverage);
      if (mine !== generation) return;
      const initial =
        found.bytes <= SMALL_PACK_BYTES || !spec.initial
          ? found.parts.map((p) => p.id)
          : spec.initial;
      coverage.required = new Set(resolveParts(found, initial).map(p => p.id));
      const loaded = await ensureLoaded(initial, id);
      if (mine !== generation) return;
      nodes = coverage.nodes;
      how =
        loaded > 0
          ? `${id}: loaded ${loaded} parts (${nodes.toLocaleString()} nodes)`
          : `${id}: ${nodes.toLocaleString()} nodes (persisted store)`;
    }
    if (mine !== generation) return;
    currentStore = id;
    el<HTMLButtonElement>("storage").disabled = false;
    el("storage").textContent = coverage ? "Sample · OPFS" : "Project · OPFS";
    localStorage.setItem(LAST_STORE_KEY, id);
    consoleRunEl.disabled = false;
    updateStoreMeta(nodes);
    // The workspace has no home view: fit to whatever it holds.
    await refreshLayers(spec.kind === "workspace");
    if (mine !== generation) return;
    // The tests' handle says the store is open once its layers are listed.
    app.currentStore = id;
    setStatus(`ready — ${how}` + (coverage?.rest.length ? " · partial pack" : ""), "ready");
  } catch (e) {
    if (mine !== generation) return;
    loadRowEl.hidden = true;
    fail(`opening ${id}`, e);
  }
}

// --- The store's layers ------------------------------------------------------

/** The store's own counts per layer id (what the list shows; the map
 * layer's `count` is what was read, capped). */
const storeCounts = new Map<string, number>();

/** Read one layer's features from the store and put them on the map. */
async function loadLayer(layer: MapLayer): Promise<void> {
  const mine = generation;
  await ensureLoaded([layer.name]);
  if (mine !== generation) return;
  const read =
    layer.kind === "node"
      ? await client.nodeLayer(layer.name)
      : await client.relLayer(layer.name);
  if (mine !== generation) return;
  layers.set(layer, { type: "FeatureCollection", features: read.features });
  if (read.truncated) {
    setStatus(
      `${layer.name}: showing the first ${read.features.length.toLocaleString()} features`,
    );
  }
  app.featureCount = layers
    .list()
    .filter((l) => l.kind === "node")
    .reduce((n, l) => n + l.count, 0);
}

/** What a pack can draw, from its manifest alone: nothing needs to be
 * loaded to list a store's layers. */
function packListing(m: PackManifest): StoreListing {
  const nodes = new Map<string, number>();
  const rels = new Map<string, { count: number; withGeom: number }>();
  for (const part of m.parts) {
    if (part.kind === "node" && (part.located ?? 0) > 0) {
      for (const label of part.labels!) {
        nodes.set(label, (nodes.get(label) ?? 0) + part.located!);
      }
    } else if (part.kind === "rel" && part.drawable) {
      const r = rels.get(part.type!) ?? { count: 0, withGeom: 0 };
      r.count += part.count;
      r.withGeom += part.withGeom ?? 0;
      rels.set(part.type!, r);
    }
  }
  return {
    nodes: [...nodes].sort().map(([label, count]) => ({ label, count })),
    rels: [...rels].sort().map(([type, r]) => ({ type, ...r })),
  };
}

/** True when everything a layer draws is in the store already. */
function layerLoaded(name: string): boolean {
  return !manifest || resolveParts(manifest, [name]).every((p) => loadedParts.has(p.id));
}

/** Re-list what the store can draw, keep each known layer's visibility
 * and colour, and (re)read the visible ones. A pack lists its layers
 * from the manifest; `live` also asks the store itself (after an import
 * or a write, which may have added labels the pack never had). `fit`
 * fits the map to the layers the first time there is something to fit to. */
let fitted = false;
async function refreshLayers(fit: boolean, live = manifest === null): Promise<void> {
  const mine = generation;
  const spec = currentStore ? storeById(currentStore) : undefined;
  const listing: StoreListing = manifest ? packListing(manifest) : { nodes: [], rels: [] };
  if (live) {
    const found = await client.layers();
    if (mine !== generation) return;
    for (const n of found.nodes) {
      const known = listing.nodes.find((x) => x.label === n.label);
      if (known) known.count = Math.max(known.count, n.count);
      else listing.nodes.push(n);
    }
    for (const r of found.rels) {
      const known = listing.rels.find((x) => x.type === r.type);
      if (known) known.count = Math.max(known.count, r.count);
      else listing.rels.push(r);
    }
  }
  const hidden = new Set(spec?.hidden ?? []);
  const wanted: MapLayer[] = [];
  storeCounts.clear();
  let color = 0;
  for (const n of listing.nodes) {
    const id = `n:${n.label}`;
    storeCounts.set(id, n.count);
    const known = layers.get(id);
    wanted.push(
      known ?? {
        id,
        kind: "node",
        name: n.label,
        color: LAYER_COLORS[color % LAYER_COLORS.length],
        // What the store holds shows; what is still in the pack waits
        // for its checkbox.
        visible: layerLoaded(n.label) && !hidden.has(id),
        count: 0,
      },
    );
    color += 1;
  }
  for (const r of listing.rels) {
    const id = `r:${r.type}`;
    storeCounts.set(id, r.count);
    const known = layers.get(id);
    wanted.push(
      known ?? {
        id,
        kind: "rel",
        name: r.type,
        color: LAYER_COLORS[color % LAYER_COLORS.length],
        // A relationship with its own geometry (a street) reads as a
        // feature; a bare link between two points starts hidden.
        visible: r.withGeom > 0 && layerLoaded(r.type) && !hidden.has(id),
        count: 0,
      },
    );
    color += 1;
  }
  for (const layer of wanted) {
    if (layer.visible) await loadLayer(layer);
    else if (!layers.get(layer.id)) {
      layers.set(layer, { type: "FeatureCollection", features: [] });
    }
    if (mine !== generation) return;
  }
  await refreshSchema(live);
  if (mine !== generation) return;
  renderLayerLists();
  build.refreshLabels();
  build.syncNetwork();
  hexagons.refreshLabels();
  await refreshFrames();
  if (mine !== generation) return;
  const visible = layers.visibleFeatures();
  if (fit && !fitted && visible.length > 0) {
    fitted = true;
    fitToFeatures(map, visible, fitZoom());
  } else if (planMode && !planFitted) {
    // A store of floor plans opens on its plans, wherever its registry
    // entry points: the sheet has no home view of its own.
    const boxes = frames.list().map(extentOnMap).filter((b) => b !== null);
    if (boxes.length > 0) {
      planFitted = true;
      map.fitBounds(
        [
          [Math.min(...boxes.map((b) => b[0])), Math.min(...boxes.map((b) => b[1]))],
          [Math.max(...boxes.map((b) => b[2])), Math.max(...boxes.map((b) => b[3]))],
        ],
        { padding: 70, maxZoom: 21, duration: 0 },
      );
    }
  }
}
let planFitted = false;

/** The layers whose style drawer is open. */
const openStyles = new Set<string>();

/** A property whose values are storeys, not metres. */
function storeys(prop: string): boolean {
  return /floor|storey|stories|level/i.test(prop);
}

/** A layer's style drawer: colour by a property (with its legend) and,
 * for polygons, stand them up by a numeric one. */
function styleDrawer(layer: MapLayer): HTMLElement {
  const drawer = document.createElement("div");
  drawer.className = "layer-style";
  const features = layers.features(layer.id);
  const props = styleProps(features);
  if (props.length === 0) {
    drawer.textContent =
      layer.count === 0 ? "show the layer to style it" : "no properties to style by";
    return drawer;
  }
  const pick = (label: string, options: string[], value: string): HTMLSelectElement => {
    const row = document.createElement("label");
    row.className = "row";
    const text = document.createElement("span");
    text.textContent = label;
    const select = document.createElement("select");
    for (const name of ["", ...options]) {
      const option = document.createElement("option");
      option.value = name;
      option.textContent = name || "—";
      select.appendChild(option);
    }
    select.value = value;
    row.append(text, select);
    drawer.appendChild(row);
    return select;
  };

  const colorBy = pick("Colour by", props.map((p) => p.name), layer.scale?.prop ?? "");
  colorBy.dataset.role = "color-by";
  colorBy.addEventListener("change", () => {
    layers.setStyle(layer.id, {
      scale: colorBy.value ? buildScale(features, colorBy.value) : null,
    });
    renderLayerLists();
  });

  const polygons = features.some((f) => f.geometry.type.endsWith("Polygon"));
  const numeric = props.filter((p) => p.numeric).map((p) => p.name);
  if (layer.kind === "node" && polygons && numeric.length > 0) {
    const heightBy = pick("Height by", numeric, layer.height?.prop ?? "");
    heightBy.dataset.role = "height-by";
    heightBy.addEventListener("change", () => {
      const prop = heightBy.value;
      layers.setStyle(layer.id, {
        // A storey stands about three metres.
        height: prop ? { prop, factor: storeys(prop) ? 3 : 1 } : null,
      });
      // Tilt the map the first time something stands up.
      if (prop && map.getPitch() < 20) map.easeTo({ pitch: 55, bearing: -18 });
      renderLayerLists();
    });
  }

  if (layer.scale) {
    const list = document.createElement("ul");
    list.className = "legend";
    for (const entry of legend(layer.scale)) {
      const li = document.createElement("li");
      const swatch = document.createElement("span");
      swatch.className = "layer-swatch";
      swatch.style.background = entry.color;
      li.append(swatch, entry.label);
      list.appendChild(li);
    }
    drawer.appendChild(list);
  }
  return drawer;
}

/** Show or hide a layer; one that started hidden is read from the store
 * the first time it is shown. */
async function showLayer(id: string, visible: boolean): Promise<void> {
  const layer = layers.get(id);
  if (!layer) return;
  layers.setVisible(id, visible);
  if (visible && layer.count === 0 && (storeCounts.get(id) ?? 0) > 0) {
    setStatus(`reading ${layer.name}…`);
    await loadLayer(layer);
    setStatus(`${layer.name}: ${layer.count.toLocaleString()} on the map`, "ready");
  }
  renderLayerLists();
}

function layerItem(layer: MapLayer): HTMLElement {
  const wrap = document.createElement("div");
  wrap.className = "layer";
  const item = document.createElement("label");
  item.className = "layer-item";
  item.dataset.kind = layer.kind;
  const box = document.createElement("input");
  box.type = "checkbox";
  box.checked = layer.visible;
  box.addEventListener("change", () => {
    showLayer(layer.id, box.checked).catch((e) => fail(`reading ${layer.name}`, e));
  });
  const swatch = document.createElement("span");
  swatch.className = "layer-swatch";
  // A layer coloured by a property shows its ramp in miniature.
  swatch.style.background = layer.scale
    ? `linear-gradient(90deg, ${layer.scale.colors.join(", ")})`
    : layer.color;
  const name = document.createElement("span");
  name.className = "layer-name";
  name.textContent = layer.name;
  const count = document.createElement("span");
  count.className = "layer-count";
  count.textContent = (storeCounts.get(layer.id) ?? layer.count).toLocaleString();
  const style = document.createElement("button");
  style.className = "layer-style-toggle";
  style.title = `style ${layer.name}`;
  style.textContent = "⋯";
  style.setAttribute("aria-expanded", String(openStyles.has(layer.id)));
  style.addEventListener("click", (e) => {
    e.preventDefault();
    if (openStyles.has(layer.id)) openStyles.delete(layer.id);
    else openStyles.add(layer.id);
    renderLayerLists();
  });
  item.append(box, swatch, name, count, style);
  wrap.appendChild(item);
  if (openStyles.has(layer.id)) wrap.appendChild(styleDrawer(layer));
  return wrap;
}

function renderLayerLists(): void {
  for (const [target, kind, empty] of [
    [layerListEl, "node", "no features in this store yet"],
    [relListEl, "rel", "no relationships between located nodes yet"],
  ] as const) {
    target.textContent = "";
    const mine = layers.list().filter((l) => l.kind === kind);
    if (mine.length === 0) {
      const div = document.createElement("div");
      div.className = "layer-empty";
      div.textContent = empty;
      target.appendChild(div);
    }
    for (const layer of mine) target.appendChild(layerItem(layer));
  }
  renderSchemaNow();
}

// --- The schema, the store's history and its containment (schema.ts) ------------

const schemaEl = el("schema-graph");
const lineageSectionEl = el<HTMLDetailsElement>("lineage-section");
const lineageEl = el("lineage");
const containmentEl = el<HTMLDetailsElement>("containment");
const icicleEl = el("icicle");

/** The open store's labels and relationship types with their counts. */
let schema: Schema = { nodes: [], edges: [] };

/** Read the schema: a pack's from its manifest (whatever is loaded), a
 * live store's from what it holds; a pack that has been written to since
 * takes the larger of the two for each entry. */
async function refreshSchema(live: boolean): Promise<void> {
  const mine = generation;
  let next: Schema = manifest
    ? schemaOfPack(manifest.parts as unknown as Array<Record<string, unknown>>)
    : { nodes: [], edges: [] };
  if (live) {
    const held = schemaOfInventory(
      await client.rows(INVENTORY_NODES),
      await client.rows(INVENTORY_RELS),
    );
    if (mine !== generation) return;
    for (const n of held.nodes) {
      const known = next.nodes.find((x) => x.label === n.label);
      if (known) known.count = Math.max(known.count, n.count);
      else next.nodes.push(n);
    }
    for (const e of held.edges) {
      const known = next.edges.find(
        (x) => x.from === e.from && x.type === e.type && x.to === e.to,
      );
      if (known) known.count = Math.max(known.count, e.count);
      else next.edges.push(e);
    }
  }
  // Run records are bookkeeping, not part of the picture.
  next = {
    nodes: next.nodes.filter((n) => n.label !== "GeoImportRun"),
    edges: next.edges,
  };
  schema = next;
  app.schema = schema;
  // A hierarchy inside one label is what the icicle draws.
  const hierarchy = hierarchyOf(schema);
  containmentEl.hidden = hierarchy === null;
  if (hierarchy) {
    el("containment-info").textContent =
      `(:${hierarchy.label})-[:${hierarchy.type}]->(:${hierarchy.label}), each box as wide ` +
      "as what it holds. Hover to outline it on the map; click to select it.";
  }
  if (containmentEl.open) void renderContainment();
  if (lineageSectionEl.open) void renderRuns();
}

function renderSchemaNow(): void {
  renderSchema(schemaEl, schema, {
    color: (label) => layers.get(`n:${label}`)?.color,
    shown: (id) => layers.get(id)?.visible ?? false,
    drawable: (id) => layers.get(id) !== undefined,
    toggle: (id) => {
      const layer = layers.get(id);
      if (layer) showLayer(id, !layer.visible).catch((e) => fail(`reading ${layer.name}`, e));
    },
  });
}

/** The label and relationship type of a hierarchy the store holds
 * within one label: divisions first, when it has them. */
function hierarchyOf(s: Schema): { label: string; type: string } | null {
  const nested = s.edges.filter((e) => e.from === e.to && e.type === "PART_OF");
  const found = nested.find((e) => e.from === "Division") ?? nested[0];
  return found ? { label: found.from, type: found.type } : null;
}

/** The runs in order, and the run whose layers alone are showing. */
let runs: Run[] = [];
let soloRun: string | null = null;
/** Which layers were showing before a run was soloed. */
let beforeSolo: Map<string, boolean> | null = null;

async function renderRuns(): Promise<void> {
  const mine = generation;
  await ensureLoaded(["GeoImportRun"]);
  const rows = await client.rows(RUNS);
  if (mine !== generation) return;
  runs = rows.map((r) => runOf(r.props as Record<string, unknown>));
  app.runs = runs;
  renderLineage(lineageEl, runs, soloRun, (run) => {
    soloLayers(run).catch((e) => fail("showing a run's layers", e));
  });
}

/** Show only the layers a run names (null: put back what was showing). */
async function soloLayers(run: Run | null): Promise<void> {
  if (run === null) {
    for (const [id, visible] of beforeSolo ?? []) layers.setVisible(id, visible);
    beforeSolo = null;
    soloRun = null;
  } else {
    beforeSolo ??= new Map(layers.list().map((l) => [l.id, l.visible]));
    const named = new Set(run.names.flatMap((n) => [`n:${n}`, `r:${n}`]));
    for (const layer of layers.list()) {
      const on = named.has(layer.id);
      layers.setVisible(layer.id, on);
      if (on && layer.count === 0 && (storeCounts.get(layer.id) ?? 0) > 0) await loadLayer(layer);
    }
    soloRun = run.key;
    const drawn = layers.visibleFeatures();
    if (drawn.length > 0) fitToFeatures(map, drawn, fitZoom());
  }
  app.soloRun = soloRun;
  renderLayerLists();
  renderLineage(lineageEl, runs, soloRun, (next) => {
    soloLayers(next).catch((e) => fail("showing a run's layers", e));
  });
}

async function renderContainment(): Promise<void> {
  const mine = generation;
  const hierarchy = hierarchyOf(schema);
  if (!hierarchy) return;
  await ensureLoaded([hierarchy.label, hierarchy.type]);
  const nodes = await client.rows(hierarchyNodes(hierarchy.label));
  const links = await client.rows(hierarchyLinks(hierarchy.label, hierarchy.type));
  if (mine !== generation) return;
  const trees = buildTrees(
    nodes.map((r) => ({
      key: String(r.key),
      name: String(r.name ?? r.key),
      own: Number(r.own ?? 0),
    })),
    links.map((r) => ({ child: String(r.child), parent: String(r.parent) })),
  );
  app.containment = { label: hierarchy.label, nodes: nodes.length, roots: trees.length };
  /** The stored feature behind a box, as the map would draw it. */
  const featureOf = async (key: string): Promise<GeoJSON.Feature | null> => {
    const row = (await client.rows(nodeByKey(hierarchy.label), { key }))[0];
    const geometry = row ? geometryFromProps(row.props as Record<string, unknown>, frames) : null;
    return geometry ? { type: "Feature", geometry, properties: { key } } : null;
  };
  renderIcicle(icicleEl, trees, {
    hover: (key) => {
      if (key === null) {
        setSelection(map, []);
        return;
      }
      featureOf(key)
        .then((f) => setSelection(map, f ? [f] : []))
        .catch(() => undefined);
    },
    pick: (key) => {
      selection.set([{ label: hierarchy.label, key }]);
      featureOf(key)
        .then((f) => {
          if (f) fitToFeatures(map, [f], fitZoom());
          return openInspector(hierarchy.label, key);
        })
        .catch((e: unknown) => fail("inspect", e));
    },
  });
}

lineageSectionEl.addEventListener("toggle", () => {
  if (lineageSectionEl.open) renderRuns().catch((e) => fail("reading the run records", e));
});
containmentEl.addEventListener("toggle", () => {
  if (containmentEl.open) renderContainment().catch((e) => fail("reading the hierarchy", e));
});

// --- Queries -------------------------------------------------------------------

/** Run a statement against the open store, first loading the pack parts
 * its labels and relationship types name. */
async function runQuery(cypher: string, readOnly = false): Promise<QueryResult> {
  const mine = generation;
  const names = namesInQuery(cypher);
  if (coverage) coverage.required = new Set(resolveParts(coverage.pack, names).map(p => p.id));
  await ensureLoaded(names);
  if (mine !== generation || !currentStore) throw new Error("Store changed");
  const scope = coverage?.scope;
  const result = await client.query(cypher, undefined, readOnly);
  if (mine !== generation) throw new Error("Store changed");
  if (coverage && Object.values(result.envelope.stats ?? {}).some(n => n !== 0)) {
    coverage.modified = true;
    rememberCoverage(coverage);
    await reconcile(coverage);
    if (mine !== generation) throw new Error("Store changed");
  }
  return { ...result, scope };
}

// --- Query results on the map ------------------------------------------------

/** Put a query result's geometry-bearing rows on the map and fit to
 * them; null (or an error envelope) clears the results layer. */
function paintResults(envelope: Envelope | null, fit = true): void {
  const fc: GeoJSON.FeatureCollection =
    envelope && !envelope.error
      ? envelopeToFeatures(envelope, frames)
      : { type: "FeatureCollection", features: [] };
  setResults(map, fc);
  app.resultCount = fc.features.length;
  if (fit && fc.features.length > 0) fitToFeatures(map, fc.features, fitZoom());
}

// --- The stories -------------------------------------------------------------

let activeTour: Tour | null = null;
let activeStep = -1;

/** The tour list: this store's stories first, then the others (picking
 * one of those switches store). */
function renderTours(store: string): void {
  activeTour = null;
  activeStep = -1;
  tourViewEl.hidden = true;
  stepViewEl.hidden = true;
  tourListEl.hidden = false;
  tourListEl.textContent = "";
  const ordered = [
    ...TOURS.filter((t) => t.store === store),
    ...TOURS.filter((t) => t.store !== store),
  ];
  for (const tour of ordered) {
    const card = document.createElement("button");
    card.className = "tour-card";
    card.dataset.tour = tour.id;
    // The story's picture (`npm run gallery`); a card without one is
    // just its words.
    const thumb = document.createElement("img");
    thumb.className = "tour-thumb";
    thumb.alt = "";
    thumb.loading = "lazy";
    thumb.src = new URL(`gallery/${tour.id}.jpg`, document.baseURI).href;
    thumb.addEventListener("error", () => thumb.remove());
    card.appendChild(thumb);
    const title = document.createElement("strong");
    title.textContent = tour.title;
    const summary = document.createElement("span");
    summary.textContent = tour.summary;
    card.append(title, summary);
    if (tour.store !== store) {
      const tag = document.createElement("span");
      tag.className = "tour-store";
      tag.textContent = `opens ${storeById(tour.store)?.title ?? tour.store}`;
      card.append(document.createElement("br"), tag);
    }
    card.addEventListener("click", () => void runTourStep(tour.id, 0));
    tourListEl.appendChild(card);
  }
}

function showTour(tour: Tour): void {
  activeTour = tour;
  activeStep = -1;
  tourListEl.hidden = true;
  tourViewEl.hidden = false;
  stepViewEl.hidden = true;
  tourTitleEl.textContent = tour.title;
  tourSummaryEl.textContent = tour.summary;
  if (tour.id === "pdx-transit") tourSummaryEl.append(coverageNotice(manifest?.timetable));
  tourStepsEl.textContent = "";
  // The whole story is on the page: each step its heading, its prose
  // and its query. Scrolling it drives the view (`watchScroll`); a click
  // on a heading goes straight to that step.
  tour.steps.forEach((step, i) => {
    const li = document.createElement("li");
    const button = document.createElement("button");
    button.textContent = step.title;
    button.addEventListener("click", () => void runTourStep(tour.id, i));
    const body = document.createElement("div");
    body.className = "step-body";
    const prose = document.createElement("p");
    prose.textContent = step.prose;
    const query = document.createElement("pre");
    query.textContent = step.query;
    body.append(prose);
    if (step.walkshed) {
      const panel = document.createElement("div");
      panel.className = "walk-audit";
      if (step.walkshed === "junctions" && manifest) drawBands(panel, manifest, loadedParts);
      body.append(panel);
    }
    body.append(query);
    li.append(button, body);
    tourStepsEl.appendChild(li);
  });
  storiesPaneEl.scrollTop = 0;
}

// --- A story scrolls: the prose on one side, the view answering on the other ----

const storiesPaneEl = document.querySelector<HTMLElement>('.pane[data-pane="stories"]')!;
// Scroll events are delivered asynchronously, sometimes after expensive
// geometry work. Ignore the actual position set by navigation, independent
// of elapsed time. A reader can scroll immediately after selecting a step.
let navigationTop: number | null = null;
let scrollTimer = 0;

/** The step whose heading is nearest the reading line, a third of the
 * way down the pane. */
function stepAtReadingLine(): number {
  const pane = storiesPaneEl.getBoundingClientRect();
  const line = pane.top + pane.height * 0.33;
  let best = -1;
  let distance = Infinity;
  Array.from(tourStepsEl.children).forEach((li, i) => {
    const box = li.getBoundingClientRect();
    // The step the line is inside wins; else the nearest heading.
    const d = line >= box.top && line <= box.bottom ? 0 : Math.abs(box.top - line);
    if (d < distance) {
      distance = d;
      best = i;
    }
  });
  return best;
}

storiesPaneEl.addEventListener("scroll", () => {
  window.clearTimeout(scrollTimer);
  if (!activeTour || tourViewEl.hidden || storiesPaneEl.scrollTop === navigationTop) return;
  navigationTop = null;
  const tour = activeTour;
  // Wait for the scroll to rest: a step loads layers and moves the camera.
  scrollTimer = window.setTimeout(() => {
    if (tour !== activeTour || tourViewEl.hidden || navigationTop !== null) return;
    const step = stepAtReadingLine();
    if (step < 0 || step === activeStep) return;
    void runTourStep(tour.id, step, true);
  }, 260);
});

/** Bring a step's section to the reading line (not read as a scroll). */
function scrollToStep(step: number): void {
  const li = tourStepsEl.children[step] as HTMLElement | undefined;
  if (!li) return;
  window.clearTimeout(scrollTimer);
  const pane = storiesPaneEl.getBoundingClientRect();
  const top = li.getBoundingClientRect().top - pane.top + storiesPaneEl.scrollTop;
  storiesPaneEl.scrollTo({ top: Math.max(0, top - pane.height * 0.2), behavior: "instant" });
  navigationTop = storiesPaneEl.scrollTop;
}

/** Run one tour step: show its prose and query, and execute the query —
 * results land in the console table and on the map. Returns the envelope. */
async function runTourStep(
  tourId: string,
  step: number,
  fromScroll = false,
): Promise<Envelope | null> {
  const tour = tourById(tourId);
  if (!tour || !tour.steps[step]) return null;
  if (currentStore !== tour.store) await selectStore(tour.store);
  if (currentStore !== tour.store) return null; // the store failed to load
  if (activeTour !== tour) showTour(tour);
  activeStep = step;
  // Use a fresh URL. Views and console text can describe private work.
  const publicLink = new URL(location.pathname, location.origin);
  publicLink.search = new URLSearchParams({store: tour.store, tour: tour.id, step: String(step + 1)}).toString();
  el<HTMLAnchorElement>("story-link").href = publicLink.href;
  const s = tour.steps[step];
  stepViewEl.hidden = false;
  stepTitleEl.textContent = s.title;
  stepProseEl.textContent = s.prose;
  stepQueryEl.textContent = s.query;
  stepPrevEl.disabled = step === 0;
  stepNextEl.disabled = step === tour.steps.length - 1;
  consoleInput.value = s.query;
  for (const [i, li] of Array.from(tourStepsEl.children).entries()) {
    li.classList.toggle("active", i === step);
  }
  // The reader's own scroll already has the step where they want it.
  if (!fromScroll) scrollToStep(step);
  app.tourStep = step;
  const mine = generation;
  const active = () => mine === generation && activeTour === tour && activeStep === step && currentStore === tour.store;
  try {
    await directView(s);
    if (!active()) return null;
    const { envelope, elapsedMs, scope } = await runQuery(s.query, true);
    if (!active()) return null;
    // What goes on the map: the highlight's rows when the step has one
    // (its own query often returns counts, which draw nothing).
    const drawn = s.highlight ? (await runQuery(s.highlight, true)).envelope : envelope;
    if (!active()) return null;
    paintResults(drawn, !s.view);
    if (coverage) {
      const names = [...namesInQuery(s.query + "\n" + (s.highlight ?? "")), ...(s.show ?? [])];
      coverage.required = new Set(resolveParts(coverage.pack, names).map(p => p.id));
    }
    renderEnvelope(envelope, elapsedMs, s.query, scope);
    const panel = tourStepsEl.children[step]?.querySelector<HTMLElement>(".walk-audit");
    if (panel && manifest && !envelope.error) {
      if (s.walkshed === "junctions") drawBands(panel, manifest, loadedParts, envelope.rows);
      if (s.walkshed === "buildings") {
        compareBuildings(panel, manifest.walkshed, envelope.rows, layers.features("n:Building"), {
          active,
          draw(features, focus) {
            setResults(map, { type: "FeatureCollection", features });
            app.resultCount = features.length;
            if (focus) fitToFeatures(map, features, 18);
            else if (s.view) map.easeTo({center:s.view.center, zoom:s.view.zoom});
          },
          clearRoute: () => build.clear(),
          async route(from, to) {
            el<HTMLSelectElement>("reach-profile").value = "walk";
            el<HTMLSelectElement>("reach-weight").value = "time";
            map.fitBounds([from, to], { padding: 60, maxZoom: 16 });
            await build.routeBetween(from, to);
            return build.routed?.properties?.cost;
          },
        });
      }
    }
    await runTool(s);
    setStatus(`${tour.title}: step ${step + 1} of ${tour.steps.length}`, "ready");
    return envelope;
  } catch (error) {
    if (active()) {
      paintResults(null);
      consoleStatsEl.textContent = "";
      showError(consoleResultsEl, String(error));
      fail("running the story", error);
    }
    return null;
  }
}

/** A step's view directives: close the previous step's tool, move the
 * camera, switch layers on (reading them) and off, and style them. */
async function directView(s: TourStep): Promise<void> {
  closeMorph();
  timeView.hide();
  build.clear();
  hexagons.clear();
  if (soloRun) await soloLayers(null);
  if (s.globe !== undefined) setGlobe(s.globe);
  if (s.view) {
    map.easeTo({
      center: tourPosition(s.view.center),
      zoom: s.view.zoom,
      pitch: s.view.pitch ?? 0,
      bearing: s.view.bearing ?? 0,
      duration: matchMedia("(prefers-reduced-motion: reduce)").matches ? 0 : 1200,
    });
  }
  for (const id of s.hide ?? []) layers.setVisible(id, false);
  for (const id of s.show ?? []) {
    const layer = layers.get(id);
    if (!layer) continue;
    layers.setVisible(id, true);
    if (layer.count === 0) await loadLayer(layer);
  }
  for (const [id, style] of Object.entries(s.style ?? {})) {
    const features = layers.features(id);
    if (style.colorBy !== undefined) {
      layers.setStyle(id, { scale: style.colorBy ? buildScale(features, style.colorBy) : null });
    }
    if (style.heightBy !== undefined) {
      const prop = style.heightBy;
      layers.setStyle(id, {
        height: prop ? { prop, factor: storeys(prop) ? 3 : 1 } : null,
      });
    }
  }
  if (s.show || s.hide || s.style) renderLayerLists();
}

/** A position a tour gives, on the map: a tour in a local frame gives
 * `[x, y]` in the frame's metres (`Tour.frame`). */
function tourPosition(at: [number, number]): [number, number] {
  const key = activeTour?.frame;
  return key ? toMap(frames.get(key), at[0], at[1]) : at;
}

/** A step's tool, once its layers and results are on the map. */
async function runTool(s: TourStep): Promise<void> {
  const tool = s.tool;
  if (!tool) return;
  if (tool.kind === "morph") {
    // Lay the graph out where the camera settles, then play it there and back.
    if (s.view && map.isMoving()) await new Promise((resolve) => map.once("moveend", resolve));
    await openMorph();
    if (!morphEl.hidden && !matchMedia("(prefers-reduced-motion: reduce)").matches) el("morph-play").click();
  } else if (tool.kind === "reach") {
    await build.reachAt(tourPosition(tool.at), tool);
  } else if (tool.kind === "run") {
    // The store's own record of a run, and only what that run names.
    await renderRuns();
    const run = runs.find((r) => r.names.includes(tool.names));
    if (run) await soloLayers(run);
  } else if (tool.kind === "hexagons") {
    await hexagons.show(tool.height, tool.color, tool.res);
  } else if (tool.kind === "transit") {
    await timeView.show(tool.at, tool.cube === true);
    timeView.reachFrom(tool.from, tool.budget ?? 30);
    if (tool.to) timeView.journeyTo(tool.to);
  } else if (tool.kind === "route") {
    await build.routeBetween(
      tourPosition(tool.from),
      tourPosition(tool.to),
      tool.close ? tourPosition(tool.close) : undefined,
    );
  } else {
    await timeView.show(tool.at, tool.kind === "cube");
  }
}

el("tour-back").addEventListener("click", () => {
  closeMorph();
  timeView.hide();
  build.clear();
  if (currentStore) renderTours(currentStore);
});
stepPrevEl.addEventListener("click", () => {
  if (activeTour) void runTourStep(activeTour.id, activeStep - 1);
});
stepNextEl.addEventListener("click", () => {
  if (activeTour) void runTourStep(activeTour.id, activeStep + 1);
});

// --- The Cypher console --------------------------------------------------------

function cellText(v: unknown): string {
  if (v === null || v === undefined) return "null";
  return typeof v === "object" ? JSON.stringify(v) : String(v);
}

function showError(target: HTMLElement, message: string): void {
  target.textContent = "";
  const div = document.createElement("div");
  div.className = "error";
  div.textContent = message;
  target.appendChild(div);
}

/** The stored node a result row returns, if it returns one. */
function rowRef(row: Record<string, unknown>): Ref | null {
  for (const value of Object.values(row)) {
    const node = value as { labels?: unknown; properties?: { key?: unknown } } | null;
    if (
      node &&
      typeof node === "object" &&
      Array.isArray(node.labels) &&
      typeof node.properties?.key === "string"
    ) {
      return { label: String(node.labels[0] ?? ""), key: node.properties.key };
    }
  }
  return null;
}

function accessibleRow(row: HTMLTableRowElement, ref: Ref) {
  row.tabIndex = 0;
  row.setAttribute("aria-label", "Inspect " + ref.label + " " + ref.key);
  row.addEventListener("keydown", e => {
    if (e.key !== "Enter" && e.key !== " ") return;
    e.preventDefault();
    row.dispatchEvent(new MouseEvent("click", {shiftKey: e.shiftKey}));
  });
}

function renderEnvelope(env: Envelope, elapsedMs?: number, query = consoleInput.value, scope = coverage?.scope): void {
  if (env.error) {
    showError(consoleResultsEl, env.error);
    consoleStatsEl.textContent = "";
    return;
  }
  consoleResultsEl.textContent = "";
  if (scope) {
    const note = document.createElement("div");
    note.className = "query-scope";
    note.textContent = "At query time · " + scope;
    consoleResultsEl.append(note);
  }
  if ((manifest?.timetable || manifest?.store === "pdx") &&
      /\b(?:StopTime|Trip|NEXT_STOP|RIDE|WAIT)\b/i.test(query)) {
    consoleResultsEl.append(coverageNotice(manifest.timetable, query));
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
    // A row that returns a stored node selects it (the first, if several).
    const ref = rowRef(row);
    if (ref) {
      tr.dataset.ref = `${ref.label}\u0000${ref.key}`;
      tr.classList.toggle("selected", selection.has(ref.label, ref.key));
      accessibleRow(tr, ref);
      tr.addEventListener("click", (e) => {
        if (e.shiftKey) selection.toggle(ref);
        else {
          selection.set([ref]);
          inspectFrom(tr, ref);
        }
      });
    }
    for (const c of env.columns) {
      const td = document.createElement("td");
      td.textContent = cellText(row[c]);
      td.title = td.textContent;
      tr.appendChild(td);
    }
    table.appendChild(tr);
  }
  consoleResultsEl.appendChild(table);
  // The query's time, the engine's non-zero write counters, the row count.
  const parts = Object.entries(env.stats ?? {})
    .filter(([, n]) => n !== 0)
    .map(([k, n]) => `${k}: ${n}`);
  if (elapsedMs !== undefined) parts.unshift(`${elapsedMs.toFixed(1)} ms`);
  parts.push(`${env.rows.length} row${env.rows.length === 1 ? "" : "s"}`);
  if (app.resultCount > 0) parts.push(`${app.resultCount} on the map`);
  consoleStatsEl.textContent = parts.join("  ·  ");
}

/** Run the console's query; `fit` moves the map to what it draws (a
 * shared view keeps the camera the link carries). */
async function runConsole(fit = true, readOnly = false): Promise<void> {
  const mine = generation;
  const cypher = consoleInput.value;
  try {
    const before = loadedParts.size;
    const { envelope, elapsedMs, scope } = await runQuery(cypher, readOnly);
    if (mine !== generation) return;
    paintResults(envelope, fit);
    renderEnvelope(envelope, elapsedMs, cypher, scope);
    const loaded = loadedParts.size - before;
    if (loaded > 0) setStatus(`loaded ${loaded} parts for this query`, "ready");
    // A write may have changed what the store can draw.
    const wrote = Object.values(envelope.stats ?? {}).some((n) => n !== 0);
    if (wrote && !envelope.error) await refreshLayers(false, true);
  } catch (e) {
    if (mine !== generation) return;
    paintResults(null);
    consoleStatsEl.textContent = "";
    fail("running the query", e);
    showError(consoleResultsEl, e instanceof Error ? e.message : String(e));
  }
}

consoleRunEl.addEventListener("click", () => void runConsole());
consoleInput.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && !consoleRunEl.disabled) {
    e.preventDefault();
    void runConsole();
  }
});
el("dock-toggle").addEventListener("click", () => {
  el("dock").classList.toggle("collapsed");
  map.resize();
});

// --- The inspector ---------------------------------------------------------------
//
// A click on a drawn feature highlights it and shows what the store holds
// for it: the full stored node, read back on its `key` (the map feature
// carries only scalars — the node has every column of the convention), or
// a relationship's endpoints and properties.

const INSPECTOR_EMPTY = "click a feature on the map to inspect it";

let returnTo: HTMLElement | null = null;
let inspection = 0;
function inspectFrom(row: HTMLElement, ref: Ref) {
  returnTo = row;
  openInspector(ref.label, ref.key).catch((err: unknown) => fail("inspect", err));
  document.getElementById("inspector-close")?.focus({preventScroll: true});
}
inspectorEl.onkeydown = e => {
  if (e.key === "Escape") closeInspector();
};

function closeInspector(): void {
  inspection++;
  if (inspectorEl.contains(document.activeElement)) returnTo?.focus({preventScroll: true});
  returnTo = null;
  setSelection(map, []);
  deck?.clear("expand:");
  inspectorEl.textContent = "";
  const empty = document.createElement("p");
  empty.className = "inspector-empty";
  empty.textContent = INSPECTOR_EMPTY;
  inspectorEl.appendChild(empty);
}

function inspectorShell(title: string): void {
  inspection++;
  inspectorEl.scrollTop = 0;
  inspectorEl.textContent = "";
  const head = document.createElement("div");
  head.className = "inspector-head";
  const name = document.createElement("span");
  name.className = "inspector-label";
  name.textContent = title;
  const close = document.createElement("button");
  close.id = "inspector-close";
  close.title = "close the inspector";
  close.setAttribute("aria-label", close.title);
  close.textContent = "✕";
  close.addEventListener("click", closeInspector);
  head.append(name, close);
  inspectorEl.appendChild(head);
}

function inspectorTable(props: Record<string, unknown>): void {
  const table = document.createElement("table");
  for (const [prop, value] of Object.entries(props)) {
    const tr = document.createElement("tr");
    const td = document.createElement("td");
    td.textContent = prop;
    const tdValue = document.createElement("td");
    tdValue.textContent = cellText(value);
    tdValue.title = tdValue.textContent;
    tr.append(td, tdValue);
    table.appendChild(tr);
  }
  inspectorEl.appendChild(table);
}

async function openInspector(label: string, key: string): Promise<void> {
  // Highlight the stored feature (the rendered one may be a tile's clip).
  const drawn = layers.features(`n:${label}`).find((f) => f.properties?.key === key);
  setSelection(map, drawn ? [drawn] : []);
  inspectorShell(`:${label}`);
  const request = inspection;
  const { envelope } = await client.query(nodeByKey(label), { key });
  if (request !== inspection) return;
  if (envelope.error) {
    showError(inspectorEl, envelope.error);
    return;
  }
  const props = envelope.rows[0]?.props as Record<string, unknown> | undefined;
  if (!props) {
    const div = document.createElement("div");
    div.className = "inspector-empty";
    div.textContent = "no stored node for this feature";
    inspectorEl.appendChild(div);
    return;
  }
  inspectorTable(props);
  await showNeighbours(label, key, pointOnMap(frames, props.loc, props.frame));
}

/** How many of a node's relationships the inspector reads. */
const NEIGHBOUR_CAP = 400;
/** How many neighbours one group lists before "and N more". */
const NEIGHBOUR_LIST = 14;

/** A relationship type's colour: its layer's, or one picked by name. */
function relColor(type: string): string {
  const known = layers.get(`r:${type}`);
  if (known) return known.color;
  let h = 0;
  for (const c of type) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return LAYER_COLORS[h % LAYER_COLORS.length];
}

/** The inspected node's relationships: listed by direction, type and the
 * label at the other end — each neighbour a click away — and fanned out
 * on the map as arcs to the neighbours that have a location. Only what
 * the store holds: a pack part not loaded yet contributes nothing. */
async function showNeighbours(
  label: string,
  key: string,
  at: [number, number] | null,
): Promise<void> {
  const request = inspection;
  const rows = await client.rows(neighbours(label), { key, limit: NEIGHBOUR_CAP });
  if (request !== inspection || rows.length === 0) return;
  const heading = document.createElement("h5");
  heading.textContent =
    rows.length === NEIGHBOUR_CAP ? `Relationships (first ${NEIGHBOUR_CAP})` : "Relationships";
  inspectorEl.appendChild(heading);

  const groups = new Map<string, typeof rows>();
  for (const row of rows) {
    const id = `${row.out ? "→" : "←"} ${row.type} :${row.label}`;
    groups.set(id, [...(groups.get(id) ?? []), row]);
  }
  const spokes: Spoke[] = [];
  for (const [id, members] of [...groups].sort((a, b) => b[1].length - a[1].length)) {
    const type = String(members[0].type);
    const details = document.createElement("details");
    const summary = document.createElement("summary");
    const swatch = document.createElement("span");
    swatch.className = "swatch";
    swatch.style.background = relColor(type);
    const name = document.createElement("span");
    name.textContent = id;
    const count = document.createElement("span");
    count.className = "count";
    count.textContent = String(members.length);
    summary.append(swatch, name, count);
    const list = document.createElement("div");
    list.className = "neighbours";
    for (const m of members.slice(0, NEIGHBOUR_LIST)) {
      const button = document.createElement("button");
      button.textContent = String(m.name ?? m.key ?? "?");
      button.title = `:${m.label} ${m.key}`;
      button.addEventListener("click", () => {
        const there = pointOnMap(frames, m.loc, m.frame);
        if (there) map.easeTo({ center: there });
        openInspector(String(m.label), String(m.key)).catch((e: unknown) => fail("inspect", e));
      });
      list.appendChild(button);
    }
    if (members.length > NEIGHBOUR_LIST) {
      const more = document.createElement("span");
      more.className = "muted";
      more.textContent = `and ${members.length - NEIGHBOUR_LIST} more`;
      list.appendChild(more);
    }
    details.append(summary, list);
    inspectorEl.appendChild(details);
    if (at) {
      for (const m of members) {
        const there = pointOnMap(frames, m.loc, m.frame);
        if (!there) continue;
        spokes.push({
          from: at,
          to: there,
          color: rgb(relColor(type)),
          out: Boolean(m.out),
          label: String(m.label),
          key: String(m.key),
        });
      }
    }
  }
  app.spokeCount = spokes.length;
  if (deck) {
    const [arcs, dots] = expansionLayers(spokes);
    deck.set("expand:arcs", spokes.length > 0 ? arcs : null);
    deck.set("expand:nodes", spokes.length > 0 ? dots : null);
  }
}

function inspectRelationship(layer: MapLayer, props: Record<string, unknown>): void {
  const drawn = layers
    .features(layer.id)
    .find((f) => f.properties?.from === props.from && f.properties?.to === props.to);
  setSelection(map, drawn ? [drawn] : []);
  inspectorShell(`[:${layer.name}]`);
  const { straight: _straight, type: _type, ...rest } = props;
  inspectorTable(rest);
}

// Hover: a pointer over a feature (the Sketch owns the cursor while a
// draw is active). Click: inspect that feature.
map.on("mousemove", (e) => {
  // Over a local frame the readout follows the pointer, in its metres.
  if (frames.list().length > 0) updateMapCoords(e.lngLat);
  if (sketch.active() || build.wantsClick() || timeView.wantsClick()) return;
  setCursor(map, layers.featureAt(e.point) ? "pointer" : "");
});
map.on("click", (e) => {
  if (sketch.active()) return;
  // A Build tool waiting for a point takes the click.
  if (build.wantsClick()) {
    build.click(e.lngLat);
    return;
  }
  // So does the Time tab, waiting for a stop.
  if (timeView.wantsClick()) {
    timeView.click(e.lngLat);
    return;
  }
  const hit = layers.featureAt(e.point);
  if (!hit) return;
  const props = hit.feature.properties as Record<string, unknown>;
  if (hit.layer.kind === "rel") {
    inspectRelationship(hit.layer, props);
    return;
  }
  if (typeof props.key === "string" && props.key) {
    const ref = { label: hit.layer.name, key: props.key };
    // Shift adds to (or takes from) the selection; a plain click
    // selects the one feature and opens it.
    if (e.originalEvent.shiftKey) {
      selection.toggle(ref);
      return;
    }
    selection.set([ref]);
    openInspector(hit.layer.name, props.key).catch((err: unknown) => fail("inspect", err));
  }
});

// --- The Ask tab -----------------------------------------------------------------
//
// A question, answered by a model running in this tab through typed tools
// over the open store (agent.ts). Each step is shown as it lands.

const askModelEl = el<HTMLSelectElement>("ask-model");
const askLoadEl = el<HTMLButtonElement>("ask-load");
const askGoEl = el<HTMLButtonElement>("ask-go");
const askInfoEl = el("ask-model-info");
const askQuestionEl = el<HTMLTextAreaElement>("ask-question");
const askTranscriptEl = el("ask-transcript");
let askModel: ChatModel | null = null;

/** The open store's schema as the model reads it: from the pack's
 * manifest when there is one (nothing has to be loaded), else from the
 * store itself. */
async function schemaText(): Promise<string> {
  const skip = new Set(["geom", "bbox", "srid", "geomType"]);
  const props = (names: string[] | undefined): string =>
    (names ?? []).filter((n) => !skip.has(n)).join(", ") || "—";
  const lines: string[] = [];
  if (manifest) {
    const labelsOf = new Map<string, string[]>();
    for (const part of manifest.parts) {
      if (part.kind !== "node") continue;
      labelsOf.set(part.labels![0], part.labels!);
      lines.push(
        `(:${part.labels!.join(":")}) ${part.count} nodes. Properties: ${props(part.properties)}`,
      );
    }
    const pattern = (anchor: string): string => `(:${(labelsOf.get(anchor) ?? [anchor]).join(":")})`;
    for (const part of manifest.parts) {
      if (part.kind !== "rel") continue;
      lines.push(
        `${pattern(part.from!)}-[:${part.type}]->${pattern(part.to!)} ${part.count} relationships. ` +
          `Properties: ${props(part.properties)}`,
      );
    }
    return lines.join("\n");
  }
  const labels = await client.rows(
    "MATCH (n) UNWIND labels(n) AS label RETURN label, count(*) AS n ORDER BY n DESC",
  );
  for (const row of labels) {
    const sample = await client.rows(`MATCH (n:${ident(String(row.label))}) RETURN keys(n) AS k LIMIT 1`);
    lines.push(`(:${row.label}) ${row.n} nodes. Properties: ${props(sample[0]?.k as string[])}`);
  }
  const rels = await client.rows(
    "MATCH (a)-[r]->(b) RETURN labels(a)[0] AS a, type(r) AS t, labels(b)[0] AS b, count(*) AS n " +
      "ORDER BY n DESC",
  );
  for (const row of rels) {
    lines.push(`(:${row.a})-[:${row.t}]->(:${row.b}) ${row.n} relationships.`);
  }
  return lines.join("\n");
}

const agent = new Agent({
  schema: schemaText,
  query: (cypher) => runQuery(cypher, true),
  draw: (cypher, envelope, elapsedMs) => {
    consoleInput.value = cypher;
    paintResults(envelope);
    renderEnvelope(envelope, elapsedMs);
  },
  showLayer: async (name) => {
    const layer = layers.get(`n:${name}`) ?? layers.get(`r:${name}`);
    if (!layer) return false;
    layers.setVisible(layer.id, true);
    if (layer.count === 0) await loadLayer(layer);
    renderLayerLists();
    return true;
  },
  flyTo: (lon, lat, zoom) => map.easeTo({ center: [lon, lat], zoom }),
  reach: async (lon, lat, minutes) => {
    await build.reachAt([lon, lat], { bands: minutes.join(", "), weight: "time" });
    return el("reach-info").textContent ?? "drawn";
  },
});

function renderStep(step: Step): void {
  if (step.action.tool === "answer") {
    const answer = document.createElement("div");
    answer.className = "ask-answer";
    answer.textContent = step.observation;
    askTranscriptEl.appendChild(answer);
    return;
  }
  const div = document.createElement("div");
  div.className = step.ok ? "ask-step" : "ask-step failed";
  const tool = document.createElement("div");
  tool.className = "ask-tool";
  tool.textContent = `${step.action.tool} · ${step.ms.toFixed(0)} ms`;
  div.appendChild(tool);
  if (step.action.thought) {
    const thought = document.createElement("div");
    thought.className = "ask-thought";
    thought.textContent = step.action.thought;
    div.appendChild(thought);
  }
  if (step.action.query) {
    const pre = document.createElement("pre");
    pre.textContent = step.action.query;
    div.appendChild(pre);
  }
  const result = document.createElement("div");
  result.className = "ask-result";
  result.textContent =
    step.observation.length > 300 ? `${step.observation.slice(0, 300)}…` : step.observation;
  div.appendChild(result);
  askTranscriptEl.appendChild(div);
}

/** Ask the loaded model a question; returns its answer. */
async function ask(question: string): Promise<string> {
  if (!askModel) throw new Error("load a model first");
  askTranscriptEl.textContent = "";
  askGoEl.disabled = true;
  setStatus("thinking…");
  try {
    const answer = await agent.ask(askModel, question, renderStep);
    setStatus("answered", "ready");
    return answer;
  } finally {
    askGoEl.disabled = false;
  }
}

function useModel(model: ChatModel): void {
  askModel = model;
  askGoEl.disabled = false;
  askInfoEl.textContent = `${model.name} is loaded in this tab.`;
}

// The model list comes from the library, which is only fetched when the
// tab is first opened.
let modelsListed = false;
document.querySelector('[data-tab="ask"]')!.addEventListener("click", () => {
  if (modelsListed) return;
  modelsListed = true;
  modelChoices()
    .then((choices) => {
      for (const choice of choices) {
        const option = document.createElement("option");
        option.value = choice.id;
        option.textContent = choice.vramMB
          ? `${choice.id.replace(/-MLC$/, "")} (~${(choice.vramMB / 1024).toFixed(1)} GB)`
          : choice.id;
        askModelEl.appendChild(option);
      }
      if (!("gpu" in navigator)) {
        askInfoEl.textContent = "This browser has no WebGPU, which the in-browser model needs.";
        askLoadEl.disabled = true;
      }
    })
    .catch((e) => fail("listing models", e));
});

askLoadEl.addEventListener("click", async () => {
  askLoadEl.disabled = true;
  try {
    useModel(
      await loadWebLlm(askModelEl.value, (fraction, text) => {
        askInfoEl.textContent = `${Math.round(fraction * 100)}% — ${text}`;
      }),
    );
  } catch (e) {
    askInfoEl.textContent = "";
    fail("loading the model", e);
  } finally {
    askLoadEl.disabled = false;
  }
});

askGoEl.addEventListener("click", () => {
  const question = askQuestionEl.value.trim();
  if (question) ask(question).catch((e) => fail("ask", e));
});

// --- The morph -------------------------------------------------------------------
//
// The relationship layers shown, inside the viewport, as a graph whose
// nodes slide between where they are and where the graph's structure
// would put them (morph.ts). While it is away from geography the store's
// own layers fade to a ghost underneath.

const morphEl = el("morph");
const morphToggleEl = el("morph-toggle");
const morphSliderEl = el<HTMLInputElement>("morph-slider");
const morphInfoEl = el("morph-info");
let morphPlaying = 0;

function setMorph(t: number): void {
  morphSliderEl.value = String(Math.round(t * 100));
  morph?.set(t);
  layers.setMuted(t > 0.02);
}

function closeMorph(): void {
  cancelAnimationFrame(morphPlaying);
  morphPlaying = 0;
  morph?.clear();
  layers.setMuted(false);
  morphEl.hidden = true;
  morphSliderEl.value = "0";
  morphToggleEl.setAttribute("aria-pressed", "false");
}

async function openMorph(): Promise<void> {
  if (!morph) return;
  const inputs: MorphInput[] = layers
    .list()
    .filter((l) => l.kind === "rel" && l.visible && l.count > 0)
    .map((layer) => ({ layer, features: layers.features(layer.id) }));
  if (inputs.length === 0) {
    showTab("layers");
    setStatus("the morph needs a relationship layer: switch one on under Layers", "error");
    return;
  }
  setStatus("laying out the graph in view…");
  await morph.build(
    inputs,
    (label) => layers.get(`n:${label}`)?.color ?? "#e6edf3",
    (fraction) => setStatus(`laying out the graph in view… ${Math.round(fraction * 100)}%`),
  );
  const { nodes, edges } = morph.size;
  if (edges === 0) {
    morph.clear();
    setStatus("no relationships of the layers shown are in view", "error");
    return;
  }
  morphEl.hidden = false;
  morphToggleEl.setAttribute("aria-pressed", "true");
  morphInfoEl.textContent = `${nodes.toLocaleString()} nodes · ${edges.toLocaleString()} relationships`;
  setMorph(0);
  setStatus(
    `morph: ${inputs.map((i) => i.layer.name).join(", ")} in view — drag the slider`,
    "ready",
  );
}

morphToggleEl.addEventListener("click", () => {
  if (!morphEl.hidden) {
    closeMorph();
    setStatus("morph closed");
    return;
  }
  openMorph().catch((e: unknown) => {
    closeMorph();
    fail("morph", e);
  });
});
morphSliderEl.addEventListener("input", () => {
  cancelAnimationFrame(morphPlaying);
  setMorph(Number(morphSliderEl.value) / 100);
});
el("morph-play").addEventListener("click", () => {
  cancelAnimationFrame(morphPlaying);
  // There in 2.5 s, a rest, and back.
  const started = performance.now();
  const frame = (now: number): void => {
    const s = (now - started) / 1000;
    const t = s < 2.5 ? s / 2.5 : s < 4 ? 1 : s < 6.5 ? 1 - (s - 4) / 2.5 : 0;
    setMorph(t);
    if (s < 6.5) morphPlaying = requestAnimationFrame(frame);
  };
  morphPlaying = requestAnimationFrame(frame);
});

// --- Search that draws ---------------------------------------------------------
//
// The names in the store, searched as typed. Every hit that has a place
// is drawn, larger the better it matches; the table lists them all, a row
// selects its node, and one click selects every hit — after which the
// graph view shows how they connect.

const findInputEl = el<HTMLInputElement>("find-input");
const findSelectEl = el<HTMLButtonElement>("find-select");
const FIND_LIMIT = 500;

interface Hit extends Ref {
  name: string;
  score: number;
  at: [number, number] | null;
}
let hits: Hit[] = [];

/** How well a name matches what was typed: 1 for the name itself, less
 * for a name that starts with it, less again for a word that does, least
 * for a match inside a word; a little more the more of the name it is. */
function matchScore(name: string, needle: string): number {
  const text = name.toLowerCase();
  const at = text.indexOf(needle);
  if (at < 0) return 0;
  const share = needle.length / Math.max(needle.length, text.length);
  if (text === needle) return 1;
  const wordStart = at === 0 || /[^a-z0-9]/.test(text[at - 1]);
  const base = at === 0 ? 0.7 : wordStart ? 0.5 : 0.3;
  return Math.min(0.95, base + 0.25 * share);
}

async function find(text: string): Promise<Hit[]> {
  const needle = text.trim().toLowerCase();
  if (needle.length < 2) {
    hits = [];
    findSelectEl.hidden = true;
    paintResults(null);
    return hits;
  }
  const rows = await client.rows(FIND_BY_NAME, { q: needle, limit: FIND_LIMIT });
  hits = rows
    .map((r) => ({
      label: String(r.label ?? ""),
      key: String(r.key ?? ""),
      name: String(r.name ?? ""),
      score: matchScore(String(r.name ?? ""), needle),
      at: pointOnMap(frames, r.loc, r.frame),
    }))
    .sort((a, b) => b.score - a.score || a.name.localeCompare(b.name));
  const drawn = hits.filter((h) => h.at);
  setResults(map, {
    type: "FeatureCollection",
    features: drawn.map((h) => ({
      type: "Feature",
      geometry: { type: "Point", coordinates: h.at! },
      properties: { key: h.key, label: h.label, name: h.name, score: h.score },
    })),
  });
  app.resultCount = drawn.length;
  renderHits(needle);
  return hits;
}

/** The hits as a table: the better the match the longer its bar. */
function renderHits(needle: string): void {
  consoleResultsEl.textContent = "";
  const table = document.createElement("table");
  const head = document.createElement("tr");
  for (const c of ["match", "name", "label", "key"]) {
    const th = document.createElement("th");
    th.textContent = c;
    head.appendChild(th);
  }
  table.appendChild(head);
  for (const hit of hits) {
    const tr = document.createElement("tr");
    tr.dataset.ref = `${hit.label}\u0000${hit.key}`;
    tr.classList.toggle("selected", selection.has(hit.label, hit.key));
    accessibleRow(tr, hit);
    tr.addEventListener("click", (e) => {
      const ref = { label: hit.label, key: hit.key };
      if (e.shiftKey) selection.toggle(ref);
      else {
        selection.set([ref]);
        if (hit.at) map.easeTo({ center: hit.at });
        inspectFrom(tr, ref);
      }
    });
    const score = document.createElement("td");
    score.className = "score";
    const bar = document.createElement("span");
    bar.className = "score-bar";
    bar.style.width = `${Math.round(hit.score * 56)}px`;
    bar.title = hit.score.toFixed(2);
    score.appendChild(bar);
    tr.appendChild(score);
    for (const text of [hit.name, hit.label, hit.key]) {
      const td = document.createElement("td");
      td.textContent = text;
      td.title = text;
      tr.appendChild(td);
    }
    table.appendChild(tr);
  }
  consoleResultsEl.appendChild(table);
  const placed = hits.filter((h) => h.at).length;
  const partial = manifest ? manifest.parts.length - loadedParts.size : 0;
  consoleStatsEl.textContent =
    `“${needle}”: ${hits.length}${hits.length === FIND_LIMIT ? "+" : ""} names` +
    `  ·  ${placed} on the map` +
    (partial > 0 ? `  ·  searched what is loaded (${partial} parts of the pack are not)` : "");
  findSelectEl.hidden = hits.length === 0;
  findSelectEl.textContent = `Select ${hits.length}`;
  if (placed > 0) {
    fitToFeatures(
      map,
      hits
        .filter((h) => h.at)
        .map((h) => ({
          type: "Feature",
          geometry: { type: "Point", coordinates: h.at! },
          properties: {},
        })),
      fitZoom(),
    );
  }
}

let findTimer = 0;
findInputEl.addEventListener("input", () => {
  window.clearTimeout(findTimer);
  findTimer = window.setTimeout(() => {
    find(findInputEl.value).catch((e: unknown) => fail("search", e));
  }, 220);
});
findInputEl.addEventListener("keydown", (e) => {
  if (e.key !== "Enter") return;
  window.clearTimeout(findTimer);
  find(findInputEl.value).catch((err: unknown) => fail("search", err));
});
findSelectEl.addEventListener("click", () => {
  selection.set(hits.map((h) => ({ label: h.label, key: h.key })));
  setStatus(
    `${hits.length} selected — open the graph view to see how they connect`,
    "ready",
  );
});

// --- The shared selection -------------------------------------------------------
//
// One set of stored nodes, by label and key, that the map, the graph view
// and the result table all read and write (`selection.ts`).

const selection = new Selection();
const lassoEl = el("lasso-toggle");
const selectionClearEl = el<HTMLButtonElement>("selection-clear");

/** The drawn features of the selected nodes (those whose layers are read). */
function selectedFeatures(refs: Ref[]): GeoJSON.Feature[] {
  const byLabel = new Map<string, Set<string>>();
  for (const r of refs) {
    if (!byLabel.has(r.label)) byLabel.set(r.label, new Set());
    byLabel.get(r.label)!.add(r.key);
  }
  const out: GeoJSON.Feature[] = [];
  for (const [label, keys] of byLabel) {
    for (const f of layers.features(`n:${label}`)) {
      if (keys.has(String(f.properties?.key))) out.push(f);
    }
  }
  return out;
}

/** Select every node of a visible layer whose anchor a ring holds. */
function selectWithin(ring: number[][]): number {
  const refs: Ref[] = [];
  for (const layer of layers.list()) {
    if (layer.kind !== "node" || !layer.visible) continue;
    for (const f of layers.features(layer.id)) {
      const at = f.geometry ? anchor(f.geometry) : null;
      const key = f.properties?.key;
      if (at && typeof key === "string" && inRing(at, ring)) refs.push({ label: layer.name, key });
    }
  }
  selection.set(refs);
  return refs.length;
}

selection.on((refs) => {
  setSelected(map, selectedFeatures(refs));
  selectionClearEl.hidden = refs.length === 0;
  selectionClearEl.textContent = `${refs.length.toLocaleString()} selected ✕`;
  if (graphView) graphView.setSelected(selectedIds(graphNodes, refs));
  for (const tr of Array.from(consoleResultsEl.querySelectorAll<HTMLElement>("tr[data-ref]"))) {
    const [label, key] = tr.dataset.ref!.split("\u0000");
    tr.classList.toggle("selected", selection.has(label, key));
  }
});

lassoEl.addEventListener("click", () => {
  if (sketch.active()) {
    sketch.cancel();
    return;
  }
  sketch.start("polygon", (drawn) => {
    // The lasso is a selection, not an import area: take it off the map.
    showArea(map, area);
    if (!drawn?.polygon) {
      setStatus("lasso cancelled");
      return;
    }
    const ring = (JSON.parse(drawn.polygon) as GeoJSON.Polygon).coordinates[0];
    const n = selectWithin(ring);
    setStatus(
      n > 0
        ? `${n.toLocaleString()} selected — open the graph view to see how they connect`
        : "nothing of the visible layers is inside the lasso",
      n > 0 ? "ready" : "error",
    );
  });
  setStatus("lasso: click around the features; click the first point to close (Esc cancels)");
});
selectionClearEl.addEventListener("click", () => {
  selection.clear();
  setStatus("selection cleared");
});

// --- The graph view ----------------------------------------------------------------
//
// The store's nodes and relationships on an NVL canvas, over the map. A
// node click opens the same inspector as a map click; leaving the view
// destroys the NVL instance and its interaction handlers.

let graphView: GraphView | null = null;
/** The nodes the open graph view draws. */
let graphNodes: GraphNode[] = [];
const graphBarEl = el("graph-bar");
const graphInfoEl = el("graph-info");
const graphPinEl = el<HTMLInputElement>("graph-pin");

/** What the graph view grows from: the selection, else the map in view. */
async function exploreNow(): Promise<Explored> {
  const ctx = {
    client,
    map,
    frames: () => frames,
    color: (label: string) => layers.get(`n:${label}`)?.color,
  };
  if (selection.size > 0) {
    return explore(ctx, await seedsOf(ctx, selection.list()), "selection");
  }
  const inView = seedsInView(
    map,
    layers
      .list()
      .filter((l) => l.kind === "node" && l.visible)
      .map((l) => ({ label: l.name, features: layers.features(l.id) })),
  );
  return explore(ctx, inView.seeds, "view", inView.capped);
}

async function openGraphView(): Promise<void> {
  const found = await exploreNow();
  if (found.nodes.length === 0) {
    setStatus(
      "nothing to graph: select some features (Lasso), or show a layer with features in view",
      "error",
    );
    return;
  }
  graphView?.destroy();
  graphViewEl.textContent = "";
  graphViewEl.hidden = false;
  graphNodes = found.nodes;
  graphView = new GraphView(
    graphViewEl,
    found.nodes,
    found.rels,
    (node, additive) => {
      const ref = { label: node.label, key: node.key };
      if (additive) {
        selection.toggle(ref);
        return;
      }
      selection.set([ref]);
      openInspector(node.label, node.key).catch((err: unknown) => fail("inspect", err));
    },
    graphPinEl.checked,
  );
  graphView.setSelected(selectedIds(graphNodes, selection.list()));
  app.graphNodeCount = found.nodes.length;
  app.graphNodeLabels = found.nodes.map((n) => n.label);
  app.graphRelCount = found.rels.length;
  app.graphFrom = found.from;
  app.graphPinned = graphView.isPinned;
  graphToggleEl.textContent = "Close graph view";
  const what =
    found.from === "selection" ? "the selection and what it is related to" : "the map in view";
  graphInfoEl.textContent =
    `${found.nodes.length.toLocaleString()} nodes · ${found.rels.length.toLocaleString()} ` +
    `relationships — ${what}${found.capped ? " (capped)" : ""}`;
  graphBarEl.hidden = false;
  setStatus(
    `graph view: ${found.nodes.length} nodes, ${found.rels.length} relationships of ${what}` +
      (found.capped ? " — more than the view draws: select fewer, or zoom in" : ""),
    "ready",
  );
}

function closeGraphView(): void {
  // The handlers first, then the NVL instance (see GraphView.destroy).
  graphView?.destroy();
  graphView = null;
  graphNodes = [];
  graphViewEl.hidden = true;
  graphViewEl.textContent = "";
  graphBarEl.hidden = true;
  app.graphNodeCount = 0;
  app.graphNodeLabels = [];
  app.graphRelCount = 0;
  app.graphFrom = null;
  app.graphPinned = false;
  graphToggleEl.textContent = "Graph view";
}

// The other layout of the same graph.
graphPinEl.addEventListener("change", () => {
  if (graphView) openGraphView().catch((e: unknown) => fail("graph view", e));
});

graphToggleEl.addEventListener("click", () => {
  if (graphView) {
    closeGraphView();
    setStatus("graph view closed");
    return;
  }
  openGraphView().catch((e: unknown) => {
    closeGraphView();
    fail("graph view", e);
  });
});

// --- The import area: drawn on the map or from a place search ---------------------

let area: Area | null = null;

function setArea(next: Area | null): void {
  area = next;
  showArea(map, next);
  areaLabelEl.textContent = next
    ? `import area: ${next.label}`
    : "no import area — draw one on the map or search a place below";
}

function startSketch(mode: "bbox" | "polygon", hint: string): void {
  sketch.start(mode, (a) => {
    setArea(a);
    if (a) setStatus(`import area set: ${a.label}`, "ready");
    else setStatus("draw cancelled");
  });
  setStatus(hint);
}

el("draw-bbox").addEventListener("click", () =>
  startSketch("bbox", "drag on the map to draw a bbox (Esc cancels)"),
);
el("draw-polygon").addEventListener("click", () =>
  startSketch("polygon", "click vertices on the map; click the first to close (Esc cancels)"),
);
el("clear-area").addEventListener("click", () => {
  sketch.cancel();
  setArea(null);
  setStatus("import area cleared");
});
window.addEventListener("keydown", (e) => {
  if (e.key !== "Escape") return;
  sketch.cancel();
  build.cancelPick();
  timeView.cancelPick();
});

/** The Nominatim hit as it comes back. */
interface Place {
  display_name: string;
  boundingbox: [string, string, string, string]; // south, north, west, east
}

const searchInputEl = el<HTMLInputElement>("search-input");

async function searchPlace(): Promise<void> {
  const q = searchInputEl.value.trim();
  if (!q) return;
  sketch.cancel();
  setStatus(`searching “${q}”…`);
  try {
    const reply = await fetch(
      `https://nominatim.openstreetmap.org/search?format=jsonv2&limit=1&q=${encodeURIComponent(q)}`,
    );
    const hits = (await reply.json()) as Place[];
    if (!Array.isArray(hits) || hits.length === 0) {
      setStatus(`no place found for “${q}”`, "error");
      return;
    }
    const [south, north, west, east] = hits[0].boundingbox.map(Number);
    map.fitBounds(
      [
        [west, south],
        [east, north],
      ],
      { padding: 60, duration: 0 },
    );
    setArea({ bbox: `${west},${south},${east},${north}`, label: hits[0].display_name });
    setStatus(`import area set: ${hits[0].display_name}`, "ready");
  } catch (e) {
    fail("search", e);
  }
}

el("search-go").addEventListener("click", () => void searchPlace());
searchInputEl.addEventListener("keydown", (e) => {
  if (e.key === "Enter") void searchPlace();
});

// --- The basemap ---------------------------------------------------------------------

for (const f of FLAVORS) {
  const option = document.createElement("option");
  option.value = f;
  option.textContent = `${f} basemap`;
  flavorEl.appendChild(option);
}
flavorEl.addEventListener("change", () => setBasemapFlavor(map, flavorEl.value as Flavor));

// The globe: the same map on a sphere (MapLibre's globe projection; the
// deck.gl overlay follows it).
const globeEl = el("globe-toggle");
/** Draw the map on a globe, or flat (a story step may ask for either). */
function setGlobe(on: boolean): void {
  if ((globeEl.getAttribute("aria-pressed") === "true") === on) return;
  globeEl.setAttribute("aria-pressed", String(on));
  map.setProjection({ type: on ? "globe" : "mercator" });
  app.globe = on;
}
globeEl.addEventListener("click", () =>
  setGlobe(globeEl.getAttribute("aria-pressed") !== "true"),
);

const basemapUrlEl = el<HTMLInputElement>("basemap-url");
const basemapFileEl = el<HTMLInputElement>("basemap-file");

el("basemap-url-apply").addEventListener("click", () => {
  const raw = basemapUrlEl.value.trim();
  if (!raw) {
    setStatus("enter a pmtiles:// URL for the basemap", "error");
    return;
  }
  setStatus(`setting basemap ${raw}…`);
  setBasemapUrl(map, raw)
    .then(() => setStatus(`basemap set: ${raw}`, "ready"))
    .catch((e) => fail("basemap", e));
});

el("basemap-file-button").addEventListener("click", () => basemapFileEl.click());
basemapFileEl.addEventListener("change", () => {
  const file = (basemapFileEl.files ?? [])[0];
  basemapFileEl.value = "";
  if (!file) return;
  setStatus(`setting basemap ${file.name}…`);
  setBasemapFile(map, file)
    .then(() => setStatus(`basemap set: ${file.name}`, "ready"))
    .catch((e) => fail("basemap", e));
});

// --- Imports -------------------------------------------------------------------------

function showSummary(summary: RunSummary): void {
  app.lastSummary = summary;
  const info = summary.details;
  el("summary-space").textContent = info?.frame
    ? `Local frame ${info.frame} · x, y in metres`
    : info?.sourceCrs
      ? `Source ${info.sourceCrs} (${info.crsSource}) → WGS 84 longitude, latitude in degrees`
      : "";
  summaryEl.textContent = JSON.stringify(summary, null, 2);
}

/** After a run that wrote to the store: show its record and redraw. */
async function landed(what: string, summary: RunSummary, verb = "imported"): Promise<void> {
  showSummary(summary);
  await refreshLayers(true, true);
  if (currentStore) {
    updateStoreMeta(Number((await client.rows("MATCH (n) RETURN count(n) AS n"))[0]?.n ?? 0));
  }
  setStatus(`${verb} ${what}: ${summary.status}`, "ready");
}

function ext(name: string): string {
  return name.split(".").pop()!.toLowerCase();
}

const gpkgDialog = el<HTMLDialogElement>("gpkg-dialog");
el("gpkg-cancel").addEventListener("click", () => gpkgDialog.close("cancel"));

/** Select one feature table per run. Keep the suggested label editable,
 * since unrelated layers frequently reuse the same integer primary keys. */
async function chooseLayer(
  name: string,
  bytes: Uint8Array,
): Promise<{ layer: string; label: string } | null> {
  const tables = await client.geoPackageLayers(bytes);
  if (!tables.length) throw new Error("The GeoPackage has no feature layers.");
  if (gpkgDialog.open) throw new Error("Finish the current layer selection first.");
  const select = el<HTMLSelectElement>("gpkg-layer");
  const label = el<HTMLInputElement>("gpkg-label");
  el("gpkg-name").textContent = name;
  select.replaceChildren(...tables.map((t) => new Option(t.name, t.name)));
  label.value = tables[0].label;
  select.onchange = () => {
    label.value = tables[select.selectedIndex].label;
  };
  gpkgDialog.returnValue = "";
  gpkgDialog.showModal();
  await new Promise<void>((resolve) => {
    gpkgDialog.addEventListener("close", () => resolve(), { once: true });
  });
  return gpkgDialog.returnValue === "import"
    ? { layer: select.value, label: label.value.trim() }
    : null;
}

/** Import the dropped/chosen files: one primary file plus, for a
 * shapefile, its sidecar buffers from the same drop. */
async function handleFiles(files: File[]): Promise<void> {
  const primary = files.find((f) => FORMATS[ext(f.name)] !== undefined);
  if (!primary) {
    setStatus("no importable file in the drop", "error");
    return;
  }
  if (!currentStore) {
    setStatus("no store is open yet", "error");
    return;
  }
  const mine = generation;
  const format = FORMATS[ext(primary.name)];
  let sidecars: [string, Uint8Array][] | undefined;
  if (format === "shapefile") {
    sidecars = [];
    for (const f of files) {
      if (f !== primary && SIDECAR_EXTS.has(ext(f.name))) {
        sidecars.push([f.name, new Uint8Array(await f.arrayBuffer())]);
      }
    }
  }
  setStatus(`reading ${primary.name}…`);
  try {
    const bytes = new Uint8Array(await primary.arrayBuffer());
    if (mine !== generation) return;
    let optsJson: string | undefined;
    if (format === "csv") {
      const srid = el<HTMLInputElement>("csv-srid").value.trim();
      const frame = el<HTMLInputElement>("csv-frame").value.trim();
      const wkt = el<HTMLInputElement>("csv-wkt").value.trim();
      if (srid && frame) throw Error("Choose an EPSG code or a local frame, one per file.");
      if (srid && !/^[1-9][0-9]{0,8}$/.test(srid)) throw Error("Enter a positive numeric EPSG code.");
      const options: Record<string, unknown> = {};
      if (srid) options.srid = Number(srid);
      if (frame) options.frame = frame;
      if (wkt) options["wkt-column"] = wkt;
      optsJson = JSON.stringify(options);
    }
    if (format === "geopackage") {
      const choice = await chooseLayer(primary.name, bytes);
      if (!choice) {
        setStatus("import cancelled", "ready");
        return;
      }
      optsJson = JSON.stringify(choice);
    }
    if (mine !== generation) return;
    setStatus(`importing ${primary.name}…`);
    const summary = await client.importFile(format, bytes, sidecars, primary.name, optsJson);
    if (mine === generation) {
      if (format === "csv") {
        for (const id of ["csv-srid", "csv-frame", "csv-wkt"]) el<HTMLInputElement>(id).value = "";
      }
      await landed(primary.name, summary);
    }
  } catch (e) {
    fail("import", e);
  }
}

// Drag and drop onto the page (a dragenter/dragleave counter keeps the
// highlight steady over child elements).
let dragDepth = 0;
window.addEventListener("dragenter", (e) => {
  e.preventDefault();
  dragDepth += 1;
  dropzoneEl.classList.add("active");
});
window.addEventListener("dragover", (e) => e.preventDefault());
window.addEventListener("dragleave", () => {
  dragDepth -= 1;
  if (dragDepth <= 0) dropzoneEl.classList.remove("active");
});
window.addEventListener("drop", (e) => {
  e.preventDefault();
  dragDepth = 0;
  dropzoneEl.classList.remove("active");
  const files = Array.from(e.dataTransfer?.files ?? []);
  if (files.length > 0) void handleFiles(files);
});

// The same path via a file picker (and the tests' setInputFiles).
dropzoneEl.addEventListener("click", () => fileInput.click());
fileInput.addEventListener("change", () => {
  const files = Array.from(fileInput.files ?? []);
  fileInput.value = "";
  if (files.length > 0) void handleFiles(files);
});

el("overture-import").addEventListener("click", async () => {
  if (!area || (!area.bbox && !area.polygon)) {
    setStatus("no import area — draw a bbox or polygon, or search a place", "error");
    return;
  }
  const theme = el<HTMLSelectElement>("overture-theme").value;
  const release = el<HTMLSelectElement>("overture-release").value;
  // The several-pass themes read much more than a few blocks' rows: the
  // street network's file footers alone are about 300 MB, and a division
  // chain ends in a country's outline. Say so, and store the outlines
  // simplified (a country at full detail is megabytes of WKT).
  const heavy: Record<string, string> = {
    transportation: " — this reads about 300 MB of file footers first; allow a minute",
    divisions: " — this reads the outlines up to the country; allow half a minute",
  };
  // Outlines are simplified a little on the way in. A country's stays
  // large whatever the tolerance (most of its vertices are small islands,
  // which the simplifier keeps whole rather than distort), and capping
  // its vertices takes minutes and ends in a refusal, so it is not capped.
  const optsJson = theme === "divisions" ? JSON.stringify({ "simplify-m": 100 }) : undefined;
  setStatus(`importing Overture ${theme} (${release})…${heavy[theme] ?? ""}`);
  try {
    const summary = await client.importOverture(
      theme,
      release,
      area.bbox,
      area.polygon,
      optsJson,
    );
    await landed(`Overture ${theme}`, summary);
  } catch (e) {
    fail("Overture import", e);
  }
});

el("url-import").addEventListener("click", async () => {
  const url = el<HTMLInputElement>("url-input").value.trim();
  if (!url) {
    setStatus("enter a URL to import", "error");
    return;
  }
  // geo-import's rule: a remote read needs a bbox unless
  // allow-full-remote; pass the drawn area's bbox when there is one and
  // let a refusal surface as the error it is.
  const optsJson = area?.bbox ? JSON.stringify({ bbox: area.bbox }) : undefined;
  sketch.cancel();
  setStatus(`importing ${url}…`);
  try {
    await landed(url, await client.importUrl(url, optsJson));
  } catch (e) {
    fail("URL import", e);
  }
});

// --- Export --------------------------------------------------------------------------

function download(name: string, text: string, type: string): void {
  const a = document.createElement("a");
  a.href = URL.createObjectURL(new Blob([text], { type }));
  a.download = name;
  a.click();
  URL.revokeObjectURL(a.href);
}

el("export-ontology").addEventListener("click", async () => {
  const store = currentStore;
  try {
    const [row] = await client.rows("CALL db.ontology.get('json')");
    if (!store || store !== currentStore) return;
    if (!row?.ontology) throw new Error("This store has no ontology.");
    const pretty = JSON.stringify(JSON.parse(String(row.ontology)), null, 2);
    download(store + ".ontology.json", pretty + "\n", "application/json");
  } catch (error) {
    fail("ontology download", error);
  }
});

/** The labels geo-export can write: those whose nodes carry geometry. */
async function exportLabels(): Promise<string[]> {
  return (await client.layers()).nodes.map((n) => n.label);
}

el("export-geojson").addEventListener("click", async () => {
  try {
    const labels = await exportLabels();
    if (labels.length === 0) {
      setStatus("nothing to export", "error");
      return;
    }
    const features: GeoJSON.Feature[] = [];
    for (const label of labels) {
      const text = await client.exportStore(JSON.stringify({ label, format: "geojson" }));
      const fc = JSON.parse(text) as GeoJSON.FeatureCollection;
      for (const f of fc.features ?? []) {
        f.properties = { ...f.properties, label };
        features.push(f);
      }
    }
    download(
      "export.geojson",
      JSON.stringify({ type: "FeatureCollection", features }, null, 2),
      "application/geo+json",
    );
  } catch (e) {
    fail("export", e);
  }
});

el("export-csv").addEventListener("click", async () => {
  try {
    const labels = await exportLabels();
    if (labels.length === 0) {
      setStatus("nothing to export", "error");
      return;
    }
    // geo-export reads one label at a time: one CSV per label.
    for (const label of labels) {
      const text = await client.exportStore(JSON.stringify({ label, format: "csv" }));
      download(labels.length === 1 ? "export.csv" : `${label}.csv`, text, "text/csv");
    }
  } catch (e) {
    fail("export", e);
  }
});

// --- A view in a link (share.ts) --------------------------------------------------------

/** What is on screen, as a link carries it. */
function currentView(): SharedView {
  const c = map.getCenter();
  const shared: SharedView = {
    view: [c.lng, c.lat, map.getZoom(), map.getPitch(), map.getBearing()],
    on: [],
    off: [],
    colorBy: {},
    heightBy: {},
    query: consoleInput.value,
  };
  for (const layer of layers.list()) {
    (layer.visible ? shared.on : shared.off).push(layer.id);
    if (layer.scale) shared.colorBy[layer.id] = layer.scale.prop;
    if (layer.height) shared.heightBy[layer.id] = layer.height.prop;
  }
  return shared;
}

/** The link to what is on screen: this page, this store, this view. */
function shareUrl(): string {
  const url = new URL(location.href);
  url.search = currentStore ? `?store=${encodeURIComponent(currentStore)}` : "";
  url.hash = encodeView(currentView());
  return url.href;
}

/** Put a shared view on screen: layers, their styling, the camera, and
 * the query (run only when it reads; a link must not write to a store). */
async function applyView(shared: SharedView): Promise<void> {
  for (const id of shared.off) layers.setVisible(id, false);
  for (const id of shared.on) {
    const layer = layers.get(id);
    if (!layer) continue;
    layers.setVisible(id, true);
    if (layer.count === 0 && (storeCounts.get(id) ?? 0) > 0) await loadLayer(layer);
  }
  for (const [id, prop] of Object.entries(shared.colorBy)) {
    if (layers.get(id)) layers.setStyle(id, { scale: buildScale(layers.features(id), prop) });
  }
  for (const [id, prop] of Object.entries(shared.heightBy)) {
    if (layers.get(id)) layers.setStyle(id, { height: { prop, factor: storeys(prop) ? 3 : 1 } });
  }
  renderLayerLists();
  if (shared.view) {
    const [lon, lat, zoom, pitch, bearing] = shared.view;
    map.jumpTo({ center: [lon, lat], zoom, pitch, bearing });
  }
  if (shared.query) {
    consoleInput.value = shared.query;
    if (isReadOnly(shared.query)) await runConsole(false, true);
  }
  app.sharedApplied = true;
}

el("share-view").addEventListener("click", () => {
  const url = shareUrl();
  history.replaceState(null, "", url);
  const done = (): void => setStatus("link to this view copied — it is in the address bar too", "ready");
  // The clipboard needs a secure context and a focused page; the address
  // bar has the link either way.
  if (navigator.clipboard?.writeText) navigator.clipboard.writeText(url).then(done, done);
  else done();
});

// --- The store's cross-tab ownership ---------------------------------------------------
//
// The OPFS stores are exclusive: one tab of this app holds them at a time
// (store/lock.ts). The owner starts the app; a second tab shows the
// held-by-another-tab overlay, whose take-over button makes it the owner
// — the previous owner's worker is terminated and it reports the loss.

// Tracked from module scope so the flag never misses the event (the
// lock's grant callback runs after it may already have fired, and
// map.loaded() goes false again while basemap tiles stream).
let mapLoaded = false;
map.on("load", () => {
  mapLoaded = true;
  deck = new DeckLayers(map);
  layers.attachDeck(deck);
  morph = new Morph(map, deck);
  build.attach();
});

/** The store to open first: the `?store=` parameter, else the one this
 * browser had open last, else the committed default. */
function initialStore(): string {
  const asked = new URLSearchParams(location.search).get("store");
  const last = localStorage.getItem(LAST_STORE_KEY);
  for (const id of [asked, last]) {
    if (id && storeById(id)) return id;
  }
  return DEFAULT_STORE;
}

function startApp(): void {
  storeLockEl.hidden = true;
  const open = () => {
    storeSelectEl.disabled = false;
    const store = initialStore();
    // `?tour=<id>&step=<n>` opens a story at a step (its store with it);
    // `&embed=1` leaves only the story and the map, for a page that
    // frames the app.
    const params = new URLSearchParams(location.search);
    const tour = tourById(params.get("tour") ?? "");
    if (params.get("embed") === "1") {
      document.body.classList.add("embed");
      map.resize();
    }
    if (tour) {
      showTab("stories");
      const requested = Number(params.get("step"));
      const step = Number.isSafeInteger(requested) && requested > 0 ? requested - 1 : 0;
      void runTourStep(tour.id, Math.min(step, tour.steps.length - 1));
      return;
    }
    // The visitor's own store opens on the data tab; a curated one on
    // its stories. A link to a view (share.ts) opens on that view.
    const shared = decodeView(location.hash);
    showTab(shared ? "layers" : store === WORKSPACE ? "data" : "stories");
    void selectStore(store).then(() => {
      if (shared && currentStore === store) {
        applyView(shared).catch((e: unknown) => fail("opening the shared view", e));
      }
    });
  };
  if (mapLoaded) open();
  else map.once("load", open);
}

const ownership = {
  onReady: startApp,
  onHeld: () => {
    storeLockEl.hidden = false;
    setStatus("store held by another tab", "error");
  },
  onRelease: () => client.terminate(),
  onLost: () => {
    storeLockEl.hidden = true;
    setStatus("store lost — another tab took over; reload to use the app here", "error");
  },
};

storeTakeOverEl.addEventListener("click", () => {
  storeTakeOverEl.disabled = true;
  setStatus("taking over the store…");
  takeOverStore(ownership);
});

acquireStore(ownership);
