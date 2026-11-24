/** Same place, two names: the points of interest of Nob Hill and the Pearl
 * District in Portland, Oregon from two sources with no shared id.
 * OpenStreetMap's tagged nodes (ODbL, (c) OpenStreetMap contributors;
 * Geofabrik's Oregon snapshot of 2026-01-01) against Overture places
 * (CDLA-Permissive-2.0; release 2026-11-18.0). `geo-enrich --predicate
 * dwithin` writes the candidate pairs once; the names are scored in the
 * store build; the matching and the review queue are Cypher.
 *
 * The store is built by `examples/tools/build_data.sh conflation`; every
 * number in the prose was read from it (`docs/recipes/conflation.md`). */

import type { Tour } from "../tours";

/** The whole box, a block of NW 23rd Avenue, and NW Lovejoy Street
 * between 10th and 14th, where three of the conflicts are. */
const BOX = { center: [-122.69, 45.529] as [number, number], zoom: 13.8 };
const BLOCK = { center: [-122.6985, 45.5292] as [number, number], zoom: 17.4, pitch: 50 };
const LOVEJOY = { center: [-122.6832, 45.53] as [number, number], zoom: 16.5 };

/** `b` beats `c` at one end: more alike, then nearer, then the lower key. */
const beats = (other: string, own: string) =>
  "(b.nameSim > c.nameSim OR (b.nameSim = c.nameSim AND b.distanceM < c.distanceM) " +
  `OR (b.nameSim = c.nameSim AND b.distanceM = c.distanceM AND ${other}.key < ${own}.key))`;

export const conflationTour: Tour = {
  id: "conflation",
  store: "conflation",
  title: "Same place, two names",
  summary:
    "818 named OpenStreetMap points and 5,117 Overture places cover the " +
    "same two neighbourhoods and share no id. One spatial join turns 4.2 " +
    "million possible pairs into 22,696 candidates; matching is then a " +
    "query over those, and what a person still has to decide is a " +
    "relationship type of its own.",
  cover: 2,
  steps: [
    {
      title: "Two sources, no shared id",
      prose:
        "Nob Hill and the Pearl District, twice. osm-to-graph read the " +
        "tagged nodes of an OpenStreetMap extract: 2,115 points, 818 of " +
        "them with a name (the rest are bike racks, benches and the " +
        "like). overture-to-graph read 5,117 Overture places, which come " +
        "from Meta, BrightQuery, Microsoft, Foursquare and others, not " +
        "from OpenStreetMap. Both importers write the label Place, so the " +
        "build moved the OpenStreetMap points to OsmPoi. The snapshot is " +
        "ten months older than the release, and a shop mapped as a " +
        "building outline is not a node, so it is not here.",
      query:
        "MATCH (o:OsmPoi) WITH count(o) AS osmPoints, count(o.name) AS named " +
        "MATCH (p:Place) RETURN osmPoints, named, count(p) AS overturePlaces",
      view: BOX,
      show: ["n:OsmPoi", "n:Place"],
      hide: ["r:CANDIDATE", "r:SAME_AS", "r:REVIEW", "r:SEGMENT", "n:Junction"],
    },
    {
      title: "Candidates are one spatial join",
      prose:
        "geo-enrich --predicate dwithin --distance-m 50 wrote a CANDIDATE " +
        "relationship, with distanceM, from every named point to every " +
        "place within 50 metres: 22,696 pairs, 27.8 for a point on " +
        "average and 118 at most, out of 4.2 million possible. The radius " +
        "was measured, not guessed: of the 376 pairs with the same name " +
        "within 250 metres, 359 are within 50; going to 100 metres finds 8 " +
        "more and triples the candidates. This block of NW 23rd Avenue " +
        "shows what the join leaves to do.",
      query:
        "MATCH (o:OsmPoi)-[c:CANDIDATE]->(:Place) WITH o, count(c) AS n " +
        "RETURN count(o) AS pointsWithCandidates, sum(n) AS candidates, " +
        "round(avg(n) * 10) / 10 AS perPoint, max(n) AS most",
      view: BLOCK,
      show: ["n:OsmPoi", "n:Place", "r:CANDIDATE"],
      hide: ["r:SAME_AS", "r:REVIEW", "r:SEGMENT", "n:Junction"],
      style: { "r:CANDIDATE": { colorBy: "" } },
    },
    {
      title: "Names, scored once",
      prose:
        "The store build normalised both names of each pair (accents and " +
        "punctuation dropped, lower case, & read as and) and wrote " +
        "nameSim on the relationship: the share of two-letter sequences " +
        "the two names have in common, 1 when they are the same. 20,625 " +
        "of the candidates score under 0.2 and 367 score 1. The same " +
        "block, each link now as heavy as the names are alike.",
      query:
        "MATCH (:OsmPoi)-[c:CANDIDATE]->(:Place) " +
        "RETURN toInteger(c.nameSim * 10) / 10.0 AS nameSim, count(*) AS pairs ORDER BY nameSim",
      view: BLOCK,
      show: ["n:OsmPoi", "n:Place", "r:CANDIDATE"],
      hide: ["r:SAME_AS", "r:REVIEW", "r:SEGMENT", "n:Junction"],
      style: { "r:CANDIDATE": { colorBy: "nameSim" } },
    },
    {
      title: "Matching is a query",
      prose:
        "A candidate passes on its name at 0.8, or at 0.4 when one name " +
        "is the other followed by more words (Matta and Matta Café Bar): " +
        "550 pass. A passing candidate is accepted when nothing beats it " +
        "at either end: more alike, then nearer. This query applies that " +
        "rule to the candidates as you read; the store build ran the " +
        "same statement with MERGE in place of RETURN, and the stored " +
        "column shows its 536 SAME_AS relationships are these. That is " +
        "536 of the 818 named points, and a tenth of the Overture places. " +
        "On the block, the tangle is down to the links that were accepted.",
      query:
        "MATCH (o:OsmPoi)-[c:CANDIDATE]->(p:Place) WHERE c.passes IS NOT NULL " +
        "OPTIONAL MATCH (o)-[b:CANDIDATE]->(q:Place) WHERE b.passes IS NOT NULL AND " +
        beats("q", "p") +
        " WITH o, c, p, count(b) AS better WHERE better = 0 " +
        "OPTIONAL MATCH (q:OsmPoi)-[b:CANDIDATE]->(p) WHERE b.passes IS NOT NULL AND " +
        beats("q", "o") +
        " WITH o, c, p, count(b) AS better WHERE better = 0 " +
        "RETURN c.passes AS rule, count(*) AS accepted, " +
        "sum(CASE WHEN (o)-[:SAME_AS]->(p) THEN 1 ELSE 0 END) AS stored, " +
        "round(avg(c.distanceM) * 10) / 10 AS meanMetres ORDER BY rule",
      view: BLOCK,
      show: ["n:OsmPoi", "n:Place", "r:SAME_AS"],
      hide: ["r:CANDIDATE", "r:REVIEW", "r:SEGMENT", "n:Junction"],
      style: { "r:SAME_AS": { colorBy: "rule" } },
    },
    {
      title: "Checked by something the matcher never read",
      prose:
        "Addresses took no part in the matching, so they can test it. " +
        "507 accepted pairs have a house number in OpenStreetMap and a " +
        "first word in Overture's address line; 477 agree. The 30 that " +
        "differ are outlined. Read one by one, their names agree: 3 " +
        "differ only in how the number is written, 13 give another " +
        "number on the same street, 9 another street, 4 have an Overture " +
        "address in another part of the city, and one pairs a resource " +
        "centre with its parent organisation a block away. That reading " +
        "is not ground truth; nothing here was checked on the street.",
      query:
        "MATCH (o:OsmPoi)-[s:SAME_AS]->(p:Place) " +
        "WITH o.`addr:housenumber` AS osm, split(p.address, ' ')[0] AS overture " +
        "RETURN count(*) AS accepted, " +
        "sum(CASE WHEN osm IS NOT NULL AND overture IS NOT NULL THEN 1 ELSE 0 END) AS bothHaveOne, " +
        "sum(CASE WHEN osm = overture THEN 1 ELSE 0 END) AS agree, " +
        "sum(CASE WHEN osm <> overture THEN 1 ELSE 0 END) AS differ",
      highlight:
        "MATCH (o:OsmPoi)-[:SAME_AS]->(p:Place) " +
        "WHERE o.`addr:housenumber` <> split(p.address, ' ')[0] RETURN o",
      view: BOX,
      show: ["n:OsmPoi", "n:Place", "r:SAME_AS"],
      hide: ["r:CANDIDATE", "r:REVIEW", "r:SEGMENT", "n:Junction"],
    },
    {
      title: "Review is a traversal",
      prose:
        "14 candidates passed and lost an end to another match; they are " +
        "stored as REVIEW with the reason taken. One hop from each shows " +
        "what happened. On this stretch of NW Lovejoy Street, " +
        "OpenStreetMap has two points named Safeway, a pharmacy and a " +
        "supermarket; Overture's Safeway went to the nearer one, the " +
        "pharmacy, and the supermarket has no match. The branch of U.S. " +
        "Bank lost to its own cash machine the same way, and Posh Baby " +
        "is in Overture twice. These are wrong or doubtful matches the " +
        "rule made, found by asking the graph who took what.",
      query:
        "MATCH (o:OsmPoi)-[r:REVIEW {reason: 'taken'}]->(p:Place) " +
        "OPTIONAL MATCH (winner:OsmPoi)-[:SAME_AS]->(p) " +
        "OPTIONAL MATCH (o)-[:SAME_AS]->(got:Place) " +
        "RETURN o.name AS osmPoint, coalesce(o.amenity, o.shop) AS kind, p.name AS wanted, " +
        "round(r.distanceM) AS metres, coalesce(winner.amenity, winner.shop) AS wentToThe, " +
        "got.name AS matchedInstead ORDER BY osmPoint, metres",
      highlight: "MATCH (o:OsmPoi)-[:REVIEW {reason: 'taken'}]->(:Place) RETURN o",
      view: LOVEJOY,
      show: ["n:OsmPoi", "n:Place", "r:SAME_AS", "r:REVIEW"],
      hide: ["r:CANDIDATE", "r:SEGMENT", "n:Junction"],
      style: { "r:SAME_AS": { colorBy: "" }, "r:REVIEW": { colorBy: "reason" } },
    },
    {
      title: "What is left for a person",
      prose:
        "Of the 818 named points, 536 are matched, 50 are in the review " +
        "queue and 232 have nothing within 50 metres whose name comes " +
        "close: public art, bike-share docks, offices Overture does not " +
        "list. The queue's other 45 pairs are the best candidate, of at " +
        "least 0.5, of a point that matched nothing: Kaliedo Coffee and " +
        "Kaleido Coffee, Ringlers Pub and McMenamins Ringlers Pub, but " +
        "also Hal's Café and Zeus Café. 37 of the 45 share a house " +
        "number, which is where a reviewer would start. Drag the slider: " +
        "a clean match is two nodes and a link, and anything larger is a " +
        "conflict. A mode that steps through the queue and records the " +
        "decision is not built.",
      query:
        "MATCH (o:OsmPoi) WHERE o.name IS NOT NULL " +
        "OPTIONAL MATCH (o)-[s:SAME_AS]->(:Place) " +
        "OPTIONAL MATCH (o)-[r:REVIEW]->(:Place) " +
        "WITH o, count(DISTINCT s) AS matched, count(DISTINCT r) AS queued " +
        "RETURN CASE WHEN matched > 0 THEN 'matched' WHEN queued > 0 THEN 'for review' " +
        "ELSE 'nothing close in name' END AS state, count(o) AS points ORDER BY points DESC",
      view: LOVEJOY,
      show: ["n:OsmPoi", "n:Place", "r:SAME_AS", "r:REVIEW"],
      hide: ["r:CANDIDATE", "r:SEGMENT", "n:Junction"],
      tool: { kind: "morph" },
    },
  ],
};

export default conflationTour;
