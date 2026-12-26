# Recipe: where did the trace really go?

*The question: a GPS trace is a list of positions; which streets was it on, how far from
them, and what path on the network does it describe? It shows a trace becoming
relationships: every fix to its street with `geo-route --mode snap`, and the drive rebuilt
as routed legs with `geo-route --mode pairs`. This is snapping and anchored routing. It is
not map matching, and step 6 shows the difference on a real junction.*

Recorded on 2026-11-23 with relate 1.2.0 and the 0.3.0 packages (release builds).
`examples/tools/build_data.sh trace` runs the same sequence and writes the app's pack; the
browser story is "Where the trace really went".

For private GPX or indoor fixes, [check the observation window](../../examples/field-inputs/README.md)
for missing times, uncertainty and frame changes before matching.

## The data

| Source | Pinned to | Licence and attribution |
| --- | --- | --- |
| OpenStreetMap public GPS trace 11114865: a drive through north Berkeley, California, recorded 2023-10-16, uploaded as an identifiable trace by the account `sunnypilot` ("Routes from sunnypilot 0.9.4.1-release (LEXUS RX HYBRID 2020)") | `https://www.openstreetmap.org/trace/11114865/data`, 852,796 bytes, sha256 `b33af6f7…e0dc59` | Contributed under the [OpenStreetMap Contributor Terms](https://osmfoundation.org/wiki/Licence/Contributor_Terms), which let the OSMF distribute contributions under ODbL 1.0. OSM states no separate licence for GPS traces. © OpenStreetMap contributors; trace by `sunnypilot` |
| Streets: Geofabrik's Northern California extract of OpenStreetMap | `norcal-260101.osm.pbf`, data of 2026-01-01, 630,703,883 bytes (the file [single-egress.md](single-egress.md) uses) | [ODbL 1.0](https://opendatacommons.org/licenses/odbl/), © OpenStreetMap contributors |

The trace was found with one call to OpenStreetMap's public trackpoints API for a small
box and is pinned by its number. The API's own download of a trace by number
(`/api/0.6/gpx/11114865/data`) answers 401 without a login; the website's download link
above serves a public trace to anyone. Nothing downloaded or built is committed.

Needs, besides the packages: a Python with `relate-db` for `examples/tools/make_trace.py`.

## 1. From a recording to something `geo-import` can snap

`geo-import` reads GPX: a track becomes one line (its segments kept apart), a waypoint
becomes a point. A track's own points are not imported as points, and a fix has to be a
point to be snapped. `make_trace.py prepare` rewrites the recording as the two files that
get it there, and does two more things, both stated in its output:

```console
$ curl -L -o osm-trace-11114865.gpx https://www.openstreetmap.org/trace/11114865/data
$ python examples/tools/make_trace.py prepare osm-trace-11114865.gpx . --trim-m 300
trace: {'recorded': 6000, 'recordedM': 4137, 'onePerSecond': 604, 'segments': 1, 'fixes': 497, 'keptM': 3513}
```

- The recorder wrote 6,000 positions over ten and a half minutes, about ten under each
  timestamp. One a second is kept: 604.
- The first and last 300 m are dropped, so the stored trace begins and ends in the street
  and not where the recorder was switched on and off: 497 fixes.

`track.gpx` holds the track, `fixes.gpx` each kept fix as a `<wpt>` named by its ordinal
(`00001` to `00497`), with its time.

## 2. The streets, the track and the fixes

```console
$ relate run osm-to-graph norcal-260101.osm.pbf --network drive \
    --bbox -122.291,37.874,-122.265,37.893 -d ./berkeley
merged 1079 junctions (1079 created) and 2789 segments (2789 created) from 797 of 797 ways, in norcal-260101.osm.pbf; run: 78f446711d2f
$ relate run geo-import track.gpx --label Track --key name -d ./berkeley
merged 1 features into :Track (1 created) from track.gpx; run: 0abfbc230457
$ relate run geo-import fixes.gpx --label Fix --key name -d ./berkeley
merged 497 features into :Fix (497 created) from fixes.gpx; run: 377989660ad2
```

The street import took 19.6 seconds over the 631 MB file (peak resident size 60 MB). The
box is the trace's extent with about 350 m around it: 1,396 pieces of street, 254 of them
one-way.

```cypher
MATCH (t:Track) MATCH (f:Fix) RETURN t.name AS track, round(t.lengthM) AS metres,
  count(f) AS fixes, min(f.time) AS firstFix, max(f.time) AS lastFix
```

| track | metres | fixes | firstFix | lastFix |
| --- | --- | --- | --- | --- |
| osm-trace-11114865 | 3516 | 497 | 2023-10-16T23:08:12.404000000Z | 2023-10-16T23:16:45.404000000Z |

## 3. Each fix to its street: `geo-route --mode snap`

```console
$ relate run geo-route --mode snap --snap-label Fix --profile drive --max-snap-m 50 -d ./berkeley
merged 497 NEAREST_NODE relationships (497 created) from 497 :Fix features to :Junction (drive network, within 50 m); warning: 1 :SEGMENT arcs are self-loops or end at a node without a key or loc and were left out; run: e36ae2567d85
```

Each `(:Fix)-[:NEAREST_NODE]->(:Junction)` carries `distanceM` (how far the nearest
street's centreline is from the fix), `segmentKey` (which piece of street that is) and
`alongM` (how far along it the junction is). The junction is the nearer end of that piece.

```cypher
MATCH (:Fix)-[n:NEAREST_NODE]->(:Junction) RETURN count(n) AS fixes,
  round(avg(n.distanceM) * 10) / 10 AS meanM, round(max(n.distanceM) * 10) / 10 AS maxM,
  sum(CASE WHEN n.distanceM < 3 THEN 1 ELSE 0 END) AS within3m,
  sum(CASE WHEN n.distanceM >= 5 THEN 1 ELSE 0 END) AS fiveOrMore
```

| fixes | meanM | maxM | within3m | fiveOrMore |
| --- | --- | --- | --- | --- |
| 497 | 2.7 | 7.0 | 295 | 45 |

A mean of 2.7 m is the width of a lane: the centreline is where the map puts the street,
the fix is where the car was. The recording looks smoothed (about ten positions under each
timestamp, moving evenly), so these offsets are small for a GPS trace; nothing here was
tried on a noisier one.

## 4. The street names, by a join on the snap

```cypher
MATCH (f:Fix)-[n:NEAREST_NODE]->(:Junction)
MATCH (:Junction)-[s:SEGMENT]->(:Junction) WHERE s.key = n.segmentKey
WITH s.name AS street, count(f) AS fixes, min(f.key) AS firstFix,
  round(avg(n.distanceM) * 10) / 10 AS meanM
RETURN street, fixes, firstFix, meanM ORDER BY firstFix
```

Nineteen rows. The ones with more than two fixes are the drive:

| street | fixes | firstFix | meanM |
| --- | --- | --- | --- |
| Cedar Street | 108 | 00001 | 4.3 |
| Martin Luther King Junior Way | 51 | 00068 | 1.2 |
| (a service road, unnamed) | 15 | 00110 | 1.7 |
| Shattuck Avenue | 71 | 00116 | 1.1 |
| Shattuck Place | 49 | 00187 | 5.2 |
| Rose Street | 38 | 00238 | 1.1 |
| The Alameda | 72 | 00327 | 2.5 |
| Marin Avenue | 81 | 00413 | 2.8 |

Ten more street names have exactly one fix each (McGee Avenue, Edith Street, Josephine
Street, Milvia Street and six others): cross streets. A fix in the middle of an
intersection is as near the street being crossed as the one being driven, and a snap looks
at one fix at a time. Martin Luther King Junior Way's first fix, 00068, is the same thing:
the car crossed it on Cedar Street and drove along it about 200 fixes later.

## 5. The drive, rebuilt on the network: `geo-route --mode pairs`

Consecutive fixes on one junction fold into one *anchor*. `make_trace.py pairs` reads the
snapped fixes back in order and writes the legs between anchors as the file `--pairs`
takes:

```console
$ python examples/tools/make_trace.py pairs ./berkeley pairs.csv
trace: {'anchors': 65, 'legs': 64, 'distinctLegs': 64}
$ head -3 pairs.csv
fromKey,toKey
n53082306,n53076858
n53076858,n53040927
$ relate run geo-route --mode pairs --pairs pairs.csv --profile drive --steps -d ./berkeley
merged 64 route paths (64 created) of 64 pairs (drive by distance), 134 ROUTE_STEP relationships (134 created); warning: 1 :SEGMENT arcs are self-loops or end at a node without a key or loc and were left out; run: dd552d0946ba
$ python examples/tools/make_trace.py legs ./berkeley pairs.csv
trace: {'legs': 64, 'linked': 64, 'unrouted': 0}
```

A `RoutePath` is keyed by its two ends, so it does not know where it comes in the drive.
`legs` writes that with Cypher: `(:Track)-[:LEG {seq}]->(:RoutePath)`.

```cypher
MATCH (t:Track)-[l:LEG]->(p:RoutePath) RETURN count(l) AS legs,
  round(sum(p.lengthM)) AS rebuiltM, round(t.lengthM) AS recordedM,
  sum(p.nodes) - count(l) AS streetPieces
```

| legs | rebuiltM | recordedM | streetPieces |
| --- | --- | --- | --- |
| 64 | 3708 | 3516 | 70 |

The rebuilt path is 192 m longer than the recording. It runs junction to junction, so it
covers the whole of the first and last blocks: the first fix is 6 m past its junction and
the last 18 m short of its own, 24 m together. Most of the rest is at one place.

## 6. Where snapping is not map matching

Legs that are much longer by road than the straight line between their ends:

```cypher
MATCH (t:Track)-[l:LEG]->(p:RoutePath)
MATCH (a:Junction), (b:Junction) WHERE a.key = p.originKey AND b.key = p.destKey
WITH l, p, point.distance(a.loc, b.loc) AS straightM WHERE p.lengthM > 1.5 * straightM
RETURN l.seq AS leg, round(p.lengthM) AS roadM, round(straightM) AS straightM,
  p.nodes AS junctions ORDER BY leg
```

| leg | roadM | straightM | junctions |
| --- | --- | --- | --- |
| 21 | 50 | 26 | 3 |
| 22 | 122 | 33 | 7 |

Shattuck Place is two one-way carriageways. The car waited between them, 6.3 to 7.0 m from
each centreline, and 16 fixes in a row (00217 to 00232) snapped to the carriageway that
runs the other way. Their anchor is a junction the car could reach only by going round, and
the router did as asked: leg 22 leaves Shattuck Place by 53 m of unnamed service road,
takes 49 m of Henry Street and comes back along Rose Street. The car was never on the
service road or on Henry Street, and both are in the rebuilt path:

```cypher
MATCH (:Track)-[:LEG]->(p:RoutePath)-[a:ROUTE_STEP]->(x:Junction)
MATCH (p)-[b:ROUTE_STEP]->(y:Junction) WHERE b.seq = a.seq + 1
MATCH (x)-[s:SEGMENT]->(y) WHERE s.car = true
RETURN s.name AS street, round(sum(s.lengthM)) AS metres ORDER BY metres DESC
```

| street | metres |
| --- | --- |
| Marin Avenue | 984 |
| Cedar Street | 940 |
| The Alameda | 557 |
| Rose Street | 357 |
| Martin Luther King Junior Way | 313 |
| Shattuck Avenue | 275 |
| Shattuck Place | 181 |
| (unnamed) | 53 |
| Henry Street | 49 |

This recipe snaps each fix independently. To use the order of observations,
try [`geo-route --mode match-track`](../native-routing.md#local-recordings).
It scores candidate positions and travel between them along directed roads.
[Notebook 22](../../examples/notebooks/22-route-rehearsal.qmd) shows how the
jump limit affects a reconstruction and where to look for gaps.

## Notes

- **What this is.** Per-fix snapping, then shortest paths between consecutive snapped
  junctions. It is right where the trace is clean and the streets are far apart, which is
  most of this drive: 62 of the 64 legs are within half again of the straight line between
  their ends.
- **What it is not.** It does not use the order of the fixes, their times, speed or
  heading to choose a street; it does not reject a fix that jumps; it has no notion of how
  likely a path is. Sixteen fixes on the wrong side of a divided street made two legs
  172 m of road between junctions 59 m apart.
- **Barriers and turn restrictions.** `osm-to-graph` does not read barriers and
  this replay uses default routing without turn enforcement, so a rebuilt leg can pass a traffic
  diverter the car could not.
- **The network is of 2026, the drive of 2023.** A street changed since would show as a
  detour too.
- **Two ends are not enough.** The cheapest path on foot between the first and last fix is
  2,071 m (measured in the browser app's router); the drive was 3,516 m by way of Shattuck
  Avenue. The anchors carry the route.
- `geo-route --mode snap` took 53 ms and `--mode pairs` 51 ms on this network (1,079
  junctions). Both warn about one `SEGMENT` that is a self-loop: a 167 m service road that
  returns to its own first junction. It is left out of routing.
