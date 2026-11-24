/** Where the trace really went: one recorded drive through north Berkeley,
 * California (OpenStreetMap public GPS trace 11114865) imported by
 * `geo-import`, each fix snapped to the street network by `geo-route --mode
 * snap`, and the drive rebuilt as routed legs by `geo-route --mode pairs`.
 * Built by `examples/tools/stores/trace.sh`; `docs/recipes/gps-trace.md` is
 * the same sequence with its outputs. */

import type { Tour } from "../tours";

export const traceTour: Tour = {
  id: "trace",
  store: "trace",
  title: "Where the trace really went",
  summary:
    "A GPS trace is a list of positions. Snapped to the street network it " +
    "becomes relationships: each of 497 fixes to its street, 2.7 m away on " +
    "average, and the drive rebuilt as 64 routed legs. This is snapping " +
    "and anchored routing, not map matching, and one junction shows the " +
    "difference.",
  cover: 5,
  steps: [
    {
      title: "A drive, as the recorder wrote it",
      prose:
        "OpenStreetMap public GPS trace 11114865: a car's drive through " +
        "north Berkeley on 16 October 2023, uploaded by the account " +
        "sunnypilot. The recorder wrote 6,000 positions. The build " +
        "kept one a second and dropped the first and last 300 m, leaving " +
        "497 fixes over 3,516 m. geo-import read the track as one line and " +
        "the fixes as points. Nothing yet says which street any of it is on.",
      query:
        "MATCH (t:Track) MATCH (f:Fix) RETURN t.name AS track, round(t.lengthM) AS metres, " +
        "count(f) AS fixes, min(f.time) AS firstFix, max(f.time) AS lastFix",
      view: { center: [-122.278, 37.8835], zoom: 13.85 },
      show: ["n:Track", "n:Fix"],
      hide: ["r:SEGMENT", "r:NEAREST_NODE", "n:RoutePath", "n:Junction"],
    },
    {
      title: "The streets, from OpenStreetMap",
      prose:
        "osm-to-graph read the same 631 MB extract of Northern California " +
        "the Paradise story uses, windowed to this neighbourhood: 797 ways " +
        "a car may use became 1,079 junctions and 1,396 pieces of street, " +
        "a SEGMENT relationship per direction. 254 of the pieces are " +
        "one-way, which matters further on. The drive is drawn over them.",
      query:
        "MATCH (:Junction)-[s:SEGMENT]->(:Junction) WHERE s.key ENDS WITH '/f' " +
        "RETURN s.class AS class, count(s) AS pieces, round(sum(s.lengthM) / 1000) AS km, " +
        "sum(CASE WHEN s.oneway THEN 1 ELSE 0 END) AS oneWay ORDER BY km DESC",
      view: { center: [-122.278, 37.8835], zoom: 13.85 },
      highlight: "MATCH (t:Track) RETURN t",
      show: ["r:SEGMENT"],
      hide: ["n:Track", "n:Fix", "r:NEAREST_NODE", "n:RoutePath", "n:Junction"],
      style: { "r:SEGMENT": { colorBy: "class" } },
    },
    {
      title: "Each fix finds its street",
      prose:
        "geo-route --mode snap gave every fix a NEAREST_NODE relationship: " +
        "the nearest street a car may use, how far its centreline is " +
        "(distanceM), and the junction at the nearer end. The mean is " +
        "2.7 m and the most 7.0 m; 295 of the 497 are within 3 m. That is " +
        "the width of a lane: the centreline is where the map puts the " +
        "street, the fix is where the car was. Each leader is drawn to " +
        "the fix's junction, so its length on the map is not distanceM.",
      query:
        "MATCH (:Fix)-[n:NEAREST_NODE]->(:Junction) RETURN count(n) AS fixes, " +
        "round(avg(n.distanceM) * 10) / 10 AS meanM, round(max(n.distanceM) * 10) / 10 AS maxM, " +
        "sum(CASE WHEN n.distanceM < 3 THEN 1 ELSE 0 END) AS within3m, " +
        "sum(CASE WHEN n.distanceM >= 5 THEN 1 ELSE 0 END) AS fiveOrMore",
      view: { center: [-122.2752, 37.8782], zoom: 16.4 },
      show: ["r:SEGMENT", "n:Fix", "r:NEAREST_NODE"],
      hide: ["n:Track", "n:RoutePath", "n:Junction"],
      style: { "r:SEGMENT": { colorBy: "" }, "r:NEAREST_NODE": { colorBy: "distanceM" } },
    },
    {
      title: "The street names, by a join on the snap",
      prose:
        "The snap recorded which piece of street each fix is nearest, so " +
        "the drive's itinerary is a join: Cedar Street, Shattuck Avenue, " +
        "Shattuck Place, Rose Street, Martin Luther King Junior Way, The " +
        "Alameda, Marin Avenue. Ten more street names got exactly one fix " +
        "each (drawn): cross streets. A fix in the middle of an " +
        "intersection is as near the street being crossed as the one being " +
        "driven, and a snap looks at one fix at a time.",
      query:
        "MATCH (f:Fix)-[n:NEAREST_NODE]->(:Junction) " +
        "MATCH (:Junction)-[s:SEGMENT]->(:Junction) WHERE s.key = n.segmentKey " +
        "WITH s.name AS street, count(f) AS fixes, min(f.key) AS firstFix, " +
        "round(avg(n.distanceM) * 10) / 10 AS meanM " +
        "RETURN street, fixes, firstFix, meanM ORDER BY firstFix",
      highlight:
        "MATCH (f:Fix)-[n:NEAREST_NODE]->(:Junction) " +
        "MATCH (:Junction)-[s:SEGMENT]->(:Junction) WHERE s.key = n.segmentKey " +
        "WITH s.name AS street, collect(f) AS fixes WHERE size(fixes) = 1 " +
        "UNWIND fixes AS f RETURN f",
      view: { center: [-122.278, 37.8835], zoom: 13.85 },
      show: ["r:SEGMENT"],
      hide: ["n:Track", "n:Fix", "r:NEAREST_NODE", "n:RoutePath", "n:Junction"],
    },
    {
      title: "Rebuilt as a path on the network",
      prose:
        "Consecutive fixes on one junction fold into one anchor: 65 of " +
        "them. geo-route --mode pairs drove from each to the next (the " +
        "drive profile, so one-way streets count) and stored 64 RoutePath " +
        "nodes (drawn), tied to the track in order by LEG relationships. " +
        "Together they are 3,708 m against the 3,516 m recorded, 192 m " +
        "more. The path runs junction to junction, so 24 m of that is the " +
        "part blocks at its two ends. Most of the rest is at one place.",
      query:
        "MATCH (t:Track)-[l:LEG]->(p:RoutePath) RETURN count(l) AS legs, " +
        "round(sum(p.lengthM)) AS rebuiltM, round(t.lengthM) AS recordedM, " +
        "sum(p.nodes) - count(l) AS streetPieces",
      highlight: "MATCH (:Track)-[:LEG]->(p:RoutePath) RETURN p",
      view: { center: [-122.278, 37.8835], zoom: 13.85 },
      show: ["r:SEGMENT"],
      hide: ["n:Track", "n:Fix", "n:RoutePath", "r:NEAREST_NODE", "n:Junction"],
    },
    {
      title: "Where snapping is not map matching",
      prose:
        "Shattuck Place is two one-way carriageways. The car waited " +
        "between them, about 7 m from each centreline, and 16 fixes " +
        "(217 to 232) snapped to the carriageway that runs the other way. " +
        "Their anchor is a junction the car could only reach by going " +
        "round, and the router obliges: leg 21 is 50 m of road between " +
        "junctions 26 m apart, and leg 22 goes round the block, 122 m " +
        "through 7 junctions for 33 m. A map matcher weighs each fix with " +
        "the ones before and after and would keep the car on its " +
        "carriageway. Nothing in this store, and no package here, does that.",
      query:
        "MATCH (t:Track)-[l:LEG]->(p:RoutePath) " +
        "MATCH (a:Junction), (b:Junction) WHERE a.key = p.originKey AND b.key = p.destKey " +
        "WITH l, p, point.distance(a.loc, b.loc) AS straightM WHERE p.lengthM > 1.5 * straightM " +
        "RETURN l.seq AS leg, round(p.lengthM) AS roadM, round(straightM) AS straightM, " +
        "p.nodes AS junctions ORDER BY leg",
      highlight: "MATCH (:Track)-[l:LEG]->(p:RoutePath) WHERE l.seq IN [21, 22] RETURN p",
      view: { center: [-122.2704, 37.8817], zoom: 18.2 },
      show: ["r:SEGMENT", "n:Fix", "r:NEAREST_NODE"],
      hide: ["n:Track", "n:RoutePath", "n:Junction"],
      style: { "r:NEAREST_NODE": { colorBy: "distanceM" } },
    },
    {
      title: "What a router alone would say",
      prose:
        "The cheapest way between the two ends of the trace, found in this " +
        "tab (white): 2,071 m through 24 junctions, on foot, because the " +
        "app's router walks. The drive (orange) was 3,516 m by way of " +
        "Shattuck Avenue. Two ends are not enough to rebuild a drive; the " +
        "anchors along the way carry it. The query walks the rebuilt path " +
        "step by step and sums its streets. Henry Street is on the list " +
        "with 49 m: the car was never on it. It is the way round the block " +
        "from the step before.",
      query:
        "MATCH (:Track)-[:LEG]->(p:RoutePath)-[a:ROUTE_STEP]->(x:Junction) " +
        "MATCH (p)-[b:ROUTE_STEP]->(y:Junction) WHERE b.seq = a.seq + 1 " +
        "MATCH (x)-[s:SEGMENT]->(y) WHERE s.car = true " +
        "RETURN s.name AS street, round(sum(s.lengthM)) AS metres ORDER BY metres DESC",
      highlight: "MATCH (t:Track) RETURN t",
      view: { center: [-122.278, 37.8835], zoom: 13.85 },
      show: ["r:SEGMENT"],
      hide: ["n:Track", "n:Fix", "r:NEAREST_NODE", "n:RoutePath", "n:Junction"],
      tool: { kind: "route", from: [-122.2795277, 37.8770586], to: [-122.2869136, 37.8891677] },
    },
  ],
};

export default traceTour;
