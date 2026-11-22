/** The page: the map, drag-and-drop import through the bridge, the run
 * summary panel, the Cypher console and the export buttons. All store
 * work happens in the dedicated worker (see worker.ts / bridge.ts). */

import { Bridge, type Envelope, type RunSummary } from "./bridge";
import {
  createMap,
  setFeatures,
  fitToFeatures,
  setVisibleLabels,
  showArea,
  setBasemapUrl,
  setBasemapFile,
  featureAt,
  setSelectedFeature,
  Sketch,
  type Area,
} from "./map";
import { GraphView, type GraphNode, type GraphRelationship } from "./graph";
import { acquireStore, takeOverStore } from "./store";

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

const statusEl = document.getElementById("status")!;
const summaryEl = document.getElementById("summary")!;
const layerListEl = document.getElementById("layer-list")!;
const mapCoordsEl = document.getElementById("map-coords")!;
const dropzoneEl = document.getElementById("dropzone")!;
const fileInput = document.getElementById("file-input") as HTMLInputElement;
const consoleInput = document.getElementById(
  "console-input",
) as HTMLTextAreaElement;
const consoleRunEl = document.getElementById("console-run")!;
const consoleResultsEl = document.getElementById("console-results")!;
const overtureThemeEl = document.getElementById(
  "overture-theme",
) as HTMLSelectElement;
const overtureReleaseEl = document.getElementById(
  "overture-release",
) as HTMLSelectElement;
const overtureImportEl = document.getElementById("overture-import")!;
const drawBboxEl = document.getElementById("draw-bbox")!;
const drawPolygonEl = document.getElementById("draw-polygon")!;
const clearAreaEl = document.getElementById("clear-area")!;
const areaLabelEl = document.getElementById("area-label")!;
const inspectorEl = document.getElementById("inspector")!;
const searchInputEl = document.getElementById(
  "search-input",
) as HTMLInputElement;
const searchGoEl = document.getElementById("search-go")!;
const urlInputEl = document.getElementById("url-input") as HTMLInputElement;
const urlImportEl = document.getElementById("url-import")!;
const basemapUrlEl = document.getElementById("basemap-url") as HTMLInputElement;
const basemapUrlApplyEl = document.getElementById("basemap-url-apply")!;
const basemapFileEl = document.getElementById("basemap-file") as HTMLInputElement;
const basemapFileButtonEl = document.getElementById("basemap-file-button")!;
const graphToggleEl = document.getElementById("graph-toggle")!;
const graphViewEl = document.getElementById("graph-view")!;
const storeLockEl = document.getElementById("store-lock")!;
const storeTakeOverEl = document.getElementById(
  "store-take-over",
) as HTMLButtonElement;

const bridge = new Bridge();
const map = createMap(document.getElementById("map")!);

/** Small debug handle the browser tests (test/*.spec.ts) assert on:
 * the map, the feature count, the last run summary, a raw Cypher query
 * and the import-area setter (the drawn area, without drawing it on the
 * map). */
const app = {
  map,
  featureCount: 0,
  lastSummary: null as unknown,
  query: (cypher: string) => bridge.query(cypher),
  setArea: (next: Area | null) => setArea(next),
  graphNodeCount: 0,
  graphNodeLabels: [] as string[],
};
(window as unknown as { __app: typeof app }).__app = app;

function setStatus(text: string, kind: "" | "ready" | "error" = ""): void {
  statusEl.textContent = text;
  statusEl.className = kind;
}

/** The status bar's viewport readout: the map center and zoom, updated
 * as the map pans. */
function updateMapCoords(): void {
  const c = map.getCenter();
  mapCoordsEl.textContent = `${c.lat.toFixed(5)}, ${c.lng.toFixed(5)} · z ${map.getZoom().toFixed(2)}`;
}
map.on("move", updateMapCoords);
updateMapCoords();

function showSummary(summary: RunSummary): void {
  app.lastSummary = summary;
  summaryEl.textContent = JSON.stringify(summary, null, 2);
}

function importError(what: string, e: unknown): void {
  setStatus(`${what} failed: ${e instanceof Error ? e.message : e}`, "error");
}

// --- The import area: drawn on the map or from a place search -------------

const sketch = new Sketch(map);
let area: Area | null = null;

function setArea(next: Area | null): void {
  area = next;
  showArea(map, next);
  areaLabelEl.textContent = next
    ? `import area: ${next.label}`
    : "no import area — draw one on the map or search a place below";
}

drawBboxEl.addEventListener("click", () => {
  sketch.start("bbox", (a) => {
    setArea(a);
    if (a) setStatus(`import area set: ${a.label}`, "ready");
    else setStatus("draw cancelled");
  });
  setStatus("drag on the map to draw a bbox (Esc cancels)");
});

drawPolygonEl.addEventListener("click", () => {
  sketch.start("polygon", (a) => {
    setArea(a);
    if (a) setStatus(`import area set: ${a.label}`, "ready");
    else setStatus("draw cancelled");
  });
  setStatus("click vertices on the map; click the first to close (Esc cancels)");
});

clearAreaEl.addEventListener("click", () => {
  sketch.cancel();
  setArea(null);
  setStatus("import area cleared");
});

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") sketch.cancel();
});

// --- The feature inspector -------------------------------------------------
//
// A click on a rendered feature opens the panel's Inspector section: it
// highlights the feature on the map and reads the full stored node back
// through the store on its `key` — the map feature only carries the
// GeoJSON export's properties, the stored node has every column of the
// convention (geom, loc, bbox, …).

const INSPECTOR_EMPTY = "click a feature on the map to inspect it";

function closeInspector(): void {
  setSelectedFeature(map, null);
  inspectorEl.textContent = "";
  const empty = document.createElement("p");
  empty.className = "inspector-empty";
  empty.textContent = INSPECTOR_EMPTY;
  inspectorEl.appendChild(empty);
}

async function openInspector(label: string, key: string): Promise<void> {
  setSelectedFeature(map, key);
  inspectorEl.textContent = "";
  const head = document.createElement("div");
  head.className = "inspector-head";
  const name = document.createElement("span");
  name.className = "inspector-label";
  name.textContent = `:${label}`;
  const close = document.createElement("button");
  close.id = "inspector-close";
  close.title = "close the inspector";
  close.textContent = "✕";
  close.addEventListener("click", closeInspector);
  head.append(name, close);
  inspectorEl.appendChild(head);

  // The full stored node, matched on the convention's stable `key`
  // (identifiers backtick-quoted, the value a string literal).
  const env = await bridge.query(
    `MATCH (n:\`${label.replace(/`/g, "``")}\` {key: ${JSON.stringify(key)}}) ` +
      "RETURN labels(n) AS labels, properties(n) AS props LIMIT 1",
  );
  if (env.error) {
    const div = document.createElement("div");
    div.className = "error";
    div.textContent = env.error;
    inspectorEl.appendChild(div);
    return;
  }
  const props = env.rows[0]?.props as Record<string, unknown> | undefined;
  if (!props) {
    const div = document.createElement("div");
    div.className = "inspector-empty";
    div.textContent = "no stored node for this feature";
    inspectorEl.appendChild(div);
    return;
  }
  const table = document.createElement("table");
  for (const [prop, value] of Object.entries(props)) {
    const tr = document.createElement("tr");
    const td = document.createElement("td");
    td.textContent = prop;
    const tdValue = document.createElement("td");
    tdValue.textContent =
      value === null || value === undefined
        ? "null"
        : typeof value === "object"
          ? JSON.stringify(value)
          : String(value);
    tdValue.title = tdValue.textContent;
    tr.append(td, tdValue);
    table.appendChild(tr);
  }
  inspectorEl.appendChild(table);
}

// Hover: a pointer over a feature (the Sketch owns the cursor while a
// draw is active). Click: open the inspector for that feature.
map.on("mousemove", (e) => {
  if (sketch.active()) return;
  map.getCanvas().style.cursor = featureAt(map, e.point) ? "pointer" : "";
});
map.on("click", (e) => {
  if (sketch.active()) return;
  const hit = featureAt(map, e.point);
  const key = hit?.properties.key;
  const label = hit?.properties.label;
  if (typeof key === "string" && key && typeof label === "string") {
    openInspector(label, key).catch((err: unknown) =>
      importError("inspect", err),
    );
  }
});

// --- The graph view --------------------------------------------------------
//
// The store's nodes and relationships on an NVL canvas, over the map.
// A node click opens the same inspector as a map click (matched on the
// node's label + key); leaving the view destroys the NVL instance and
// its interaction handlers.

let graphView: GraphView | null = null;

async function openGraphView(): Promise<void> {
  // The nodes (label, key, a caption from the name when there is one)
  // and the relationships between them, as reads over the store.
  const nodeEnv = await bridge.query(
    "MATCH (n) RETURN labels(n)[0] AS label, n.key AS key, n.name AS name",
  );
  if (nodeEnv.error) throw new Error(nodeEnv.error);
  const relEnv = await bridge.query(
    "MATCH (a)-[r]->(b) RETURN labels(a)[0] AS fromLabel, a.key AS fromKey, " +
      "labels(b)[0] AS toLabel, b.key AS toKey, type(r) AS type",
  );
  if (relEnv.error) throw new Error(relEnv.error);

  // The id namespaces the key by its label (keys are only unique within
  // a label).
  const nodes: GraphNode[] = nodeEnv.rows.map((row) => {
    const label = String(row.label ?? "");
    const key = String(row.key ?? "");
    const name = typeof row.name === "string" ? row.name : "";
    return {
      id: `${label}:${key}`,
      label,
      key,
      caption: name || `:${label} ${key}`,
    };
  });
  const rels: GraphRelationship[] = relEnv.rows.map((row, i) => ({
    id: `rel-${i}`,
    from: `${row.fromLabel}:${row.fromKey}`,
    to: `${row.toLabel}:${row.toKey}`,
    type: String(row.type ?? "RELATES_TO"),
  }));

  graphViewEl.hidden = false;
  graphView = new GraphView(graphViewEl, nodes, rels, (node) =>
    openInspector(node.label, node.key).catch((err: unknown) =>
      importError("inspect", err),
    ),
  );
  app.graphNodeCount = nodes.length;
  app.graphNodeLabels = nodes.map((n) => n.label);
  graphToggleEl.textContent = "Close graph view";
  setStatus(
    `graph view: ${nodes.length} nodes, ${rels.length} relationships`,
    "ready",
  );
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
    importError("graph view", e);
  });
});

/** The Nominatim hit as it comes back. */
interface Place {
  display_name: string;
  boundingbox: [string, string, string, string]; // south, north, west, east
}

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
    setArea({
      bbox: `${west},${south},${east},${north}`,
      label: hits[0].display_name,
    });
    setStatus(`import area set: ${hits[0].display_name}`, "ready");
  } catch (e) {
    importError("search", e);
  }
}

searchGoEl.addEventListener("click", () => void searchPlace());
searchInputEl.addEventListener("keydown", (e) => {
  if (e.key === "Enter") void searchPlace();
});

// --- The basemap control --------------------------------------------------

basemapUrlApplyEl.addEventListener("click", () => {
  const raw = basemapUrlEl.value.trim();
  if (!raw) {
    setStatus("enter a pmtiles:// URL for the basemap", "error");
    return;
  }
  setStatus(`setting basemap ${raw}…`);
  setBasemapUrl(map, raw)
    .then(() => setStatus(`basemap set: ${raw}`, "ready"))
    .catch((e) => importError("basemap", e));
});

basemapFileButtonEl.addEventListener("click", () => basemapFileEl.click());
basemapFileEl.addEventListener("change", () => {
  const file = (basemapFileEl.files ?? [])[0];
  basemapFileEl.value = "";
  if (!file) return;
  setStatus(`setting basemap ${file.name}…`);
  setBasemapFile(map, file)
    .then(() => setStatus(`basemap set: ${file.name}`, "ready"))
    .catch((e) => importError("basemap", e));
});

// --- The remote imports ---------------------------------------------------

overtureImportEl.addEventListener("click", async () => {
  if (!area || (!area.bbox && !area.polygon)) {
    setStatus("no import area — draw a bbox or polygon, or search a place", "error");
    return;
  }
  const theme = overtureThemeEl.value;
  const release = overtureReleaseEl.value;
  setStatus(`importing Overture ${theme} (${release})…`);
  try {
    const summary = await bridge.importOverture(
      theme,
      release,
      area.bbox,
      area.polygon,
      undefined,
    );
    showSummary(summary);
    setStatus(`imported Overture ${theme}: ${summary.status}`, "ready");
    await refreshMap();
  } catch (e) {
    importError("Overture import", e);
  }
});

urlImportEl.addEventListener("click", async () => {
  const url = urlInputEl.value.trim();
  if (!url) {
    setStatus("enter a URL to import", "error");
    return;
  }
  // geo-import's rule: a remote read needs a bbox unless
  // allow-full-remote; pass the drawn area's bbox when there is one and
  // let a refusal surface as the error it is.
  const opts: Record<string, unknown> = {};
  if (area?.bbox) opts.bbox = area.bbox;
  const optsJson = Object.keys(opts).length > 0 ? JSON.stringify(opts) : undefined;
  sketch.cancel();
  setStatus(`importing ${url}…`);
  try {
    const summary = await bridge.importUrl(url, optsJson);
    showSummary(summary);
    setStatus(`imported ${url}: ${summary.status}`, "ready");
    await refreshMap();
  } catch (e) {
    importError("URL import", e);
  }
});

/** Labels of nodes carrying a geometry (`geom` WKT or a `loc` point). */
async function geometryLabels(): Promise<string[]> {
  const env = await bridge.query(
    "MATCH (n) WHERE n.geom IS NOT NULL OR n.loc IS NOT NULL " +
      "UNWIND labels(n) AS label RETURN DISTINCT label",
  );
  if (env.error) throw new Error(env.error);
  return env.rows.map((r) => r.label).filter((l): l is string => typeof l === "string");
}

let fitted = false;

/** The labels currently shown on the map (the layer panel's checked
 * boxes); `setVisibleLabels` applies it as the feature layers' filter. */
const visibleLabels = new Set<string>();

/** The layer panel: one checkbox per imported geometry label; unchecking
 * one hides that label's features on the map. */
function renderLayerList(
  labels: string[],
  counts: Map<string, number>,
): void {
  layerListEl.textContent = "";
  if (labels.length === 0) {
    const empty = document.createElement("div");
    empty.className = "layer-empty";
    empty.textContent = "no layers imported yet";
    layerListEl.appendChild(empty);
    return;
  }
  for (const label of labels) {
    const item = document.createElement("label");
    item.className = "layer-item";
    const box = document.createElement("input");
    box.type = "checkbox";
    box.checked = visibleLabels.has(label);
    box.addEventListener("change", () => {
      if (box.checked) visibleLabels.add(label);
      else visibleLabels.delete(label);
      setVisibleLabels(map, [...visibleLabels]);
    });
    const name = document.createElement("span");
    name.className = "layer-name";
    name.textContent = label;
    const count = document.createElement("span");
    count.className = "layer-count";
    count.textContent = String(counts.get(label) ?? 0);
    item.append(box, name, count);
    layerListEl.appendChild(item);
  }
}

/** Re-export every geometry-bearing label through the bridge and put the
 * merged FeatureCollection on the map, then refresh the layer panel. */
async function refreshMap(): Promise<void> {
  const labels = await geometryLabels();
  const features: GeoJSON.Feature[] = [];
  const counts = new Map<string, number>();
  for (const label of labels) {
    const text = await bridge.exportStore(
      JSON.stringify({ label, format: "geojson" }),
    );
    const fc = JSON.parse(text) as GeoJSON.FeatureCollection;
    counts.set(label, (fc.features ?? []).length);
    for (const f of fc.features ?? []) {
      f.properties = { ...f.properties, label };
      features.push(f);
    }
  }
  const merged: GeoJSON.FeatureCollection = {
    type: "FeatureCollection",
    features,
  };
  setFeatures(map, merged);
  app.featureCount = features.length;

  // The layer panel: track the labels that exist now (new ones shown,
  // gone ones dropped) and re-apply the visibility filter.
  for (const label of labels) visibleLabels.add(label);
  for (const label of [...visibleLabels]) {
    if (!labels.includes(label)) visibleLabels.delete(label);
  }
  setVisibleLabels(map, [...visibleLabels]);
  renderLayerList(labels, counts);

  if (features.length > 0 && !fitted) {
    fitted = true;
    fitToFeatures(map, merged);
  }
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
    const summary = await bridge.importFile(format, bytes, sidecars, primary.name);
    showSummary(summary);
    setStatus(`imported ${primary.name}: ${summary.status}`, "ready");
    await refreshMap();
  } catch (e) {
    importError("import", e);
  }
}

// Drag and drop onto the map (a dragenter/dragleave counter keeps the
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

// The same path via a file picker (and the smoke test's setInputFiles).
dropzoneEl.addEventListener("click", () => fileInput.click());
fileInput.addEventListener("change", () => {
  const files = Array.from(fileInput.files ?? []);
  fileInput.value = "";
  if (files.length > 0) void handleFiles(files);
});

function renderEnvelope(env: Envelope): void {
  consoleResultsEl.textContent = "";
  if (env.error) {
    const div = document.createElement("div");
    div.className = "error";
    div.textContent = env.error;
    consoleResultsEl.appendChild(div);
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
  const changed = Object.entries(env.stats ?? {}).filter(([, n]) => n !== 0);
  if (changed.length > 0) {
    const div = document.createElement("div");
    div.className = "stats";
    div.textContent = changed.map(([k, n]) => `${k}: ${n}`).join("  ");
    consoleResultsEl.appendChild(div);
  }
}

consoleRunEl.addEventListener("click", async () => {
  try {
    renderEnvelope(await bridge.query(consoleInput.value));
  } catch (e) {
    const div = document.createElement("div");
    div.className = "error";
    div.textContent = e instanceof Error ? e.message : String(e);
    consoleResultsEl.textContent = "";
    consoleResultsEl.appendChild(div);
  }
});

function download(name: string, text: string, type: string): void {
  const a = document.createElement("a");
  a.href = URL.createObjectURL(new Blob([text], { type }));
  a.download = name;
  a.click();
  URL.revokeObjectURL(a.href);
}

document.getElementById("export-geojson")!.addEventListener("click", async () => {
  try {
    const labels = await geometryLabels();
    if (labels.length === 0) {
      setStatus("nothing to export", "error");
      return;
    }
    const features: GeoJSON.Feature[] = [];
    for (const label of labels) {
      const text = await bridge.exportStore(
        JSON.stringify({ label, format: "geojson" }),
      );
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
    setStatus(`export failed: ${e instanceof Error ? e.message : e}`, "error");
  }
});

document.getElementById("export-csv")!.addEventListener("click", async () => {
  try {
    const labels = await geometryLabels();
    if (labels.length === 0) {
      setStatus("nothing to export", "error");
      return;
    }
    // geo-export reads one label at a time: one CSV per label.
    for (const label of labels) {
      const text = await bridge.exportStore(
        JSON.stringify({ label, format: "csv" }),
      );
      download(labels.length === 1 ? "export.csv" : `${label}.csv`, text, "text/csv");
    }
  } catch (e) {
    setStatus(`export failed: ${e instanceof Error ? e.message : e}`, "error");
  }
});

// --- The store's cross-tab ownership ---------------------------------------
//
// The OPFS store is exclusive: one tab of this app holds it at a time
// (see store.ts). The owner starts the app; a second tab shows the
// held-by-another-tab overlay, whose take-over button makes it the owner
// — the previous owner's worker is terminated and it reports the loss.

// Tracked from module scope so the flag never misses the event (the
// lock's grant callback runs after it may already have fired, and
// map.loaded() goes false again while basemap tiles stream).
let mapLoaded = false;
map.on("load", () => {
  mapLoaded = true;
});

/** Open the store and load the map, once the map's own load has fired. */
function startApp(): void {
  storeLockEl.hidden = true;
  const open = () =>
    bridge
      .ready()
      .then(() => {
        setStatus("ready — store: opfs://spatial-web-import", "ready");
        return refreshMap();
      })
      .catch((e) =>
        setStatus(`worker failed: ${e instanceof Error ? e.message : e}`, "error"),
      );
  if (mapLoaded) void open();
  else map.once("load", () => void open());
}

const ownership = {
  onReady: startApp,
  onHeld: () => {
    storeLockEl.hidden = false;
    setStatus("store held by another tab", "error");
  },
  onRelease: () => bridge.terminate(),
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
