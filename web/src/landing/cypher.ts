/** Plain Cypher export, generated on demand from the complete result. Each
 * statement is independently executable and has one static schema shape. */
import { snapshotEdge, snapshotNode, snapshotWrite } from "../store/queries";
import type { Snapshot } from "./model";

export function cypher({ nodes, edges }: Snapshot): string[] {
  const labels = new Map(nodes.map((node) => [node.id, node.label]));
  const groups = new Map<string, { caption: string; rows: string[] }>();
  const add = (merge: string, caption: string, row: string) => {
    const group = groups.get(merge);
    if (group) group.rows.push(row);
    else groups.set(merge, { caption, rows: [row] });
  };

  // The order of first insertion guarantees all nodes (including isolates)
  // precede any relationships. Resolve endpoints by label as well as key.
  for (const node of nodes) add(...snapshotNode(node));
  for (const edge of edges) {
    const from = labels.get(edge.from);
    const to = labels.get(edge.to);
    if (!from || !to) throw new Error("Missing relationship endpoint in the graph export.");
    add(...snapshotEdge(edge, from, to));
  }

  // Bound both the number of rows and the size of each pasted query.
  // A single large geometry stays intact, even if it needs its own batch.
  const encoder = new TextEncoder();
  const statements: string[] = [];
  for (const [merge, { caption, rows }] of groups) {
    let batch: string[] = [];
    let bytes = 0;
    for (const row of rows) {
      const size = encoder.encode(row).length + 4;
      if (batch.length && (batch.length >= 100 || bytes + size > 48 * 1024)) {
        statements.push(snapshotWrite(batch, merge, caption));
        batch = [];
        bytes = 0;
      }
      batch.push(row);
      bytes += size;
    }
    statements.push(snapshotWrite(batch, merge, caption));
  }
  return statements;
}
