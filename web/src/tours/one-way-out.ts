/** One way out: the streets of Paradise, California (OpenStreetMap,
 * through `osm-to-graph`), CAL FIRE's fire hazard zones joined to the
 * junctions by `geo-enrich`, and every part of the network that one closed
 * street cuts off (`examples/tools/make_egress.py`). Built by
 * `examples/tools/stores/one-way-out.sh`; `docs/recipes/single-egress.md`
 * is the same sequence with its outputs. */

import type { Tour } from "../tours";

/** The pocket the story closes: everything behind Sawmill Road. */
const SAWMILL = "pocket/w10298703/29";

export const oneWayOutTour: Tour = {
  id: "one-way-out",
  store: "one-way-out",
  title: "One way out",
  summary:
    "Planning illustration only. Never use this for evacuation. In Paradise, California, " +
    "1,615 distinct junctions lose a path to the study margin under at least one single-road " +
    "closure. Different roads affect different groups. This undirected model uses OpenStreetMap " +
    "from 1 January 2026 and CAL FIRE hazard zones, without live fire or traffic data.",
  cover: 6,
  steps: [
    {
      title: "A town on a ridge, as a graph",
      prose:
        "osm-to-graph read a 631 MB OpenStreetMap extract of Northern " +
        "California and kept the ways a car may use around Paradise: 1,972 " +
        "ways became 3,517 junctions and 4,087 pieces of street between " +
        "them, 633 km in all. Each piece is a SEGMENT relationship per " +
        "direction of travel, so the map of the town is already a graph.",
      query:
        "MATCH (:Junction)-[s:SEGMENT]->(:Junction) WHERE s.key ENDS WITH '/f' " +
        "RETURN s.class AS class, count(s) AS pieces, round(sum(s.lengthM) / 1000) AS km " +
        "ORDER BY km DESC",
      view: { center: [-121.605, 39.763], zoom: 11.45 },
      show: ["r:SEGMENT"],
      hide: ["n:HazardZone", "n:Pocket", "n:Junction"],
      style: { "r:SEGMENT": { colorBy: "class" } },
    },
    {
      title: "The hazard map says: nearly all of it",
      prose:
        "CAL FIRE's Fire Hazard Severity Zones, cut to the same box. The " +
        "town is one polygon, Very High; the land around it is the state's " +
        "responsibility, Very High or High. geo-enrich --predicate within " +
        "linked each junction to its zone: 3,384 of the 3,517 are in a Very " +
        "High zone, 73 in a High one, 60 in none. The hazard map is about " +
        "land. It does not tell one street from the next.",
      query:
        "MATCH (j:Junction) OPTIONAL MATCH (j)-[:IN_ZONE]->(z:HazardZone) " +
        "RETURN z.zone AS zone, z.responsibility AS responsibility, count(j) AS junctions " +
        "ORDER BY junctions DESC",
      view: { center: [-121.605, 39.763], zoom: 11.45 },
      show: ["n:HazardZone", "r:SEGMENT"],
      hide: ["n:Pocket", "n:Junction"],
      style: { "n:HazardZone": { colorBy: "name" }, "r:SEGMENT": { colorBy: "" } },
    },
    {
      title: "A dead end is a degree",
      prose:
        "The network can be asked what the polygons cannot. A junction with " +
        "exactly one neighbour is a dead end: 1,130 of the 3,260 junctions " +
        "inside the box the story judges (the import's box less a kilometre " +
        "of margin, where roads leave the extract). They are drawn. But a " +
        "dead end is only the last junction of the problem; the question is " +
        "how much of the town sits behind one street.",
      query:
        "MATCH (j:Junction)-[:SEGMENT]-(n:Junction) WHERE n <> j AND point.withinBBox(j.loc, " +
        "point({longitude: -121.668, latitude: 39.71}), point({longitude: -121.542, latitude: 39.82})) " +
        "WITH j, count(DISTINCT n) AS neighbours " +
        "RETURN neighbours, count(j) AS junctions ORDER BY neighbours",
      highlight:
        "MATCH (j:Junction)-[:SEGMENT]-(n:Junction) WHERE n <> j AND point.withinBBox(j.loc, " +
        "point({longitude: -121.668, latitude: 39.71}), point({longitude: -121.542, latitude: 39.82})) " +
        "WITH j, count(DISTINCT n) AS neighbours WHERE neighbours = 1 RETURN j",
      view: { center: [-121.6, 39.757], zoom: 12.6 },
      show: ["r:SEGMENT"],
      hide: ["n:HazardZone", "n:Pocket", "n:Junction"],
    },
    {
      title: "Everything behind one street",
      prose:
        "The study tests one piece between junctions at a time. Crossing the box " +
        "(−121.668, 39.710 to −121.542, 39.820) counts as an exit. We allow both directions " +
        "if either permits cars, exclude private roads without a car override and ignore physical " +
        "barriers. Of 3,260 junctions, two start disconnected. The 864 pockets hold 1,615 " +
        "distinct junctions. Respecting direction raises that to 1,668. Moving the boundary " +
        "halfway toward the extract edge gives 1,620 and 1,673 respectively inside the original " +
        "area. The largest original pocket is behind Sawmill Road, with 42 junctions.",
      query:
        "MATCH (p:Pocket) RETURN p.name AS gateStreet, p.junctions AS junctions, " +
        "round(p.streetM) AS streetM, round(p.farthestM) AS farthestM " +
        "ORDER BY junctions DESC, streetM DESC LIMIT 8",
      highlight: "MATCH (p:Pocket) RETURN p",
      view: { center: [-121.6, 39.757], zoom: 12.6 },
      show: ["r:SEGMENT"],
      hide: ["n:Pocket", "n:HazardZone", "n:Junction"],
    },
    {
      title: "In the hazard zone, with one way out",
      prose:
        "Both facts are now relationships of the same junctions, so the " +
        "question is one query: 1,306 of the 2,720 junctions in the town's " +
        "Very High zone have one way out, and 283 of the 664 in the Very " +
        "High zone around it. Drawn: the 354 junctions of the 22 pockets " +
        "that hold ten or more. The count is of junctions; the store holds " +
        "no houses, so it cannot say how many people that is.",
      query:
        "MATCH (j:Junction)-[:IN_ZONE]->(z:HazardZone) " +
        "OPTIONAL MATCH (j)-[:IN_POCKET]->(p:Pocket) " +
        "RETURN z.zone AS zone, z.responsibility AS responsibility, count(j) AS junctions, " +
        "count(p) AS oneWayOut, count(DISTINCT p) AS pockets ORDER BY junctions DESC",
      highlight:
        "MATCH (j:Junction)-[:IN_POCKET]->(p:Pocket) WHERE p.junctions >= 10 " +
        "MATCH (j)-[:IN_ZONE]->(z:HazardZone) WHERE z.zone = 'Very High' RETURN j",
      view: { center: [-121.605, 39.763], zoom: 11.7 },
      show: ["n:HazardZone", "r:SEGMENT"],
      hide: ["n:Pocket", "n:Junction"],
      style: { "n:HazardZone": { colorBy: "name" } },
    },
    {
      title: "The way out of Sawmill Road",
      prose:
        "From the far end of the largest pocket (drawn in orange) to the " +
        "Skyway at the west edge of town: 7,710 m through 77 junctions, " +
        "found in this tab on the network held in memory. Every junction of " +
        "the pocket starts its way out along the same piece of Sawmill " +
        "Road: the query counts the streets that leave the pocket, and " +
        "finds one. The app's router walks; in this store every street a " +
        "car may use can also be walked, so read the metres, not the minutes.",
      query:
        `MATCH (j:Junction)-[:IN_POCKET]->(p:Pocket {key: '${SAWMILL}'}) ` +
        "MATCH (j)-[s:SEGMENT]-(o:Junction) WHERE NOT (o)-[:IN_POCKET]->(p) " +
        "RETURN p.name AS gateStreet, p.junctions AS junctions, " +
        "count(DISTINCT s.sourceKey) AS streetsOut, round(p.farthestM) AS farthestM",
      highlight: `MATCH (p:Pocket {key: '${SAWMILL}'}) RETURN p`,
      view: { center: [-121.621, 39.745], zoom: 12.9 },
      show: ["r:SEGMENT"],
      hide: ["n:HazardZone", "n:Pocket", "n:Junction"],
      tool: { kind: "route", from: [-121.587572, 39.73949], to: [-121.655183, 39.741108] },
    },
    {
      title: "Close that one street",
      prose:
        "The same route with the gate closed, in memory only: nothing is " +
        "written. The router marks 42 junctions as cut off from the rest of " +
        "the network (red), the same 42 the build stored for this pocket, " +
        "found by different code. The route cannot start where it did: it " +
        "now runs from the nearest street still connected, 8,200 m. What " +
        "this does not know: gates and bollards are not in the network, a " +
        "forest track is not counted as a way out, and a closure here is " +
        "one piece of street. A route from a new start proves nothing about escape from the original one.",
      query:
        `MATCH (j:Junction)-[:IN_POCKET]->(p:Pocket {key: '${SAWMILL}'}) ` +
        "MATCH (j)-[s:SEGMENT]-(:Junction) WHERE s.key ENDS WITH '/f' " +
        "WITH DISTINCT s RETURN s.name AS street, round(sum(s.lengthM)) AS metres " +
        "ORDER BY metres DESC",
      view: { center: [-121.5893, 39.744], zoom: 14.4 },
      show: ["r:SEGMENT"],
      hide: ["n:HazardZone", "n:Pocket", "n:Junction"],
      tool: {
        kind: "route",
        from: [-121.587572, 39.73949],
        to: [-121.655183, 39.741108],
        close: [-121.589008, 39.747494],
      },
    },
  ],
};

export default oneWayOutTour;
