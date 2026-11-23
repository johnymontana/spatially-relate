/** The admin containment tour on the pdx store
 * (docs/recipes/containment.md): the administrative hierarchy as a
 * PART_OF* traversal — no geometry in the queries. */

import type { Tour } from "../tours";

export const pdxContainmentTour: Tour = {
  id: "pdx-containment",
  store: "pdx",
  title: "Which neighbourhood, which county?",
  summary:
    "Overture divisions — neighbourhood, city, county, state — import as a " +
    "PART_OF hierarchy, and places carry WITHIN edges to the division their " +
    "point lands in. Containment questions are traversals, not joins.",
  steps: [
    {
      title: "The hierarchy at a glance",
      prose:
        "Each (:Division) carries its polygon and its subtype; " +
        "(child)-[:PART_OF]->(parent) is the hierarchy. A parent that lies " +
        "outside the imported bbox is kept as a named stub, so the chain is " +
        "never broken.",
      query:
        "MATCH (d:Division) " +
        "RETURN d.subtype AS subtype, count(*) AS divisions " +
        "ORDER BY divisions DESC",
      view: { center: [-122.67, 45.52], zoom: 9.5 },
      show: ["n:Division"],
      hide: ["n:Building", "n:Place", "n:Stop", "n:Isochrone"],
      style: { "n:Division": { colorBy: "subtype" } },
    },
    {
      title: "From a café to the country",
      prose:
        "Start at one place, hop to the macrohood its point is within, then " +
        "follow PART_OF to the division with no parent: neighbourhood, " +
        "city, county, state, country — one variable-length pattern.",
      query:
        "MATCH (p:Place {name: 'Caffe Umbria'})-[:WITHIN]->" +
        "(d:Division {subtype: 'macrohood'}) " +
        "MATCH path = (d)-[:PART_OF*]->(top:Division) " +
        "WHERE NOT (top)-[:PART_OF]->() " +
        "RETURN p.address AS address, [x IN nodes(path) | x.name] AS chain",
    },
    {
      title: "Places per district",
      prose:
        "Because WITHIN was written at import time, 'how many places in each " +
        "downtown district' is an aggregate over relationships — the polygons " +
        "are never re-tested.",
      query:
        "MATCH (p:Place)-[:WITHIN]->(d:Division {subtype: 'macrohood'}) " +
        "RETURN d.name AS district, count(*) AS places " +
        "ORDER BY places DESC LIMIT 8",
      view: { center: [-122.67, 45.52], zoom: 12.5 },
      show: ["n:Division"],
    },
    {
      title: "The chain ends in Oregon",
      prose:
        "Every division rolls up to the same top of hierarchy. Counting " +
        "levels along the way shows the depth the single import produced.",
      query:
        "MATCH path = (d:Division)-[:PART_OF*]->(top:Division) " +
        "WHERE NOT (top)-[:PART_OF]->() " +
        "RETURN top.name AS top, max(length(path)) AS deepest",
    },
  ],
};

export default pdxContainmentTour;
