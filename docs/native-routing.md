# Read-only routing through Relate

These `geo-route` modes share the [browser router's Rust implementation](../extensions/geo-route/src/requests/mod.rs).
Each invocation reads a fresh street network and returns one result. None creates
route nodes, closures, or a `GeoImportRun`, even on errors. Existing `pairs` mode
still writes paths unless you supply `--out` and `--no-write`.

## Try the synthetic fork

With `geo-route` installed, run these commands from the repository root.
Use an empty database for the first command. The fixture has a 1,000 m road
from `a` to `b`, a longer one-way fork through `c` and a separate island
for cars. Coordinates are metres in the local `Lab` frame.

```sh
relate query -d route-demo "$(cat examples/routing/network.cypher)"
relate run geo-route -d route-demo --profile drive --snap-mode edge \
  --mode waypoints --request @examples/routing/waypoints.json --json
relate run geo-route -d route-demo --profile drive --snap-mode edge \
  --mode alternatives --request @examples/routing/alternatives.json --json
relate run geo-route -d route-demo --profile drive \
  --mode match-track --request @examples/routing/match-track.json --json
```

The first journey includes the same stop twice at 250 m. Look for a zero-cost
Point leg between the two visits. Alternatives returns the 1,000 and 1,600 m
routes. Track matching recovers 150 m and marks a gap at sample 2.

### Ordered stops and closures

```sh
relate run geo-route -d route-demo --profile drive --snap-mode edge \
  --weight time --speed-mps 10 --mode waypoints \
  --request '{"stops":[[250,4],[750,0]]}' --json
relate run geo-route -d route-demo --profile drive --snap-mode edge \
  --mode waypoints --request '{"stops":["a","b"],"closed":[[500,0]]}' --json
```

Read `details.result` in each JSON summary. The first trip covers 500 m in
50 s. Its `legs[0].from.approachM` is 4 m, separate from the cost. The
second trip closes the nearest road in both directions for this request,
forcing the detour. All three modes accept `closed` as a list of positions
processed in order. Each closure uses the remaining network. Edge mode
distinguishes parallel road pieces with stable keys.

Supply at least two `stops`, each a junction key or an XY pair. By default
positions resolve to junctions. For partial roads, set `--snap-mode edge`
and add `--prorate-custom` only if a custom cost scales with distance.
Use `--profile`, `--weight`, `--max-snap-m`, `--any-component`,
`--node-label` and `--edge-type` as in [pairs](../extensions/geo-route/README.md).
A route that cannot reach a mandatory stop returns `ok: false`, a `reason`,
the zero-based failing `leg` and an optional `stop` index. The command can
complete successfully with that result.

Alternatives accepts `count` (1–32, default 3), `maxOverlap` (0–1, default
0.8) and `budget` (1–1,024 attempts, default 32). It may return fewer trips.
Inspect `attempted`, `rejectedOverlap` and `reason` alongside `routes`.
The search starts with the cheapest journey and counts common portions of
mandatory roads in the overlap. See [how the heuristic works](linear-routing.md#route-through-mandatory-stops).

### Local recordings

On a separate WGS 84 database, use the included synthetic GPX recording.

```sh
relate run osm-to-graph fixtures/osm/contract.osm.pbf -d gps-demo
relate run geo-route -d gps-demo --mode match-track \
  --request @examples/routing/segments.gpx --json
```

Pass a GPX or GeoJSON file directly for default matching, or provide a
JSON request with a `track` containing GPX text, GeoJSON text, a LineString,
a MultiLineString or a line feature or collection. Put `frame` on local
GeoJSON as in [the example](../examples/routing/match-track.json).
Matching always uses projected road positions and directed distances in
metres. It keeps each GPX segment and line separate. Each `parts` entry
identifies the original sample indices in `samples`, `intervals` and `gaps`.
Review the snapped candidates and any intervals marked `competing-candidates`.

The JSON request can set `radiusM` (positive, at most `--max-snap-m`, defaults
to the smaller of that limit and 40), `candidates` (1–12, default 4),
`maxJumpM` (positive, default 1,000), `ambiguityM` (nonnegative, default 3)
and `headings` (an array per part with one compass angle or null per sample).
See [the matching score and gaps](linear-routing.md#match-a-private-recording-offline).

Use a local request file to keep sensitive input out of shell history and
process arguments. Only the outer `--request` can read `@path`. Nested
values are literals. Results omit the raw observations, properties and
timestamps, but projected positions can still reveal a route. Keep results
private too.

### CLI, MCP and browser

The command accepts a UTF-8 request up to 32 MiB. A command result over
768 KiB fails explicitly. Split long traces at natural breaks or request
fewer alternatives. With `RELATE_GEO_PROGRESS_FILE` set, native alternatives
and matching report progress. To cancel, create the file named by
`RELATE_GEO_CANCEL_FILE`. The search checks between attempts or every
16 track samples.

Start the [MCP adapter](../mcp/README.md) with
`python3 mcp/server.py --database route-demo`. In a `tools/call` request
use these params. The tool accepts a JSON object for `request` and
sets the output format itself.

```json
{
  "name": "geo-route",
  "arguments": {
    "mode": "alternatives",
    "profile": "drive",
    "snap-mode": "edge",
    "request": { "stops": ["a", "b"], "count": 2 }
  }
}
```

In a browser with the same network, pass these flags to
`store.run("geo-route", flags)`. As in the CLI, `request` is a string.

```json
{
  "mode": "alternatives",
  "profile": "drive",
  "snap-mode": "edge",
  "request": "{\"stops\":[\"a\",\"b\"],\"count\":2}",
  "json": true
}
```

For repeated queries in a browser, [keep a router open](linear-routing.md).
The snapshot methods provide progress and AbortSignal cancellation during
alternative search and matching.
