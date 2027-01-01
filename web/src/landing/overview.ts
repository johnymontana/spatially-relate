/** The view is a projection of the result. Never merge records in Relate.
 * Every leaf has exactly one representative, even at the coarsest zoom. */
import { forceCollide, forceLink, forceManyBody, forceSimulation, forceX, forceY } from "d3-force";
import type { Place, Link, Kind } from "./model";

export type Layout = "spatial" | "network" | "types";
type Point = { x: number; y: number };
type Leaf = Point & { place: Place; degree: number };
export type Mark = Point & {
  id: string;
  kind: Kind;
  members: Place[];
  degree: number;
  radius: number;
};
export type Bundle = {
  id: string;
  from: string;
  to: string;
  type: string;
  count: number;
  distance: number;
};
const important = (k: Kind) => k === "route" || k === "reach" || k === "cell";
const path = (type: string) => type === "ROUTE_STEP";
const distance = (a: Point, b: Point) => Math.hypot(a.x - b.x, a.y - b.y);

function extent(values: number[]) {
  const min = Math.min(...values),
    max = Math.max(...values);
  return { center: (max + min) / 2, span: max - min };
}

function project(points: Point[], width: number, height: number) {
  const x = extent(points.map((p) => p.x)),
    y = extent(points.map((p) => p.y));
  const scale = Math.min(width / (x.span || 1e-8), height / (y.span || 1e-8));
  for (const p of points) {
    p.x = (p.x - x.center) * scale;
    p.y = (p.y - y.center) * scale;
  }
}

/** Compute the underlying positions once per dataset/layout. Zoom can then
 * split a group around its existing centre without rerunning a global force. */
export function positions(nodes: Place[], edges: Link[], layout: Layout, w: number, h: number): Leaf[] {
  if (!nodes.length) return [];
  const cos = Math.cos((nodes[0].at[1] * Math.PI) / 180);
  const leaves = nodes.map((place) => ({ place, degree: 0, x: place.at[0] * cos, y: -place.at[1] }));
  const lookup = new Map(leaves.map((p) => [p.place.id, p]));
  const width = Math.max(100, w - 104),
    height = Math.max(95, h - 133);
  project(leaves, width, height);
  for (const { from, to } of edges) {
    lookup.get(from)!.degree++;
    lookup.get(to)!.degree++;
  }
  if (layout === "network") {
    // Budget the springs, too. Dense proximity joins otherwise dominate
    // every other relationship and pull everything into the centre.
    const gap = Math.min(92, Math.sqrt((width * height) / nodes.length));
    const links = backbone(
      leaves.map((p) => p.place.id),
      edges.map((e) => ({
        ...e,
        count: 1,
        distance: distance(lookup.get(e.from)!, lookup.get(e.to)!),
      })),
      2,
    ).map((e) => ({ source: e.from, target: e.to }));
    forceSimulation(leaves)
      .stop()
      .alphaDecay(0.055)
      .force(
        "link",
        forceLink<Leaf, (typeof links)[number]>(links)
          .id((d) => d.place.id)
          .distance(gap * 0.9),
      )
      .force(
        "charge",
        forceManyBody()
          .strength(-gap * gap * 0.11)
          .distanceMax(gap * 3),
      )
      .force("x", forceX<Leaf>((p) => p.x * 0.65).strength(0.055))
      .force("y", forceY<Leaf>((p) => p.y * 0.65).strength(0.055))
      .force("avoid", forceCollide(gap * 0.33))
      .tick(65);
    project(leaves, width, height);
  }
  return leaves;
}

function partition(items: Leaf[]) {
  const x = extent(items.map((p) => p.x)),
    y = extent(items.map((p) => p.y));
  const span = Math.max(x.span, y.span);
  return {
    items,
    span,
    axis: x.span >= y.span ? ("x" as const) : ("y" as const),
    score: items.length === 1 ? 0 : (span + 16) * Math.sqrt(items.length),
  };
}

/** Bisect the longest dimension near a natural gap. Splitting the same
 * tree in priority order makes successive levels strictly nested. */
function groups(leaves: Leaf[], limit: number, minSpan: number, layout: Layout) {
  const roots = new Map<string, Leaf[]>();
  for (const item of leaves) {
    const { kind, id } = item.place;
    const key =
      kind === "route" || kind === "reach" ? id : layout === "types" || kind === "cell" ? kind : "*";
    const group = roots.get(key) ?? [];
    group.push(item);
    roots.set(key, group);
  }
  const parts = Array.from(roots.values(), partition);
  while (parts.length < limit) {
    let top = -1;
    for (const [i, g] of parts.entries()) {
      if (g.items.length > 1 && g.span >= minSpan && (top < 0 || g.score > parts[top].score)) top = i;
    }
    if (top < 0) break;
    const { items, axis } = parts[top];
    items.sort((a, b) => a[axis] - b[axis]);
    const n = items.length,
      mid = Math.floor(n / 2);
    let split = mid,
      best = -1;
    for (let i = Math.max(1, Math.ceil(n * 0.28)); i <= Math.floor(n * 0.72); i++) {
      const score = (items[i][axis] - items[i - 1][axis]) / (1 + Math.abs(i - mid) / n);
      if (score > best || (score === best && i === mid)) {
        split = i;
        best = score;
      }
    }
    parts.splice(top, 1, partition(items.slice(0, split)), partition(items.slice(split)));
  }
  return parts.map((g) => g.items);
}

function aggregate(group: Leaf[], index: number, scale: number, maxDegree: number, space: number): Mark {
  const [first] = group,
    n = group.length;
  const tally = new Map<Kind, number>();
  let x = 0,
    y = 0,
    degree = 0;
  for (const p of group) {
    x += p.x;
    y += p.y;
    degree += p.degree;
    tally.set(p.place.kind, (tally.get(p.place.kind) ?? 0) + 1);
  }
  const kind = [...tally].sort((a, b) => b[1] - a[1])[0][0];
  const weight = Math.sqrt(degree / (maxDegree || 1));
  const radius = n > 1 ? Math.min(26, 15 + 3 * Math.log2(n)) : important(kind) ? 20 : 8 + weight * 9;
  return {
    id: n > 1 ? "group:" + index : first.place.id,
    kind,
    members: group.map((p) => p.place),
    degree,
    radius: Math.min(radius, Math.max(n > 1 ? 13 : 5, space * 0.29)),
    x: (x * scale) / n,
    y: (y * scale) / n,
  };
}

/** On machines without accelerated WebGL, pack the kinds into separate
 * discs. NVL's force-directed cluster overlay needs hardware acceleration. */
function pack(marks: Mark[], w: number, h: number) {
  const byKind = new Map<Kind, Mark[]>();
  for (const mark of marks) {
    const list = byKind.get(mark.kind) ?? [];
    list.push(mark);
    byKind.set(mark.kind, list);
  }
  const gap = Math.min(56, Math.sqrt((w * h) / marks.length) * 0.7);
  const discs = [...byKind.values()].map((list, i) => {
    const a = (i * 2 * Math.PI) / byKind.size;
    return {
      list,
      x: Math.cos(a) * w * 0.25,
      y: Math.sin(a) * h * 0.25,
      r: Math.sqrt(list.length) * gap * 0.63,
    };
  });
  forceSimulation(discs)
    .stop()
    .force(
      "collide",
      forceCollide<(typeof discs)[number]>((d) => d.r + 10),
    )
    .force("x", forceX(0).strength(0.08))
    .force("y", forceY(0).strength(0.08))
    .tick(45);
  for (const disc of discs) {
    disc.list.forEach((p, i) => {
      const r = gap * 0.57 * Math.sqrt(i);
      p.x = disc.x + r * Math.cos(i * 2.4);
      p.y = disc.y + r * Math.sin(i * 2.4);
    });
  }
  project(marks, w, h);
}

/** Keep a spanning forest so simplifying the view never disconnects a
 * component. Prefer routes, high multiplicity bundles and short links. */
function backbone(ids: string[], links: Bundle[], perNode: number) {
  if (links.length <= ids.length * perNode) return links;
  links.sort(
    (a, b) =>
      Number(path(b.type)) - Number(path(a.type)) || b.count - a.count || a.distance - b.distance,
  );
  const parent = new Map(ids.map((id) => [id, id]));
  const root = (id: string): string => {
    while (parent.get(id) !== id) {
      parent.set(id, parent.get(parent.get(id)!)!);
      id = parent.get(id)!;
    }
    return id;
  };
  const connections = new Set<Bundle>();
  for (const e of links) {
    const from = root(e.from),
      to = root(e.to);
    if (from !== to || path(e.type)) connections.add(e);
    if (from !== to) parent.set(to, from);
  }
  const budget = Math.ceil(ids.length * perNode);
  for (const e of links) {
    if (connections.size >= budget) break;
    connections.add(e);
  }
  return [...connections];
}

export function overview(
  leaves: Leaf[],
  edges: Link[],
  layout: Layout,
  w: number,
  h: number,
  scale: number,
  all: boolean,
) {
  const width = Math.max(100, w - 104) * scale,
    height = Math.max(95, h - 133) * scale;
  const density = edges.length / Math.max(1, leaves.length);
  const limit = Math.max(
    scale < 1 ? 3 : 7,
    Math.round((width * height) / (4900 + Math.min(2400, density * 480))),
  );
  const parts = all || scale >= 8 ? leaves.map((p) => [p]) : groups(leaves, limit, 22 / scale, layout);
  const max = Math.max(...leaves.map((p) => p.degree));
  const space = Math.sqrt((width * height) / Math.max(1, parts.length));
  const marks = parts.map((g, i) => aggregate(g, i, scale, max, space));
  if (layout === "types") pack(marks, width, height);
  // Separate coincident points (for instance, entrances in one building)
  // without introducing artificial geographic or network connections.
  forceSimulation(marks)
    .stop()
    .force("avoid", forceCollide<Mark>((p) => p.radius + Math.min(10, space * 0.1)).iterations(3))
    .force("x", forceX<Mark>((p) => p.x).strength(0.18))
    .force("y", forceY<Mark>((p) => p.y).strength(0.18))
    .tick(20);
  const owners = new Map<string, Mark>();
  for (const mark of marks) {
    mark.x /= scale;
    mark.y /= scale;
    for (const p of mark.members) owners.set(p.id, mark);
  }
  const pairs = new Map<string, Bundle>();
  for (const edge of edges) {
    const a = owners.get(edge.from)!,
      b = owners.get(edge.to)!;
    if (a === b && a.members.length > 1) continue;
    // Preserve direction. A bundle joins the same ordered pair of symbols.
    const key = JSON.stringify([a.id, b.id]);
    const old = pairs.get(key);
    if (old) {
      old.count++;
      if (path(edge.type)) old.type = edge.type;
    } else
      pairs.set(key, {
        id: "bundle:" + pairs.size,
        from: a.id,
        to: b.id,
        type: edge.type,
        count: 1,
        distance: distance(a, b),
      });
  }
  const links = Array.from(pairs.values());
  const shown = backbone(
    marks.map((p) => p.id),
    links,
    Math.min(4, 1.45 + 0.35 * (scale - 1)),
  );
  return { marks, owners, shown, links };
}
