# What happens when a site moves?

Start with A at (0, 0) and Z at (0.0005, 0). A 100 m point join
writes `A-[:NEAR]->Z` with `distanceM` of 55.66. Reimport Z at
(0.02, 0) under the same key. The next join matches zero pairs.
**The earlier edge is still there.** Its stored distance describes the
earlier geometry. Reading a node's current position cannot date that edge.

| Change | Ordinary keyed import and join |
|---|---|
| Replay identical rows | Reuses keys. A write run still records its own history. |
| Move a key | Updates its geometry. New matches can be added. Old links can remain. |
| Omit an attribute | Existing properties can survive. Absence is not an explicit clear. |
| Omit a row | The node can remain. Confirm whether the input is a complete snapshot or a delta. |
| Replace a complete store | Build and verify in another directory, then direct new readers to that revision. Preserve the old path until readers drain and rollback is no longer needed. |

## Run the native lesson

Use the [ten installed extensions](../../README.md#install-all-ten-extensions)
or run the following from the checkout root. The Python wrapper uses the
`examples/data/xdg` installation created by the fixture builder. The lesson
writes only to temporary directories. Run it separately from the builder if
you already have fixtures you want to keep.

```sh
pip install -e examples/py relate-db==1.7.0
sh examples/tools/build_data.sh fixtures
python examples/refresh/replay.py
```

The [source](replay.py) runs each import, preview and publication through
`relate run`. To inspect the first failure manually, use a new store.

```sh
export XDG_CONFIG_HOME="$PWD/examples/data/xdg"
tmp=$(mktemp -d)
printf 'name,lon,lat\nA,0,0\nZ,0.0005,0\n' > "$tmp/sites.csv"
relate run geo-import "$tmp/sites.csv" --label Site --key name -d "$tmp/db"
relate run geo-enrich --from Site --predicate dwithin --distance-m 100 --props distanceM -d "$tmp/db"
printf 'name,lon,lat\nZ,0.02,0\n' > "$tmp/sites.csv"
relate run geo-import "$tmp/sites.csv" --label Site --key name -d "$tmp/db"
relate run geo-enrich --from Site --predicate dwithin --distance-m 100 --props distanceM -d "$tmp/db"
relate query -d "$tmp/db" 'MATCH (a)-[r:NEAR]->(b) RETURN a.key, b.key, r.distanceM'
```

## Run the browser lesson

Copy [replay.mjs](replay.mjs) and [snapshots.json](snapshots.json) next
to your worker entry in the [Vite example](../worker-quickstart/).
Pass the same WASM configuration used by that worker. Each call opens
a fresh in-memory database. The lesson closes them on success and failure.

```js
import { openSpatial } from "@johnymontana/spatially-relate";
import spatialWasm from "@johnymontana/spatially-relate/spatial.wasm?url";
import relateWasm from "@relate/relate-wasm/relate_bg.wasm?url";
import { replay } from "./replay.mjs";
import inputs from "./snapshots.json";

const result = await replay(() => openSpatial({ spatialWasm, relateWasm }), inputs, { budgets: true });
console.table(result.now);
console.log(result.diff);
```

## Replace only the work you own

The second demonstration uses a [complete manifest](snapshots.json). The
old edition contains eight sites and the new one seven. Two independent
owners publish their own evidence. Inspect the diff before publishing
with the same revision and inputs. See [managed evidence](../../docs/recipes/derived-evidence.md)
and [the original implementation](https://github.com/johnymontana/spatially-relate/issues/36).

| Keys | Old distance (m) | New distance (m) | Dispatch decision |
|---|---:|---:|---|
| A–Z | 55.66 | Outside | Retract |
| B–C | 33.40 | 33.40 | Keep |
| D–E | 55.66 | 77.92 | Update |
| F–G | 44.53 | G omitted | Retract |

Both scripts stage the new source edition with a filter on **both** sides.
An incomplete three-row import fails the seven-row check. The old evidence
remains at revision 1. Matching counts alone cannot prove content integrity.
Verify the source file and stable IDs independently. During a partial load
the nodes themselves can already have changed. If readers need a consistent
geometry and evidence snapshot, use a fresh directory or a separate OPFS
store, verify it and switch the application’s active store pointer only
after completion. Keep manual observations in a separate layer.

The dry run predicts two removals and one changed distance. Publication
advances the revision to 2. A second writer expecting 1 fails. Re-read the
descriptor and revision and repeat the complete input at revision 2 for a
zero-write retry. Both scripts compare the current evidence against a
clean rebuild, including source version and unrounded distances.

```cypher
MATCH (a:Site)-[r:GEO_ASSERTION]->(b:Site), (d:GeoDerivation)
WHERE r.scope = d.key AND d.stale = false AND r.predicate = 'NEAR'
  AND d.key = '["dispatch","near","west"]'
RETURN a.key, b.key, r.evidence, d.revision, d.descriptor
```

Before dispatch, verify the descriptor names the expected edition. During
migration build a complete managed partition, compare it to a clean store
and switch readers to the query above. `GEO_ASSERTION` never deletes
ordinary `NEAR` links. Keep them for audit or retire the old store once
consumers have migrated. The survey owner's earlier evidence remains
historical and must be read with its own edition.

Only an explicitly confirmed empty replacement supplies `facts=[]`,
`complete=true` and zero from, to and fact counts. The examples use this
to retire just the dispatch partition. Never infer retirement from an
empty response, a budget refusal or an interrupted download.

For the limit checks 129 coincident points would produce 8,256 pairs,
over the 8,192 computed-assertion ceiling. Even 90 points can produce
a 4,005-pair encoded change larger than 512 KiB. Both failures leave
the partition unpublished. Choose smaller stable partitions in advance
and account for cross-partition neighbours. A truncated page is unsafe
as a replacement.
