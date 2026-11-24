/** A robot's building: the warehouse store, whose coordinates are metres
 * from a corner of the floor (docs/conventions.md, "Local frames"). The
 * same packages built it — geo-import --frame, geo-enrich, geo-route —
 * and the same graph shapes hold it: a network of waypoints and lanes,
 * and a fleet's plan stored as a timetable. */

import type { Tour } from "../tours";

export const warehouseTour: Tour = {
  id: "warehouse",
  store: "warehouse",
  title: "A robot's building",
  summary:
    "A warehouse has no longitude and latitude that matter: it is surveyed " +
    "in metres from a corner of the floor. The store holds it in that local " +
    "frame — the rooms, the shelves, the lanes a robot drives and a " +
    "three-robot plan — and every measure is the floor's own.",
  frame: "warehouse",
  cover: 9,
  steps: [
    {
      title: "A floor, in metres",
      prose:
        "geo-import --frame warehouse stored these rooms as they were " +
        "drawn: nothing was reprojected. Each has a Cartesian loc, a WKT " +
        "geom in metres and planar measures, and names its frame. The map " +
        "draws the frame as a plan on a blank sheet, with a metre grid " +
        "where a basemap would be.",
      query:
        "MATCH (r:Room) RETURN r.name AS room, r.kind AS kind, r.areaM2 AS areaM2, " +
        "r.perimeterM AS perimeterM, r.frame AS frame ORDER BY areaM2 DESC",
      view: { center: [28, 20], zoom: 19.2 },
      show: ["n:Room", "n:Shelf", "n:Dock", "n:Charger"],
      hide: ["n:Waypoint", "r:LANE", "n:Isochrone", "n:RoutePath"],
      style: { "n:Room": { colorBy: "kind" } },
    },
    {
      title: "What is in each room",
      prose:
        "geo-enrich ran the same containment join it runs on the globe, on " +
        "the plane instead: every shelf, dock and charger points at the " +
        "room it is WITHIN. What a room holds is then a traversal, and the " +
        "stock on its shelves a sum.",
      query:
        "MATCH (s:Shelf)-[:WITHIN]->(r:Room) " +
        "RETURN r.name AS room, count(s) AS shelves, sum(s.units) AS units ORDER BY shelves DESC",
      view: { center: [28, 20], zoom: 19.2 },
      style: { "n:Shelf": { colorBy: "units" } },
    },
    {
      title: "Rooms that share a wall",
      prose:
        "TOUCHES between rooms carries sharedBoundaryM, measured along the " +
        "wall in the frame's metres: the loading bay runs the hall's whole " +
        "56 m, the cold room 22.4 m of it. A door is somewhere along a " +
        "shared wall.",
      query:
        "MATCH (a:Room)-[t:TOUCHES]-(b:Room) WHERE a.key < b.key " +
        "RETURN a.name AS room, b.name AS neighbour, t.sharedBoundaryM AS wallM",
      // The dual graph: each room a node at its centre, each shared wall a
      // link as heavy as the wall is long.
      show: ["r:TOUCHES"],
      hide: ["n:Shelf"],
      style: { "n:Shelf": { colorBy: "" }, "r:TOUCHES": { colorBy: "sharedBoundaryM" } },
    },
    {
      title: "The lanes a robot drives",
      prose:
        "The navigation graph has the street network's shape: waypoints " +
        "with a loc, one LANE per direction with its lengthM. Nothing about " +
        "geo-route is special to streets, so it routes here unchanged — and " +
        "says so in metres of floor.",
      query:
        "MATCH (:Waypoint)-[l:LANE]->(:Waypoint) " +
        "RETURN count(l) AS lanes, round(sum(l.lengthM)) AS metres, min(l.lengthM) AS shortest, " +
        "max(l.lengthM) AS longest",
      view: { center: [28, 20], zoom: 19.2 },
      show: ["n:Waypoint", "r:LANE"],
      hide: ["n:Shelf", "r:TOUCHES"],
    },
    {
      title: "Thirty metres from dock 1",
      prose:
        "A live reach from the first dock, computed in this tab on the " +
        "lanes held in memory: bands at ten, twenty and thirty metres of " +
        "driving. Drag the marker. The point you drop is a place on the " +
        "plan; it reaches the router in the frame's own coordinates.",
      query:
        "MATCH (d:Dock)-[n:NEAREST_NODE]->(w:Waypoint) " +
        "RETURN d.name AS dock, w.key AS waypoint, n.distanceM AS metresToLane ORDER BY dock",
      view: { center: [28, 14], zoom: 19.4 },
      tool: { kind: "reach", at: [8, -3], bands: "10, 20, 30", weight: "distance" },
    },
    {
      title: "The way to the cold room, and the search behind it",
      prose:
        "A route from dock 1 to the cold room, found by A* on the lanes: " +
        "the faint dots are every waypoint the search expanded on the way, " +
        "the cone it looked down rather than the whole floor. Routing is " +
        "the same code as on a city's streets; only the metres are " +
        "straight lines here.",
      query:
        "MATCH (w:Waypoint)-[:WITHIN]->(r:Room) " +
        "RETURN r.name AS room, count(w) AS waypoints ORDER BY waypoints DESC",
      view: { center: [28, 20], zoom: 19.2 },
      tool: { kind: "route", from: [8, -4], to: [48, 44] },
    },
    {
      title: "What if the cold room's lane is blocked?",
      prose:
        "Close the one lane inside the cold room's door — in the network " +
        "held in memory, not in the store. The waypoint beyond it turns " +
        "red: it has lost its only way to the rest of the graph, and the " +
        "route now stops at the door. A single-exit room is a property of " +
        "the graph, and the graph can be asked before anything breaks.",
      query:
        "MATCH (w:Waypoint {room: 'cold'})-[l:LANE]->(o:Waypoint) " +
        "RETURN w.key AS waypoint, o.key AS leadsTo, o.room AS inRoom, l.lengthM AS metres " +
        "ORDER BY waypoint, leadsTo",
      view: { center: [40, 30], zoom: 19.6 },
      tool: { kind: "route", from: [8, -4], to: [48, 44], close: [48, 41] },
    },
    {
      title: "Which shelves are near a charger",
      prose:
        "A radius join in a frame is a straight line on the floor: these " +
        "are the shelves within twelve metres of a charger, each with the " +
        "distance geo-enrich measured. The same question on the globe " +
        "would be a geodesic; here it is Pythagoras.",
      query:
        "MATCH (s:Shelf)-[n:NEAR_CHARGER]->(c:Charger) " +
        "RETURN c.name AS charger, s.sku AS sku, round(n.distanceM * 10) / 10.0 AS metres " +
        "ORDER BY charger, metres",
      highlight: "MATCH (s:Shelf)-[:NEAR_CHARGER]->(:Charger) RETURN s",
      show: ["n:Shelf", "n:Charger"],
      hide: ["r:LANE"],
    },
    {
      title: "A fleet is a timetable",
      prose:
        "Three robots, three jobs, one set of lanes. Their plan is stored " +
        "in the shape a transit timetable takes: a StopTime for every " +
        "waypoint a robot holds, with when it arrives and leaves, and a " +
        "RIDE to its next one. Play it: each robot waits where the plan " +
        "says it must.",
      query:
        "MATCH (st:StopTime) RETURN st.tripKey AS robot, count(*) AS calls, " +
        "min(st.arrivesS) AS startsS, max(st.arrivesS) AS doneS ORDER BY robot",
      view: { center: [28, 20], zoom: 19.2, pitch: 0, bearing: 0 },
      show: ["n:Waypoint", "r:LANE"],
      hide: ["n:Shelf"],
      tool: { kind: "day", at: 0 },
    },
    {
      title: "Is the plan safe? Ask the graph",
      prose:
        "With time as height the plan is a set of paths that only climb: a " +
        "slope is a robot driving, a vertical step is one waiting. Two " +
        "robots collide where two paths meet, and that is a query: are " +
        "there two calls at one waypoint whose times overlap? None.",
      query:
        "MATCH (a:StopTime)-[:AT]->(w:Waypoint)<-[:AT]-(b:StopTime) " +
        "WHERE a.tripKey < b.tripKey AND a.arrivesS <= b.departsS AND b.arrivesS <= a.departsS " +
        "RETURN count(*) AS conflicts",
      view: { center: [28, 20], zoom: 19, pitch: 62, bearing: -24 },
      tool: { kind: "cube", at: 0 },
    },
  ],
};

export default warehouseTour;
