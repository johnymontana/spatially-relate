/** The sample tour on the tiny fixtures store: the committed offline demo
 * (web/public/stores/fixtures.cypher), also the smoke test's tour. */

import type { Tour } from "../tours";

export const fixturesTour: Tour = {
  id: "fixtures-intro",
  store: "fixtures",
  title: "A tiny downtown",
  summary:
    "A first walk around the convention: a handful of downtown Portland " +
    "buildings, zones and POIs as one small knowledge graph.",
  cover: 2,
  steps: [
    {
      title: "Everything in the store",
      prose:
        "Every node follows the same geometry convention: a stable key, a " +
        "loc point, the full geometry as WKT and a bbox. Buildings, zones " +
        "and POIs live side by side in one store — the map shows them all.",
      query: "MATCH (n) RETURN n",
    },
    {
      title: "The zoning layer",
      prose:
        "Two zones cover the blocks: CX (Central Commercial) and RX (Central " +
        "Residential). Zones are polygons; their centroids are the loc points " +
        "spatial predicates operate on.",
      query: "MATCH (z:Zone) RETURN z",
      show: ["n:Zone", "n:Building"],
    },
    {
      title: "Buildings in the CX zone",
      prose:
        "The WITHIN edges were written by one geo-enrich run over the built " +
        "store: each building points at the zone containing it. Containment " +
        "is a traversal, not a spatial recomputation.",
      query: "MATCH (b:Building)-[:WITHIN]->(z:Zone {zone: 'CX'}) RETURN b",
      show: ["r:WITHIN"],
      style: { "n:Building": { colorBy: "floors", heightBy: "floors" } },
    },
    {
      title: "The store at a glance",
      prose:
        "One aggregate closes the tour: how many nodes of each kind the " +
        "store holds. The console's stats line shows what the engine did.",
      query:
        "MATCH (n) RETURN labels(n) AS label, count(n) AS nodes ORDER BY nodes DESC",
      hide: ["r:WITHIN"],
      style: { "n:Building": { colorBy: "", heightBy: "" } },
      tool: { kind: "morph" },
    },
  ],
};

export default fixturesTour;
