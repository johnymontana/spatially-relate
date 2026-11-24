/** The 15-minute walk-shed tour on the pdx store (docs/recipes/walkshed.md):
 * a routing result becomes a node with a polygon, and everything else relates
 * to it with one more containment join. */

import type { Tour } from "../tours";

export const pdxWalkshedTour: Tour = {
  id: "pdx-walkshed",
  store: "pdx",
  title: "The 15-minute walk-shed",
  summary:
    "One geo-route isochrone turns the street network into a polygon, and " +
    "every place and building inside it is one precomputed relationship " +
    "away. This is the raw material of 15-minute-city scoring.",
  cover: 3,
  steps: [
    {
      title: "Two reachability bands",
      prose:
        "geo-route snapped Pioneer Courthouse Square to the street network " +
        "and computed how far a walk reaches: a ten-minute band and a " +
        "fifteen-minute band, stored as (:Isochrone) polygons. The area is " +
        "the geodesic area of the hull of the junctions reached.",
      query:
        "MATCH (i:Isochrone) RETURN i.band / 60 AS minutes, i.nodes AS junctions, " +
        "round(i.areaM2) AS areaM2 ORDER BY minutes",
      view: { center: [-122.6794, 45.5189], zoom: 14.2 },
      show: ["n:Isochrone"],
      hide: ["n:Building", "n:Place", "n:Stop"],
    },
    {
      title: "What is in a fifteen-minute walk",
      prose:
        "Each place inside the fifteen-minute band points at it with one " +
        "IN_WALKSHED relationship, written at enrichment time. Counting by " +
        "category is a plain group-by — no geometry in the query at all.",
      query:
        "MATCH (p:Place)-[:IN_WALKSHED]->(:Isochrone {band: 900}) " +
        "RETURN p.category AS category, count(*) AS places " +
        "ORDER BY places DESC LIMIT 8",
      view: { center: [-122.6794, 45.5189], zoom: 14.4 },
      show: ["n:Isochrone", "n:Place"],
      style: { "n:Place": { colorBy: "category" } },
      highlight:
        "MATCH (p:Place)-[:IN_WALKSHED]->(:Isochrone {band: 900}) RETURN p LIMIT 400",
    },
    {
      title: "Coffee within reach",
      prose:
        "The same traversal with a filter is a shortlist. Because the " +
        "containment was precomputed, this is a two-hop pattern, not a " +
        "point-in-polygon test over every place in the store.",
      query:
        "MATCH (p:Place {category: 'coffee_shop'})-[:IN_WALKSHED]->" +
        "(:Isochrone {band: 900}) " +
        "RETURN p.name AS name, p.address AS address ORDER BY name LIMIT 8",
      hide: ["n:Place"],
      highlight:
        "MATCH (p:Place {category: 'coffee_shop'})-[:IN_WALKSHED]->" +
        "(:Isochrone {band: 900}) RETURN p",
    },
    {
      title: "The buildings under the band",
      prose:
        "Buildings are polygons, but the join used their representative " +
        "points. One aggregate over the ten-minute band: how many buildings " +
        "are in a short walk of the square, and how tall they are.",
      query:
        "MATCH (b:Building)-[:IN_WALKSHED]->(:Isochrone {band: 600}) " +
        "RETURN count(b) AS buildings, count(b.height) AS withHeight, " +
        "round(avg(b.height)) AS meanHeight, max(b.height) AS tallest",
      view: { center: [-122.6794, 45.5189], zoom: 15, pitch: 58, bearing: -20 },
      show: ["n:Building", "n:Isochrone"],
      style: { "n:Building": { colorBy: "height", heightBy: "height" } },
    },
    {
      title: "The walk itself",
      prose:
        "With --reachable, geo-route linked every junction it reached to the " +
        "smallest band containing it, with the walk cost in seconds. The " +
        "walk-shed is not one number: it is the network, annotated.",
      query:
        "MATCH (j:Junction)-[r:REACHABLE]->(:Isochrone {band: 900}) " +
        "RETURN count(j) AS junctions, round(avg(r.cost) / 60.0) AS meanMinutes",
      view: { center: [-122.6794, 45.5189], zoom: 14.2, pitch: 0, bearing: 0 },
      hide: ["n:Building"],
      style: { "n:Building": { colorBy: "", heightBy: "" } },
      tool: { kind: "reach", at: [-122.6794, 45.5189], bands: "5, 10, 15", weight: "time" },
    },
  ],
};

export default pdxWalkshedTour;
