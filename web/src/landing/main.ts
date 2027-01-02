import { LANDING_EDGES } from "../store/queries";
import { PlaceGraph } from "./graph";
import { colors, decorate, kinds } from "./icons";
import { StreetMap, type MapStyle } from "./map";
import { controls } from "./controls";
import { locations } from "./location";
import { download } from "./ingest";
import { parcels } from "./parcels";
import { recipe } from "./recipe";
import { replay } from "./replay";
import type { Kind, Link, Place, Request, Result, Ring } from "./model";

const el = (id: string) => document.getElementById(id)!;

let request: AbortController | undefined;
const dialog = el("results") as HTMLDialogElement;
const inspector = el("inspector");
const status = el("status");
let selected: string | null = null;
let area: Ring;
let active: Awaited<ReturnType<typeof recipe>>;
let data: Result;
let serial = 0;
let worker: Worker | undefined;

const options = controls(() => run(area));
decorate();
replay(() => ({ plan: active, snapshot: data.snapshot! }));

function legend(nodes: Place[]) {
  const group = el("legend");
  group.replaceChildren();
  const visible = new Set(nodes.map((p) => p.kind));
  group.classList.toggle("compact", visible.size > 4);
  for (const [kind, name] of Object.entries(kinds)) {
    if (!visible.has(kind as Kind)) continue;
    const item = document.createElement("span");
    item.style.setProperty("--color", colors[kind as Kind]);
    item.textContent = name;
    group.append(item);
  }
}

function measure(edge: Link) {
  const value =
    edge.metres !== undefined
      ? edge.metres.toFixed(1) + " m"
      : edge.seconds !== undefined
        ? edge.seconds.toFixed(1) + " s"
        : "";
  return [
    edge.rank != null ? "#" + edge.rank : "",
    value,
    edge.area != null ? edge.area.toFixed(1) + " m²" : "",
    edge.fraction != null ? (edge.fraction * 100).toFixed(1) + "%" : "",
    edge.boundary != null ? edge.boundary.toFixed(1) + " m shared" : "",
  ]
    .filter(Boolean)
    .join(" · ");
}

const graph = new PlaceGraph(el("graph"), select, highlight, (ids) => map.highlightGroup(ids));
const map = new StreetMap(
  (ring) => {
    location.selected();
    run(ring);
  },
  select,
  highlight,
);
const basemap = el("basemap") as HTMLSelectElement;
basemap.onchange = () => map.setStyle(basemap.value as MapStyle);
const location = locations((lon, lat) => map.jump(lon, lat));

function highlight(id: string | null) {
  map.highlight(id ?? selected);
  graph.highlight(id ?? selected);
}

function placeButton(place: Place, text: string) {
  const button = document.createElement("button");
  button.textContent = place.name;
  button.style.setProperty("--color", colors[place.kind]);
  const value = document.createElement("span");
  value.textContent = text;
  button.append(value);
  button.onclick = () => {
    if (dialog.open) dialog.close();
    select(place.id);
  };
  return button;
}

function select(id: string | null) {
  const place = data?.nodes.find((p) => p.id === id);
  selected = place?.id ?? null;
  highlight(selected);
  inspector.hidden = !place;
  if (!place) return;
  graph.reveal(place.id);
  inspector.querySelector("h3")!.textContent = place.name;
  const attributes = el("attributes");
  attributes.textContent = Object.entries(place.properties ?? {})
    .map(([k, v]) => k.replaceAll("_", " ").replace(/[A-Z]/g, (c) => " " + c.toLowerCase()) + " · " + String(v).replaceAll("_", " "))
    .join("  /  ");
  attributes.hidden = !attributes.textContent;
  const nearby = el("nearby");
  nearby.replaceChildren();
  const index = new Map(data.nodes.map((n) => [n.id, n]));
  for (const e of data.edges) {
    if (e.from !== id && e.to !== id) continue;
    const other = index.get(e.from === id ? e.to : e.from)!;
    const label = [e.type, measure(e)].filter(Boolean).join(" · ");
    const item = placeButton(other, (e.from === id ? "→ " : "← ") + label);
    if (e.name) item.title = e.name;
    nearby.append(item);
  }
  if (!nearby.childElementCount) nearby.textContent = "No connections for this feature.";
}

function releases({ release, parcels, parcelRelease }: typeof active) {
  return "Overture " + release + (parcels.length ? ", parcels " + parcelRelease : "");
}

async function run(ring: Ring) {
  select(null);
  area = ring;
  const id = ++serial;
  request?.abort();
  const controller = (request = new AbortController());
  const settings = options.read();
  const progress = (message: string) => {
    if (id === serial) {
      status.hidden = false;
      status.textContent = message;
    }
  };
  for (const key of ["view", "show-code"]) el(key).setAttribute("disabled", "");
  el("stats").hidden = el("notice").hidden = true;
  options.counts(new Map());
  el("engine").hidden = true;
  el("release").textContent = "";
  legend([]);
  progress("Fetching live data…");
  if (data) {
    graph.draw([], []);
    map.show([]);
  }
  try {
    if (!worker) {
      worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
      worker.onmessage = ({ data }: MessageEvent<Result>) => receive(data);
      worker.onerror = () => {
        worker?.terminate();
        worker = undefined;
        receive({
          id: serial,
          nodes: [],
          edges: [],
          ms: 0,
          error: "Could not start the Relate worker.",
        });
      };
    }
    const overture = settings.layers.filter((label) => label !== "Parcel");
    const input = await download(ring, overture, controller.signal, progress);
    if (settings.layers.includes("Parcel")) {
      progress("Downloading parcels…");
      Object.assign(input, await parcels(ring, controller.signal));
    }
    if (id !== serial) return;
    progress("Building graph in Relate WASM…");
    const plan = (active = recipe(ring, settings, input));
    options.counts(plan.counts, plan.available);
    options.endpoints(plan.choices);
    el("release").textContent = releases(plan) + ".";
    worker.postMessage({ id, steps: plan.steps } satisfies Request);
  } catch (error) {
    if (id === serial)
      receive({
        id,
        nodes: [],
        edges: [],
        ms: 0,
        error: error instanceof Error ? error.message : String(error),
      });
  }
}

function receive(result: Result) {
  if (result.id !== serial) return;
  data = result;
  const { nodes, edges, ms, error } = data;
  status.hidden = Boolean(nodes.length);
  legend(nodes);
  if (error) {
    el("engine").hidden = true;
    status.textContent =
      error.length < 200
        ? error
        : "Couldn’t load this area. Check your connection or draw a smaller area.";
    console.error(error);
    const retry = document.createElement("button");
    retry.textContent = "Try again";
    retry.onclick = () => run(area);
    status.append(retry);
    return;
  }
  if (!nodes.length)
    status.textContent = "No matching features here. Try another layer or draw a larger area.";
  const loaded = [...active.counts.values()].reduce((a, b) => a + b, 0);
  const total = [...active.available.values()].reduce((a, b) => a + b, 0);
  el("engine").title =
    releases(active) + " · " + loaded + " of " + total + " matching features loaded";
  el("engine").textContent = loaded < total ? loaded + " of " + total + " loaded" : "Relate WASM";
  if (active.settings.layers.includes("Parcel") && !active.parcels.length) {
    const visit = document.createElement("button");
    visit.textContent = "Go to Madison, WI";
    visit.onclick = location.parcels;
    if (!nodes.length) {
      status.textContent = active.notes.join(" ") + " ";
      status.append(visit);
    }
  }
  if (nodes.length && active.notes.length) {
    el("notice").textContent = active.notes.join(" ");
    el("notice").hidden = false;
  }
  graph.draw(nodes, edges);
  map.show(nodes, edges);
  el("engine").hidden = false;
  for (const [id, text] of [
    ["nodes", nodes.length + (nodes.length === 1 ? " node" : " nodes")],
    ["edges", edges.length + (edges.length === 1 ? " relationship" : " relationships")],
    ["timer", ms + " ms"],
  ]) {
    const value = document.createElement("span");
    value.textContent = text;
    el(id).querySelector("span")?.remove();
    el(id).append(value);
  }
  el("view").removeAttribute("disabled");
  el("show-code").removeAttribute("disabled");
  el("stats").hidden = false;
}

el("view").onclick = () => {
  const { nodes, edges } = data;
  const types = new Map<string, number>();
  for (const edge of edges) types.set(edge.type, 1 + (types.get(edge.type) ?? 0));
  const breakdown = [...types].map(([type, n]) => n + " " + type).join(", ");
  el("summary").textContent = nodes.length
    ? releases(active) +
      ". " +
      [...active.counts]
        .map(([key, n]) => key + " (" + n + " of " + active.available.get(key) + ")")
        .join(", ") +
      ". Relate WASM returned " +
      nodes.length +
      " nodes. " +
      (edges.length
        ? "The query found " + breakdown + "."
        : "The selected settings produced no relationships.")
    : "No matching records. Try a larger area.";
  el("cypher").textContent = LANDING_EDGES;
  const rows = el("rows");
  const names = new Map(nodes.map((node) => [node.id, node.name]));
  rows.replaceChildren();
  for (const edge of edges) {
    const row = document.createElement("tr");
    row.insertCell().textContent = names.get(edge.from)!;
    row.insertCell().textContent = names.get(edge.to)!;
    row.insertCell().textContent = edge.type;
    row.insertCell().textContent = measure(edge) || edge.name || "—";
    rows.append(row);
  }
  const details = dialog.querySelector("details")!;
  details.open = false;
  details.hidden = !edges.length;
  const list = el("list");
  list.replaceChildren();
  const degree = new Map<string, number>();
  for (const { from, to } of edges) {
    for (const key of new Set([from, to])) degree.set(key, 1 + (degree.get(key) ?? 0));
  }
  for (const node of nodes) {
    const count = degree.get(node.id) ?? 0;
    list.append(placeButton(node, count + (count === 1 ? " link" : " links")));
  }
  if (!nodes.length) list.textContent = "No features in this selection.";
  dialog.showModal();
  dialog.scrollTop = 0;
};
for (const [id, url] of Object.entries({
  cdla: new URL("./CDLA-Permissive-2.0.txt", import.meta.url),
  apache: new URL("./credits/Apache-2.0.txt", import.meta.url),
  noticeFile: new URL("./credits/Foursquare-NOTICE.txt", import.meta.url),
  providers: new URL("./credits/providers.txt", import.meta.url),
  addressFile: new URL("./credits/addresses.txt", import.meta.url),
}))
  (el(id) as HTMLAnchorElement).href = url.href;

el("sources").onclick = () => (el("about") as HTMLDialogElement).showModal();
el("dismiss").onclick = () => select(null);
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") select(null);
});
el("fit").onclick = () => graph.fit();
el("larger").onclick = () => graph.zoom(1);
el("smaller").onclick = () => graph.zoom(-1);
el("full").hidden = !document.fullscreenEnabled;
el("full").onclick = () =>
  document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen();
document.onfullscreenchange = () => {
  el("full").title = document.fullscreenElement ? "Exit full screen" : "Full screen";
  el("full").setAttribute("aria-label", el("full").title);
};
el("reset").onclick = () => {
  basemap.value = "paper";
  map.setStyle("paper");
  graph.reset();
  options.reset();
  location.reset();
};
location.reset();
