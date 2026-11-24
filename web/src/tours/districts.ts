/** Drawing districts: the 197 census tracts of Multnomah County, Oregon
 * (2020 TIGER/Line, public domain) as a dual graph, and two plans of four
 * districts stored on the tracts. Contiguity is connectivity inside a
 * district and compactness is arithmetic over stored measures, so judging
 * a plan is Cypher: no geometry is opened after the import.
 *
 * The store is built by `examples/tools/build_data.sh districts`; every
 * number in the prose was read from it (`docs/recipes/redistricting.md`). */

import type { Tour } from "../tours";

/** The whole county, and the part of it most people live in. */
const COUNTY = { center: [-122.375, 45.575] as [number, number], zoom: 9.05 };
const CITY = { center: [-122.61, 45.53] as [number, number], zoom: 10.6 };
/** Close enough to tell one link of the dual graph from the next. */
const GRID = { center: [-122.625, 45.535] as [number, number], zoom: 11.7 };

export const districtsTour: Tour = {
  id: "districts",
  store: "districts",
  title: "Drawing districts",
  summary:
    "A districting plan is one property on 197 census tracts. Whether its " +
    "districts hold together is a path query over the borders between " +
    "tracts, and how compact they are is arithmetic over areas and lengths " +
    "already stored. Two plans with equal populations: one passes, one is " +
    "in seven pieces.",
  cover: 4,
  steps: [
    {
      title: "197 tracts, 815,428 people",
      prose:
        "geo-import read the Census Bureau's 2020 TIGER/Line tracts for " +
        "Multnomah County, Oregon: a shapefile in NAD83 with clockwise " +
        "rings, stored as WGS 84 polygons wound the other way. The area " +
        "it measured for the 197 tracts is within 110 square metres of the " +
        "Bureau's own land and water figures, out of 1,205 square " +
        "kilometres. The 2020 Census count of each tract was joined on by " +
        "key from a second Bureau file; the tracts hold between 55 and " +
        "8,087 people.",
      query:
        "MATCH (t:Tract) RETURN count(t) AS tracts, sum(t.population) AS people, " +
        "min(t.population) AS fewest, max(t.population) AS most, " +
        "round(sum(t.areaM2)) AS measuredM2, sum(t.landM2 + t.waterM2) AS censusM2",
      view: COUNTY,
      show: ["n:Tract"],
      hide: ["r:TOUCHES", "r:KEPT_GROWN", "r:KEPT_NUMBERED"],
      style: { "n:Tract": { colorBy: "population" } },
    },
    {
      title: "Every shared boundary is a relationship",
      prose:
        "geo-enrich --predicate touches compared the outlines and wrote " +
        "610 TOUCHES relationships, each with sharedBoundaryM. 510 pairs " +
        "share a line; 100 meet only at a corner and share 0 metres, " +
        "which is why every query from here asks for sharedBoundaryM > 0: " +
        "a district held together by a corner is not contiguous. Drawn " +
        "centre to centre and weighted by the length shared, this is the " +
        "dual graph of the tract map. A tract has 5.2 neighbours on " +
        "average and at most 13.",
      query:
        "MATCH (:Tract)-[b:TOUCHES]->(:Tract) RETURN count(b) AS pairs, " +
        "sum(CASE WHEN b.sharedBoundaryM > 0 THEN 1 ELSE 0 END) AS shareALine, " +
        "sum(CASE WHEN b.sharedBoundaryM > 0 THEN 0 ELSE 1 END) AS meetAtACorner, " +
        "round(sum(b.sharedBoundaryM) / 1000) AS sharedKm",
      view: GRID,
      show: ["n:Tract", "r:TOUCHES"],
      hide: ["r:KEPT_GROWN", "r:KEPT_NUMBERED"],
      style: { "n:Tract": { colorBy: "" }, "r:TOUCHES": { colorBy: "sharedBoundaryM" } },
    },
    {
      title: "A plan is a property",
      prose:
        "The county elects four commissioners by district. The store " +
        "build grew a plan over the graph: four seed tracts spread across " +
        "the county (outlined here), each district in turn taking the " +
        "bordering tract nearest its seed, the least populous district " +
        "first, then three tracts moved across a district line to even " +
        "the count. The plan is the property grown on each tract, D1 to " +
        "D4. Every district is within 0.6 percent of a quarter of the " +
        "county. This plan is an exercise, not the county's adopted map.",
      query:
        "MATCH (t:Tract) WITH sum(t.population) / 4.0 AS ideal " +
        "MATCH (t:Tract) WITH ideal, t.grown AS district, count(t) AS tracts, " +
        "sum(t.population) AS people " +
        "RETURN district, tracts, people, " +
        "round(1000 * (people - ideal) / ideal) / 10 AS percentOffEqual ORDER BY district",
      highlight: "MATCH (t:Tract {seed: true}) RETURN t",
      view: COUNTY,
      show: ["n:Tract"],
      hide: ["r:TOUCHES", "r:KEPT_GROWN", "r:KEPT_NUMBERED"],
      style: { "n:Tract": { colorBy: "grown" } },
    },
    {
      title: "Contiguity is connectivity",
      prose:
        "A plan cuts the dual graph: 442 of the 510 borders have the same " +
        "district on both sides and are kept as KEPT_GROWN relationships " +
        "(one Cypher statement over TOUCHES); the other 68 are district " +
        "lines. A district is contiguous when its tracts are one " +
        "connected piece of what is kept. The query counts pieces: a " +
        "tract starts a piece when no path of kept borders leads to a " +
        "tract with a lower key. Four districts, four pieces.",
      query:
        "MATCH (t:Tract) " +
        "OPTIONAL MATCH p = shortestPath((t)-[:KEPT_GROWN*]-(u:Tract)) WHERE u.key < t.key " +
        "WITH t, count(p) AS lower " +
        "RETURN t.grown AS district, count(t) AS tracts, " +
        "sum(CASE WHEN lower = 0 THEN 1 ELSE 0 END) AS pieces ORDER BY district",
      view: CITY,
      show: ["n:Tract", "r:KEPT_GROWN"],
      hide: ["r:TOUCHES", "r:KEPT_NUMBERED"],
      style: { "n:Tract": { colorBy: "grown" }, "r:KEPT_GROWN": { colorBy: "" } },
    },
    {
      title: "Compactness is arithmetic",
      prose:
        "A district's area is the sum of its tracts' areaM2. Its perimeter " +
        "is the sum of their perimeterM less the borders kept inside it, " +
        "counted once from each side. Polsby-Popper is 4π times area " +
        "over perimeter squared: 1 for a circle, near 0 for a ribbon. The " +
        "four districts score 0.244 to 0.509. One caution, measured: " +
        "sharedBoundaryM comes out 0.2 to 0.5 percent shorter than the " +
        "geodesic perimeterM at this latitude, so these perimeters are 0.6 " +
        "to 2.1 percent longer than the dissolved outlines and the scores " +
        "1 to 4 percent lower. The ranking is the same either way.",
      query:
        "MATCH (t:Tract) " +
        "OPTIONAL MATCH (t)-[b:TOUCHES]-(n:Tract) WHERE n.grown = t.grown " +
        "WITH t, coalesce(sum(b.sharedBoundaryM), 0) AS inside " +
        "WITH t.grown AS district, sum(t.areaM2) AS area, sum(t.perimeterM - inside) AS perimeter " +
        "RETURN district, round(area / 1e6, 1) AS km2, round(perimeter / 1000, 1) AS perimeterKm, " +
        "round(4 * pi() * area / (perimeter * perimeter), 3) AS polsbyPopper ORDER BY district",
      view: COUNTY,
      show: ["n:Tract"],
      hide: ["r:TOUCHES", "r:KEPT_GROWN", "r:KEPT_NUMBERED"],
      style: { "n:Tract": { colorBy: "grown" } },
    },
    {
      title: "Equal populations, and in pieces",
      prose:
        "A second plan never looks at the map: the tracts in the order of " +
        "their census numbers, cut into four runs of equal population. It " +
        "balances as well as the first, within 1.9 percent. The same two " +
        "queries fail it. D2 is in two pieces and D4 in three: the six " +
        "tracts outlined are cut off from the rest of their district, " +
        "three in the northeast of Portland, two downtown and one on the " +
        "Willamette north of it where 55 people live: 19,233 people " +
        "between them. D3 is contiguous and scores 0.092.",
      query:
        "MATCH (t:Tract) " +
        "OPTIONAL MATCH (t)-[b:KEPT_NUMBERED]-(:Tract) " +
        "WITH t, coalesce(sum(b.sharedBoundaryM), 0) AS inside " +
        "OPTIONAL MATCH p = shortestPath((t)-[:KEPT_NUMBERED*]-(u:Tract)) WHERE u.key < t.key " +
        "WITH t, inside, count(p) AS lower " +
        "WITH t.numbered AS district, count(t) AS tracts, sum(t.population) AS people, " +
        "sum(CASE WHEN lower = 0 THEN 1 ELSE 0 END) AS pieces, sum(t.areaM2) AS area, " +
        "sum(t.perimeterM - inside) AS perimeter " +
        "RETURN district, tracts, people, pieces, " +
        "round(4 * pi() * area / (perimeter * perimeter), 3) AS polsbyPopper ORDER BY district",
      highlight:
        "MATCH (t:Tract) " +
        "OPTIONAL MATCH p = shortestPath((t)-[:KEPT_NUMBERED*]-(u:Tract)) WHERE u <> t " +
        "WITH t, count(p) + 1 AS piece WHERE piece < 10 RETURN t",
      view: CITY,
      show: ["n:Tract"],
      hide: ["r:TOUCHES", "r:KEPT_GROWN", "r:KEPT_NUMBERED"],
      style: { "n:Tract": { colorBy: "numbered" } },
    },
    {
      title: "The failure, as topology",
      prose:
        "The borders the second plan keeps, relaxed from where the tracts " +
        "are into how they connect: drag the slider. The graph comes " +
        "apart into six clusters where a plan of four districts should " +
        "give four; the seventh piece is a single tract with no kept " +
        "border, so it has no link to draw. The table lists the pieces. " +
        "Painting a plan by hand and seeing these numbers move is not " +
        "built: the app has no tool that writes a district to a tract.",
      query:
        "MATCH (r:Tract) " +
        "OPTIONAL MATCH p = shortestPath((r)-[:KEPT_NUMBERED*]-(u:Tract)) WHERE u <> r " +
        "WITH r, collect(u.key) AS others WHERE all(k IN others WHERE k > r.key) " +
        "RETURN r.numbered AS district, r.name AS lowestTract, size(others) + 1 AS tracts " +
        "ORDER BY district, tracts DESC",
      view: COUNTY,
      show: ["n:Tract", "r:KEPT_NUMBERED"],
      hide: ["r:TOUCHES", "r:KEPT_GROWN"],
      style: { "n:Tract": { colorBy: "numbered" }, "r:KEPT_NUMBERED": { colorBy: "" } },
      tool: { kind: "morph" },
    },
  ],
};

export default districtsTour;
