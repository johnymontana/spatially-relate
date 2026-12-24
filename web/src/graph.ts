/** The graph view: stored nodes and relationships on an NVL canvas
 * (canvas renderer, the app's dark-theme colours). The view owns the NVL
 * instance and its interaction handlers — `destroy` tears the handlers
 * down first, then the instance, so leaving the graph view leaves
 * nothing behind.
 *
 * Two layouts. **Force**: NVL's own, topology alone. **Pinned to the
 * map**: a node that has a location sits where the map draws it, and a
 * node that has none (a route, a run record, a category) floats, held by
 * its relationships to the ones that do — the same picture as the map,
 * with the non-spatial part of the graph hung on it. */

import { NVL, type Node, type NodeWithClientPosition } from "@neo4j-nvl/base";
import {
  ClickInteraction,
  DragNodeInteraction,
  HoverInteraction,
  PanInteraction,
  ZoomInteraction,
} from "@neo4j-nvl/interaction-handlers";
import {
  forceCollide,
  forceLink,
  forceManyBody,
  forceSimulation,
  type SimulationLinkDatum,
  type SimulationNodeDatum,
} from "d3-force";

/** One graph node: the NVL id, the convention's `key` and the store
 * label it was read from (the inspector matches on label + key). */
export interface GraphNode {
  id: string;
  label: string;
  key: string;
  caption: string;
  /** The label's colour on the map. */
  color?: string;
  /** Where the map draws it, in screen pixels (absent: it has no place). */
  at?: [number, number];
}

/** One relationship between two graph nodes. */
export interface GraphRelationship {
  id: string;
  from: string;
  to: string;
  type: string;
}

interface Body extends SimulationNodeDatum {
  id: string;
}

/** How far apart, in the view's units, located neighbours should sit. */
const NODE_GAP = 58;

/** The factor that brings the lower-quartile nearest-neighbour distance
 * of the located nodes up to `NODE_GAP` (1 when they are apart already). */
function spreadFactor(nodes: GraphNode[]): number {
  const at = nodes.filter((n) => n.at).map((n) => n.at!);
  if (at.length < 2) return 1;
  const nearest: number[] = [];
  for (let i = 0; i < at.length; i++) {
    let best = Infinity;
    for (let j = 0; j < at.length; j++) {
      if (i === j) continue;
      const d = (at[i][0] - at[j][0]) ** 2 + (at[i][1] - at[j][1]) ** 2;
      if (d > 0 && d < best) best = d;
    }
    if (Number.isFinite(best)) nearest.push(Math.sqrt(best));
  }
  if (nearest.length === 0) return 1;
  nearest.sort((a, b) => a - b);
  const typical = nearest[Math.floor(nearest.length / 4)];
  return Math.min(40, Math.max(1, NODE_GAP / typical));
}

/** Positions for every node with the located ones held where the map
 * has them: the rest are placed by a force layout over the relationships
 * (starting beside a located neighbour, so they settle near what they
 * are tied to). Deterministic for a given input. */
export function pinnedLayout(
  nodes: GraphNode[],
  rels: GraphRelationship[],
): Map<string, [number, number]> {
  // The map's pixels put neighbours closer than a graph node is wide:
  // spread the located nodes by one factor (the arrangement is kept) until
  // a typical nearest neighbour is a node's width away.
  const spread = spreadFactor(nodes);
  nodes = nodes.map((n) => (n.at ? { ...n, at: [n.at[0] * spread, n.at[1] * spread] } : n));
  const located = nodes.filter((n) => n.at);
  const centre: [number, number] =
    located.length > 0
      ? [
          located.reduce((s, n) => s + n.at![0], 0) / located.length,
          located.reduce((s, n) => s + n.at![1], 0) / located.length,
        ]
      : [0, 0];
  const byId = new Map<string, Body>();
  for (const n of nodes) {
    const body: Body = { id: n.id };
    if (n.at) {
      [body.fx, body.fy] = n.at;
      [body.x, body.y] = n.at;
    }
    byId.set(n.id, body);
  }
  const links: Array<SimulationLinkDatum<Body>> = [];
  for (const r of rels) {
    const [a, b] = [byId.get(r.from), byId.get(r.to)];
    if (a && b) links.push({ source: a, target: b });
  }
  // A floating node starts beside the first located node it is tied to,
  // offset by its own index so two never start on one spot.
  let k = 0;
  for (const link of links) {
    for (const [free, held] of [
      [link.source as Body, link.target as Body],
      [link.target as Body, link.source as Body],
    ]) {
      if (free.x === undefined && held.x !== undefined && held.y !== undefined) {
        const angle = (k * 2.399963) % (2 * Math.PI); // the golden angle
        free.x = held.x + 40 * Math.cos(angle);
        free.y = held.y + 40 * Math.sin(angle);
        k += 1;
      }
    }
  }
  for (const body of byId.values()) {
    if (body.x === undefined) {
      const angle = (k * 2.399963) % (2 * Math.PI);
      body.x = centre[0] + 120 * Math.cos(angle);
      body.y = centre[1] + 120 * Math.sin(angle);
      k += 1;
    }
  }
  const floating = [...byId.values()].some((b) => b.fx === undefined);
  if (floating) {
    const simulation = forceSimulation([...byId.values()])
      .force("link", forceLink<Body, SimulationLinkDatum<Body>>(links).distance(60).strength(0.5))
      .force("charge", forceManyBody<Body>().strength(-60).distanceMax(300))
      .force("collide", forceCollide<Body>(14))
      .stop();
    for (let i = 0; i < 160; i++) simulation.tick();
  }
  const out = new Map<string, [number, number]>();
  for (const body of byId.values()) out.set(body.id, [body.x ?? 0, body.y ?? 0]);
  return out;
}

/** An embedded graph lets its page own wheel scrolling and draw the
 * labels and backdrop. Include the full feature shapes when fitting. */
interface GraphOverlay {
  bounds?: DOMRect;
  render(nodes: NodeWithClientPosition[], scale: number, panX: number, panY: number): void;
}

export class GraphView {
  private nvl: NVL;
  private interactions: Array<{ destroy(): void }>;
  private nodes: GraphNode[];
  private pinned: boolean;
  private frame = 0;

  constructor(
    private container: HTMLElement,
    nodes: GraphNode[],
    rels: GraphRelationship[],
    onNodeClick: (node: GraphNode, additive: boolean) => void,
    pinned = false,
    private overlay?: GraphOverlay,
  ) {
    this.nodes = nodes;
    this.pinned = pinned && nodes.some((n) => n.at);
    const fixed = overlay && this.pinned && nodes.every((n) => n.at);
    // Preserve the supplied scale when a backdrop shares these coordinates.
    const positions = fixed ? new Map(nodes.map((n) => [n.id, n.at!]))
      : this.pinned ? pinnedLayout(nodes, rels) : null;
    this.nvl = new NVL(
      container,
      nodes.map((n) => {
        const at = positions?.get(n.id);
        return {
          id: n.id,
          caption: overlay ? "" : n.caption,
          ...(overlay ? { size: (fixed ? 13 : 18) / window.devicePixelRatio } : {}),
          ...(n.color ? { color: n.color } : {}),
          ...(at ? { x: at[0], y: at[1], pinned: true } : {}),
        };
      }),
      rels.map((r) => ({ id: r.id, from: r.from, to: r.to, type: r.type, caption: overlay ? "" : r.type })),
      {
        renderer: "canvas",
        disableTelemetry: true,
        // Positions that are the map's must not be moved by a layout.
        ...(this.pinned ? { layout: "free" as const } : {}),
        styling: {
          defaultNodeColor: "#4dabf7",
          defaultRelationshipColor: "#30363d",
          selectedBorderColor: "#22d3ee",
        },
      },
      // Zoom, fit and pan are deferred until NVL renders the next frame.
      // Only small embedded maps need to mirror the viewport on that frame.
      overlay ? {
        onLayoutStep: (rendered) => {
          const { x, y } = this.nvl.getPan();
          overlay.render(rendered, this.nvl.getScale() / window.devicePixelRatio, x, y);
        },
        onLayoutDone: () => { if (!this.pinned) this.fit(); },
      } : undefined,
    );
    if (positions) {
      this.nvl.setNodePositions(
        nodes.map((n) => {
          const at = positions.get(n.id)!;
          return { id: n.id, x: at[0], y: at[1] };
        }),
      );
      // The whole picture in view, once NVL has the positions.
      this.frame = requestAnimationFrame(() => {
        if (overlay) this.fit();
        else this.nvl.fit(nodes.map((n) => n.id));
      });
    }
    const click = new ClickInteraction(this.nvl);
    click.updateCallback("onNodeClick", (node, _hits, event) => {
      const found = nodes.find((n) => n.id === String((node as Node).id));
      if (found) onNodeClick(found, Boolean((event as MouseEvent | undefined)?.shiftKey));
    });
    this.interactions = [
      click,
      new HoverInteraction(this.nvl, { drawShadowOnHover: true }),
      ...(fixed ? [] : [new DragNodeInteraction(this.nvl)]),
      new PanInteraction(this.nvl),
      ...(overlay ? [] : [new ZoomInteraction(this.nvl)]),
    ];
  }

  fit(): void {
    const bounds = this.overlay?.bounds;
    if (bounds && this.pinned && bounds.width && bounds.height) {
      const scale = Math.min(1.5, (this.container.clientWidth - 36) / bounds.width,
        (this.container.clientHeight - 42) / bounds.height);
      this.nvl.setZoomAndPan(scale * devicePixelRatio,
        bounds.x + bounds.width / 2, bounds.y + bounds.height / 2);
      return;
    }
    this.nvl.fit(this.nodes.map((n) => n.id), { animated: false, maxZoom: 1.5 * devicePixelRatio });
  }

  zoom(factor: number): void {
    this.nvl.setZoom(this.nvl.getScale() * factor);
  }

  /** True when located nodes sit where the map has them. */
  get isPinned(): boolean {
    return this.pinned;
  }

  /** Where the view has each node now (for the tests, and for whoever
   * wants to compare the two layouts). */
  positions(): Array<{ id: string; x: number; y: number }> {
    return this.nvl.getNodePositions().map((p) => ({ id: String(p.id), x: p.x, y: p.y }));
  }

  /** Mark these nodes selected (and every other one not). */
  setSelected(ids: Set<string>): void {
    this.nvl.updateElementsInGraph(
      this.nodes.map((n) => ({ id: n.id, selected: ids.has(n.id) })),
      [],
    );
  }

  /** Leave the graph view: every interaction handler, then the NVL
   * instance. */
  destroy(): void {
    cancelAnimationFrame(this.frame);
    for (const handler of this.interactions) handler.destroy();
    this.nvl.destroy();
  }
}
