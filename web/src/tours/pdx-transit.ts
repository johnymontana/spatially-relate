/** The multimodal transit tour on the pdx store
 * (docs/recipes/multimodal.md): one TriMet service day joined to the street
 * network by WALK relationships, queried from both sides. */

import type { Tour } from "../tours";

export const pdxTransitTour: Tour = {
  id: "pdx-transit",
  store: "pdx",
  title: "Multimodal transit in one graph",
  summary:
    "Compare all scheduled trips on one TriMet service day with the trips " +
    "that have timed calls. WALK connects stops to streets. The clock, " +
    "rankings and journeys use only available calls in Portland local time.",
  cover: 5,
  steps: [
    {
      title: "Scheduled trips by route",
      prose:
        "Count each Trip key once on this service day, even if the bus serves " +
        "ten stops. The next step counts its nine segment traversals. Neither " +
        "measure counts passengers.",
      query:
        "MATCH (t:Trip) RETURN t.routeKey AS route, count(DISTINCT t.key) AS scheduledTrips " +
        "ORDER BY scheduledTrips DESC, route LIMIT 8",
      view: { center: [-122.66, 45.52], zoom: 11.2 },
      show: ["n:Stop", "r:NEXT_STOP"],
      hide: ["n:Building", "n:Isochrone", "n:Place"],
    },
    {
      title: "How often is each segment travelled?",
      prose:
        "NEXT_STOP groups consecutive stops by route and direction over the day. " +
        "Each traversal contributes one to trips. Headway is the median gap in " +
        "seconds between departures on that segment.",
      query:
        "MATCH (a:Stop)-[n:NEXT_STOP]->(b:Stop) " +
        "RETURN a.name AS from, b.name AS to, n.routeKey AS route, " +
        "n.directionId AS direction, n.trips AS segmentTraversals, n.headwaySeconds AS headwayS " +
        "ORDER BY segmentTraversals DESC LIMIT 8",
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
      title: "Which stops have the most stored calls?",
      prose:
        "Each StopTime is one scheduled call, including terminal arrivals. " +
        "Rank stop keys separately even when names match. The clock interpolates " +
        "between calls, so vehicle positions are estimates. A sampled ranking " +
        "can miss entire routes.",
      query:
        "MATCH (st:StopTime)-[:AT]->(s:Stop) " +
        "RETURN s.key AS stopKey, s.name AS stop, count(DISTINCT st.key) AS storedCalls " +
        "ORDER BY storedCalls DESC, stopKey LIMIT 8",
      view: { center: [-122.675, 45.52], zoom: 13 },
      hide: ["r:TRANSFER", "r:NEXT_STOP"],
      tool: { kind: "day", at: 29400 },
    },
    {
      title: "Route 2 at NW 5th & Davis, 08:00–09:00",
      prose:
        "Find stop 9301 via the 600-second walking band, then count direction 0 " +
        "departures from 08:00 inclusive to 09:00 exclusive. A departure needs " +
        "an onward RIDE. Each call counts once across access paths, and a " +
        "return visit on a loop counts again. Pickup restrictions and actual " +
        "boardings are outside this measure.",
      query:
        "MATCH (s:Stop {key:'9301'})-[:WALK]->(:Junction)-[:REACHABLE]->" +
        "(:Isochrone {band:600, profile:'walk', weight:'time', unit:'s'}) " +
        "WITH DISTINCT s MATCH (s)<-[:AT]-(c:StopTime)-[:RIDE]->(:StopTime) " +
        "WHERE c.routeKey = '2' AND c.departsS >= 28800 AND c.departsS < 32400 " +
        "MATCH (t:Trip {key:c.tripKey}) WHERE t.directionId = 0 " +
        "RETURN s.key AS stop, c.routeKey AS route, t.directionId AS direction, " +
        "count(DISTINCT c.key) AS scheduledDepartures",
      view: { center: [-122.675, 45.52], zoom: 13, pitch: 62, bearing: -24 },
      hide: ["n:Stop"],
      tool: { kind: "cube", at: 28800 },
    },
    {
      title: "Reach in 30 minutes",
      prose:
        "Drag the clock to scan stored calls and transfers from NW 5th & Davis. " +
        "The bars repeat the scan by hour. Gaps can reflect missing trips. " +
        "The table shows scheduled departures with an onward ride from this " +
        "stop by route and direction for the full stored service-day window.",
      query:
        "MATCH (:Stop {key:'9301'})<-[:AT]-(c:StopTime)-[:RIDE]->(:StopTime) " +
        "MATCH (t:Trip {key:c.tripKey}) " +
        "RETURN c.routeKey AS route, t.directionId AS direction, " +
        "count(DISTINCT c.key) AS storedDepartures ORDER BY storedDepartures DESC LIMIT 8",
      view: { center: [-122.672, 45.52], zoom: 12.6, pitch: 0, bearing: 0 },
      show: ["n:Stop"],
      hide: ["n:Building", "n:Isochrone"],
      tool: { kind: "transit", from: "9301", at: 28800, budget: 30 },
    },
    {
      title: "A journey is a path that only climbs",
      prose:
        "The same scan remembers how each stop was reached, so a journey " +
        "is its legs: which vehicle, from where, until when, and the walk " +
        "between. Drawn through the space-time cube it is the white path — " +
        "a slope is a ride, a vertical step a wait — and every reached " +
        "stop floats at the time it is reached. Missing trips can change " +
        "the best arrival or hide a feasible journey. geo-route --mode transit " +
        "can store a computed journey as a RoutePath.",
      query:
        "MATCH (a:Stop {key: '9301'}), (b:Stop {key: '10491'}) " +
        "RETURN a.name AS from, b.name AS to, round(point.distance(a.loc, b.loc)) AS straightLineM",
      view: { center: [-122.679, 45.517], zoom: 13.2, pitch: 62, bearing: -24 },
      hide: ["n:Stop"],
      tool: { kind: "transit", from: "9301", at: 28800, budget: 30, to: "10491", cube: true },
    },
  ],
};

export default pdxTransitTour;
