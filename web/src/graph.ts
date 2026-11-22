/** The graph view: the store's nodes and relationships on an NVL canvas
 * (canvas renderer, the app's dark-theme colors). The view owns the NVL
 * instance and its interaction handlers — `destroy` tears the handlers
 * down first, then the instance, so leaving the graph view leaves
 * nothing behind. */

import { NVL, type Node } from "@neo4j-nvl/base";
import {
  ClickInteraction,
  DragNodeInteraction,
  HoverInteraction,
  PanInteraction,
  ZoomInteraction,
} from "@neo4j-nvl/interaction-handlers";

/** One graph node: the NVL id, the convention's `key` and the store
 * label it was read from (the inspector matches on label + key). */
export interface GraphNode {
  id: string;
  label: string;
  key: string;
  caption: string;
}

/** One relationship between two graph nodes. */
export interface GraphRelationship {
  id: string;
  from: string;
  to: string;
  type: string;
}

export class GraphView {
  private nvl: NVL;
  private interactions: Array<{ destroy(): void }>;

  constructor(
    container: HTMLElement,
    nodes: GraphNode[],
    rels: GraphRelationship[],
    onNodeClick: (node: GraphNode) => void,
  ) {
    this.nvl = new NVL(
      container,
      nodes.map((n) => ({ id: n.id, caption: n.caption })),
      rels.map((r) => ({ id: r.id, from: r.from, to: r.to, type: r.type })),
      {
        renderer: "canvas",
        disableTelemetry: true,
        styling: {
          defaultNodeColor: "#4dabf7",
          defaultRelationshipColor: "#30363d",
        },
      },
    );
    const click = new ClickInteraction(this.nvl);
    click.updateCallback("onNodeClick", (node) => {
      const found = nodes.find((n) => n.id === String((node as Node).id));
      if (found) onNodeClick(found);
    });
    this.interactions = [
      click,
      new HoverInteraction(this.nvl, { drawShadowOnHover: true }),
      new DragNodeInteraction(this.nvl),
      new PanInteraction(this.nvl),
      new ZoomInteraction(this.nvl),
    ];
  }

  /** Leave the graph view: every interaction handler, then the NVL
   * instance. */
  destroy(): void {
    for (const handler of this.interactions) handler.destroy();
    this.nvl.destroy();
  }
}
