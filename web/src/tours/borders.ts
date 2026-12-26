/** Borders: the world's countries (Natural Earth's 1:110m outlines,
 * public domain) and every pair that shares a border, written by
 * `geo-enrich --predicate touches` with the length they share. A small
 * world-scale store: on a globe a border is an arc, and in the graph it
 * is an edge a query can walk. */

import type { Tour } from "../tours";

export const bordersTour: Tour = {
  id: "borders",
  store: "borders",
  title: "Borders",
  summary:
    "A map shows where countries are. Ask which ones touch and it becomes " +
    "a graph: 177 countries, 314 shared borders, each a relationship with " +
    "its length. Then the questions a map cannot answer by looking are one " +
    "query each.",
  cover: 3,
  steps: [
    {
      title: "177 countries, one label",
      prose:
        "geo-import read Natural Earth's country outlines into (:Country) " +
        "nodes: a WKT polygon, a representative point, geodesic area, and " +
        "the attributes kept from the source. Nothing is a graph yet; this " +
        "is a layer, on a globe.",
      query:
        "MATCH (c:Country) RETURN c.continent AS continent, count(*) AS countries, " +
        "sum(c.population) AS people ORDER BY people DESC",
      view: { center: [15, 25], zoom: 1.4 },
      globe: true,
      show: ["n:Country"],
      hide: ["r:TOUCHES"],
      style: { "n:Country": { colorBy: "continent" } },
    },
    {
      title: "A border is a relationship",
      prose:
        "geo-enrich compared 176 outlines, excluding Antarctica on both sides because it wraps the pole. It " +
        "wrote a TOUCHES relationship for each pair that shares a boundary, " +
        "with sharedBoundaryM: the length of the line they share, measured " +
        "on these generalised outlines. Drawn centre to centre, each link " +
        "as heavy as the border is long, it is the dual graph of the map.",
      query:
        "MATCH (a:Country)-[t:TOUCHES]-(b:Country) WHERE a.key < b.key " +
        "RETURN a.name AS country, b.name AS neighbour, round(t.sharedBoundaryM / 1000) AS km " +
        "ORDER BY km DESC LIMIT 8",
      view: { center: [60, 35], zoom: 1.6 },
      globe: true,
      show: ["n:Country", "r:TOUCHES"],
      style: { "r:TOUCHES": { colorBy: "sharedBoundaryM" } },
    },
    {
      title: "Who has the most neighbours",
      prose:
        "Degree in the border graph. China and Russia touch fourteen " +
        "countries each; summing the relationship's own property gives the " +
        "length of border each one keeps.",
      query:
        "MATCH (a:Country)-[t:TOUCHES]-(b:Country) " +
        "RETURN a.name AS country, count(b) AS neighbours, " +
        "round(sum(t.sharedBoundaryM) / 1000) AS borderKm ORDER BY neighbours DESC, borderKm DESC LIMIT 8",
      highlight:
        "MATCH (a:Country)-[:TOUCHES]-(b:Country) WITH a, count(b) AS n WHERE n >= 9 RETURN a",
      view: { center: [70, 40], zoom: 1.7 },
      globe: true,
    },
    {
      title: "The shortest chain of borders",
      prose:
        "From Portugal to China overland: a shortest path over TOUCHES. " +
        "Six borders, by way of Spain, France, Germany, Poland and Russia. " +
        "On the map it is a route; in the store it is a path query, and " +
        "the two ends are parameters.",
      query:
        "MATCH p = shortestPath((a:Country {name: 'Portugal'})-[:TOUCHES*]-(b:Country {name: 'China'})) " +
        "RETURN [n IN nodes(p) | n.name] AS chain, length(p) AS borders",
      highlight:
        "MATCH p = shortestPath((a:Country {name: 'Portugal'})-[:TOUCHES*]-(b:Country {name: 'China'})) " +
        "UNWIND nodes(p) AS n RETURN n",
      view: { center: [45, 45], zoom: 2 },
      globe: true,
      hide: ["r:TOUCHES"],
    },
    {
      title: "Countries with no recorded border",
      prose:
        "A country tested without a match has no recorded " +
        "land boundary at this scale. Some are islands. Generalisation can " +
        "also leave gaps. Antarctica was outside the join and is excluded here.",
      query:
        "MATCH (c:Country) WHERE c.key <> 'ATA' AND NOT (c)-[:TOUCHES]-() " +
        "RETURN c.name AS country, c.continent AS continent ORDER BY continent, country",
      highlight: "MATCH (c:Country) WHERE c.key <> 'ATA' AND NOT (c)-[:TOUCHES]-() RETURN c",
      view: { center: [120, 0], zoom: 1.5 },
      globe: true,
    },
    {
      title: "Geography relaxes into topology",
      prose:
        "The same countries and borders, laid out by their connections " +
        "instead of their coordinates: drag the slider. Africa and Eurasia " +
        "stay one piece, joined through Egypt; the Americas hang by the " +
        "border of Panama and Colombia. What the morph keeps is exactly " +
        "what the graph knows.",
      query:
        "MATCH (a:Country)-[:TOUCHES]-(b:Country) WHERE a.continent <> b.continent AND a.key < b.key " +
        "RETURN a.name AS country, a.continent AS continent, b.name AS neighbour, " +
        "b.continent AS neighbourContinent ORDER BY continent, country LIMIT 12",
      view: { center: [20, 20], zoom: 1.7 },
      globe: false,
      show: ["n:Country", "r:TOUCHES"],
      style: { "r:TOUCHES": { colorBy: "" } },
      tool: { kind: "morph" },
    },
  ],
};

export default bordersTour;
