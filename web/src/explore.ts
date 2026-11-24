/** What the graph view shows: the shared selection with everything
 * related to it, or — with nothing selected — the nodes the map has in
 * view with the relationships among them and the non-spatial nodes hung
 * on them. Either way it is read from the store around a set of node
 * ids, never "the first N nodes of the store". */

import type * as maplibregl from "maplibre-gl";
import { Frames, pointOnMap } from "./frames";
import type { GraphNode, GraphRelationship } from "./graph";
import { anchor, refId, type Ref } from "./selection";
import type { StoreClient } from "./store/client";
import { GRAPH_AROUND, nodesByKeys } from "./store/queries";

/** The most nodes and relationships the graph view draws. */
export const GRAPH_NODE_CAP = 1500;
export const GRAPH_REL_CAP = 6000;
/** The most nodes with no location hung on a view's located ones. */
const FLOATING_CAP = 300;

export interface Seed extends Ref {
  id: number;
  name?: string;
  /** Map position, when the node has one. */
  at?: [number, number];
}

export interface Explored {
  nodes: GraphNode[];
  rels: GraphRelationship[];
  /** `selection` or `view`: what the graph was grown from. */
  from: "selection" | "view";
  /** True when there was more than the caps let through. */
  capped: boolean;
}

export interface ExploreContext {
  client: StoreClient;
  map: maplibregl.Map;
  frames: () => Frames;
  /** The colour of a label's layer on the map. */
  color: (label: string) => string | undefined;
}

type Row = Record<string, unknown>;

function caption(label: string, key: string, name: unknown): string {
  return typeof name === "string" && name ? name : `:${label} ${key}`;
}

/** The seeds the selection names, read from the store by label. */
export async function seedsOf(ctx: ExploreContext, refs: Ref[]): Promise<Seed[]> {
  const byLabel = new Map<string, string[]>();
  for (const r of refs) byLabel.set(r.label, [...(byLabel.get(r.label) ?? []), r.key]);
  const seeds: Seed[] = [];
  for (const [label, keys] of byLabel) {
    for (const row of await ctx.client.rows(nodesByKeys(label), { keys })) {
      seeds.push({
        id: Number(row.id),
        label,
        key: String(row.key),
        name: typeof row.name === "string" ? row.name : undefined,
        at: pointOnMap(ctx.frames(), row.loc, row.frame) ?? undefined,
      });
    }
  }
  return seeds;
}

/** The seeds the map has in view: the features of its visible node
 * layers inside the viewport, the ones nearest its centre first. */
export function seedsInView(
  map: maplibregl.Map,
  layers: Array<{ label: string; features: GeoJSON.Feature[] }>,
): { seeds: Seed[]; capped: boolean } {
  const bounds = map.getBounds();
  const centre = map.getCenter();
  const found: Array<Seed & { d: number }> = [];
  for (const { label, features } of layers) {
    for (const f of features) {
      const at = f.geometry ? anchor(f.geometry) : null;
      const key = f.properties?.key;
      if (!at || typeof key !== "string" || !bounds.contains(at)) continue;
      found.push({
        id: Number(f.id),
        label,
        key,
        name: typeof f.properties?.name === "string" ? f.properties.name : undefined,
        at,
        d: (at[0] - centre.lng) ** 2 + (at[1] - centre.lat) ** 2,
      });
    }
  }
  found.sort((a, b) => a.d - b.d);
  return { seeds: found.slice(0, GRAPH_NODE_CAP), capped: found.length > GRAPH_NODE_CAP };
}

/** Grow a graph around the seeds: a selection takes every neighbour; a
 * view takes the relationships among its seeds and the nodes that have
 * no place of their own. */
export async function explore(
  ctx: ExploreContext,
  seeds: Seed[],
  from: "selection" | "view",
  capped = false,
): Promise<Explored> {
  const nodes = new Map<number, GraphNode>();
  const project = (at?: [number, number]): [number, number] | undefined => {
    if (!at) return undefined;
    const p = ctx.map.project(at);
    return [p.x, p.y];
  };
  const add = (id: number, label: string, key: string, name: unknown, at?: [number, number]) => {
    if (nodes.has(id)) return;
    nodes.set(id, {
      id: String(id),
      label,
      key,
      caption: caption(label, key, name),
      color: ctx.color(label),
      at: project(at),
    });
  };
  for (const s of seeds) add(s.id, s.label, s.key, s.name, s.at);

  const rels = new Map<number, GraphRelationship>();
  let floating = 0;
  if (seeds.length > 0) {
    const rows: Row[] = await ctx.client.rows(GRAPH_AROUND, {
      ids: seeds.map((s) => s.id),
      limit: GRAPH_REL_CAP + 1,
    });
    if (rows.length > GRAPH_REL_CAP) capped = true;
    for (const row of rows.slice(0, GRAPH_REL_CAP)) {
      const other = Number(row.other);
      if (!nodes.has(other)) {
        const at = pointOnMap(ctx.frames(), row.loc, row.frame) ?? undefined;
        if (from === "view") {
          // In view mode a located node that is not a seed is off screen
          // (or its layer is hidden): leave it out. One with no place is
          // what the view cannot show any other way.
          if (at) continue;
          if (floating >= FLOATING_CAP) {
            capped = true;
            continue;
          }
          floating += 1;
        } else if (nodes.size >= GRAPH_NODE_CAP) {
          capped = true;
          continue;
        }
        add(other, String(row.label ?? ""), String(row.key ?? other), row.name, at);
      }
      rels.set(Number(row.id), {
        id: `r${row.id}`,
        from: String(row.from),
        to: String(row.to),
        type: String(row.type ?? "RELATES_TO"),
      });
    }
  }
  return { nodes: [...nodes.values()], rels: [...rels.values()], from, capped };
}

/** The graph ids of the selected nodes among those drawn. */
export function selectedIds(nodes: GraphNode[], refs: Ref[]): Set<string> {
  const chosen = new Set(refs.map(refId));
  return new Set(nodes.filter((n) => chosen.has(refId(n))).map((n) => n.id));
}
