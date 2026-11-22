/** The H3 fusion tour on the h3-fusion store (docs/recipes/h3-fusion.md):
 * unrelated Overture themes compared cell by cell on one hexagon lattice. */

import type { Tour } from "../tours";

export const h3FusionTour: Tour = {
  id: "h3-fusion",
  store: "h3-fusion",
  title: "Two datasets, one hexagon lattice",
  summary:
    "Places are points with categories; buildings are polygons with " +
    "footprints. They share no key and no schema — put both on one H3 grid " +
    "and they become comparable cell by cell.",
  steps: [
    {
      title: "The lattice",
      prose:
        "geo-enrich --predicate h3 assigned every place and building the cell " +
        "of its representative point at resolution 9 (~0.1 km²). Both labels " +
        "hang off the same (:H3Cell) nodes — the second run merged into the " +
        "cells the first created.",
      query:
        "MATCH (n)-[:IN_CELL]->(c:H3Cell) " +
        "RETURN labels(n)[0] AS layer, count(*) AS features, " +
        "count(DISTINCT c) AS cells ORDER BY layer",
    },
    {
      title: "Places per cell",
      prose:
        "Everything IN_CELL of a cell is its contents, whatever its label. " +
        "The busiest cells downtown, ranked by the places they hold.",
      query:
        "MATCH (c:H3Cell)<-[:IN_CELL]-(p:Place) " +
        "RETURN c.key AS cell, count(p) AS places " +
        "ORDER BY places DESC LIMIT 8",
    },
    {
      title: "Comparing the two layers",
      prose:
        "Places per 1,000 m² of building footprint — a rough measure of how " +
        "intensively the built space is used. One WITH chain over the shared " +
        "lattice joins the two schemas without either knowing the other.",
      query:
        "MATCH (c:H3Cell) " +
        "OPTIONAL MATCH (p:Place)-[:IN_CELL]->(c) " +
        "WITH c, count(p) AS places " +
        "OPTIONAL MATCH (b:Building)-[:IN_CELL]->(c) " +
        "WITH c, places, count(b) AS buildings, sum(b.areaM2) AS footprint " +
        "WHERE buildings >= 10 " +
        "RETURN c.key AS cell, places, buildings, round(footprint) AS footprintM2, " +
        "round(1000.0 * places / footprint) AS placesPer1000M2 " +
        "ORDER BY placesPer1000M2 DESC LIMIT 8",
    },
    {
      title: "Smoothing over the neighbours",
      prose:
        "Neighbouring cells are joined by ADJACENT, so a one-ring window is a " +
        "one-hop traversal — the lattice carries its own topology.",
      query:
        "MATCH (c:H3Cell)-[:ADJACENT*0..1]-(n:H3Cell)<-[:IN_CELL]-(p:Place) " +
        "RETURN c.key AS cell, count(DISTINCT p) AS placesWithinOneRing " +
        "ORDER BY placesWithinOneRing DESC LIMIT 5",
    },
  ],
};

export default h3FusionTour;
