/** One disposable in-memory graph per drawing. The full explorer's
 * persistent stores and tab lock are independent of this demo. */
import { RelateDb } from "@relate/relate-wasm";
import { enrich, importFile, route } from "../gen/relate_geo_web.js";
import { parseWkt } from "../geo";
import { LANDING_EDGES, LANDING_NODES } from "../store/queries";
import type { Link, Place, Request, Result, Snapshot, Step } from "./model";
import type { Layer } from "./recipe";
import { initDemo } from "./runtime";

const ctx = self as unknown as DedicatedWorkerGlobalScope;
type H3 = typeof import("h3-js");

function execute<T>(db: RelateDb, query: string, params?: Record<string, unknown>): T[] {
  const { rows, error } = JSON.parse(db.execute(query, JSON.stringify(params)));
  if (error) throw new Error(error);
  return rows;
}

/** These are the same inputs the demo offers for replay at the CLI. */
function runStep(db: RelateDb, step: Step) {
  if (step.tool === "cypher") {
    execute(db, step.query, step.params);
    return;
  }
  const options = JSON.stringify(step.options);
  let summary: string;
  switch (step.tool) {
    case "geo-import": {
      const bytes = new TextEncoder().encode(step.content);
      summary = importFile(db, "geojson", bytes, undefined, step.file, options);
      break;
    }
    case "geo-enrich":
      summary = enrich(db, options);
      break;
    case "geo-route":
      summary = route(db, options, step.pairs);
      break;
  }
  const { status, message } = JSON.parse(summary);
  if (status !== "complete") throw new Error(message || status);
}

interface Located {
  loc: { longitude: number; latitude: number };
  geom: string;
}

type NodeRow = Snapshot["nodes"][number] &
  (
    | { label: Layer; props: Located & Pick<Place, "kind" | "name"> }
    | { label: "H3Cell"; props: { res: number } }
    | { label: "Isochrone"; props: Located & { band: number; unit: string } }
    | { label: "RoutePath"; props: Located & { cost: number; unit: string } }
  );

// NVL and the map share a single ID space. Keep the original keys in the
// snapshot and qualify only display IDs with the label of each endpoint.
function viewId(label: string, key: string) {
  return label + ":" + key;
}

function place({ id: key, label, props }: NodeRow, h3?: H3): Place {
  const id = viewId(label, key);
  // geo-enrich stores H3 indexes and resolution. Reconstruct each cell
  // from its actual index, independent of which places were selected.
  if (label === "H3Cell") {
    if (!h3) throw new Error("The H3 library did not load.");
    const [lat, lon] = h3.cellToLatLng(key);
    return {
      id,
      name: `H3 ${key}`,
      kind: "cell",
      at: [lon, lat],
      geometry: { type: "Polygon", coordinates: [h3.cellToBoundary(key, true)] },
    };
  }

  const at: Place["at"] = [props.loc.longitude, props.loc.latitude];
  const geometry = parseWkt(props.geom) ?? undefined;
  if (label === "Isochrone") {
    const band = props.unit === "s" ? `${props.band / 60} min` : `${props.band} m`;
    return { id, kind: "reach", name: `${band} reach`, at, geometry };
  }
  if (label === "RoutePath") {
    return {
      id,
      kind: "route",
      name: `Route · ${Math.round(props.cost)} ${props.unit}`,
      at,
      geometry,
    };
  }
  const properties: NonNullable<Place["properties"]> = {};
  for (const key of [
    "basic_category",
    "address",
    "class",
    "subtype",
    "height",
    "num_floors",
    "street",
    "postcode",
    "country",
    "operating_status",
    "confidence",
    "source",
    "provider",
    "license",
    "parcelId",
    "locality",
    "useClass",
    "totalValue",
    "valueKind",
    "currency",
    "stackSize",
    "rollYear",
  ]) {
    const value = props[key];
    if (typeof value === "string" || typeof value === "number" || typeof value === "boolean")
      properties[key] = value;
  }
  return { id, kind: props.kind, name: props.name || key, at, geometry, properties };
}

type EdgeRow = Snapshot["edges"][number] & {
  id: number;
  props: {
    name?: string;
    geom?: string;
    distanceM?: number;
    lengthM?: number;
    costS?: number;
    rank?: number;
    overlapAreaM2?: number;
    overlapFraction?: number;
    sharedBoundaryM?: number;
    seq?: number;
  };
};

function link({ id, from, fromLabel, to, toLabel, type, props }: EdgeRow): Link {
  return {
    id: `edge:${id}`,
    from: viewId(fromLabel, from),
    to: viewId(toLabel, to),
    type,
    name: props.name ?? (props.seq == null ? undefined : `Step ${props.seq + 1}`),
    metres: props.distanceM ?? props.lengthM,
    seconds: props.costS,
    rank: props.rank,
    area: props.overlapAreaM2,
    fraction: props.overlapFraction,
    boundary: props.sharedBoundaryM,
    geometry: props.geom ? (parseWkt(props.geom) ?? undefined) : undefined,
  };
}

function run({ steps }: Request, h3?: H3) {
  const db = new RelateDb();
  try {
    for (const step of steps) runStep(db, step);
    const nodes = execute<NodeRow>(db, LANDING_NODES);
    const edges = execute<EdgeRow>(db, LANDING_EDGES);
    // Capture complete property maps here. Some graph features lack a
    // geometry and others have routing or source metadata hidden in the UI.
    const snapshot: Snapshot = { nodes, edges };
    return { nodes: nodes.map((row) => place(row, h3)), edges: edges.map(link), snapshot };
  } finally {
    db.free();
  }
}

let latest: number;
ctx.onmessage = async ({ data }: MessageEvent<Request>) => {
  const { id } = data;
  latest = id;
  let result: Result;
  try {
    const cells = data.steps.some((s) => s.tool === "geo-enrich" && s.options.predicate === "h3");
    const [, h3] = await Promise.all([initDemo(), cells ? import("h3-js") : undefined]);
    // Let queued requests supersede a draw before entering synchronous WASM.
    await new Promise((resolve) => setTimeout(resolve, 0));
    if (id !== latest) return;
    const started = performance.now();
    const graph = run(data, h3);
    result = { id, ...graph, ms: Math.round(performance.now() - started) };
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    result = { id, nodes: [], edges: [], ms: 0, error: message };
  }
  if (id === latest) ctx.postMessage(result);
};
