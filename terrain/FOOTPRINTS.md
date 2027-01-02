# Survey contacts for a swept disc

`browser/footprints.js` is an independent ES module. The existing browser
`exclusions` helper ranks a route blocker. Use `footprintIndex` when a review
needs **every** affected source geometry, distance, version and coverage state.

```js
import { footprintIndex } from "@johnymontana/spatially-relate/footprints";

const frame = "yard-m";
const index = footprintIndex({
  frame, version: "sheet-2", tileSizeM: 50,
  outline: [[0,0], [200,0], [200,200], [0,200], [0,0]],
  features: [{
    id: "ditch", source: "survey", version: "revision-7",
    paths: [[[80,110], [130,110]]]
  }]
});
const request = { frame, start: [60,100], end: [150,100], radiusM: 7, driftM: 3 };
const result = index.query(request); // complete, ditch touched at 10 m
index.replaceTile("2,2", null);
console.log(index.current(result));  // false
console.log(index.query(request).coverage); // unknown
```

## Input

Verify the shared projected metre frame before use. The index checks frame
identity only, with a guard for common geographic labels. Supply complete
features and a simple closed survey outline. An empty list asserts a completed
survey in the outline. Missing data must be marked explicitly. Keep layers with
different source buffers or coverage separate.

Each feature has a unique string id, source, version and either `paths`
(an array of lines) or `polygons` (an array of polygons, each a shell followed
by any holes). Points are `[east,north]`. Close rings, remove consecutive
duplicates and verify OGC topology in preparation. The browser screens for
broken rings, crossings, shared arcs and misplaced holes. Use GEOS to verify
complicated point contacts and connected interiors. A rejected feature or
outline makes the layer uncertain. A malformed request raises an error.

## Measurement and coverage

Omit `end` for a point or uncertain fix. The measurement radius is the sum of
`radiusM`, `driftM` and `uncertaintyM`, all symmetric worst-case bounds.
`bufferM` adds a source setback to both contact and coverage checks. Leave it
zero for an already buffered geometry. All four default to zero.

The original geometry stays intact. Hits have a stable id order and include
the shortest distance from the whole centre segment to each source in metres.
Distances within 0.000001 m of the combined reach count as `touch`. A smaller
distance or endpoint inside a polygon counts as `overlap`. A zero-width crossing
with exterior endpoints counts as contact. The drawing ring approximates the
swept radius with 32 chords per semicircle and excludes the source setback.
Use the analytic test for decisions.

The browser indexes unsimplified features by bounding tiles of 1000 m by
default. A query checks all tiles under the expanded bounding box, including
corner neighbours. Touching the survey boundary or a missing or stale
candidate tile yields `unknown`. Retained hits remain useful for review.
An empty hit list under unknown coverage proves nothing.

Tile names are floor(east / tileSizeM),floor(north / tileSizeM). Call
`replaceTile` with null for a gap, another edition for a stale tile, or the
original layer version once its contents are restored. This increments the
generation and invalidates all previous results. Build a fresh index for new
geometry. Windows are bounded to 100,000 tiles and the browser to 1,000,000
index references. Ring validation rejects shapes exceeding 20 million edge
comparisons. Partition larger surveys before indexing.

## Verification

With Node 22 and the survey environment (Shapely 2, GEOS 3.10+), run from
the repository root.

```sh
node --test browser/test/footprints.test.js
python3 -m unittest terrain.test_footprints
python3 -m terrain.compare_footprints
python3 tests/check_adr.py
```

The shared [matrix](footprints.json) includes a 20 mm sliver, tangent contact,
a hole, multiple hits, a concave gap and tile changes. The comparison also
uses 512 seeded diagonal sweeps, requiring identical metadata and contacts
with distance differences at most 0.000001 m. The [native implementation](footprints.py)
uses a GEOS STRtree, with independent predicates and rendering ring order.
