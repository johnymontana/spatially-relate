import { inRing } from "../selection";
import { LANDING_SEGMENTS } from "../store/queries";
import type { Dataset, Segment } from "./ingest";
import type { Kind, Options, Place, Ring, Step } from "./model";

export const layers = {
  Place: "Places",
  Address: "Addresses",
  Building: "Buildings",
  Stop: "Transit stops",
  GreenSpace: "Green spaces",
  Junction: "Street network",
  Parcel: "Parcels",
};
export type Layer = keyof typeof layers;

export interface Settings {
  layers: Layer[];
  limit: number;
  kinds: Kind[];
  from: Layer;
  to: Layer;
  near: boolean;
  distance: number;
  geometry: boolean;
  directed: boolean;
  nearest: boolean;
  k: number;
  topology: string;
  metrics: boolean;
  tolerance: string;
  mesh: string;
  cells: boolean;
  res: number;
  snap: boolean;
  matrix: boolean;
  facility: boolean;
  profile: "walk" | "bike" | "drive";
  weight: "time" | "distance";
  snapLimit: number;
  reach: boolean;
  band: number;
  path: boolean;
  origin: string;
  destination: string;
  any: boolean;
}

// Spread points across the whole selection, instead of truncating in tile
// order. This also separates overlapping POIs in very dense city centres.
function spread(points: Place[], limit: number) {
  if (points.length <= limit) return points;
  const scale = Math.cos((points[0].at[1] * Math.PI) / 180);
  const distances = points.map(() => Infinity);
  const selected: Place[] = [];
  let index = 0;
  while (selected.length < limit) {
    const last = points[index];
    selected.push(last);
    distances[index] = -1;
    for (const [i, p] of points.entries()) {
      const dx = (p.at[0] - last.at[0]) * scale;
      const dy = p.at[1] - last.at[1];
      distances[i] = Math.min(distances[i], dx * dx + dy * dy);
      if (distances[i] > distances[index]) index = i;
    }
  }
  return selected;
}

// Preserve street connectivity when the graph is limited. Visit neighbours
// of the most central junction first, then any remaining components.
function streets(points: Place[], segments: Segment[], limit: number) {
  if (points.length <= limit) return points;
  const byID = new Map(points.map((p) => [p.id, p]));
  const next = new Map(points.map((p) => [p.id, new Set<string>()]));
  for (const edge of segments) {
    if (byID.has(edge.from) && byID.has(edge.to)) {
      next.get(edge.from)!.add(edge.to);
      next.get(edge.to)!.add(edge.from);
    }
  }
  const found = new Set<string>();
  for (const p of centralFirst(points)) {
    if (found.has(p.id)) continue;
    const queue = new Set([p.id]);
    for (const key of queue) {
      found.add(key);
      if (found.size === limit) return Array.from(found, (id) => byID.get(id)!);
      for (const other of next.get(key)!) queue.add(other);
    }
  }
  return points;
}

function centralFirst(points: Place[]) {
  const [x, y] = points.reduce(
    ([x, y], p) => [x + p.at[0] / points.length, y + p.at[1] / points.length],
    [0, 0],
  );
  const scale = Math.cos((y * Math.PI) / 180);
  const distance = ({ at }: Place) => Math.hypot(scale * (at[0] - x), at[1] - y);
  return [...points].sort((a, b) => distance(a) - distance(b));
}

/** Choose an origin near the centre in a well-connected part of the sample.
 * BFS only picks a reachable example destination. geo-route computes the
 * actual minimum-cost path and reachable area for the requested profile. */
function endpoints(arcs: Segment[], junctions: Place[], s: Settings) {
  const next = new Map<string, string[]>();
  for (const { from, to } of arcs) {
    if (!next.has(from)) next.set(from, []);
    next.get(from)!.push(to);
  }
  const nearCenter = centralFirst(junctions);
  let best: string[] = [];
  const starts = junctions.filter((p) => next.has(p.id));
  for (const { id } of nearCenter) {
    if (!next.has(id)) continue;
    const reached = new Set([id]);
    for (const point of reached) {
      for (const target of next.get(point) ?? []) reached.add(target);
    }
    if (s.origin === id) {
      best = [...reached];
      break;
    }
    if (reached.size > best.length) best = [...reached];
    if (!s.origin && best.length === junctions.length) break;
  }
  const reachable = new Set(best.slice(1));
  const ends = junctions.filter((p) => reachable.has(p.id));
  return {
    starts,
    ends,
    origin: best[0],
    destination: ends.find((p) => p.id === s.destination)?.id ?? best[best.length - 1],
  };
}

/** Shared by the page and exported live loaders. Preserve the geometry
 * selected by the representative point, including polygon boundaries and
 * street curves. */
export function selectFeatures(
  ring: Ring,
  s: Pick<Settings, "layers" | "kinds" | "limit">,
  input: Dataset,
) {
  const steps: Step[] = [];
  const counts = new Map<Layer, number>();
  const notes: string[] = [];
  let parcels: Place[] = [];
  const available = new Map<Layer, number>();
  let junctions: Place[] = [];
  for (const label of s.layers) {
    const source = (input[label] ?? []).filter(
      (p) => inRing(p.at, ring) && (label !== "Place" || s.kinds.includes(p.kind)),
    );
    available.set(label, source.length);
    const selected =
      label === "Junction" ? streets(source, input.segments ?? [], s.limit) : spread(source, s.limit);
    counts.set(label, selected.length);
    if (!selected.length) {
      notes.push(
        label === "Parcel"
          ? "No parcels here. They cover Wisconsin so far."
          : "No " + layers[label].toLowerCase() + " here.",
      );
      continue;
    }
    if (label === "Junction") junctions = selected;
    if (label === "Parcel") parcels = selected;
    const features = selected.map(({ id, name, kind, geometry, at, properties }) => ({
      type: "Feature",
      id,
      properties: { ...properties, name, kind },
      geometry: geometry ?? { type: "Point", coordinates: at },
    }));
    steps.push({
      tool: "geo-import",
      file: label + ".geojson",
      content: JSON.stringify({ type: "FeatureCollection", features }),
      options: { label, strict: true },
    });
  }
  const ids = new Set(junctions.map((n) => n.id));
  const segments = (input.segments ?? []).filter((r) => ids.has(r.from) && ids.has(r.to));
  if (segments.length) {
    steps.push({
      tool: "cypher",
      query: LANDING_SEGMENTS,
      params: { rows: segments.map((r) => ({ ...r, subtype: "road" })) },
    });
  } else if (junctions.length) notes.push("Include both ends of a street segment to connect junctions.");

  return { steps, counts, available, notes, junctions, segments, parcels };
}

/** One ordered, replayable description for WASM, JavaScript and the CLI. */
export function recipe(ring: Ring, s: Settings, input: Dataset) {
  const { steps, counts, available, notes, junctions, segments, parcels } = selectFeatures(ring, s, input);
  const { from, to, profile, weight, k } = s;
  const enrich = (options: Options) => steps.push({ tool: "geo-enrich", options: { from, ...options } });
  const directed: Options = s.directed ? { directed: true } : {};
  if (counts.get(from)) {
    if (counts.get(to)) {
      const both = from === to ? directed : {};
      if (s.near)
        enrich({
          to,
          predicate: "dwithin",
          "distance-m": s.distance,
          props: ["distanceM"],
          ...both,
          ...(s.geometry ? { geometry: true } : {}),
        });
      if (s.nearest) enrich({ to, predicate: "knn", k, type: "KNN", props: ["distanceM"] });
      if (s.topology) {
        const symmetric = !["within", "contains", "covers"].includes(s.topology);
        const topology: Options = { to, predicate: s.topology, ...(symmetric ? both : {}) };
        if (s.metrics) topology.props = ["overlapAreaM2", "overlapFraction", "sharedBoundaryM"];
        if (s.topology === "touches" || s.metrics) topology["tolerance-m"] = s.tolerance;
        enrich(topology);
      }
    }
    if (s.cells) enrich({ predicate: "h3", res: s.res });
    if (s.mesh) {
      if (counts.get(from)! >= 3) enrich({ predicate: s.mesh, type: s.mesh.toUpperCase() });
      else notes.push("A mesh needs at least three features.");
    }
  }

  let choices: ReturnType<typeof endpoints> | undefined;
  if (segments.length && (s.snap || s.matrix || s.facility || s.path || s.reach)) {
    const access = { walk: "foot", bike: "bike", drive: "car" } as const;
    const arcs = segments.filter((r) => r[access[profile]]);
    if (!arcs.length) notes.push("No streets support this travel mode here.");
    else {
      const snap: Options = { "snap-label": from, "max-snap-m": s.snapLimit };
      if (s.any) snap["any-component"] = true;
      const route = (options: Options) =>
        steps.push({ tool: "geo-route", options: { profile, ...options } });
      if (counts.get(from)) {
        if (s.snap) route({ mode: "snap", ...snap });
        if (s.matrix) route({ mode: "matrix", weight, k, ...snap });
        if (s.facility && counts.get(to))
          route({ mode: "nearest-facility", weight, k, ...snap, "facility-label": to });
      }
      if (s.reach || s.path) {
        choices = endpoints(arcs, junctions, s);
        const { origin, destination } = choices;
        if (s.reach)
          route({ mode: "isochrone", origin, weight, bands: [String(s.band)], reachable: true });
        if (s.path)
          steps.push({
            tool: "geo-route",
            options: { mode: "pairs", profile, weight, pairs: "pairs.csv", steps: true },
            pairs: `fromKey,toKey\n${origin},${destination}\n`,
          });
      }
    }
  }
  return {
    ring,
    settings: s,
    steps,
    counts,
    available,
    notes,
    choices,
    release: input.release,
    parcels,
    parcelRelease: input.parcelRelease,
    parcelCredit: input.parcelCredit,
  };
}
