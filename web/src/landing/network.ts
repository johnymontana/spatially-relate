/** Overture transportation tiles carry both connector IDs and the ordered
 * references on each road. Use those IDs for connectivity. Crossings in
 * the drawing alone say nothing about bridges or grade separation. */
import { inRing } from "../selection";
import type { Place, Ring } from "./model";
import type { Segment } from "./ingest";

type Point = Place["at"];
type Ref = { connector_id: string; at: number };
type Rule = {
  access_type: string;
  between?: [number, number] | null;
  when?: {
    mode?: string[];
    heading?: "forward" | "backward";
    during?: unknown;
    vehicle?: unknown;
    using?: string[];
    recognized?: string[];
  } | null;
} | null;

function list<T>(value: unknown): T[] {
  // Nested Overture properties are JSON strings in Mapbox vector tiles.
  const parsed = typeof value === "string" ? JSON.parse(value) : value;
  return Array.isArray(parsed) ? parsed : [];
}

const foot = 1,
  bike = 2,
  car = 4;
const vehicles = bike | car;
const all = foot | vehicles;
const defaults: Record<string, number> = {
  motorway: car,
  trunk: vehicles,
  footway: foot,
  pedestrian: foot,
  steps: foot,
  cycleway: foot | bike,
  path: foot | bike,
  track: foot | bike,
  construction: 0,
  proposed: 0,
  abandoned: 0,
  raceway: 0,
  platform: 0,
};
const modes: Record<string, number> = {
  foot,
  bicycle: bike,
  motor_vehicle: car,
  car,
  vehicle: vehicles,
};

/** Mirror overture-to-graph's network::directions on a piece between two
 * references. Apply general rules before heading-specific ones. Timed and
 * vehicle-size restrictions are outside the demo's three travel profiles. */
function access(road: string, rules: Rule[], start: number, end: number) {
  let allowed = defaults[road] ?? all;
  const denied = { forward: 0, backward: 0 };
  let oneway = false;
  for (const rule of rules) {
    if (!rule) continue;
    const { access_type, when, between } = rule;
    if (when?.during || when?.vehicle) continue;
    const { heading, mode, recognized, using } = when ?? {};
    let close = access_type === "denied";
    if (close) {
      if (recognized?.length || using?.length) continue;
    } else {
      if (access_type !== "allowed" && access_type !== "designated") continue;
      close = !!(
        recognized?.some((r) => r !== "as_permitted") ||
        using?.some((u) => u === "to_farm" || u === "for_forestry")
      );
      if (!close && using?.length) continue;
    }
    const [low, high] = between ?? [0, 1];
    const extent = Math.min(end, high) - Math.max(start, low);
    if (close ? extent <= 1e-9 : extent < end - start - 1e-9) continue;
    const mask = mode?.length
      ? mode.reduce((bits, m) => bits | (modes[m] ?? 0), 0)
      : !close
        ? 0
        : heading
          ? vehicles
          : all;
    if (heading === "forward" || heading === "backward") {
      denied[heading] = close ? denied[heading] | mask : denied[heading] & ~mask;
      if (close && mask & car) oneway = true;
    } else if (!heading) {
      allowed = close ? allowed & ~mask : allowed | mask;
    }
  }
  return { forward: allowed & ~denied.forward, backward: allowed & ~denied.backward, oneway };
}

function point([x, y]: GeoJSON.Position): Point {
  return [Number(x.toFixed(7)), Number(y.toFixed(7))];
}

const radians = Math.PI / 180;
function metres([x, y]: Point, [u, v]: Point) {
  const h =
    Math.sin(((y - v) * radians) / 2) ** 2 +
    Math.cos(y * radians) * Math.cos(v * radians) * Math.sin(((x - u) * radians) / 2) ** 2;
  return 2 * 6371008.8 * Math.asin(Math.min(1, Math.sqrt(h)));
}

// Segment geometry may be clipped at a tile edge or simplified between
// junctions. Locate each end on the fragment instead of applying the full
// road's linear references to its clipped length.
function locate(line: Ring, [x, y]: Point, after = -1) {
  let offset = 0,
    error = Infinity;
  const cos = Math.cos(y * radians);
  for (let i = 1; i < line.length; i++) {
    const [a, b] = line[i - 1],
      [c, d] = line[i];
    const dx = (c - a) * cos,
      dy = d - b;
    const px = (x - a) * cos,
      py = y - b;
    const t = Math.max(0, Math.min(1, (px * dx + py * dy) / (dx * dx + dy * dy || 1)));
    const dist = Math.hypot(px - t * dx, py - t * dy);
    const candidate = i - 1 + t;
    // A loop visits its first connector twice. On a tie, prefer the first
    // projection after the piece's start so the return leg keeps its bends.
    if (dist < error || (dist === error && offset <= after && candidate > after)) {
      offset = candidate;
      error = dist;
    }
  }
  return { offset, error };
}

function piece(lines: Ring[], from: Point, to: Point): Ring {
  // An adjacent connector pair spanning two clipped tiles still describes
  // a real street connection. Approximate its shape with a chord when no
  // single fragment covers both ends within the vector tile precision.
  let best = 0.00002;
  let bends: Ring = [];
  for (const line of lines) {
    const a = locate(line, from),
      b = locate(line, to, a.offset);
    if (a.error + b.error >= best || b.offset <= a.offset) continue;
    best = a.error + b.error;
    bends = line.slice(Math.floor(a.offset) + 1, Math.ceil(b.offset));
  }
  return [from, ...bends, to];
}

export function network(
  features: GeoJSON.Feature[],
  ring: Ring,
): { Junction: Place[]; segments: Segment[] } {
  const connectors = new Map<string, Point>();
  const roads = new Map<string, { props: Record<string, unknown>; lines: Ring[] }>();
  for (const { properties: p, geometry } of features) {
    if (!p?.id) continue;
    if (p["@layer"] === "connector" && geometry.type === "Point") {
      const at = point(geometry.coordinates);
      if (inRing(at, ring)) connectors.set(p.id, at);
    } else if (p["@layer"] === "segment" && p.subtype === "road") {
      const lines =
        geometry.type === "LineString"
          ? [geometry.coordinates]
          : geometry.type === "MultiLineString"
            ? geometry.coordinates
            : [];
      if (!lines.length) continue;
      let road = roads.get(p.id);
      if (!road) roads.set(p.id, (road = { props: p, lines: [] }));
      for (const line of lines) road.lines.push(line.map(point));
    }
  }

  const streets = new Map<string, Set<string>>();
  const segments: Segment[] = [];
  for (const [sourceKey, { props, lines }] of roads) {
    const refs = list<Ref>(props.connectors).sort((a, b) => a.at - b.at);
    const road = String(props.class || "unclassified").replace(/_link$/, "");
    const name = String(props["@name"] || road.replaceAll("_", " "));
    const rules = list<Rule>(props.access_restrictions);
    for (let i = 1; i < refs.length; i++) {
      const a = refs[i - 1],
        b = refs[i];
      const start = connectors.get(a.connector_id),
        end = connectors.get(b.connector_id);
      if (!start || !end || a.at >= b.at || a.connector_id === b.connector_id) continue;
      const { forward, backward, oneway } = access(road, rules, a.at, b.at);
      if (!forward && !backward) continue;
      const line = piece(lines, start, end);
      let lengthM = 0;
      const bbox = [Infinity, Infinity, -Infinity, -Infinity];
      for (const [j, [x, y]] of line.entries()) {
        if (j) lengthM += metres(line[j - 1], line[j]);
        bbox[0] = Math.min(bbox[0], x);
        bbox[1] = Math.min(bbox[1], y);
        bbox[2] = Math.max(bbox[2], x);
        bbox[3] = Math.max(bbox[3], y);
      }
      if (!lengthM) continue;
      for (const id of [a.connector_id, b.connector_id]) {
        if (!streets.has(id)) streets.set(id, new Set());
        streets.get(id)!.add(name);
      }
      const arc = (from: string, to: string, mask: number, direction: "f" | "r") => {
        const points = direction === "f" ? line : [...line].reverse();
        segments.push({
          from: "j-" + from,
          to: "j-" + to,
          key: `${sourceKey}/${i - 1}/${direction}`,
          sourceKey,
          name,
          class: road,
          oneway,
          bbox,
          lengthM,
          foot: !!(mask & foot),
          bike: !!(mask & bike),
          car: !!(mask & car),
          geom: "LINESTRING(" + points.map((p) => p.join(" ")).join(",") + ")",
        });
      };
      if (forward) arc(a.connector_id, b.connector_id, forward, "f");
      if (backward) arc(b.connector_id, a.connector_id, backward, "r");
    }
  }
  const Junction: Place[] = Array.from(streets, ([id, names]) => ({
    id: "j-" + id,
    kind: "junction",
    name: [...names].slice(0, 2).join(" & "),
    at: connectors.get(id)!,
  }));
  return { Junction, segments };
}
