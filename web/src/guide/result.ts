import type { GraphNode, GraphRelationship } from "../graph";
import { isCartesian, isGeographic } from "../frames";

type Fields = Record<string, unknown>;
export interface Result {
  columns: string[];
  rows: Fields[];
  total: number | null;
  ms: number;
}

type Point = [number, number];
export interface LocatedNode extends GraphNode {
  frame?: string;
  props: Fields;
}

// A small patch of downtown Portland, in approximate metres from the
// centre. Use the same transform for the street layer and node positions.
export function portland(lon: number, lat: number): Point {
  return [(lon + 122.678) * 78130, (45.52 - lat) * 111140];
}

const colors: Record<string, string> = {
  Zone: "#f8ad50", Building: "#147d83", Junction: "#176b9d", Division: "#6551ae",
  Charger: "#f8ad50", Shelf: "#147d83",
};

function node(value: Fields): LocatedNode {
  const props = value.properties as Fields;
  const label = String((value.labels as string[])[0] ?? "Node");
  const key = String(props.key ?? value.id);
  const caption = String(props.zone ?? props.name ?? props.sku ?? key);
  const loc = props.loc;
  const result: LocatedNode = {
    id: "n" + value.id, key, label, caption, props,
    color: Object.hasOwn(colors, label) ? colors[label] : "#247e87",
  };
  if (isGeographic(loc)) {
    result.at = portland(loc.longitude, loc.latitude);
    result.frame = "WGS 84";
  } else if (isCartesian(loc) && typeof props.frame === "string") {
    result.at = [loc.x * 10, -loc.y * 10];
    result.frame = props.frame;
  }
  return result;
}

function isNode(v: Fields) {
  return v.kind === "node" && v.id != null && Array.isArray(v.labels) && v.properties;
}

function isEdge(v: Fields) {
  return v.kind === "relationship" && v.id != null && v.start_node != null && v.end_node != null;
}

// Walk paths, collections and maps as well as whole entities. Relate's
// integer IDs start at 0 and are unique within each *kind* of entity.
export function graphOf(rows: Fields[]) {
  const nodes = new Map<string, LocatedNode>();
  const edges = new Map<string, GraphRelationship>();
  function collect(value: unknown) {
    if (!value || typeof value !== "object") return;
    const v = value as Fields;
    if (isNode(v)) {
      const n = node(v);
      nodes.set(n.id, n);
    } else if (isEdge(v)) {
      const id = "r" + v.id;
      edges.set(id, { id, from: "n" + v.start_node, to: "n" + v.end_node, type: String(v.type) });
    } else Object.values(v).forEach(collect);
  }
  rows.forEach(row => Object.values(row).forEach(collect));
  const all = [...nodes.values()];
  const frame = all.every(n => n.frame === all[0].frame) ? all[0]?.frame : undefined;
  const rels = [...edges.values()].filter(e => nodes.has(e.from) && nodes.has(e.to));
  return { nodes: all, rels, frame, missing: edges.size - rels.length };
}

export function summary(value: unknown): string {
  if (value == null) return "—";
  if (typeof value !== "object") return String(value);
  const v = value as Fields;
  if (isNode(v)) return node(v).caption;
  if (isEdge(v)) return String(v.type);
  if (Array.isArray(v)) return v.map(summary).join(" → ");
  return JSON.stringify(v);
}
