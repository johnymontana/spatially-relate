# Keep route scenarios and service days separate

Two routes can have equal keys and different costs. Give each scenario a
separate store and use **(scenario, result key)** in downstream tables.
These examples run on the 0.4.0 conventions. They preserve existing keys.

## Same endpoints, different network or speed

With Relate 1.7 and the extensions installed, run
`node examples/routing/scenarios-cli.mjs` from the checkout (Node 22.12+).
The [shared exercise](../../examples/routing/scenarios.mjs) uses a new
temporary directory per configuration. Its
[browser worker](../../examples/routing/scenarios.worker.mjs) opens four
independent in-memory databases using the npm package. Copy the two
modules into a Vite application with ES workers. From a module in the same
directory, read `event.data.results` or handle `event.data.error`.

```js
const worker = new Worker(new URL("./scenarios.worker.mjs", import.meta.url), {type:"module"});
worker.onmessage = event => {
  if (event.data.error) console.error(event.data.error);
  else console.table(event.data.results);
  worker.terminate();
};
```

All four contain a → b → c in the local Floor frame. The same walk
profile and time weight produce `route/a/c/walk/time` and
`iso/a/walk/time/7` in every store.

| Dataset, revision | Network | Speed (m/s) | a to c (s) | Reached by 7 s |
|---|---|---:|---:|---|
| yard r1 | Waypoint, LANE | 1 | 10 | a, b |
| yard r1 | Waypoint, LANE | 2 | 5 | a, b, c |
| plant r2 | Gate, AISLE | 1 | 16 | a, b |
| plant r2 | Gate, AISLE | 2 | 8 | a, b |

The worker and CLI both check geometry length, origin, ordered steps,
band keys, reached members, costs and units twice, then reread all stores.
An exact retry should preserve these facts. Audit records can accumulate.

### Which edges answer which question?

A radius and k-nearest join can both default to NEAR. Set distinct types.
Here `dwithin` uses `--distance-m 5 --type IN_RADIUS --props distanceM`.
Read the symmetric pair without direction for one known endpoint. For a
whole-table count, read the single stored direction.

```cypher
MATCH (a {key:'b'})-[r:IN_RADIUS]-(b) RETURN b.key, r.distanceM
```

Expect a at 3 m in the yard and 4 m in the plant. A separate `knn` run
uses `--k 1 --type CLOSEST`. Read outgoing edges by rank.

```cypher
MATCH (a)-[r:CLOSEST]->(b) RETURN a.key, b.key, r.rank ORDER BY a.key
```

Expect a → b, b → a and c → b, each rank 1. No rank belongs on IN_RADIUS.
CLOSEST has no distance here because this run did not request it.

### Identity and migration

The route key includes endpoints, profile and weight. Isochrone keys add
the band to the origin, profile and weight. Neither identifies the input
revision, label, edge type, exclusions or speed override. Ordinary join
edges also lack an owner and parameter history. Reusing the default type
can mix measurements, and additive writes can leave stale pairs.

Record the scenario beside the store. Include dataset and revision, label,
edge type, frame, mode, profile, speed with units, weight, endpoint and
snap policy, exclusions, bands and thresholds, predicate, metric, k,
direction, selected properties and tool versions as applicable. The example
uses fixed settings and a fixed-order JSON configuration. Keep identifiers
stable across retries. A changed answer parameter starts a new store.
For independently refreshed joins, [managed assertions](derived-evidence.md)
support explicit owners and revisions.

To migrate, freeze the old graph, recover parameters from trusted run inputs
and rebuild each variant from its own source. Mark ambiguous results unknown
until recomputed. Check IDs and costs against the old graph only when the
inputs are known to agree. Switch readers together and retain the old
directory for rollback. Renaming a mixed NEAR edge cannot recover lost facts.

## Replace a GTFS day and its transfers

Run `python3 examples/routing/replace_day.py`. The
[script](../../examples/routing/replace_day.py) creates two tiny UTC feeds
and a local publication directory. The second edition adds a calendar
exception cancelling Express on Tuesday. The same In and Local trip IDs
exist in both editions. The rider starts at A at 07:55 and walks B → C.

| Service day | Timed calls | Radius | Transfer keys | Arrival at D |
|---|---:|---:|---|---|
| 2027-01-11 | 6 | 100 m | B → C declared, B ↔ E proximity | 08:20 Express |
| 2027-01-12 | 4 | 25 m | B → C declared | 08:25 Local |

The declared minimum is 180 seconds even though B → C lies beyond either
radius. The two proximity directions disappear together in Tuesday's store.
Reusing Monday's directory would leave old calls and links accessible.

1. Give a single publisher a fresh directory for each attempt. Copy the
   source once. Record the SHA-256, agency timezone, date, transfer policy,
   street revision and every trip offset, status and run ID. The synthetic
   example explicitly uses no street layer. For integrated routing, rebuild
   street access links against the specified revision before validation.
2. Require every window through `complete`. Close and reopen. Verify the
   service calendar independently and compare call IDs, departure seconds,
   trips, RIDE, WAIT, both transfer directions and the actual journey legs
   with a clean single-pass build. Large deployments can use an upstream
   manifest and reference journeys instead of a second full import.
3. Replace a small local pointer file atomically on the same filesystem.
   Each reader resolves it once per session. Existing readers may keep the
   previous directory. The demonstration is single-writer and assumes a
   local filesystem. Production power-loss recovery also needs durable file
   and directory sync and an explicit retention policy.
4. Interrupting a window or supplying the wrong reference must leave the
   old pointer intact. Retry in a clean directory. To roll back, verify
   and republish the retained manifest. Keep observations in a different
   store keyed by source, service day and stop. Retire old snapshots only
   after their readers release them.
