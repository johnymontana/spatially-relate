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
  GRAPH_NODES,
  GRAPH_RELS,
  INVENTORY_NODES,
  INVENTORY_RELS,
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
import { TimeView } from "./time";
import { Agent, loadWebLlm, modelChoices, type ChatModel, type Step } from "./agent";
import { buildScale, legend, styleProps } from "./scale";
import { Sketch, showArea, type Area } from "./sketch";
import { GraphView, type GraphNode, type GraphRelationship } from "./graph";
import { DEFAULT_STORE, STORES, WORKSPACE, storeById } from "./registry";
import { TOURS, tourById, type Tour, type TourStep } from "./tours";

/** The eight local input kinds, by file extension (the bridge's
 * `format` names). `.shx`/`.dbf`/`.prj` travel as shapefile sidecars. */
const FORMATS: Record<string, string> = {
  geojson: "geojson",
  json: "geojson",
  csv: "csv",
  shp: "shapefile",
  fgb: "flatgeobuf",
  parquet: "geoparquet",
  gpx: "gpx",
  pbf: "osm",
  zip: "gtfs",
};
const SIDECAR_EXTS = new Set(["shx", "dbf", "prj", "cpg"]);

/** The graph view draws at most this many nodes and relationships. */
const GRAPH_NODE_CAP = 1500;
const GRAPH_REL_CAP = 4000;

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
  /** The open store's local frames, each with where it is drawn. */
  frames: [] as Placement[],
  /** True while the store is drawn as floor plans, with no basemap. */
  planMode: false,
  /** The Build tab, for tests. */
  build,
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

client.onProgress = (part, done, total) => setProgress(part, done, total);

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
  for (const tab of tabEls) {
    tab.setAttribute("aria-selected", String(tab.dataset.tab === name));
  }
  for (const pane of paneEls) pane.hidden = pane.dataset.pane !== name;
}
for (const tab of tabEls) {
  tab.addEventListener("click", () => showTab(tab.dataset.tab!));
}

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
const loadedParts = new Set<string>();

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

function megabytes(bytes: number): string {
  return `${(bytes / 1e6).toFixed(bytes < 1e6 ? 2 : 1)} MB`;
}

/** The top bar's store line: how much is in the store, and how much of
 * its pack that is. */
function updateStoreMeta(nodes: number): void {
  let text = `${nodes.toLocaleString()} nodes`;
  loadAllEl.hidden = true;
  if (manifest) {
    const rest = manifest.parts.filter((p) => !loadedParts.has(p.id));
    if (rest.length > 0) {
      text += ` · ${manifest.parts.length - rest.length} of ${manifest.parts.length} parts loaded`;
      loadAllEl.hidden = false;
      loadAllEl.textContent = `Load the rest (${megabytes(rest.reduce((n, p) => n + p.bytes, 0))})`;
    }
  }
  storeMetaEl.textContent = text;
}

/** Load whatever of `names` — labels, relationship types, part ids — the
 * pack has and the store does not hold yet (a relationship part brings
 * its endpoints' node parts). Returns how many parts it loaded. */
async function ensureLoaded(names: Iterable<string>, store = currentStore): Promise<number> {
  if (!manifest || !store) return 0;
  const parts = resolveParts(manifest, names).filter((p) => !loadedParts.has(p.id));
  if (parts.length === 0) return 0;
  const mine = generation;
  const what = parts.length > 4 ? `${parts.length} parts` : parts.map((p) => p.id.slice(2)).join(", ");
  setStatus(`loading ${what} (${megabytes(parts.reduce((n, p) => n + p.bytes, 0))})…`);
  try {
    const result = await client.loadParts(store, packBase, parts);
    if (mine !== generation) return 0;
    for (const p of parts) loadedParts.add(p.id);
    updateStoreMeta(result.nodes);
    return result.loaded.length;
  } finally {
    loadRowEl.hidden = true;
  }
}

loadAllEl.addEventListener("click", async () => {
  if (!manifest) return;
  loadAllEl.disabled = true;
  try {
    await ensureLoaded(manifest.parts.map((p) => p.id));
    setStatus(`${currentStore}: everything is loaded`, "ready");
  } catch (e) {
    fail("loading the store", e);
  } finally {
    loadAllEl.disabled = false;
  }
});

/** The pack a store was last loaded from, so a rebuilt pack replaces
 * what an earlier one left in the browser. */
function packFingerprint(m: PackManifest): string {
  return `${m.format}:${m.nodes}:${m.relationships}:${m.bytes}`;
}

async function selectStore(id: string): Promise<void> {
  const spec = storeById(id);
  if (!spec) return;
  const mine = ++generation;
  storeSelectEl.value = id;
  storeBlurbEl.textContent = spec.blurb;
  storeMetaEl.textContent = "";
  loadAllEl.hidden = true;
  consoleRunEl.disabled = true;
  currentStore = null;
  app.currentStore = null;
  manifest = null;
  loadedParts.clear();
  closeGraphView();
  closeInspector();
  closeMorph();
  layers.clear();
  frames = new Frames();
  planMode = false;
  setPlans(map, [], false);
  document.body.classList.remove("plan");
  app.frames = [];
  app.planMode = false;
  openStyles.clear();
  build.reset();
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
        await client.reset();
      }
      localStorage.setItem(fingerprintKey, packFingerprint(found));
      manifest = found;
      packBase = new URL(`stores/${id}/`, document.baseURI).href;
      // A reopened store: which parts did earlier visits load?
      if (opened.loaded) {
        const held = partsHeld(
          found,
          (await client.rows(INVENTORY_NODES)) as never,
          (await client.rows(INVENTORY_RELS)) as never,
        );
        if (mine !== generation) return;
        for (const part of held) loadedParts.add(part);
      }
      const initial =
        found.bytes <= SMALL_PACK_BYTES || !spec.initial
          ? found.parts.map((p) => p.id)
          : spec.initial;
      const loaded = await ensureLoaded(initial, id);
      if (mine !== generation) return;
      // Whatever was asked for is in the store now, loaded or found there.
      for (const p of resolveParts(found, initial)) loadedParts.add(p.id);
      nodes = Number((await client.rows("MATCH (n) RETURN count(n) AS n"))[0]?.n ?? 0);
      how =
        loaded > 0
          ? `${id}: loaded ${loaded} parts (${nodes.toLocaleString()} nodes)`
          : `${id}: ${nodes.toLocaleString()} nodes (persisted store)`;
    }
    if (mine !== generation) return;
    currentStore = id;
    localStorage.setItem(LAST_STORE_KEY, id);
    consoleRunEl.disabled = false;
    updateStoreMeta(nodes);
    // The workspace has no home view: fit to whatever it holds.
    await refreshLayers(spec.kind === "workspace");
    if (mine !== generation) return;
    // The tests' handle says the store is open once its layers are listed.
    app.currentStore = id;
    setStatus(`ready — ${how}`, "ready");
  } catch (e) {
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
  renderLayerLists();
  build.refreshLabels();
  build.syncNetwork();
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
    layers.setVisible(layer.id, box.checked);
    // A layer that started hidden is read the first time it is shown.
    if (box.checked && layer.count === 0 && (storeCounts.get(layer.id) ?? 0) > 0) {
      setStatus(`reading ${layer.name}…`);
      loadLayer(layer)
        .then(() => {
          setStatus(`${layer.name}: ${layer.count.toLocaleString()} on the map`, "ready");
          if (openStyles.has(layer.id)) renderLayerLists();
        })
        .catch((e) => fail(`reading ${layer.name}`, e));
    }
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
}

// --- Queries -------------------------------------------------------------------

/** Run a statement against the open store, first loading the pack parts
 * its labels and relationship types name. */
async function runQuery(cypher: string): Promise<QueryResult> {
  await ensureLoaded(namesInQuery(cypher));
  return client.query(cypher);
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
  if (activeTour !== tour) showTour(tour);
  activeStep = step;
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
  await directView(s);
  const { envelope, elapsedMs } = await runQuery(s.query);
  // What goes on the map: the highlight's rows when the step has one
  // (its own query often returns counts, which draw nothing).
  const drawn = s.highlight ? (await runQuery(s.highlight)).envelope : envelope;
  paintResults(drawn, !s.view);
  renderEnvelope(envelope, elapsedMs);
  await runTool(s);
  setStatus(`${tour.title}: step ${step + 1} of ${tour.steps.length}`, "ready");
  return envelope;
}

/** A step's view directives: close the previous step's tool, move the
 * camera, switch layers on (reading them) and off, and style them. */
async function directView(s: TourStep): Promise<void> {
  closeMorph();
  timeView.hide();
  build.clear();
  if (s.view) {
    map.easeTo({
      center: tourPosition(s.view.center),
      zoom: s.view.zoom,
      pitch: s.view.pitch ?? 0,
      bearing: s.view.bearing ?? 0,
      duration: 1200,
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
    if (s.view) await new Promise((resolve) => map.once("moveend", resolve));
    await openMorph();
    if (!morphEl.hidden) el("morph-play").click();
  } else if (tool.kind === "reach") {
    await build.reachAt(tourPosition(tool.at), tool);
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

function renderEnvelope(env: Envelope, elapsedMs?: number): void {
  if (env.error) {
    showError(consoleResultsEl, env.error);
    consoleStatsEl.textContent = "";
    return;
  }
  consoleResultsEl.textContent = "";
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

async function runConsole(): Promise<void> {
  try {
    const loaded = await ensureLoaded(namesInQuery(consoleInput.value));
    const { envelope, elapsedMs } = await client.query(consoleInput.value);
    paintResults(envelope);
    renderEnvelope(envelope, elapsedMs);
    if (loaded > 0) setStatus(`loaded ${loaded} parts for this query`, "ready");
    // A write may have changed what the store can draw.
    const wrote = Object.values(envelope.stats ?? {}).some((n) => n !== 0);
    if (wrote && !envelope.error) await refreshLayers(false, true);
  } catch (e) {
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

function closeInspector(): void {
  setSelection(map, []);
  deck?.clear("expand:");
  inspectorEl.textContent = "";
  const empty = document.createElement("p");
  empty.className = "inspector-empty";
  empty.textContent = INSPECTOR_EMPTY;
  inspectorEl.appendChild(empty);
}

function inspectorShell(title: string): void {
  inspectorEl.textContent = "";
  const head = document.createElement("div");
  head.className = "inspector-head";
  const name = document.createElement("span");
  name.className = "inspector-label";
  name.textContent = title;
  const close = document.createElement("button");
  close.id = "inspector-close";
  close.title = "close the inspector";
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
  const { envelope } = await client.query(nodeByKey(label), { key });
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
  const rows = await client.rows(neighbours(label), { key, limit: NEIGHBOUR_CAP });
  if (rows.length === 0) return;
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
  if (sketch.active() || build.wantsClick()) return;
  setCursor(map, layers.featureAt(e.point) ? "pointer" : "");
});
map.on("click", (e) => {
  if (sketch.active()) return;
  // A Build tool waiting for a point takes the click.
  if (build.wantsClick()) {
    build.click(e.lngLat);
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
  query: (cypher) => runQuery(cypher),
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

// --- The graph view ----------------------------------------------------------------
//
// The store's nodes and relationships on an NVL canvas, over the map. A
// node click opens the same inspector as a map click; leaving the view
// destroys the NVL instance and its interaction handlers.

let graphView: GraphView | null = null;

async function openGraphView(): Promise<void> {
  const nodeRows = await client.rows(GRAPH_NODES, { limit: GRAPH_NODE_CAP });
  const relRows = await client.rows(GRAPH_RELS, { limit: GRAPH_REL_CAP });
  const nodes: GraphNode[] = nodeRows.map((row) => {
    const label = String(row.label ?? "");
    const key = String(row.key ?? "");
    const name = typeof row.name === "string" ? row.name : "";
    return { id: String(row.id), label, key, caption: name || `:${label} ${key}` };
  });
  const known = new Set(nodes.map((n) => n.id));
  const rels: GraphRelationship[] = relRows
    .map((row) => ({
      id: `r${row.id}`,
      from: String(row.from),
      to: String(row.to),
      type: String(row.type ?? "RELATES_TO"),
    }))
    .filter((r) => known.has(r.from) && known.has(r.to));

  graphViewEl.hidden = false;
  graphView = new GraphView(graphViewEl, nodes, rels, (node) =>
    openInspector(node.label, node.key).catch((err: unknown) => fail("inspect", err)),
  );
  app.graphNodeCount = nodes.length;
  app.graphNodeLabels = nodes.map((n) => n.label);
  graphToggleEl.textContent = "Close graph view";
  const capped = nodeRows.length === GRAPH_NODE_CAP ? ` (the first ${GRAPH_NODE_CAP})` : "";
  setStatus(`graph view: ${nodes.length} nodes${capped}, ${rels.length} relationships`, "ready");
}

function closeGraphView(): void {
  // The handlers first, then the NVL instance (see GraphView.destroy).
  graphView?.destroy();
  graphView = null;
  graphViewEl.hidden = true;
  graphViewEl.textContent = "";
  app.graphNodeCount = 0;
  app.graphNodeLabels = [];
  graphToggleEl.textContent = "Graph view";
}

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
globeEl.addEventListener("click", () => {
  const on = globeEl.getAttribute("aria-pressed") !== "true";
  globeEl.setAttribute("aria-pressed", String(on));
  map.setProjection({ type: on ? "globe" : "mercator" });
});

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
  setStatus(`importing ${primary.name}…`);
  try {
    const bytes = new Uint8Array(await primary.arrayBuffer());
    await landed(primary.name, await client.importFile(format, bytes, sidecars, primary.name));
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
  setStatus(`importing Overture ${theme} (${release})…`);
  try {
    const summary = await client.importOverture(theme, release, area.bbox, area.polygon);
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
      const step = Math.max(1, Number(params.get("step") ?? 1)) - 1;
      void runTourStep(tour.id, Math.min(step, tour.steps.length - 1));
      return;
    }
    // The visitor's own store opens on the data tab; a curated one on
    // its stories.
    showTab(store === WORKSPACE ? "data" : "stories");
    void selectStore(store);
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
