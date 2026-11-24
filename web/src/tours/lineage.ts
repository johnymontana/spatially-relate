/** How this store was built: the fixtures store read through its own
 * `GeoImportRun` records. Every package run leaves one (what ran, on
 * what, what the host says it wrote), so the pipeline that made a store
 * is in the store, and each step of it can be shown on the map. */

import type { Tour } from "../tours";

export const lineageTour: Tour = {
  id: "lineage",
  store: "fixtures",
  title: "How this store was built",
  summary:
    "A store made by these packages remembers how it was made. Each run " +
    "left a record: the package, its source, and the counts the host " +
    "returned. Read in order they are the pipeline, and each one can show " +
    "what it wrote.",
  cover: 3,
  steps: [
    {
      title: "Eight runs, in order",
      prose:
        "The store's (:GeoImportRun) nodes, oldest first: four Overture " +
        "themes, three files through geo-import, and one enrichment. The " +
        "numbers are the host's own counts of what was created, not what " +
        "a package meant to write.",
      query:
        "MATCH (r:GeoImportRun) RETURN r.tool AS package, r.source AS source, " +
        "r.nodesCreated AS nodes, r.relationshipsCreated AS relationships, r.status AS status " +
        "ORDER BY r.startedAtMs",
      view: { center: [-122.6785, 45.519], zoom: 15 },
      show: ["n:Building", "n:Place", "n:Poi", "n:Zone", "r:SEGMENT"],
    },
    {
      title: "A street network from one theme",
      prose:
        "overture-to-graph --theme transportation wrote the junctions and " +
        "the SEGMENT arcs between them, one relationship per direction of " +
        "travel. Here are only the layers that run names.",
      query:
        "MATCH (r:GeoImportRun) WHERE r.message CONTAINS 'SEGMENT' " +
        "RETURN r.tool AS package, r.message AS wrote, r.elapsedMs AS ms",
      view: { center: [-122.6795, 45.5195], zoom: 15.6 },
      tool: { kind: "run", names: "SEGMENT" },
    },
    {
      title: "Two zones from a GeoJSON file",
      prose:
        "geo-import turned a two-feature zoning file into (:Zone) nodes: " +
        "the same convention as everything else in the store, whatever the " +
        "format it came from.",
      query:
        "MATCH (z:Zone) RETURN z.key AS zone, z.geomType AS type, round(z.areaM2) AS areaM2 " +
        "ORDER BY zone",
      view: { center: [-122.6785, 45.519], zoom: 15.2 },
      tool: { kind: "run", names: "Zone" },
    },
    {
      title: "The run that turned geometry into a relationship",
      prose:
        "geo-enrich --predicate within tested ten building footprints " +
        "against the two zones and wrote six WITHIN relationships. Its " +
        "record names what it read and what it wrote, so the map can show " +
        "exactly that: the buildings, the zones, and the links between " +
        "them.",
      query:
        "MATCH (b:Building)-[:WITHIN]->(z:Zone) " +
        "RETURN z.key AS zone, count(b) AS buildings ORDER BY zone",
      view: { center: [-122.6785, 45.519], zoom: 15.4 },
      tool: { kind: "run", names: "WITHIN" },
    },
    {
      title: "The record is the summary",
      prose:
        "What a package prints, what --json returns and what the store " +
        "keeps are one record. Asking the store what happened to it is a " +
        "query like any other.",
      query:
        "MATCH (r:GeoImportRun) RETURN r.tool AS package, count(*) AS runs, " +
        "sum(r.nodesCreated) AS nodes, sum(r.relationshipsCreated) AS relationships, " +
        "sum(r.elapsedMs) AS ms ORDER BY runs DESC",
      view: { center: [-122.6785, 45.519], zoom: 15 },
      show: ["n:Building", "n:Place", "n:Poi", "n:Zone", "r:SEGMENT"],
    },
  ],
};

export default lineageTour;
