import { GraphView } from "../graph";
import { backdrop, captions } from "./map";
import { graphOf, summary, type Result } from "./result";

const examples = {
  zoning: {
    question: "Which zone contains each building?",
    hint: "Change 6 to 10 to keep only the taller buildings. Each arrow points into a zone.",
    query: `MATCH (b:Building)-[r:WITHIN]->(z:Zone)
WHERE b.floors >= 6
RETURN b, r, z, b.floors AS floors
ORDER BY floors DESC`,
  },
  counts: {
    question: "How many links are stored for three nearby pairs?",
    hint: "Try removing the arrowhead. The same link appears in both directions. $poi is bound to Powell's City of Books.",
    query: `MATCH (a:Poi)-[r:NEAR]->(b:Poi)
RETURN a, r, b, round(r.distanceM) AS metres
ORDER BY metres`,
  },
  streets: {
    question: "Which one-way streets can drivers use?",
    hint: "Replace s.car with s.bike to compare access along the same one-way streets.",
    query: `MATCH (a:Junction)-[s:SEGMENT]->(b:Junction)
WHERE s.car AND s.oneway
RETURN a, s, b, s.name AS street, round(s.lengthM) AS metres
ORDER BY metres DESC`,
  },
  transit: {
    question: "How long does a rider wait for the bus?",
    hint: "The rider arrives at 07:59. Add p.arriveS to RETURN to see the arrival time in seconds after midnight.",
    query: `MATCH (a:Stop)-[r:NEXT_STOP]->(b:Stop),
      (p:RoutePath {mode: 'transit'})
WHERE a.key = p.originKey AND b.key = p.destKey
RETURN a, r, b, r.medianSeconds AS ride,
       p.costS - r.medianSeconds AS wait`,
  },
  warehouse: {
    question: "Which charger is closest to each shelf?",
    hint: "Lower the stock threshold to 30. Distance is measured in a straight line across the floor.",
    query: `MATCH (s:Shelf)-[r:NEAREST]->(c:Charger)
WHERE s.units >= 35
RETURN s, r, c, s.units AS stock,
       round(point.distance(s.loc, c.loc), 1) AS metres
ORDER BY metres`,
  },
  divisions: {
    question: "How do neighborhoods roll up to a country?",
    hint: "Add WHERE child.subtype = 'locality' before RETURN. One parent is a stub without a location.",
    query: `MATCH (child:Division)-[r:PART_OF]->(parent:Division)
RETURN child, r, parent, child.subtype AS level
ORDER BY level`,
  },
};
type Example = keyof typeof examples;
const root = document.querySelector<HTMLElement>("#spatial-lab")!;
const find = <T extends Element = HTMLElement>(selector: string) => root.querySelector<T>(selector)!;
const button = (name: string) => find<HTMLButtonElement>('[data-action="' + name + '"]');
const editor = find<HTMLTextAreaElement>("textarea");
const parameters = find<HTMLInputElement>("#lab-params");
const picker = find<HTMLSelectElement>(".lab-picker select");
const status = find('[role="status"]');
const canvas = find(".lab-canvas");
const stage = find(".lab-stage");
const layer = find<SVGSVGElement>(".lab-map");
const tools = find(".lab-tools");
const legend = find(".lab-legend");
const inspector = find(".lab-inspector");
const tabs = root.querySelectorAll<HTMLButtonElement>("[data-example]");
let worker: Worker | undefined;
let active: Example;
let view: GraphView | undefined;
let graph: ReturnType<typeof graphOf>;
let useCoordinates = true;

function draw() {
  view?.destroy();
  view = undefined;
  canvas.replaceChildren();
  inspector.textContent = "";
  const { nodes, rels, frame, missing } = graph;
  const pinned = !!frame && useCoordinates;
  const showMap = pinned && (frame === "Warehouse" || frame === "WGS 84");
  layer.style.visibility = showMap && button("base").ariaPressed === "true" ? "visible" : "hidden";
  stage.dataset.frame = pinned ? frame : "";
  button("base").hidden = !showMap;
  find(".lab-credit").hidden = layer.style.visibility === "hidden" || frame !== "WGS 84";
  button("coordinates").disabled = !frame;
  button("coordinates").ariaPressed = String(pinned);
  button("force").ariaPressed = String(!pinned);
  stage.hidden = tools.hidden = find(".lab-picker").hidden = nodes.length === 0;
  picker.replaceChildren(new Option("Select a feature", ""));
  for (const node of nodes) picker.add(new Option(node.label + " · " + node.caption + " · " + node.key, node.id));
  legend.replaceChildren();
  if (!nodes.length) {
    inspector.textContent = "Return whole nodes or paths to draw a graph. See the rows below.";
    return;
  }

  for (const [label, color] of new Map(nodes.map(n => [n.label, n.color]))) {
    const key = document.createElement("span");
    key.style.setProperty("--color", color!);
    key.textContent = label;
    legend.append(key);
  }
  const description = [...new Set(rels.map(r => r.type))].join(", ");
  legend.append([description, pinned ? (frame === "Warehouse" ? "Local metres" : frame) : "Force layout"]
    .filter(Boolean).join(" · "));
  inspector.textContent = missing ? "Return both endpoints to see every edge."
    : "Select a node to inspect its properties. Drag the background to pan.";
  const base = showMap ? backdrop(layer, frame, nodes) : undefined;
  const placeLabels = captions(find(".lab-labels"), nodes);
  function inspect(id: string) {
    picker.value = id;
    const selected = nodes.find(item => item.id === id);
    view?.setSelected(new Set(selected ? [id] : []));
    if (!selected) {
      inspector.textContent = "Select a feature to read its properties.";
      return;
    }
    inspector.textContent = selected.label + " · " + Object.entries(selected.props)
      .filter(([k]) => k !== "geom" && k !== "bbox")
      .map(([k, v]) => k + " = " + summary(v)).join(" · ");
  }
  picker.onchange = () => inspect(picker.value);
  view = new GraphView(canvas, nodes, rels, n => inspect(n.id), pinned, {
    bounds: base?.bounds,
    render(rendered, scale, x, y) {
      base?.render(scale, x, y);
      placeLabels(rendered, scale);
    },
  });
}

function display(result: Result) {
  const table = document.createElement("table");
  table.setAttribute("aria-label", "Cypher result rows");
  find(".lab-rows").replaceChildren(table);
  const header = table.createTHead().insertRow();
  for (const name of result.columns) {
    const th = document.createElement("th");
    th.textContent = name;
    header.append(th);
  }
  const body = table.createTBody();
  for (const row of result.rows) {
    const tr = body.insertRow();
    for (const name of result.columns) {
      const td = tr.insertCell();
      td.textContent = summary(row[name]);
      if (typeof row[name] === "object") td.title = JSON.stringify(row[name]);
    }
  }
  graph = graphOf(result.rows);
  const count = (n: number, what: string) => n + " " + what + (n === 1 ? "" : "s");
  status.textContent = [
    result.total == null ? result.rows.length + " rows shown · total unknown" :
    result.total > 100 ? "First 100 of " + result.total + " rows" : count(result.total, "row"),
    count(graph.nodes.length, "node"), count(graph.rels.length, "edge"), result.ms.toFixed(1) + " ms",
  ].join(" · ");
  find(".lab-results").hidden = false;
  draw();
  if (result.total === 0) inspector.textContent = "No rows returned. Change the filter or reset the example.";
}

function fail(message: string) {
  button("run").disabled = false;
  status.classList.add("lab-error");
  status.textContent = message;
  find(".lab-results").hidden = true;
}

function run() {
  if (button("run").disabled) return;
  if (!editor.value.trim()) return fail("Enter a Cypher statement or reset the example.");
  let params;
  try {
    params = JSON.parse(parameters.value);
    if (!params || typeof params !== "object" || Array.isArray(params)) throw Error();
  } catch {
    return fail("Parameters must be a JSON object. Use {} for no bindings.");
  }
  status.classList.remove("lab-error");
  status.textContent = worker ? "Running query…" : "Opening Relate and loading the sample in WebAssembly…";
  button("run").disabled = true;
  if (!worker) {
    worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
    worker.onerror = event => fail(event.message || "Worker failed. Reset the example to retry.");
    worker.onmessage = ({ data }) => {
      button("run").disabled = false;
      if (data.error) return fail(data.error);
      display(data);
    };
  }
  worker.postMessage({ base: new URL("./fixtures/", document.baseURI).href, example: active, query: editor.value, params });
}

function start(id: Example) {
  worker?.terminate();
  worker = undefined;
  view?.destroy();
  view = undefined;
  find(".lab-results").hidden = true;
  active = id;
  useCoordinates = id !== "divisions";
  for (const tab of tabs) tab.ariaPressed = String(tab.dataset.example === id);
  find(".lab-question").textContent = examples[id].question;
  find(".lab-hint").textContent = examples[id].hint;
  editor.value = examples[id].query;
  parameters.value = JSON.stringify(id === "counts" ? {poi:"Powell's City of Books"} : {});
  find(".lab-storage").textContent = `Sample · ${id} · in memory · recipe v1 · whole sample after loading. ` +
    "The starter runs automatically. Run permits writes. Reset, reload or switching samples discards edits here. Saved map projects are separate. Table and graph use the first 100 rows.";
  button("run").disabled = false;
  button("base").ariaPressed = "true";
  run();
}

for (const tab of tabs) {
  tab.onclick = () => {
    const id = tab.dataset.example as Example;
    history.replaceState(null, "", "#" + id);
    start(id);
  };
}
button("run").onclick = run;
button("reset").onclick = () => start(active);
button("coordinates").onclick = () => { useCoordinates = true; draw(); };
button("force").onclick = () => { useCoordinates = false; draw(); };
button("base").onclick = () => {
  const visible = button("base").ariaPressed !== "true";
  button("base").ariaPressed = String(visible);
  layer.style.visibility = visible ? "visible" : "hidden";
  find(".lab-credit").hidden = !visible || graph.frame !== "WGS 84";
};
button("in").onclick = () => view?.zoom(1.3);
button("out").onclick = () => view?.zoom(1 / 1.3);
button("fit").onclick = () => view?.fit();
editor.onkeydown = event => {
  if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
    event.preventDefault();
    run();
  }
};
new ResizeObserver(() => {
  if (stage.clientWidth) view?.fit();
}).observe(stage);

function fromHash() {
  const id = location.hash.slice(1) as Example;
  if (Object.hasOwn(examples, id)) {
    start(id);
    root.scrollIntoView({ block: "start" });
  } else if (!active) start("zoning");
}
window.addEventListener("hashchange", fromHash);
fromHash();
