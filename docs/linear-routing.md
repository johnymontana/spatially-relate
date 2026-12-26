# From a line to a routed course

Use a horizontal line to choose an import area, place observations, cut road
sections or recover travelled roads. All the line and snapshot operations below
are read-only. The only writes in the examples are the explicit imports.
Run the same examples from Relate using [native geometry](native-geometry.md)
and [native routing](native-routing.md). See [the TypeScript types](../browser/routes.d.ts),
[the offline worker](../examples/route-worker.ts) and
[the synthetic fixtures](../browser/test/routes.test.js).

## Choose an area and cut sections

```ts
import { openSpatial, type OrderedLine } from "@johnymontana/spatially-relate";

const graph = await openSpatial();
const road: OrderedLine = {
  frame: "WGS84",
  geometry: { type: "LineString", coordinates: [
    [-122.679,45.521], [-122.675,45.521], [-122.675,45.525]
  ] },
  segmentIds: ["east", "north"],
};
const polygon = graph.corridor(road, 100);
const whole = graph.substring(road, 0, 1, "fraction");
for (let start = 0; start < whole.lengthM; start += 50) {
  const cut = graph.substring(road, start, Math.min(start + 50, whole.lengthM));
  console.log(cut.parts.map(part => [part.geometry, part.spans]));
}
const signs = graph.project(road, [
  { at: [-122.678,45.52104] }, { at: [-122.6751,45.523] }
], 20);
for (const hit of signs) {
  if (hit.status === "unique") {
    const { distanceM, offsetM, segmentId } = hit.candidates[0];
    console.log(segmentId, distanceM, offsetM);
  }
}

// This step requests public map data. Keep Overture source attribution
// with any real extract. Skip this step for an offline workflow.
await graph.run("overture-to-graph", {
  theme: "base", type: ["water", "infrastructure"], release: "2026-12-16.0",
}, { polygon });
await graph.close();
```

For an offline clip pass `polygon: JSON.stringify(polygon)` in the flags
and upload the selected files as argument three. The [regional Base fixture](../fixtures/overture/regional/base)
puts a lift inside the bounding box and outside this corridor. The wall
inside the corridor survives the exact intersection test. The coordinates
and road names in this example are synthetic.

### Frames, distance and accuracy

- Set `frame` to `"WGS84"` for longitude and latitude in degrees. A different
  nonempty value names one local Cartesian frame in metres. All positions and
  hints in a call must belong to it. A third ordinate contributes no length
  and outputs contain XY only. A local corridor keeps its frame. Convert
  the source to WGS 84 before a global import.
- `corridor` returns a dissolved MultiPolygon with round joins and caps.
  Disjoint components and holes survive. Round arcs use an angular step
  of about 2.8°. A 100 m cap approximated by 128 chords per circle
  deviates from a true arc by about 3 cm at the midpoint of each chord.
  The 100 m buffer around a straight 1 km local line is
  within 20 m² of 231,416 m². Geographic corridors project to a local
  azimuthal equidistant plane at the first vertex. Keep the whole buffer
  within 50 km of that point. Wrap across the antimeridian or a pole and
  wider extents raise an error. Supply road-scale vertices, since the
  buffer follows straight chords between projected vertices.
- `substring` uses Euclidean metres locally and WGS 84 ellipsoidal metres
  on the globe. Boundaries interpolate on that same straight segment or
  geodesic. Adjacent unrounded cuts of the regional fixtures reassemble to
  within 0.001 m. Store precision is separate. The full line's cumulative
  distance omits gaps in a MultiLineString. Each output part carries its
  zero-based original component and global start and end metres.
  The cut's fractions refer to the whole input. Span fractions refer to
  individual source edges, including when a cut starts inside an edge.
  Descending requests traverse parts, vertices and spans in reverse.
  Equal or out-of-range requests fail. Duplicate vertices have zero length
  and produce no spans. A component with no length cannot form a corridor.
- `project` searches full segments. The signed perpendicular offset is
  positive left as distance increases. The residual measures distance to
  the clamped snap, so a point beyond the end can have zero offset and
  positive residual. A common corner keeps the first tied edge at that
  measure and level. Zero-length edges supply no tangent and no candidate.
  Results retain repeated visits, rank by residual and break ties by
  component and edge. Two or more occurrences within the radius are
  ambiguous. An empty list gives `unmatched`. A level hint requires an
  explicitly matching integer in `levels`. Both `levels` and `segmentIds`
  follow original edge order across components, including duplicates.
  A geographic projection uses the segment's initial geodesic bearing
  and an azimuthal equidistant plane at its start. The residual is then
  measured on the ellipsoid. Use regional road segments for this
  approximation. Compare native and browser values within 0.001 m on
  the example routes. The fixtures include crossing and reversed lines.

The native equivalents are [LineIndex, SegmentIndex and corridor](../crates/relate-geo/src/linear.rs).
Build one LineIndex per component, pass `Space::Planar` or `Space::Geographic`,
and reuse `index.segments()` for a batch. See [ADR 0039](adr/ADR/0039.md).

## Route through mandatory stops

Load [the synthetic road network](../fixtures/osm/contract.osm.pbf) into an
empty store. A local PBF can be supplied by a file picker.

```ts
import { openSpatial } from "@johnymontana/spatially-relate";

const graph = await openSpatial();
await graph.run("osm-to-graph", { network: "drive" }, roadsFile);
const router = await graph.router({ profile: "drive", "snap-mode": "edge" });
try {
  const stops = [[-122.6795,45.521], "n3", "n4"] as const;
  const trip = router.waypoints(stops);
  if (trip.ok) {
    for (const leg of trip.legs) console.log(leg.offsetM, leg.endM, leg.cost, leg.unit);
  } else {
    console.warn("Check leg", trip.leg + 1, trip.reason);
  }
  const choices = await router.alternatives(stops, {
    count: 3, maxOverlap: 0.8, budget: 32
  });
  if (choices.ok) console.log(choices.routes, choices.reason, choices.rejectedOverlap);
} finally {
  router.free();
  await graph.close();
}
```

The default snapshot and command modes for pairs, waypoints and alternatives attach coordinates to the nearer
junction of the nearest usable arc. Set `"snap-mode": "edge"` to include
partial geometry and cost. Explicit junction keys always bypass snapping.
Interior positions can travel in reverse only on a permitted opposing arc
or via a legal return path. Distances and per-arc travel times scale with
the fraction of the arc traversed. Use `"prorate-custom": true` **only** for
custom weights that scale the same way. A fixed toll is unsuitable.
`approachM` is separate from cost. The component, profile, snapshot closures
and maximum snap distance apply to every search. As with ordinary routing,
track matching cannot enforce turn rules. For ordered travel use [opt-in turn enforcement](../extensions/geo-route/README.md#apply-stored-turns-and-costs).

A stop is resolved once. Indexed legs retain ordered geometry, directed
source spans, actual junction keys and offsets along the complete route.
A repeated stop gives a stationary Point and zero cost. On failure
`ok: false` names the zero-based failing leg and, for a bad stop, its index.
No partial journey is returned. For two pins `router.path(x, y, u, v)` still
returns a JSON string. Edge mode puts leg details under `properties.legs`
and omits the junction search trace. See [the pairs command](../extensions/geo-route/README.md#snapping)
and [ADR 0040](adr/ADR/0040.md).

The alternatives search starts with the minimum original cost and tries
one more disabled physical road per branch in breadth-first order. The
budget counts attempts including unsuccessful branches. Limits are 1 to
32 requested paths and 1 to 1,024 attempts. A returned route includes
its maximum overlap with previously accepted routes. The search unions
intervals per physical piece, counts the common metres in both directions,
and divides by the shorter covered length. Common access roads and required
stretches count. Identical empty coverages have overlap 1 and a single
empty coverage has overlap 0. The two directions of OSM or Overture piece
`source/piece/f` and `source/piece/r` share an identity when the geometries
are reverses. Other road networks pair only unambiguous reversed arcs
between the same junctions. Street names play no role.

Each leg uses the original shortest-path costs. Revisiting a road through
a mandatory stop is legal. A budget stop or exhausted search can yield
fewer routes than requested. The heuristic does not guarantee exhaustive
enumeration or globally sorted costs after the first route. Reuse the
same snapshot and request for deterministic ordering.

## Match a private recording offline

Run this inside the previous example's `try` block while the router is open.
Use a file selected on this device.

```ts
const controller = new AbortController();
cancelButton.onclick = () => controller.abort();
const matches = await router.matchTrack(trackFile, {
  radiusM: 30, candidates: 4, maxJumpM: 500,
  signal: controller.signal,
  onProgress: ({ done, total }) => console.log(done, total),
});
for (const part of matches.parts) {
  for (const gap of part.gaps) console.log(part.component, gap.index, gap.reason);
  for (const interval of part.intervals) {
    if (interval.reason) console.log("Review samples", interval.start, interval.end);
  }
}
```

Pass a local GPX or GeoJSON Blob, text, GeoJSON line feature or collection,
or an OrderedLine in the network frame. GPX tracks, individual track
segments and routes stay separate. Indices start at zero within each part.
Matching uses edge positions even on a junction snapshot. It follows the
loaded directions and access rules with transition costs in metres.
A single folded segment can contribute several candidates when it passes
close to the same sample more than once. The matcher takes the nearest
local minima of the distance to the line, up to 12 per sample (default 4), within
`radiusM` (default the smaller of 40 m and the snapshot's snap limit).

Viterbi search minimizes cumulative residual metres plus the absolute
difference between directed network travel and observed displacement.
Optional `headings` give compass degrees or null for each sample, nested
by part. Their penalty is 10 m times one minus the cosine of the heading
error, using the closer direction on a two-way road. A transition must
fit both `maxJumpM` (default 1,000 m) and three times observed displacement
plus two search radii. A larger observed jump, no nearby road or no
feasible transition breaks the trace. No line connects separate parts
or gaps.

Reviewable samples retain projected alternatives and residuals. A competing
prefix score within `ambiguityM` (default 3 m) of the selected score, or
better, marks adjacent intervals for review. This threshold is a heuristic.
The output retains snapped positions and source indices. Keep it private
as it can still reveal the route. Times, contacts, other source properties
and raw samples are excluded from the output and no run log is written.
Pass an AbortSignal to allow worker cancellation between alternatives or
every 16 matched samples. A single parse or path search runs to completion.
Wait for the result or cancellation before changing a closure or freeing the
router. The [worker example](../examples/route-worker.ts) handles a cancelled
search, accepts another request and reports the failed leg for correction.

The native implementation uses [positions and alternatives](../crates/relate-geo/src/network/positions.rs)
and [Matcher](../crates/relate-geo/src/network/matching.rs). Build the latter
with `Snapper::for_positions` on `Network::for_matching()` to obtain a
distance-costed snapshot that preserves parallel roads.

In a Vite page, this module-worker client displays the failing leg, lets the
user correct stops, and cancels a running private import or search. Save
the [worker source](../examples/route-worker.ts) alongside the page script.
Use the local road fixture above and enter a key absent from its network
to exercise the correction.

```ts
import type { RouteStop } from "@johnymontana/spatially-relate";

const worker = new Worker(new URL("./route-worker.ts", import.meta.url), { type: "module" });
const status = document.querySelector("output")!;
worker.onmessage = ({ data }) => {
  if (data.error) {
    status.textContent = data.leg == null ? data.error :
      `Leg ${data.leg + 1} failed (${data.error}). Correct the stops and retry.`;
  } else if (data.trip) {
    status.textContent = `${data.trip.lengthM.toFixed(0)} m`;
  }
};
function submit(roads: File, stops: RouteStop[], track?: File) {
  worker.postMessage({ roads, stops, track });
}
document.querySelector("#cancel")!.addEventListener("click", () => {
  worker.postMessage({ cancel: true });
});
// Call submit(roadsFile, ["n1", "n3", "n4"], optionalTrack) on each submission.
```

### Time, accuracy and levels

Use a matched checkout of the extension and JavaScript package. Published
0.4.0 predates these options. The
[request](../examples/routing/timed.json) follows two roads at the same
horizontal position plus a parallel road six metres away. Run from the root.

```sh
relate query -d fixes "$(cat examples/routing/parallel.cypher)"
relate run geo-route -d fixes --mode match-track --profile drive --any-component \
  --request @examples/routing/timed.json --json
```

For the browser, load the same Cypher fixture with `store.query`. Given the
parsed request as `input`, use the same options on a borrowed snapshot.

```js
const router = await store.router({ profile: "drive", "any-component": true });
try {
  const { track, ...options } = input;
  const { parts, scoring } = await router.matchTrack(track, options);
  console.log(scoring.calibrated, parts[0].gaps.map(g => g.reason));
} finally {
  router.free();
}
```

Provide one array per part and one entry per observation, including any
fix later rejected. No clocks, GPX metadata, altitude or levels are
inferred. Omit the new options to keep the original scoring and shape.

| Option | Meaning and handling |
| --- | --- |
| `timesS` | Strictly increasing finite seconds within each part. Relative times work. Duplicate and decreasing times fail. |
| `maxGapS` | Positive seconds, default 60 with times. A larger interval starts a new run with `time-gap`. |
| `maxSpeedMps` | Positive metres per second, default 60 with times. Lower it to suit the vehicle. Legal network travel must also fit elapsed time × speed. If no transition meets the combined bounds the gap is `no-transition-within-time`. A disconnected graph can cause this too. |
| `accuracyM` | Positive horizontal uncertainty in metres, or null to use geometry alone at that fix. Values above `radiusM` give `low-accuracy`. Search to the smaller of three times the accuracy and the radius. Scale the residual term by min(1, 5 m / accuracy). No candidates gives `unsnapped`. |
| `levels` and `segmentLevels` | Optional integer level per fix or null, plus an object mapping directed segment keys to integer levels in the same system. Supply both together. A known level admits only explicit matches in range. Otherwise expect `no-level-candidate`. This checks observations, it cannot infer level changes along a connecting path. |

The example keeps intervals 0–1 on `upper` and 5–6 on `ground`. It reports
gaps at 2, 3, 4 and 7. It never connects samples across a break.
`prefixMarginM` is the best competing prefix score minus the chosen
prefix score in metre-equivalent units. A future observation can make it
negative. Null means there was no surviving competitor. A score at or
below `ambiguityM` sets `reviewReason` to `competing-candidates`. This
is an uncalibrated comparison among candidates left after filtering.

#### Check the held-out segment IDs

Run `python examples/routing/check_matching.py` against the installed
extension. [Five additional fictional rides](../examples/routing/matching_holdout.json)
start with known road IDs and fixed lateral displacements. They are
separate from the development trace. The script independently checks each
residual against the analytic horizontal road at 0 or 6 m. The nearest
control resolves equal distances by key. Every method has a 12 m ceiling
and a 3 m ambiguity threshold. The nearest control compares two residuals.
The other two compare prefix scores. All 30 samples are evaluated.

| Method | Assigned | Wrong among assigned | Mean residual | Flagged | Wrong flagged | Wrong unflagged |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Nearest | 30/30 | 17/30 | 1.23 m | 24/30 | 17/24 | 0/6 |
| Geometry matcher | 30/30 | 12/30 | 1.63 m | 19/30 | 12/19 | 0/11 |
| With observations | 29/30 | 5/29 | 1.66 m | 6/29 | 5/6 | 0/23 |

The nearest control has the lowest residual and the most wrong IDs. Level
evidence disambiguates coincident decks, while one 18 m uncertainty
exceeds the search radius. All remaining errors are on a deck without
a level observation. This small control cannot estimate field accuracy.
The comparison changes multiple inputs together. It does not isolate
the effect of the clock. See [ADR 0057](adr/ADR/0057.md).
