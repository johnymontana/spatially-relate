import type { Place, Link } from "./model";
import { colors, kinds, symbol } from "./icons";
import type { Map as VectorMap } from "maplibre-gl";
import workerUrl from "maplibre-gl/dist/maplibre-gl-worker.mjs?worker&url";
import "maplibre-gl/dist/maplibre-gl.css";
import "./map.css";
import { Protocol } from "pmtiles";
import type { MapStyle } from "./basemap";

export type { MapStyle };

type Point = [number, number];
type Camera = { center: Point; scale: number };
type Mode = "box" | "polygon" | "pan";

// A north-up Web Mercator camera shared by the basemap and drawing tools.
// Coordinates are world pixels at MapLibre zoom 15, before viewport scaling.
const world = 512 * 2 ** 15;
const clamp = (x: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, x));
function project([lon, lat]: Point): Point {
  const y = Math.asinh(Math.tan((clamp(lat, -85.05112878, 85.05112878) * Math.PI) / 180));
  return [(lon / 360 + 0.5) * world, ((1 - y / Math.PI) * world) / 2];
}
function lngLat([x, y]: Point): Point {
  return [
    (x / world - 0.5) * 360,
    (Math.atan(Math.sinh((1 - (2 * y) / world) * Math.PI)) * 180) / Math.PI,
  ];
}

/** The explorer's Protomaps archive and glyphs, without the explorer's deck.gl
 * overlays. Keep the basemap independent of the graph and usable without WebGL. */
class Basemap {
  private base = document.querySelector<HTMLElement>(".basemap")!;
  private vector?: VectorMap;
  private style: MapStyle = "paper";
  private basemap?: typeof import("./basemap").basemap;
  private tiles = new Map<string, HTMLImageElement>();
  private fallback = false;
  private frame = 0;

  constructor(
    private map: HTMLElement,
    private camera: () => Camera,
  ) {
    this.map.dataset.style = this.style;
    this.start().catch(() => this.raster());
  }

  setStyle(style: MapStyle) {
    if (this.style === style) return;
    this.map.dataset.style = this.style = style;
    if (this.vector && this.basemap) this.vector.setStyle(this.basemap(style));
  }

  private async start() {
    const [gl, { basemap }] = await Promise.all([import("maplibre-gl"), import("./basemap")]);
    this.basemap = basemap;
    gl.setWorkerUrl(workerUrl);
    gl.addProtocol("pmtiles", new Protocol().tile);
    const { center, scale } = this.camera();
    const view = (this.vector = new gl.Map({
      container: this.base,
      interactive: false,
      attributionControl: false, // The same visible credit also covers the raster fallback.
      renderWorldCopies: false,
      center: lngLat(center),
      zoom: 15 + Math.log2(scale),
      style: basemap(this.style),
    }));
    this.map.dataset.basemap = "protomaps";
    // Clear the timeout on the first tile. A busy GPU can defer the load event
    // even when the map is already usable.
    const timeout = window.setTimeout(() => this.raster(), 25000);
    const firstTile = view.on("sourcedata", ({ tile }) => {
      if (!tile) return;
      clearTimeout(timeout);
      firstTile.unsubscribe();
    });
    view.on("error", () => this.raster());
    view.on("webglcontextlost", () => this.raster());
  }

  // Never bounce between providers on repeated errors. Let MapLibre finish its
  // current event before disposing of its canvas and tile requests.
  private raster() {
    if (this.fallback) return;
    this.fallback = true;
    requestAnimationFrame(() => {
      this.vector?.remove();
      this.vector = undefined;
      this.base.replaceChildren();
      this.map.dataset.basemap = "osm";
      this.draw();
    });
  }

  draw() {
    if (this.frame) return;
    this.frame = requestAnimationFrame(() => {
      this.frame = 0;
      const { center, scale } = this.camera();
      if (this.vector) this.vector.jumpTo({ center: lngLat(center), zoom: 15 + Math.log2(scale) });
      else if (this.fallback) this.paintTiles(center, scale);
    });
  }

  // Only request the currently visible tiles. Reposition the same image nodes
  // while dragging, and leave caching to the browser and OSM's HTTP headers.
  private paintTiles([x, y]: Point, scale: number) {
    const z = clamp(Math.round(16 + Math.log2(scale)), 0, 19);
    const side = (world * scale) / 2 ** z;
    const w = this.map.clientWidth,
      h = this.map.clientHeight;
    const left = x * scale - w / 2,
      top = y * scale - h / 2;
    const keep = new Set<string>();
    for (let i = Math.floor(left / side); i < (left + w) / side; i++) {
      for (let j = Math.floor(top / side); j < (top + h) / side; j++) {
        if (i < 0 || j < 0 || i >= 2 ** z || j >= 2 ** z) continue;
        const key = `${z}/${i}/${j}`;
        keep.add(key);
        let tile = this.tiles.get(key);
        if (!tile) {
          tile = new Image();
          tile.alt = "";
          tile.onerror = () => {
            if (this.tiles.has(key)) this.map.dataset.basemap = "unavailable";
          };
          tile.onload = () => {
            this.map.dataset.basemap = "osm";
          };
          tile.src = `https://tile.openstreetmap.org/${key}.png`;
          this.tiles.set(key, tile);
          this.base.append(tile);
        }
        tile.style.cssText = `position:absolute;left:${i * side - left}px;top:${j * side - top}px;width:${side + 0.5}px;height:${side + 0.5}px`;
      }
    }
    for (const [key, tile] of this.tiles) {
      if (keep.has(key)) continue;
      tile.remove();
      this.tiles.delete(key);
    }
  }
}

// Keep coordinates local to avoid rounding in the SVG transform at street zoom.
function pathData(geometry: GeoJSON.Geometry, origin: Point): string {
  const line = (positions: GeoJSON.Position[]) =>
    positions
      .map(([lon, lat], i) => {
        const [x, y] = project([lon, lat]);
        return `${i ? "L" : "M"}${(x - origin[0]).toFixed(3)},${(y - origin[1]).toFixed(3)}`;
      })
      .join("");
  const ring = (positions: GeoJSON.Position[]) => line(positions) + "Z";
  switch (geometry.type) {
    case "Polygon":
      return geometry.coordinates.map(ring).join("");
    case "MultiPolygon":
      return geometry.coordinates.flat().map(ring).join("");
    case "LineString":
      return line(geometry.coordinates);
    case "MultiLineString":
      return geometry.coordinates.map(line).join("");
    default:
      return ""; // Points have their own interactive markers.
  }
}

// Opening polygon in ground metres, about six by four city blocks.
const shape: Point[] = [
  [-332, -100],
  [-151, -210],
  [196, -178],
  [268, -31],
  [108, 196],
  [-257, 124],
];
const distance = (a: Point, b: Point) => Math.hypot(a[0] - b[0], a[1] - b[1]);
const midpoint = (a: Point, b: Point): Point => [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];

/** Reject crossings, a backtracked edge and the zero-area case. */
function simple(ring: Point[]) {
  const cross = ([x, y]: Point, [a, b]: Point, [c, d]: Point) => (a - x) * (d - y) - (b - y) * (c - x);
  let area = 0;
  for (let i = 0; i < ring.length; i++) {
    const a = ring[i],
      b = ring[(i + 1) % ring.length];
    area += cross([0, 0], a, b);
    for (let j = i + 2; j < ring.length; j++) {
      if (!i && j === ring.length - 1) continue;
      const c = ring[j],
        d = ring[(j + 1) % ring.length];
      // Collinear segments on different sides of a concavity can be disjoint.
      if (
        [0, 1].some(
          (k) =>
            Math.max(a[k], b[k]) < Math.min(c[k], d[k]) || Math.max(c[k], d[k]) < Math.min(a[k], b[k]),
        )
      )
        continue;
      if (cross(a, b, c) * cross(a, b, d) <= 0 && cross(c, d, a) * cross(c, d, b) <= 0) return false;
    }
  }
  return Math.abs(area) > 1;
}

type Marker = { el: HTMLButtonElement; at: Point; gap: number };

/** Distance to the nearest marker in world pixels. Recalculate on import
 * only. Zoom changes all screen distances by the same scale factor. */
function markerSpacing(markers: Marker[]) {
  markers.sort((a, b) => a.at[0] - b.at[0]);
  for (const [i, a] of markers.entries()) {
    // Once the horizontal separation exceeds the best gap, stop looking.
    for (let j = i + 1; j < markers.length && markers[j].at[0] - a.at[0] < a.gap; j++) {
      const b = markers[j];
      a.gap = Math.min(a.gap, distance(a.at, b.at));
    }
    for (let j = i - 1; j >= 0 && a.at[0] - markers[j].at[0] < a.gap; j--) {
      a.gap = Math.min(a.gap, distance(a.at, markers[j].at));
    }
  }
}

export class StreetMap {
  private map = document.querySelector<HTMLElement>("#map")!;
  private base = new Basemap(this.map, () => ({ center: this.center, scale: this.scale }));
  private features = document.querySelector<SVGGElement>("#features g")!;
  private origin: Point = [0, 0];
  private paths = new Map<string, SVGPathElement[]>();
  private ink = document.querySelector<SVGElement>("#drawing")!;
  private hint = document.querySelector<HTMLElement>("#hint")!;
  private finish = document.querySelector<HTMLButtonElement>("#finish")!;
  private markers = new Map<string, Marker>();
  private group?: Set<string>;
  private links: Link[] = [];
  private focus: string | null = null;
  private center: Point = [0, 0];
  private offset: Point = [0, 0];
  private home: Point = [0, 0];
  private scale = 1;
  private fitted = true;
  private beforeStreets?: Camera;
  private mode: Mode = "pan";
  private ring: Point[] = [];
  private draft: Point[] = [];
  private drag?: { start: Point; center: Point; target: string | null };

  constructor(
    private commit: (ring: Point[]) => void,
    private select: (id: string | null) => void,
    hover: (id: string | null) => void,
  ) {
    const map = this.map;
    for (const button of document.querySelectorAll<HTMLButtonElement>("[data-mode]")) {
      button.onclick = () => this.tool(button.dataset.mode as Mode);
    }
    document.getElementById("closer")!.onclick = () => this.zoom(2);
    document.getElementById("farther")!.onclick = () => this.zoom(0.5);
    document.getElementById("recenter")!.onclick = () => this.fit();
    document.getElementById("cancel")!.onclick = () => this.tool("pan");
    this.finish.onclick = () => this.done();
    new ResizeObserver(() => (this.fitted ? this.fit() : this.move())).observe(map);
    const marker = (e: PointerEvent) => (e.target as HTMLElement).dataset.id ?? null;
    const pointer = (e: MouseEvent): Point => {
      const rect = map.getBoundingClientRect();
      return [clamp(e.clientX - rect.x, 0, rect.width), clamp(e.clientY - rect.y, 0, rect.height)];
    };
    const touches = new Map<number, Point>();
    map.addEventListener(
      "wheel",
      (e) => {
        if (!e.ctrlKey && !e.metaKey) return;
        e.preventDefault();
        this.zoom(Math.pow(2, clamp(-e.deltaY / 120, -1, 1)), pointer(e));
      },
      { passive: false },
    );
    map.ondblclick = (e) => {
      if (this.mode === "pan" && e.target === map) this.zoom(2, pointer(e));
    };
    map.onpointerover = (e) => {
      if (!this.drag && this.mode !== "polygon") hover(marker(e));
    };
    map.onpointerleave = () => hover(null);
    map.onpointerdown = (e) => {
      if (e.button) return;
      map.setPointerCapture(e.pointerId);
      if (e.pointerType === "touch") {
        touches.set(e.pointerId, pointer(e));
        if (touches.size > 1) return this.tool("pan");
      }
      if (!e.isPrimary) return;
      this.drag = { start: pointer(e), center: this.center, target: marker(e) };
    };
    map.onpointermove = (e) => {
      const p = pointer(e);
      if (touches.has(e.pointerId)) {
        const [a, b] = touches.values();
        touches.set(e.pointerId, p);
        if (touches.size === 2) {
          const [c, d] = touches.values();
          this.zoom(distance(c, d) / Math.max(1, distance(a, b)), midpoint(a, b), midpoint(c, d));
          return;
        }
      }
      if (!e.isPrimary) return;
      if (this.mode === "polygon" && this.draft.length) {
        this.paint(this.world(p));
      } else if (this.drag) {
        const { start, center } = this.drag;
        if (distance(start, p) < 4) return;
        if (this.mode === "pan") {
          this.center = [
            center[0] + (start[0] - p[0]) / this.scale,
            center[1] + (start[1] - p[1]) / this.scale,
          ];
          this.move();
        } else if (this.mode === "box") this.box(start, p);
      }
    };
    map.onpointercancel = (e) => {
      touches.delete(e.pointerId);
      this.tool("pan");
    };
    map.onpointerup = (e) => {
      touches.delete(e.pointerId);
      if (!e.isPrimary || !this.drag) return;
      const p = pointer(e),
        { start, target } = this.drag;
      this.drag = undefined;
      if (this.mode === "polygon") {
        const first = this.draft[0];
        if (this.draft.length >= 3 && distance(p, this.screen(first)) < 16) return this.done();
        const last = this.draft.at(-1);
        if (last && distance(p, this.screen(last)) < 4) return;
        this.draft.push(this.world(p));
        this.message(this.draft.length < 3 ? "Add another corner" : "Tap the first corner to close");
        this.paint();
      } else if (this.mode === "box" && distance(start, p) >= 4) {
        this.box(start, p);
        this.done();
      } else if (distance(start, p) < 4) {
        this.draft = [];
        this.paint();
        this.select(target);
      }
    };
    map.onkeydown = (e) => {
      if (e.ctrlKey || e.metaKey) return;
      if (e.key === "+" || e.key === "=") this.zoom(2);
      if (e.key === "-") this.zoom(0.5);
      if (e.key === "Home") {
        e.preventDefault();
        this.fit();
      }
      const steps: Record<string, Point> = {
        ArrowRight: [1, 0],
        ArrowLeft: [-1, 0],
        ArrowUp: [0, -1],
        ArrowDown: [0, 1],
      };
      if (steps[e.key]) {
        e.preventDefault();
        const [dx, dy] = steps[e.key];
        this.center = [this.center[0] + (dx * 50) / this.scale, this.center[1] + (dy * 50) / this.scale];
        this.move();
      }
    };
    document.addEventListener("keydown", (e) => {
      if (e.key === "Escape") this.tool("pan");
      if (map.contains(e.target as Element) && this.mode === "polygon" && this.draft.length) {
        if (e.key === "Enter" && this.draft.length >= 3) this.done();
        if (e.key === "Backspace") {
          e.preventDefault();
          this.draft.pop();
          this.message("Click to add a corner");
          this.paint();
        }
      }
    });
  }

  setStyle(style: MapStyle) {
    this.base.setStyle(style);
  }

  jump(lon: number, lat: number) {
    const [x, y] = project([lon, lat]);
    const pixels = world / (40075016.686 * Math.cos((clamp(lat, -85, 85) * Math.PI) / 180));
    const pad = pixels * 335;
    this.home = [clamp(x, pad, world - pad), clamp(y, pad, world - pad)];
    this.ring = shape.map(([x, y]) => [this.home[0] + x * pixels, this.home[1] + y * pixels]);
    this.fit();
    this.tool("box");
    this.commit(this.ring.map(lngLat));
  }

  private message(s: string) {
    this.hint.hidden = !s;
    this.hint.querySelector("span")!.textContent = s;
    this.finish.hidden = this.mode !== "polygon" || this.draft.length < 3;
  }

  private tool(mode: Mode) {
    this.mode = mode;
    this.map.dataset.mode = mode;
    this.draft = [];
    this.drag = undefined;
    for (const b of document.querySelectorAll<HTMLElement>("button[data-mode]")) {
      b.setAttribute("aria-pressed", String(mode === b.dataset.mode));
    }
    this.message(
      mode === "box" ? "Drag to draw a box" : mode === "polygon" ? "Click to add corners" : "",
    );
    this.paint();
  }

  private box([x, y]: Point, [a, b]: Point) {
    this.draft = [this.world([x, y]), this.world([a, y]), this.world([a, b]), this.world([x, b])];
    this.paint();
  }

  private done() {
    if (!simple(this.draft.map((p) => this.screen(p)))) {
      this.draft = [];
      this.message(this.mode === "box" ? "Drag a wider box" : "Draw again without crossing edges");
      this.paint();
      return;
    }
    this.beforeStreets = undefined;
    this.ring = this.draft;
    const xs = this.ring.map((p) => p[0]),
      ys = this.ring.map((p) => p[1]);
    this.home = [(Math.max(...xs) + Math.min(...xs)) / 2, (Math.max(...ys) + Math.min(...ys)) / 2];
    this.tool("pan");
    this.commit(this.ring.map(lngLat));
  }

  private fit() {
    if (!this.ring.length) return;
    this.center = this.home;
    const w = Math.max(...this.ring.map((p) => Math.abs(p[0] - this.home[0])));
    const h = Math.max(...this.ring.map((p) => Math.abs(p[1] - this.home[1])));
    this.scale = Math.min(this.map.clientWidth / (w * 2.7), this.map.clientHeight / (h * 2.8));
    this.move();
    this.fitted = true;
  }

  // Sampling by connectivity can leave a whole street graph in a few
  // pixels. Zoom just that view, keeping the selected ring unchanged.
  // A manual zoom, pan or new drawing takes ownership of the camera.
  private frameStreets(places: Place[]) {
    if (!this.fitted || !places.length) return;
    const previous = this.beforeStreets ?? { center: this.center, scale: this.scale };
    if (
      this.features.childElementCount &&
      places.every((p) => p.kind === "junction" || p.kind === "route" || p.kind === "reach")
    ) {
      const xs: number[] = [],
        ys: number[] = [];
      for (const { at } of this.markers.values()) {
        xs.push(at[0]);
        ys.push(at[1]);
      }
      // getBBox measures the group's paths before the map's transform.
      // Include street curves, route lines and the full isochrone polygon.
      const { x, y, width, height } = this.features.getBBox();
      xs.push(this.origin[0] + x, this.origin[0] + x + width);
      ys.push(this.origin[1] + y, this.origin[1] + y + height);
      const west = Math.min(...xs),
        east = Math.max(...xs),
        north = Math.min(...ys),
        south = Math.max(...ys);
      const scale = Math.min(
        previous.scale * 4,
        (this.map.clientWidth * 0.68) / (east - west),
        (this.map.clientHeight * 0.68) / (south - north),
      );
      if (scale > previous.scale * 1.8) {
        this.center = [(west + east) / 2, (north + south) / 2];
        this.scale = scale;
        this.move();
        this.fitted = true;
        this.beforeStreets = previous;
        return;
      }
    }
    if (this.beforeStreets) {
      this.center = previous.center;
      this.scale = previous.scale;
      this.move();
      this.fitted = true;
    }
  }

  private zoom(factor: number, anchor?: Point, target = anchor) {
    const at = anchor && this.world(anchor);
    this.scale *= factor;
    this.move(at, target);
  }

  // One world copy so the submitted ring has WGS 84 longitudes even at
  // the edge of the map. Scale is CSS pixels per zoom-15 world pixel.
  private move(anchor?: Point, target?: Point) {
    this.fitted = false;
    this.beforeStreets = undefined;
    const w = this.map.clientWidth,
      h = this.map.clientHeight;
    if (!w || !h) return;
    const min = Math.max(w, h) / world,
      max = 2 ** 5;
    this.scale = clamp(this.scale, min, max);
    const dx = w / (2 * this.scale),
      dy = h / (2 * this.scale);
    if (anchor && target)
      this.center = [anchor[0] + dx - target[0] / this.scale, anchor[1] + dy - target[1] / this.scale];
    this.center = [clamp(this.center[0], dx, world - dx), clamp(this.center[1], dy, world - dy)];
    this.offset = [w / 2 - this.center[0] * this.scale, h / 2 - this.center[1] * this.scale];
    this.base.draw();
    this.paint();
    document.querySelector<HTMLButtonElement>("#closer")!.disabled = this.scale >= max;
    document.querySelector<HTMLButtonElement>("#farther")!.disabled = this.scale <= min;
  }

  private world([x, y]: Point): Point {
    return [(x - this.offset[0]) / this.scale, (y - this.offset[1]) / this.scale];
  }

  private screen([x, y]: Point): Point {
    return [x * this.scale + this.offset[0], y * this.scale + this.offset[1]];
  }

  private paint(cursor?: Point) {
    // Read the viewport only once before positioning the markers. Interleaving
    // their style writes with clientWidth reads forces a layout per point.
    const { clientWidth: w, clientHeight: h } = this.map;
    const [x, y] = this.screen(this.origin);
    this.features.setAttribute("transform", `translate(${x} ${y}) scale(${this.scale})`);
    const drawing = this.draft.length > 0;
    const points = (drawing ? this.draft : this.ring).map((p) => this.screen(p));
    const outline = cursor ? [...points, this.screen(cursor)] : points;
    this.ink.innerHTML =
      `<polygon points="${outline.join(" ")}"/>` +
      points
        .map(([a, b], i) => `<circle cx="${a}" cy="${b}" r="${drawing && i === 0 ? 6 : 4.5}"/>`)
        .join("");
    this.map.classList.toggle("drawing", drawing);
    const name = document.getElementById("place-name")!;
    const place = this.focus && this.markers.get(this.focus);
    name.hidden = !place || drawing;
    if (place && !drawing) {
      const [a, b] = this.screen(place.at);
      name.hidden = a < 0 || a > w || b < 0 || b > h;
      name.textContent = place.el.dataset.name!;
      name.style.left = clamp(a, 100, w - 100) + "px";
      name.style.top = (b < 46 ? b + 18 : b - 44) + "px";
      // Trace only relationships without their own geometry. A two-way
      // relationship needs just one line between its endpoints here.
      const traced = new Set<string>();
      for (const edge of this.links) {
        if (edge.geometry || edge.type === "ROUTE_STEP") continue;
        if (edge.from !== this.focus && edge.to !== this.focus) continue;
        const key = edge.from === this.focus ? edge.to : edge.from;
        if (traced.has(key)) continue;
        traced.add(key);
        const other = this.markers.get(key);
        if (!other) continue;
        const [c, d] = this.screen(other.at);
        this.ink.insertAdjacentHTML("beforeend", `<line x1="${a}" y1="${b}" x2="${c}" y2="${d}"/>`);
      }
    }
    for (const { el, at, gap } of this.markers.values()) {
      const room = gap * this.scale;
      el.classList.toggle("compact", room < 16);
      el.classList.toggle("symbol", room > 44);
      const [left, top] = this.screen(at);
      el.hidden = left < 0 || left > w || top < 0 || top > h;
      el.style.left = left + "px";
      el.style.top = top + "px";
    }
  }

  private drawFeature(geometry: GeoJSON.Geometry, color: string, ids: string[]) {
    const d = pathData(geometry, this.origin);
    if (!d) return;
    const polygon = geometry.type.endsWith("Polygon");
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", d);
    path.setAttribute("vector-effect", "non-scaling-stroke");
    path.setAttribute("stroke", color);
    path.setAttribute("stroke-linecap", "round");
    path.setAttribute("stroke-linejoin", "round");
    path.setAttribute("stroke-width", polygon ? "1.5" : ids.length === 2 ? "1.8" : "4");
    path.setAttribute("stroke-opacity", ids.length === 2 ? "0.55" : "0.9");
    path.setAttribute("fill", polygon ? color : "none");
    path.setAttribute("fill-rule", "evenodd");
    path.setAttribute("fill-opacity", "0.18");
    this.features.append(path);
    for (const id of ids) {
      const paths = this.paths.get(id) ?? [];
      paths.push(path);
      this.paths.set(id, paths);
    }
  }

  show(places: Place[], links: Link[] = []) {
    this.origin = this.home;
    this.links = links;
    this.focus = null;
    this.group = undefined;
    this.map.classList.remove("group");
    this.features.replaceChildren();
    this.paths.clear();
    for (const edge of links) {
      if (edge.geometry) this.drawFeature(edge.geometry, colors.junction, [edge.from, edge.to]);
    }
    const group = document.getElementById("markers")!;
    group.replaceChildren();
    group.classList.toggle("dense", places.length > 60);
    this.markers.clear();
    for (const p of places) {
      if (p.geometry) this.drawFeature(p.geometry, colors[p.kind], [p.id]);
      const el = document.createElement("button");
      el.dataset.id = p.id;
      el.dataset.kind = p.kind;
      el.setAttribute("aria-label", p.name + ", " + kinds[p.kind]);
      el.dataset.name = p.name;
      el.style.background = colors[p.kind];
      if (!["building", "address", "junction"].includes(p.kind)) el.innerHTML = symbol(p.kind);
      el.onclick = (e) => {
        if (e.detail === 0) this.select(p.id);
      };
      group.append(el);
      this.markers.set(p.id, { el, at: project(p.at), gap: Infinity });
    }
    markerSpacing([...this.markers.values()]);
    this.frameStreets(places);
    this.paint();
  }

  highlight(id: string | null) {
    if (id === this.focus && !this.group) return;
    this.emphasize(id);
  }

  // Graph clusters are a view of existing features. Preserve every marker,
  // including coincident ones, in its exact position on the map.
  highlightGroup(ids: readonly string[]) {
    this.emphasize(null, ids.length ? new Set(ids) : undefined);
  }

  private emphasize(id: string | null, group?: Set<string>) {
    this.focus = id;
    this.group = group;
    this.map.classList.toggle("group", !!group);
    const paths = new Set<Element>();
    for (const [key, { el }] of this.markers) {
      const active = key === id || !!group?.has(key);
      el.classList.toggle("active", active);
      if (active) for (const path of this.paths.get(key) ?? []) paths.add(path);
    }
    for (const path of this.features.children) path.classList.toggle("active", paths.has(path));
    this.paint();
  }
}
