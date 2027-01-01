import { NVL, type Node, type Relationship, type Point } from "@neo4j-nvl/base";
import { colors, kinds, symbol } from "./icons";
import { overview, positions, type Mark, type Bundle, type Layout } from "./overview";
import type { Kind, Link, Place } from "./model";

const el = (id: string) => document.getElementById(id)!;
const MIN = -2,
  MAX = 6;
const factor = (level: number) => 2 ** (level / 2);
const edgeColor = (type: string) =>
  type === "ROUTE_STEP"
    ? colors.route
    : type === "REACHABLE"
      ? colors.reach
      : type === "IN_CELL"
        ? "#83bcc9"
        : type === "WITHIN"
          ? "#a88dca"
          : type === "SEGMENT"
            ? "#97a4c7"
            : "#adb9d5";

// NVL's physical cluster overlay runs a WebGL 2 simulation even with
// Canvas rendering. Software rasterisers can take seconds per step.
function accelerated() {
  const gl = document
    .createElement("canvas")
    .getContext("webgl2", { failIfMajorPerformanceCaveat: true });
  if (!gl) return false;
  const info = gl.getExtension("WEBGL_debug_renderer_info");
  const software =
    info && /swiftshader|llvmpipe|software/i.test(gl.getParameter(info.UNMASKED_RENDERER_WEBGL));
  const supported = !!gl.getExtension("EXT_color_buffer_float") && !software;
  gl.getExtension("WEBGL_lose_context")?.loseContext();
  return supported;
}

function counts(members: Place[]) {
  const tally = new Map<Kind, number>();
  for (const p of members) tally.set(p.kind, (tally.get(p.kind) ?? 0) + 1);
  return [...tally].sort(([a], [b]) => a.localeCompare(b));
}

// NVL positions and scales each HTML overlay. The arcs encode the
// composition even where a spatial cluster contains several categories.
function badge(mark: Mark, zoom: number) {
  const size = (mark.radius * 2) / zoom;
  const node = document.createElement("span");
  node.className = "group-count";
  const n = mark.members.length;
  let start = 0;
  const arcs = counts(mark.members).map(([kind, num]) => {
    const end = start + (num / n) * 100;
    const arc = colors[kind] + " " + start + "% " + end + "%";
    start = end;
    return arc;
  });
  node.style.width = node.style.height = size + "px";
  node.style.fontSize = Math.min(14 / zoom, size / (n > 99 ? 3.1 : 2.5)) + "px";
  node.style.background = "conic-gradient(" + arcs.join(",") + ")";
  const text = document.createElement("strong");
  text.textContent = String(n);
  node.append(text);
  return node;
}

function names(marks: Mark[], width: number, height: number, zoom: number) {
  const labels = new Map<string, HTMLElement>();
  const boxes = marks.map((d) => ({ x: d.x * zoom, y: d.y * zoom, w: d.radius, h: d.radius }));
  const context = document.createElement("canvas").getContext("2d")!;
  context.font = "600 11px Inter, sans-serif";
  const used = new Set<string>();
  const candidates = marks.filter((d) => d.members.length === 1).sort((a, b) => b.radius - a.radius);
  for (const d of candidates) {
    if (labels.size >= Math.min(45, Math.max(3, Math.floor((width * height) / 38000)))) break;
    const name = d.members[0].name;
    const x = d.x * zoom,
      w = context.measureText(name).width / 2 + 4,
      h = 9;
    if (!name || used.has(name) || w > 88 || Math.abs(x) + w > width / 2 - 10) continue;
    for (const side of [1, -1]) {
      const y = d.y * zoom + side * (d.radius + 13);
      if (y > height / 2 - 57 || y < -height / 2 + 46) continue;
      if (boxes.some((b) => Math.abs(x - b.x) < w + b.w && Math.abs(y - b.y) < h + b.h)) continue;
      const label = document.createElement("span");
      label.className = "node-name";
      label.textContent = name;
      label.style.cssText =
        "position:absolute;left:50%;top:50%;transform:translate(-50%,calc(-50% + " +
        (y / zoom - d.y) +
        "px)) scale(" +
        1 / zoom +
        ");white-space:nowrap;pointer-events:none";
      labels.set(d.id, label);
      used.add(name);
      boxes.push({ x, y, w, h });
      break;
    }
  }
  return labels;
}

type View = ReturnType<typeof overview>;
export class PlaceGraph {
  private readonly nvl: NVL;
  private readonly gpu = accelerated();
  private readonly observer: ResizeObserver;
  private readonly events = new AbortController();
  private readonly tip = el("graph-tip");
  private places: Place[] = [];
  private edges: Link[] = [];
  private leaves: ReturnType<typeof positions> = [];
  private view?: View;
  private active: string | null = null;
  private layout: Layout = "spatial";
  private level = 0;
  private all = false;
  private native = false;
  private marks = new Map<string, Mark>();
  private focusID?: string;
  private extra: Bundle[] = [];
  private framing?: number;
  private clusterBy = (id: string) => this.marks.get(id)?.kind;

  constructor(
    private container: HTMLElement,
    private select: (id: string | null) => void,
    private hover: (id: string | null) => void,
    private group: (ids: string[]) => void,
  ) {
    this.nvl = new NVL(
      container,
      [],
      [],
      {
        layout: "free",
        renderer: "canvas",
        initialZoom: 1,
        minZoom: 0.025,
        maxZoom: 16,
        disableWebGL: !this.gpu,
        disableWebWorkers: true,
        disableTelemetry: true,
        styling: {
          nodeDefaultBorderColor: "#ffffff",
          selectedInnerBorderColor: "#fff",
          selectedBorderColor: "#462e9e",
          defaultRelationshipColor: "#adb9d5",
        },
      },
      {
        onLayoutDone: () => {
          if (this.framing !== undefined) {
            this.frameTypes();
            this.stopFraming();
          }
        },
      },
    );
    this.observer = new ResizeObserver(() => this.fit());
    this.observer.observe(container);
    for (const button of document.querySelectorAll<HTMLButtonElement>("button[data-layout]")) {
      button.onclick = () => {
        this.layout = button.dataset.layout as Layout;
        this.fit();
      };
    }
    el("grouping").onclick = () => {
      this.all = !this.all;
      this.fit();
    };
    this.interactions();
  }

  // NVL's fit() applies on the next frame. Calculate the bounds directly
  // so fitting and zooming to a group's members are one camera change.
  // Sample while the physics settles instead of copying nodes every frame.
  private frameTypes() {
    const points = this.nvl.getNodePositions();
    if (!this.native || !points.length) return;
    const xs = points.map((p) => p.x),
      ys = points.map((p) => p.y);
    const left = Math.min(...xs),
      top = Math.min(...ys),
      right = Math.max(...xs),
      bottom = Math.max(...ys);
    const { clientWidth: w, clientHeight: h } = this.container;
    const fit = Math.min(
      1.1,
      (Math.max(100, w - 110) * devicePixelRatio) / (right - left || 1),
      (Math.max(95, h - 135) * devicePixelRatio) / (bottom - top || 1),
    );
    const id = this.focusID && this.view?.owners.get(this.focusID)?.id;
    const focus = this.level > 0 && id ? points.find((p) => p.id === id) : undefined;
    this.nvl.setZoomAndPan(
      Math.min(2.6, fit * factor(this.level)),
      focus?.x ?? (left + right) / 2,
      focus?.y ?? (top + bottom) / 2,
    );
  }
  private stopFraming() {
    window.clearInterval(this.framing);
    this.framing = undefined;
  }

  private interactions() {
    const nvl = this.nvl,
      container = this.container;
    const options = { signal: this.events.signal };
    let hovered: string | undefined;
    const clear = () => {
      hovered = undefined;
      this.tip.hidden = true;
      this.hover(null);
    };
    let drag: { start: PointerEvent; id?: string; x: number; y: number; moved: boolean } | undefined;
    container.addEventListener(
      "pointerdown",
      (event) => {
        if (!event.isPrimary || event.button !== 0) return;
        this.stopFraming();
        const hit = nvl.getHits(event, ["node"]).nvlTargets.nodes[0];
        drag = {
          start: event,
          id: hit?.data.id,
          ...(hit?.targetCoordinates ?? nvl.getPan()),
          moved: false,
        };
        container.setPointerCapture(event.pointerId);
      },
      options,
    );
    container.addEventListener(
      "pointermove",
      (event) => {
        if (!event.isPrimary) return;
        if (!drag) {
          const hits = nvl.getHits(event, this.native ? ["node", "cluster"] : ["node"]).nvlTargets;
          const mark = this.marks.get(hits.nodes[0]?.data.id);
          const hull = hits.clusters[0]?.data;
          const id = mark?.id ?? (hull ? "hull:" + hull.id : undefined);
          if (hovered === id) return;
          const members =
            mark?.members ?? hull?.nodeIds.flatMap((k) => this.marks.get(k)?.members ?? []) ?? [];
          container.style.cursor = members.length > 1 ? "zoom-in" : mark ? "pointer" : "grab";
          clear();
          hovered = id;
          if (members.length === 1) this.hover(members[0].id);
          if (members.length > 1) {
            this.group(members.map((p) => p.id));
            if (mark) this.emphasize(mark.id);
            this.tip.replaceChildren();
            for (const [kind, n] of counts(members)) {
              const label = document.createElement("span");
              label.style.setProperty("--color", colors[kind]);
              label.textContent = kinds[kind] + " " + n;
              this.tip.append(label);
            }
            this.tip.append("Click to explore");
            this.tip.hidden = false;
          }
          return;
        }
        const dx = event.clientX - drag.start.clientX,
          dy = event.clientY - drag.start.clientY;
        if (!drag.moved && Math.hypot(dx, dy) < 4) return;
        if (!drag.moved) clear();
        drag.moved = true;
        container.style.cursor = "grabbing";
        const scale = devicePixelRatio / nvl.getScale();
        const { id, x, y } = drag;
        if (id && this.layout !== "types")
          nvl.setNodePositions([{ id, x: x + dx * scale, y: y + dy * scale }]);
        else {
          if (id) return;
          nvl.setPan(x - dx * scale, y - dy * scale);
          this.halos();
        }
      },
      options,
    );
    container.addEventListener(
      "pointerup",
      (event) => {
        if (!event.isPrimary || !drag || drag.moved) return;
        const { nodes, relationships, clusters } = nvl.getHits(event, undefined, {
          hitNodeMarginWidth: event.pointerType === "touch" ? 6 * devicePixelRatio : 0,
        }).nvlTargets;
        const edge = relationships[0];
        let id = nodes[0]?.data.id;
        if (!id && edge) {
          const { pointerCoordinates: p, fromTargetCoordinates, toTargetCoordinates, data } = edge;
          const dist = (q: Point) => Math.hypot(q.x - p.x, q.y - p.y);
          id = dist(fromTargetCoordinates) < dist(toTargetCoordinates) ? data.from : data.to;
        }
        const mark = this.marks.get(id);
        clear();
        if (!mark && clusters[0]) {
          nvl.fit(clusters[0].data.nodeIds, { maxZoom: 2.5 });
          return;
        }
        if (mark && mark.members.length > 1) this.expand(mark);
        else this.select(mark?.members[0]?.id ?? null);
      },
      options,
    );
    container.addEventListener(
      "lostpointercapture",
      () => {
        drag = undefined;
        container.style.cursor = "grab";
      },
      options,
    );
    container.addEventListener("pointerleave", clear, options);
    container.addEventListener(
      "keydown",
      (e) => {
        if (!["+", "=", "-", "0"].includes(e.key)) return;
        e.preventDefault();
        if (e.key === "0") this.fit();
        else this.zoom(e.key === "-" ? -1 : 1);
      },
      options,
    );
    // Trackpad pinch. Ordinary wheel scrolling belongs to the docs page.
    let last = 0;
    container.addEventListener(
      "wheel",
      (e) => {
        if (!e.ctrlKey && !e.metaKey) return;
        e.preventDefault();
        if (e.timeStamp - last < 130) return;
        last = e.timeStamp;
        const rect = container.getBoundingClientRect();
        this.zoom(e.deltaY < 0 ? 1 : -1, {
          x: e.clientX - rect.x - rect.width / 2,
          y: e.clientY - rect.y - rect.height / 2,
        });
      },
      { ...options, passive: false },
    );
  }

  draw(nodes: Place[], edges: Link[]) {
    this.places = nodes;
    this.edges = edges;
    this.active = null;
    this.fit();
  }
  reset() {
    this.layout = "spatial";
    this.all = false;
  }
  fit() {
    const { clientWidth: w, clientHeight: h } = this.container;
    this.leaves = positions(this.places, this.edges, this.layout, w, h);
    this.focusID = undefined;
    this.level = 0;
    this.render({ x: 0, y: 0 });
  }
  private project() {
    return overview(
      this.leaves,
      this.edges,
      this.layout,
      this.container.clientWidth,
      this.container.clientHeight,
      factor(this.level),
      this.all,
    );
  }

  private render(pan: Point, view?: View) {
    const { clientWidth: w, clientHeight: h } = this.container;
    const nvl = this.nvl;
    this.stopFraming();
    if (this.native) {
      this.native = false;
      nvl.setLayout("free");
    }
    nvl.removeNodesWithIds(nvl.getNodes().map((n) => n.id));
    this.extra = [];
    this.view = undefined;
    this.tip.hidden = true;
    this.marks.clear();
    el("halos").replaceChildren();
    el("graph-tools").hidden = !this.places.length;
    if (!this.places.length || w < 100 || h < 100) return;
    this.view = view ?? this.project();
    const { marks, shown, links } = this.view;
    for (const mark of marks) this.marks.set(mark.id, mark);
    const zoom = factor(this.level);
    const native = this.gpu && this.layout === "types" && new Set(marks.map((m) => m.kind)).size > 1;
    const scale = native ? 1 : zoom;
    const labels = native ? new Map() : names(marks, w * zoom, h * zoom, zoom);
    const nodes: Node[] = marks.map((mark) => {
      const multi = mark.members.length > 1;
      const icon = symbol(mark.kind).replaceAll("currentColor", "white");
      return {
        id: mark.id,
        size: mark.radius / scale,
        color: colors[mark.kind],
        html: multi ? badge(mark, scale) : labels.get(mark.id),
        overlayIcon:
          !multi && mark.radius >= 10
            ? { url: "data:image/svg+xml," + encodeURIComponent(icon), size: 0.58 }
            : undefined,
      };
    });
    const edges = shown.map((e) => this.relationship(e, scale));
    nvl.addElementsToGraph(nodes, edges);
    nvl.setNodePositions(
      marks.map(({ id, x, y }) => ({ id, x: x * devicePixelRatio, y: y * devicePixelRatio })),
    );
    nvl.setZoomAndPan(zoom, pan.x, pan.y);
    if (native) {
      this.native = true;
      nvl.setLayout("forceDirected");
      nvl.setLayoutOptions({
        clustering: {
          clusterBy: this.clusterBy,
          drawHalo: true,
          drawOutline: true,
          crossClusterRelationshipMultiplier: 0.12,
        },
      });
      this.frameTypes();
      this.framing = window.setInterval(() => this.frameTypes(), 125);
    } else this.halos();
    this.container.dataset.layout = native ? "forceDirected" : this.layout;
    this.container.dataset.level = String(this.level);
    const detail = el("detail");
    detail.hidden = shown.length === this.edges.length && marks.length === this.places.length;
    detail.textContent = marks.length + " symbols · " + shown.length + " links";
    detail.title =
      "Overview only. Thicker lines combine more links. Select a feature to inspect every connection. Results and exports include the full graph.";
    const groups = marks.filter((p) => p.members.length > 1).length;
    const toggle = el("grouping");
    toggle.setAttribute("aria-pressed", String(!this.all));
    toggle.querySelector("span")!.textContent = this.all
      ? "Group nearby"
      : groups
        ? groups + (groups === 1 ? " group" : " groups") + " · Expand nodes"
        : "Auto group";
    toggle.title =
      marks.length +
      " symbols · " +
      shown.length +
      " of " +
      links.length +
      " links drawn. " +
      (this.all
        ? "Restore automatic grouping."
        : "Zoom in or click a numbered group to see its members. Click here to expand all nodes.");
    for (const button of document.querySelectorAll<HTMLButtonElement>("button[data-layout]"))
      button.setAttribute("aria-pressed", String(button.dataset.layout === this.layout));
    (el("larger") as HTMLButtonElement).disabled = this.level === MAX;
    (el("smaller") as HTMLButtonElement).disabled = this.level === MIN;
    if (this.active) this.highlight(this.active);
  }

  private relationship(edge: Bundle, scale: number): Relationship {
    const { id, from, to, type, count } = edge;
    const width = type === "ROUTE_STEP" ? 3 : type === "SEGMENT" ? 1.5 : 1.15;
    return {
      id,
      from,
      to,
      type,
      color: edgeColor(type),
      width: (width + Math.min(2.8, Math.log2(count) * 0.78)) / scale,
    };
  }

  private halos() {
    if (this.layout !== "types" || this.native || !this.view) return;
    // A translucent envelope in the software-rendered type layout.
    const groups = new Map<Kind, Point[]>();
    for (const node of this.nvl.getNodes()) {
      const mark = this.marks.get(node.id)!;
      const points = groups.get(mark.kind) ?? [];
      const { x, y } = node.clientPosition;
      for (let i = 0; i < 16; i++) {
        const r = mark.radius + 10,
          a = (i * Math.PI) / 8;
        points.push({ x: x + r * Math.cos(a), y: y + r * Math.sin(a) });
      }
      groups.set(mark.kind, points);
    }
    const svg = el("halos");
    svg.replaceChildren();
    for (const [kind, points] of groups) {
      const polygon = document.createElementNS("http://www.w3.org/2000/svg", "polygon");
      polygon.setAttribute(
        "points",
        hull(points)
          .map((p) => p.x + "," + p.y)
          .join(" "),
      );
      polygon.setAttribute("fill", colors[kind]);
      polygon.setAttribute("fill-opacity", ".085");
      polygon.setAttribute("stroke", colors[kind]);
      polygon.setAttribute("stroke-opacity", ".42");
      svg.append(polygon);
    }
  }
  highlight(id: string | null) {
    this.active = id;
    this.emphasize(id ? this.view?.owners.get(id)?.id : undefined);
  }
  private emphasize(id?: string) {
    if (!this.view) return;
    const scale = this.native ? 1 : factor(this.level);
    // Restore the selected symbol's incident links without changing the
    // overview. Adding springs would restart the physical type layout.
    if (this.extra.length) this.nvl.removeRelationshipsWithIds(this.extra.map((e) => e.id));
    this.extra = [];
    const { links, shown } = this.view;
    if (id && !this.native && links.length > shown.length) {
      const visible = new Set(shown);
      this.extra = links.filter((e) => (e.from === id || e.to === id) && !visible.has(e));
      if (this.extra.length)
        this.nvl.addElementsToGraph(
          [],
          this.extra.map((e) => this.relationship(e, scale)),
        );
    }
    el("detail").textContent =
      this.view.marks.length + " symbols · " + (shown.length + this.extra.length) + " links";
    this.nvl.updateElementsInGraph(
      this.view.marks.map((p) => ({ id: p.id, selected: p.id === id })),
      [...shown, ...this.extra].map((e) => {
        const rel = this.relationship(e, scale);
        if (!id) return rel;
        const connected = e.from === id || e.to === id;
        return {
          id: e.id,
          color: connected ? "#6845e9" : "#e4e7f2",
          width: connected ? rel.width! + 1 / scale : rel.width!,
        };
      }),
    );
  }

  private expand(mark: Mark) {
    this.select(null);
    this.focusID = mark.members[0].id;
    let next: View;
    do {
      this.level++;
      next = this.project();
    } while (this.level < MAX && next.owners.get(this.focusID)!.members.length === mark.members.length);
    // The packed type discs may move as groups split. Centre the children.
    const children = mark.members.map((p) => next.owners.get(p.id)!);
    const mean = (axis: "x" | "y") =>
      (devicePixelRatio * children.reduce((sum, c) => sum + c[axis], 0)) / children.length;
    this.render({ x: mean("x"), y: mean("y") }, next);
  }
  reveal(id: string) {
    const mark = this.view?.owners.get(id);
    if (!mark) return;
    const node = this.nvl.getNodes().find((p) => p.id === mark.id);
    const { clientWidth: w, clientHeight: h } = this.container;
    if (
      mark.members.length === 1 &&
      node &&
      node.clientPosition.x >= 10 &&
      node.clientPosition.x < w - 10 &&
      node.clientPosition.y >= 10 &&
      node.clientPosition.y < h - 10
    )
      return;
    this.focusID = id;
    let view = this.view!;
    while (view.owners.get(id)!.members.length > 1 && this.level < MAX) {
      this.level++;
      view = this.project();
    }
    const target = view.owners.get(id)!;
    this.render({ x: target.x * devicePixelRatio, y: target.y * devicePixelRatio }, view);
  }
  zoom(delta: number, pivot: Point = { x: 0, y: 0 }) {
    if (!this.view) return;
    const next = Math.max(MIN, Math.min(MAX, this.level + delta));
    if (next === this.level) return;
    const pan = this.nvl.getPan();
    const diff = (1 / factor(this.level) - 1 / factor(next)) * devicePixelRatio;
    this.level = next;
    this.render({ x: pan.x + diff * pivot.x, y: pan.y + diff * pivot.y });
  }

  destroy() {
    this.stopFraming();
    this.observer.disconnect();
    this.events.abort();
    this.nvl.destroy();
  }
}

function hull(points: Point[]) {
  const half = (sorted: Point[]) => {
    const result: Point[] = [];
    for (const p of sorted) {
      while (result.length > 1) {
        const a = result[result.length - 2],
          b = result[result.length - 1];
        if ((b.x - a.x) * (p.y - a.y) > (b.y - a.y) * (p.x - a.x)) break;
        result.pop();
      }
      result.push(p);
    }
    result.pop();
    return result;
  };
  points.sort((a, b) => a.x - b.x || a.y - b.y);
  return [...half(points), ...half(points.reverse())];
}
