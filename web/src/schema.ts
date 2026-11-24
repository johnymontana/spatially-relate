/** Three views of what a store is, beside the map:
 *
 * - **The schema as a graph** — its labels and relationship types with
 *   their counts, drawn as a small graph that is also the layer control:
 *   click a label or a relationship type to show or hide its layer.
 * - **How the store was built** — its own `GeoImportRun` records as a
 *   pipeline, in the order they ran: which package, on what, what it
 *   wrote. Click a run to see only the layers it names.
 * - **Containment as nesting** — a hierarchy the store holds as
 *   relationships (`(:Division)-[:PART_OF]->(:Division)`) as an icicle:
 *   each level a row, each box as wide as what it contains.
 *
 * Each function draws into an element it is given and reports clicks
 * through callbacks; none of them knows about the map. */

import {
  forceCollide,
  forceLink,
  forceManyBody,
  forceSimulation,
  forceX,
  forceY,
  type SimulationLinkDatum,
  type SimulationNodeDatum,
} from "d3-force";

const SVG = "http://www.w3.org/2000/svg";

function svg<K extends keyof SVGElementTagNameMap>(
  name: K,
  attrs: Record<string, string | number> = {},
): SVGElementTagNameMap[K] {
  const node = document.createElementNS(SVG, name);
  for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, String(v));
  return node;
}

// --- The schema ---------------------------------------------------------------

export interface SchemaNode {
  /** The label the node stands for (a set of labels' first). */
  label: string;
  /** Every label its nodes carry. */
  labels: string[];
  count: number;
}

export interface SchemaEdge {
  from: string;
  type: string;
  to: string;
  count: number;
}

export interface Schema {
  nodes: SchemaNode[];
  edges: SchemaEdge[];
}

/** The schema of a pack, from its manifest alone (nothing need be loaded). */
export function schemaOfPack(parts: Array<Record<string, unknown>>): Schema {
  const nodes: SchemaNode[] = [];
  const edges: SchemaEdge[] = [];
  for (const part of parts) {
    if (part.kind === "node") {
      const labels = (part.labels as string[]) ?? [];
      if (labels.length > 0) nodes.push({ label: labels[0], labels, count: Number(part.count) });
    } else if (typeof part.type === "string") {
      edges.push({
        from: String(part.from),
        type: part.type,
        to: String(part.to),
        count: Number(part.count),
      });
    }
  }
  return { nodes, edges };
}

/** The schema of a live store, from its two inventory reads
 * (`INVENTORY_NODES`, `INVENTORY_RELS` in `store/queries.ts`). */
export function schemaOfInventory(
  nodeRows: Array<Record<string, unknown>>,
  relRows: Array<Record<string, unknown>>,
): Schema {
  const first = (v: unknown): string => String((v as string[] | undefined)?.[0] ?? "");
  const nodes = new Map<string, SchemaNode>();
  for (const r of nodeRows) {
    const labels = (r.labels as string[]) ?? [];
    if (labels.length === 0) continue;
    const known = nodes.get(labels[0]);
    if (known) known.count += Number(r.n);
    else nodes.set(labels[0], { label: labels[0], labels, count: Number(r.n) });
  }
  const edges = new Map<string, SchemaEdge>();
  for (const r of relRows) {
    const e = { from: first(r.a), type: String(r.t), to: first(r.b), count: Number(r.n) };
    const id = `${e.from}|${e.type}|${e.to}`;
    const known = edges.get(id);
    if (known) known.count += e.count;
    else edges.set(id, e);
  }
  return { nodes: [...nodes.values()], edges: [...edges.values()] };
}

export interface SchemaState {
  /** The colour of a label's layer (undefined: it draws nothing). */
  color: (label: string) => string | undefined;
  /** Whether a layer (`n:<label>` or `r:<type>`) is shown. */
  shown: (id: string) => boolean;
  /** Whether a layer exists at all (a label with no geometry has none). */
  drawable: (id: string) => boolean;
  toggle: (id: string) => void;
}

interface Body extends SimulationNodeDatum {
  label: string;
  r: number;
}

const WIDTH = 316;
const HEIGHT = 270;

/** Where the schema's nodes sit: a force layout, the same for the same
 * schema (d3-force starts from a fixed arrangement, not a random one). */
function layout(schema: Schema): Map<string, Body> {
  const most = Math.max(1, ...schema.nodes.map((n) => n.count));
  const bodies: Body[] = schema.nodes.map((n) => ({
    label: n.label,
    r: 7 + 9 * Math.sqrt(Math.log1p(n.count) / Math.log1p(most)),
  }));
  const byLabel = new Map(bodies.map((b) => [b.label, b]));
  const links: Array<SimulationLinkDatum<Body>> = [];
  for (const e of schema.edges) {
    const [a, b] = [byLabel.get(e.from), byLabel.get(e.to)];
    if (a && b && a !== b) links.push({ source: a, target: b });
  }
  // Labels with a relationship to themselves carry a loop above them.
  const looped = new Set(schema.edges.filter((e) => e.from === e.to).map((e) => e.from));
  // Start on a circle (d3's own start is a spiral that depends on order
  // alone; this is as fixed, and nearer the answer for a small graph).
  bodies.forEach((b, i) => {
    const angle = (i / bodies.length) * 2 * Math.PI;
    b.x = WIDTH / 2 + 80 * Math.cos(angle);
    b.y = HEIGHT / 2 + 70 * Math.sin(angle);
  });
  const simulation = forceSimulation(bodies)
    .force("link", forceLink<Body, SimulationLinkDatum<Body>>(links).distance(92).strength(0.5))
    .force("charge", forceManyBody<Body>().strength(-150))
    .force("collide", forceCollide<Body>((b) => b.r + 26))
    // A gentle pull to the middle keeps a label with no relationships
    // from drifting to a corner.
    .force("x", forceX<Body>(WIDTH / 2).strength(0.07))
    .force("y", forceY<Body>(HEIGHT / 2).strength(0.09))
    .stop();
  for (let i = 0; i < 400; i++) simulation.tick();
  // Keep everything on the sheet, with room for captions and loops.
  for (const b of bodies) {
    b.x = Math.min(WIDTH - 46, Math.max(46, b.x ?? WIDTH / 2));
    b.y = Math.min(HEIGHT - 30, Math.max(looped.has(b.label) ? 58 : 22, b.y ?? HEIGHT / 2));
  }
  return byLabel;
}

/** Draw the schema into `target`. A label is a circle in its layer's
 * colour, a relationship type an arrow with its name; what is hidden on
 * the map is faint here. */
export function renderSchema(target: HTMLElement, schema: Schema, state: SchemaState): void {
  target.textContent = "";
  if (schema.nodes.length === 0) {
    const empty = document.createElement("div");
    empty.className = "layer-empty";
    empty.textContent = "this store is empty";
    target.appendChild(empty);
    return;
  }
  const at = layout(schema);
  const root = svg("svg", {
    viewBox: `0 0 ${WIDTH} ${HEIGHT}`,
    class: "schema-graph",
    role: "img",
    "aria-label": "the store's labels and relationship types",
  });
  const defs = svg("defs");
  const marker = svg("marker", {
    id: "schema-arrow",
    viewBox: "0 0 10 10",
    refX: 9,
    refY: 5,
    // In the drawing's own units: an arrowhead does not grow with the
    // width of the line it ends.
    markerUnits: "userSpaceOnUse",
    markerWidth: 8,
    markerHeight: 8,
    orient: "auto-start-reverse",
  });
  marker.appendChild(svg("path", { d: "M0,0 L10,5 L0,10 z", fill: "currentColor" }));
  defs.appendChild(marker);
  root.appendChild(defs);

  const mostRels = Math.max(1, ...schema.edges.map((e) => e.count));
  // Several types between one pair of labels fan out as separate curves.
  const lanes = new Map<string, number>();
  for (const e of schema.edges) {
    const [a, b] = [at.get(e.from), at.get(e.to)];
    if (!a || !b) continue;
    const id = `r:${e.type}`;
    const pair = [e.from, e.to].sort().join("|");
    const lane = lanes.get(pair) ?? 0;
    lanes.set(pair, lane + 1);
    const group = svg("g", {
      class: `schema-edge${state.shown(id) ? " on" : ""}${state.drawable(id) ? "" : " inert"}`,
      "data-layer": id,
    });
    const width = 1 + 2.5 * Math.sqrt(Math.log1p(e.count) / Math.log1p(mostRels));
    let d: string;
    let labelAt: [number, number];
    if (a === b) {
      // A relationship from a label to itself: a loop above the node.
      const r = a.r + 8 + lane * 9;
      d = `M${a.x! - a.r * 0.7},${a.y! - a.r * 0.7} C${a.x! - r * 1.3},${a.y! - r * 1.9} ${a.x! + r * 1.3},${a.y! - r * 1.9} ${a.x! + a.r * 0.75},${a.y! - a.r * 0.75 - 2}`;
      labelAt = [a.x!, a.y! - r * 1.55];
    } else {
      const [dx, dy] = [b.x! - a.x!, b.y! - a.y!];
      const length = Math.hypot(dx, dy) || 1;
      const [ux, uy] = [dx / length, dy / length];
      // Bend to one side, more for each further type between the pair;
      // the side follows the direction, so A to B and B to A part ways.
      const bend = (lane + 1) * 13 * (e.from < e.to ? 1 : -1);
      const [mx, my] = [(a.x! + b.x!) / 2 - uy * bend, (a.y! + b.y!) / 2 + ux * bend];
      const [sx, sy] = [a.x! + ux * a.r, a.y! + uy * a.r];
      const [ex, ey] = [b.x! - ux * (b.r + 2), b.y! - uy * (b.r + 2)];
      d = `M${sx},${sy} Q${mx},${my} ${ex},${ey}`;
      labelAt = [(sx + 2 * mx + ex) / 4, (sy + 2 * my + ey) / 4];
    }
    const path = svg("path", {
      d,
      fill: "none",
      stroke: "currentColor",
      "stroke-width": width,
      "marker-end": "url(#schema-arrow)",
    });
    // A wide, invisible twin makes a thin line easy to click.
    const hit = svg("path", { d, fill: "none", stroke: "transparent", "stroke-width": 12 });
    const text = svg("text", { x: labelAt[0], y: labelAt[1], class: "schema-type" });
    text.textContent = e.type;
    const title = svg("title");
    title.textContent =
      `(:${e.from})-[:${e.type}]->(:${e.to}) · ${e.count.toLocaleString()}` +
      (state.drawable(id) ? " — click to show or hide" : " — not drawable (an end has no place)");
    group.append(path, hit, text, title);
    if (state.drawable(id)) group.addEventListener("click", () => state.toggle(id));
    root.appendChild(group);
  }
  for (const n of schema.nodes) {
    const body = at.get(n.label)!;
    const id = `n:${n.label}`;
    const group = svg("g", {
      class: `schema-node${state.shown(id) ? " on" : ""}${state.drawable(id) ? "" : " inert"}`,
      "data-layer": id,
    });
    group.appendChild(
      svg("circle", {
        cx: body.x!,
        cy: body.y!,
        r: body.r,
        fill: state.color(n.label) ?? "#6e7681",
      }),
    );
    const text = svg("text", { x: body.x!, y: body.y! + body.r + 11, class: "schema-label" });
    text.textContent = n.labels.join(" · ");
    const title = svg("title");
    title.textContent =
      `:${n.labels.join(":")} · ${n.count.toLocaleString()} nodes` +
      (state.drawable(id) ? " — click to show or hide" : " — no geometry: it has no layer");
    group.append(text, title);
    if (state.drawable(id)) group.addEventListener("click", () => state.toggle(id));
    root.appendChild(group);
  }
  target.appendChild(root);
}

// --- How the store was built ---------------------------------------------------

/** One `GeoImportRun` record, as far as the pipeline shows it. */
export interface Run {
  key: string;
  tool: string;
  status: string;
  message: string;
  source: string;
  startedAtMs: number;
  elapsedMs: number;
  nodesCreated: number;
  relationshipsCreated: number;
  /** The labels and relationship types the run's own message names,
   * the ones it wrote first. */
  names: string[];
}

/** The names a run record's message mentions as `:Name` (the packages
 * name what they wrote and what they read that way), in order, once each. */
export function namesIn(message: string): string[] {
  const out: string[] = [];
  for (const m of message.matchAll(/:`?([A-Za-z_][A-Za-z0-9_]*)`?/g)) {
    if (!out.includes(m[1])) out.push(m[1]);
  }
  // A relationship type is also named bare ("20 SEGMENT arcs").
  for (const m of message.matchAll(/\b([A-Z][A-Z0-9]*(?:_[A-Z0-9]+)*)\b/g)) {
    if (m[1].length > 2 && !out.includes(m[1])) out.push(m[1]);
  }
  return out;
}

/** What an Overture theme writes: the dataset importer's message speaks
 * of "places" and "junctions", not of the labels it gave them. */
const THEME_WRITES: Record<string, string[]> = {
  places: ["Place"],
  buildings: ["Building"],
  divisions: ["Division", "PART_OF"],
  transportation: ["Junction", "Connector", "SEGMENT"],
};

/** The labels a run's `--theme` flag stands for (its stored `args`). */
function themeNames(args: unknown): string[] {
  try {
    const theme = (JSON.parse(String(args ?? "{}")) as { theme?: unknown }).theme;
    return THEME_WRITES[String(theme)] ?? [];
  } catch {
    return [];
  }
}

export function runOf(props: Record<string, unknown>): Run {
  const message = String(props.message ?? "");
  return {
    key: String(props.key ?? ""),
    tool: String(props.tool ?? "?"),
    status: String(props.status ?? "pre-0.2"),
    message,
    source: String(props.source ?? ""),
    startedAtMs: Number(props.startedAtMs ?? 0),
    elapsedMs: Number(props.elapsedMs ?? 0),
    nodesCreated: Number(props.nodesCreated ?? 0),
    relationshipsCreated: Number(props.relationshipsCreated ?? 0),
    names: [...new Set([...themeNames(props.args), ...namesIn(message)])],
  };
}

/** Draw the runs as a pipeline, first to last. `solo` is the run whose
 * layers alone are showing (null: none); a click asks to change it. */
export function renderLineage(
  target: HTMLElement,
  runs: Run[],
  solo: string | null,
  onSolo: (run: Run | null) => void,
): void {
  target.textContent = "";
  if (runs.length === 0) {
    const empty = document.createElement("div");
    empty.className = "layer-empty";
    empty.textContent =
      "no run records: nothing here was written by a spatially-relate package yet";
    target.appendChild(empty);
    return;
  }
  const list = document.createElement("ol");
  list.className = "lineage";
  for (const run of runs) {
    const item = document.createElement("li");
    item.className = `lineage-run${run.key === solo ? " solo" : ""}`;
    item.dataset.run = run.key;
    const head = document.createElement("div");
    head.className = "lineage-head";
    const tool = document.createElement("strong");
    tool.textContent = run.tool;
    const status = document.createElement("span");
    status.className = `lineage-status ${run.status}`;
    status.textContent = run.status;
    const wrote = document.createElement("span");
    wrote.className = "lineage-wrote";
    const parts = [];
    if (run.nodesCreated > 0) parts.push(`+${run.nodesCreated.toLocaleString()} nodes`);
    if (run.relationshipsCreated > 0) {
      parts.push(`+${run.relationshipsCreated.toLocaleString()} relationships`);
    }
    wrote.textContent = parts.join(", ") || "nothing new";
    head.append(tool, status, wrote);
    const message = document.createElement("p");
    message.textContent = run.message;
    const foot = document.createElement("div");
    foot.className = "lineage-foot";
    for (const name of run.names) {
      const chip = document.createElement("span");
      chip.className = "chip";
      chip.textContent = name;
      foot.appendChild(chip);
    }
    const time = document.createElement("span");
    time.className = "muted";
    time.textContent = `${run.elapsedMs.toLocaleString()} ms`;
    foot.appendChild(time);
    item.append(head, message, foot);
    item.title = run.key === solo ? "click to show every layer again" : "click to show only what this run names";
    item.addEventListener("click", () => onSolo(run.key === solo ? null : run));
    list.appendChild(item);
  }
  target.appendChild(list);
}

// --- Containment as nesting ----------------------------------------------------

/** One node of a hierarchy, with what hangs under it. */
export interface TreeNode {
  key: string;
  name: string;
  /** What it contains directly (features `WITHIN` it, say). */
  own: number;
  /** `own` plus everything beneath it; at least one. */
  weight: number;
  children: TreeNode[];
}

/** Assemble the trees of a hierarchy from its nodes and child-to-parent
 * links. A node with no parent in the set is a root; a cycle is cut where
 * it would repeat a node. */
export function buildTrees(
  nodes: Array<{ key: string; name: string; own: number }>,
  links: Array<{ child: string; parent: string }>,
): TreeNode[] {
  const byKey = new Map<string, TreeNode>();
  for (const n of nodes) byKey.set(n.key, { ...n, weight: 0, children: [] });
  const hasParent = new Set<string>();
  for (const { child, parent } of links) {
    const [c, p] = [byKey.get(child), byKey.get(parent)];
    if (!c || !p || c === p || hasParent.has(child)) continue;
    p.children.push(c);
    hasParent.add(child);
  }
  const seen = new Set<string>();
  const weigh = (n: TreeNode): number => {
    if (seen.has(n.key)) return 0;
    seen.add(n.key);
    n.children = n.children.filter((c) => !seen.has(c.key));
    n.children.sort((a, b) => a.name.localeCompare(b.name));
    n.weight = Math.max(1, n.own + n.children.reduce((sum, c) => sum + weigh(c), 0));
    return n.weight;
  };
  const roots = [...byKey.values()].filter((n) => !hasParent.has(n.key));
  for (const root of roots) weigh(root);
  return roots.sort((a, b) => b.weight - a.weight);
}

/** Draw the trees as an icicle: a box per node, its children in a row
 * beneath it, each as wide as its weight. */
export function renderIcicle(
  target: HTMLElement,
  trees: TreeNode[],
  on: { hover: (key: string | null) => void; pick: (key: string) => void },
): void {
  target.textContent = "";
  const box = (n: TreeNode): HTMLElement => {
    const wrap = document.createElement("div");
    wrap.className = "icicle-node";
    wrap.style.flexGrow = String(n.weight);
    const cell = document.createElement("button");
    cell.className = "icicle-cell";
    cell.dataset.key = n.key;
    cell.textContent = n.name;
    cell.title = `${n.name}${n.own > 0 ? ` · ${n.own.toLocaleString()} directly within` : ""}${
      n.children.length > 0 ? ` · ${n.children.length} inside` : ""
    }`;
    cell.addEventListener("mouseenter", () => on.hover(n.key));
    cell.addEventListener("mouseleave", () => on.hover(null));
    cell.addEventListener("click", () => on.pick(n.key));
    wrap.appendChild(cell);
    if (n.children.length > 0) {
      const row = document.createElement("div");
      row.className = "icicle-row";
      for (const c of n.children) row.appendChild(box(c));
      wrap.appendChild(row);
    }
    return wrap;
  };
  const top = document.createElement("div");
  top.className = "icicle icicle-row";
  for (const tree of trees) top.appendChild(box(tree));
  target.appendChild(top);
}
