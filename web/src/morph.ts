/** The morph: one slider between geography and topology.
 *
 * The relationships drawn in the viewport become a graph on the deck.gl
 * overlay, in map space: each node starts at its real location, a force
 * layout finds where the graph's structure alone would put it, and the
 * slider blends between the two. At 0 the graph lies on the map; at 1 a
 * street grid has relaxed into a regular mesh and a transit network into
 * its line diagram — and because the layout lives in map coordinates, the
 * basemap stays underneath to show how far everything moved. */

import { LineLayer, ScatterplotLayer } from "@deck.gl/layers";
import {
  forceLink,
  forceManyBody,
  forceSimulation,
  forceX,
  forceY,
  type SimulationNodeDatum,
} from "d3-force";
import type * as maplibregl from "maplibre-gl";
import { rgb, type DeckLayers, type RGB } from "./deck";
import { TOP_ANCHOR, type MapLayer } from "./map";

/** More than this and the layout stops being readable (or quick). */
export const MORPH_EDGE_CAP = 15_000;

const TICKS = 220;

interface MorphNode extends SimulationNodeDatum {
  id: string;
  label: string;
  key: string;
  geo: [number, number];
  topo: [number, number];
  at: [number, number];
  color: RGB;
}

interface MorphEdge {
  source: MorphNode;
  target: MorphNode;
  color: RGB;
}

export interface MorphInput {
  layer: MapLayer;
  features: GeoJSON.Feature[];
}

function ends(f: GeoJSON.Feature): [[number, number], [number, number]] | null {
  const g = f.geometry;
  if (g.type === "LineString" && g.coordinates.length >= 2) {
    return [
      g.coordinates[0] as [number, number],
      g.coordinates[g.coordinates.length - 1] as [number, number],
    ];
  }
  if (g.type === "MultiLineString" && g.coordinates.length > 0) {
    const first = g.coordinates[0];
    const last = g.coordinates[g.coordinates.length - 1];
    return [first[0] as [number, number], last[last.length - 1] as [number, number]];
  }
  return null;
}

export class Morph {
  private nodes: MorphNode[] = [];
  private edges: MorphEdge[] = [];
  private t = 0;

  constructor(
    private map: maplibregl.Map,
    private deck: DeckLayers,
  ) {}

  get size(): { nodes: number; edges: number } {
    return { nodes: this.nodes.length, edges: this.edges.length };
  }

  /** Take the relationships with an endpoint in the viewport, and lay
   * their graph out. Throws when there are too many to lay out: zoom in,
   * or hide a relationship layer. `nodeColor` colours a node by its label. */
  async build(
    inputs: MorphInput[],
    nodeColor: (label: string) => string,
    onProgress?: (fraction: number) => void,
  ): Promise<void> {
    const bounds = this.map.getBounds();
    const nodes = new Map<string, MorphNode>();
    const edges: MorphEdge[] = [];
    const node = (label: string, key: string, at: [number, number]): MorphNode => {
      const id = `${label}:${key}`;
      let n = nodes.get(id);
      if (!n) {
        n = { id, label, key, geo: at, topo: at, at, color: rgb(nodeColor(label)) };
        nodes.set(id, n);
      }
      return n;
    };
    for (const { layer, features } of inputs) {
      const color = rgb(layer.color);
      for (const f of features) {
        const p = f.properties ?? {};
        const e = ends(f);
        if (!e || typeof p.from !== "string" || typeof p.to !== "string") continue;
        if (!bounds.contains(e[0]) && !bounds.contains(e[1])) continue;
        edges.push({
          source: node(String(p.fromLabel ?? ""), p.from, e[0]),
          target: node(String(p.toLabel ?? ""), p.to, e[1]),
          color,
        });
        if (edges.length > MORPH_EDGE_CAP) {
          throw new Error(
            `more than ${MORPH_EDGE_CAP.toLocaleString()} relationships in view: zoom in, or hide a relationship layer`,
          );
        }
      }
    }
    this.nodes = [...nodes.values()];
    this.edges = edges;

    // Lay out in screen pixels at the current zoom, so the forces have a
    // scale to work at; the result goes back to map coordinates.
    for (const n of this.nodes) {
      const p = this.map.project(n.geo);
      n.x = p.x;
      n.y = p.y;
    }
    const home = new Map(this.nodes.map((n) => [n.id, [n.x!, n.y!] as [number, number]]));
    const simulation = forceSimulation(this.nodes)
      .force(
        "link",
        forceLink<MorphNode, MorphEdge>(this.edges).distance(26).strength(0.8).iterations(2),
      )
      .force("charge", forceManyBody<MorphNode>().strength(-28).distanceMax(260))
      // A weak pull home keeps separate components from drifting apart.
      .force("x", forceX<MorphNode>((n) => home.get(n.id)![0]).strength(0.012))
      .force("y", forceY<MorphNode>((n) => home.get(n.id)![1]).strength(0.012))
      .stop();
    for (let i = 0; i < TICKS; i++) {
      simulation.tick();
      if (i % 20 === 19) {
        onProgress?.((i + 1) / TICKS);
        await new Promise((resolve) => requestAnimationFrame(resolve));
      }
    }
    for (const n of this.nodes) {
      const ll = this.map.unproject([n.x!, n.y!]);
      n.topo = [ll.lng, ll.lat];
    }
    this.set(this.t);
  }

  /** Draw the graph at blend `t`: 0 is geography, 1 is topology. */
  set(t: number): void {
    this.t = t;
    // Ease in and out, so the ends of the slider rest.
    const k = t * t * (3 - 2 * t);
    for (const n of this.nodes) {
      n.at = [n.geo[0] + (n.topo[0] - n.geo[0]) * k, n.geo[1] + (n.topo[1] - n.geo[1]) * k];
    }
    this.deck.set(
      "morph:edges",
      new LineLayer<MorphEdge>({
        id: "morph:edges",
        data: this.edges,
        getSourcePosition: (e) => e.source.at,
        getTargetPosition: (e) => e.target.at,
        getColor: (e) => [...e.color, 200] as [number, number, number, number],
        getWidth: 1.4,
        widthMinPixels: 1,
        updateTriggers: { getSourcePosition: t, getTargetPosition: t },
        // @ts-expect-error `beforeId` is read by the MapLibre overlay, not typed on the layer.
        beforeId: TOP_ANCHOR,
      }),
    );
    this.deck.set(
      "morph:nodes",
      new ScatterplotLayer<MorphNode>({
        id: "morph:nodes",
        data: this.nodes,
        pickable: true,
        getPosition: (n) => n.at,
        getFillColor: (n) => n.color,
        getLineColor: [13, 17, 23],
        lineWidthMinPixels: 1,
        stroked: true,
        radiusUnits: "pixels",
        getRadius: 3.2,
        updateTriggers: { getPosition: t },
        // @ts-expect-error as above.
        beforeId: TOP_ANCHOR,
      }),
    );
  }

  /** Remove the graph from the map. */
  clear(): void {
    this.nodes = [];
    this.edges = [];
    this.t = 0;
    this.deck.clear("morph:");
  }
}
