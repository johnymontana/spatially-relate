/** Portland's two time bands. All counts come from the current pack. */
import type { Tour } from "../tours";

export const pdxWalkshedTour: Tour = {
  id: "pdx-walkshed",
  store: "pdx",
  title: "The 15-minute walk-shed",
  summary:
    "Walk from Pioneer Courthouse Square. The network tells us which junctions " +
    "we can reach. A polygon around them lets us screen buildings at 600 seconds " +
    "and places and parcels at 900 seconds. Check the entrance before claiming access.",
  cover: 3,
  steps: [
    {
      title: "Junctions reached at 10 and 15 minutes",
      prose:
        "Each junction links to the smallest time band it reaches. Compare new junctions " +
        "in each band with all distinct junctions reached by then. The hull fills gaps " +
        "between streets and can enclose a barrier or a disconnected path.",
      query:
        "MATCH (i:Isochrone {profile:'walk',weight:'time',unit:'s'}) " +
        "OPTIONAL MATCH (j:Junction)-[r:REACHABLE]->(k:Isochrone {profile:'walk',weight:'time',unit:'s'}) " +
        "WHERE i.originKey = k.originKey AND k.band <= i.band " +
        "AND r.profile='walk' AND r.weight='time' AND r.unit='s' " +
        "RETURN i.originKey AS origin, i.band AS seconds, " +
        "count(DISTINCT CASE WHEN k.band=i.band THEN j.key ELSE null END) AS assignedHere, " +
        "count(DISTINCT j.key) AS reachedBy ORDER BY origin, seconds",
      walkshed: "junctions",
      view: { center: [-122.6794, 45.5189], zoom: 14.2 },
      show: ["n:Isochrone"],
      hide: ["n:Building", "n:Place", "n:Stop"],
    },
    {
      title: "Places inside the 900-second hull",
      prose:
        "Place points within the 15-minute walking polygon have IN_WALKSHED links. " +
        "Group them by category. A point in the hull gives a candidate destination.",
      query:
        "MATCH (p:Place)-[:IN_WALKSHED]->(:Isochrone {band:900,profile:'walk',weight:'time',unit:'s'}) " +
        "RETURN p.category AS category, count(DISTINCT p.key) AS places " +
        "ORDER BY places DESC, category LIMIT 8",
      view: { center: [-122.6794, 45.5189], zoom: 14.4 },
      show: ["n:Isochrone", "n:Place"],
      style: { "n:Place": { colorBy: "category" } },
      highlight:
        "MATCH (p:Place)-[:IN_WALKSHED]->(:Isochrone {band:900,profile:'walk',weight:'time',unit:'s'}) RETURN p LIMIT 400",
    },
    {
      title: "Which origin served the coffee search?",
      prose:
        "One hop takes a coffee shop's point to its 900-second walking hull. " +
        "A second hop, ISOCHRONE_OF, identifies the junction where that walk began. " +
        "The map draws the one-hop shortlist.",
      query:
        "MATCH (p:Place {category:'coffee_shop'})-[:IN_WALKSHED]->" +
        "(i:Isochrone {band:900,profile:'walk',weight:'time',unit:'s'})-[:ISOCHRONE_OF]->(j:Junction) " +
        "RETURN p.name AS name, p.address AS address, j.key AS origin ORDER BY name LIMIT 8",
      hide: ["n:Place"],
      highlight:
        "MATCH (p:Place {category:'coffee_shop'})-[:IN_WALKSHED]->" +
        "(:Isochrone {band:900,profile:'walk',weight:'time',unit:'s'}) RETURN p",
    },
    {
      title: "Footprint, point or entrance?",
      prose:
        "The stored join tests each whole building footprint within the 600-second " +
        "walking hull. A representative point can fall inside while a wall extends " +
        "outside. Toggle the orange highlights or choose one building by key.",
      query:
        "MATCH (b:Building)-[:IN_WALKSHED]->(i:Isochrone {band:600,profile:'walk',weight:'time',unit:'s'}) " +
        "RETURN i.originKey AS origin, count(DISTINCT b.key) AS footprints, " +
        "count(b.height) AS withHeight, round(avg(b.height)) AS meanHeightM",
      walkshed: "buildings",
      view: { center: [-122.6794, 45.5189], zoom: 14.8, pitch: 0, bearing: 0 },
      show: ["n:Building", "n:Isochrone"],
      hide: ["n:Place"],
      style: { "n:Building": { colorBy: "", heightBy: "" } },
    },
    {
      title: "Parcels inside the 900-second hull",
      prose:
        "The parcel join uses full taxlot polygons within the 15-minute walking " +
        "hull. A fenced lot might have a single gate on the far side. Move the " +
        "origin to explore how the network hull changes at 600 and 900 seconds. " +
        "The stored links still describe the original walk.",
      query:
        "MATCH (p:Parcel)-[:IN_WALKSHED]->(i:Isochrone {band:900,profile:'walk',weight:'time',unit:'s'}) " +
        "RETURN i.originKey AS origin, count(DISTINCT p.key) AS parcels",
      view: { center: [-122.6794, 45.5189], zoom: 14.2, pitch: 0, bearing: 0 },
      hide: ["n:Building", "n:Place"],
      tool: { kind: "reach", at: [-122.6794, 45.5189], bands: "10, 15", weight: "time", profile: "walk" },
    },
  ],
};

export default pdxWalkshedTour;
