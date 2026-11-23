/** The multimodal transit tour on the pdx store
 * (docs/recipes/multimodal.md): one TriMet service day joined to the street
 * network by WALK relationships, queried from both sides. */

import type { Tour } from "../tours";

export const pdxTransitTour: Tour = {
  id: "pdx-transit",
  store: "pdx",
  title: "Multimodal transit in one graph",
  summary:
    "Stops, routes and one day of scheduled calls share the store with the " +
    "street network: (:Stop)-[:WALK]->(:Junction) is the seam between the " +
    "two layers, and the timetable itself is traversable.",
  steps: [
    {
      title: "The feed at a glance",
      prose:
        "gtfs-to-graph aggregated one service day: every route, every stop, " +
        "and one NEXT_STOP relationship per route, direction and consecutive " +
        "stop pair, carrying the day's trip count and headway.",
      query:
        "MATCH (s:Stop)-[n:NEXT_STOP]->() " +
        "RETURN n.routeKey AS route, sum(n.trips) AS departures " +
        "ORDER BY departures DESC LIMIT 8",
      view: { center: [-122.66, 45.52], zoom: 11.2 },
      show: ["n:Stop", "r:NEXT_STOP"],
      hide: ["n:Building", "n:Isochrone", "n:Place"],
    },
    {
      title: "Headways, not schedules",
      prose:
        "A NEXT_STOP relationship is the day's service pattern compressed: " +
        "median runtime to the next stop, median headway between departures. " +
        "The MAX lines between Beaverton and Gresham show up as one arc per " +
        "line per stop pair.",
      query:
        "MATCH (a:Stop)-[n:NEXT_STOP]->(b:Stop) " +
        "RETURN a.name AS from, b.name AS to, n.routeKey AS route, " +
        "n.trips AS trips, n.headwaySeconds AS headwayS " +
        "ORDER BY trips DESC LIMIT 8",
      view: { center: [-122.675, 45.52], zoom: 12.6 },
      show: ["r:NEXT_STOP"],
      style: { "r:NEXT_STOP": { colorBy: "trips" } },
    },
    {
      title: "Interchanges are edges",
      prose:
        "Walkable interchanges are TRANSFER relationships — from the feed's " +
        "transfers.txt where it has them, and by proximity where it does " +
        "not. Platforms of one station hang under it with PART_OF.",
      query:
        "MATCH (a:Stop)-[t:TRANSFER]->(b:Stop) WHERE a.key < b.key " +
        "RETURN a.name AS from, b.name AS to, round(t.distanceM) AS distanceM " +
        "ORDER BY distanceM DESC LIMIT 8",
      view: { center: [-122.677, 45.519], zoom: 14.2 },
      show: ["r:TRANSFER", "n:Stop"],
      hide: ["r:NEXT_STOP"],
    },
    {
      title: "The timetable itself",
      prose:
        "With --time-expanded, every scheduled call is a (:StopTime) node, " +
        "chained by RIDE (stay on the vehicle) and WAIT (wait at the stop). " +
        "Which stops carry the most scheduled calls that day?",
      query:
        "MATCH (st:StopTime)-[:AT]->(s:Stop) " +
        "RETURN s.name AS stop, count(st) AS calls " +
        "ORDER BY calls DESC LIMIT 8",
      view: { center: [-122.675, 45.52], zoom: 13 },
      hide: ["r:TRANSFER", "r:NEXT_STOP"],
      tool: { kind: "day", at: 29400 },
    },
    {
      title: "Boarding from the walk-shed",
      prose:
        "The seam query: stop → street junction → the ten-minute walk-shed " +
        "from Pioneer Square, then the stop's departures. Transit and " +
        "streets are one graph, so access is one traversal.",
      query:
        "MATCH (s:Stop)-[:WALK]->(:Junction)-[:REACHABLE]->(:Isochrone {band: 600}) " +
        "MATCH (s)-[n:NEXT_STOP]->() " +
        "RETURN n.routeKey AS route, sum(n.trips) AS departures " +
        "ORDER BY departures DESC LIMIT 8",
      view: { center: [-122.675, 45.52], zoom: 13, pitch: 62, bearing: -24 },
      hide: ["n:Stop"],
      tool: { kind: "cube", at: 29400 },
    },
  ],
};

export default pdxTransitTour;
