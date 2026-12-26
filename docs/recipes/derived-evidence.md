# Review matches and refresh derived facts

Run `geo-enrich --predicate match` to compare two labels of polygons or
LineStrings in one space. The command writes neither edges nor a run
record. The default search radius is 5 m. Polygon scores are intersection
area divided by union area. Directional coverage divides the intersection
by each footprint's own area. Two 100 m² footprints sharing 80 m² score
0.667 with 0.8 coverage on each side. A pair of half-building wings can
therefore tie.

For a line, sample both directions at equal-distance cell midpoints
(spacing about half the radius, 8 to 2,048 cells). Each point within the
radius contributes to approximate shared metres and the longest continuous
run. The score multiplies the mean absolute heading cosine by 75% of the
smaller covered fraction plus 25% of the smaller longest-run fraction.
A conflicting reference multiplies the result by 0.7. Disagreement on
known layer, level, bridge or tunnel values makes a candidate ineligible.
Missing evidence remains unknown. Inspect parallel roads and crossings
even when one candidate wins. No proposal connects road topology.

```sh
relate run geo-enrich --from Building --to Survey --predicate match \
  --distance-m 5 --min-score 0.5 --match-margin 0.05 --json -d region
```

Candidates sort by eligibility, score and target key. A compatible runner-up
within the margin makes a result ambiguous. The default page holds at most
256 proposals. Continue using `--from-cursor` with `nextOffset`.
The 512 KiB guard can shorten a page. With Overture use `--provenance`
to retain source identities. Keep independent datasets on different labels.

```js
// accepted is a Set of source/target pairs already reviewed by the user.
const result = await store.run("geo-enrich", {
  from: "Building", to: "Survey", predicate: "match", "min-score": "0.65"
});
const heights = [];
for (const {source, outcome, candidates} of result.details.matches) {
  if (outcome !== "unique") continue;
  const {target, score} = candidates[0];
  if (!accepted.has(JSON.stringify([source.key, target.key]))) continue;
  const {rows} = await store.query(
    "MATCH (n:Survey {key:$key}) RETURN n.height AS height", {key:target.key});
  if (rows[0]?.height > 0) heights.push({
    from:source.key, to:target.key, predicate:"HEIGHT_FROM",
    evidence:{heightM:rows[0].height, source, target, score}
  });
}
```

## Reconcile one complete partition

[Reproduce a moved site, a missing record and a safe replacement](../../examples/refresh/README.md)
with the CLI and JavaScript package. Repeating an ordinary spatial join
can leave an earlier distance in the store.

Keep computed observations separate from source properties. Use the following
only after collecting every page of proposals and completing review. The counts
must come from a trusted input manifest. Never derive completeness from an
interrupted or partially downloaded result. For supplied facts count unique
endpoint keys on each side and include the expected number of facts. For a
pair join count the entire selected from-side and to-side, including unmatched
features. Identify repeated visits with separate `occurrence` strings.

```js
const scope = {
  owner: "editor", operation: "heights", partition: "west", version: "1",
  datasets: {buildings: "extract-7", survey: "survey-3"},
  parameters: "review-policy-v1", dependencies: [], expectedRevision: 0,
  complete: true, fromCount: 2, toCount: 2, factCount: 2
};
const labels = {from:"Building", to:"Survey"};
const preview = await store.reconcile({...labels, "dry-run":true}, scope, heights);
console.log(preview.details.diff);
const published = await store.reconcile(labels, scope, heights);
if (published.status !== "complete") throw Error(published.message);
const revision = published.details.diff.revision;
```

For a computed join omit the facts argument and provide the usual predicate
and flags. The same operation runs in a native store with JSON flags.

```sh
relate run geo-enrich --from Building --to Zone --predicate within \
  --scope '{"owner":"editor","operation":"containment","partition":"all","version":"1","datasets":{"map":"demo-1"},"parameters":"strict","expectedRevision":0,"complete":true,"fromCount":4,"toCount":2}' \
  --dry-run --json -d out/zoning
```

Omit `--dry-run` to publish. For external evidence use `--predicate facts`
and `--facts` with the complete JSON array instead. A confirmed empty
replacement uses `[]` and three zero counts. Only that owner's partition
is cleared. See [storage and provenance](../conventions.md#managed-geographic-assertions).

**Retry and cleanup.** The diff describes the proposed revision in a
preview or capacity stop. Treat it as published only on a complete run.
Read the stored revision before retrying. A stale
revision, partial window, missing endpoint or wrong count fails before
publication. An unchanged rerun with the current revision does nothing.
Staging lives in memory and disappears if the job stops. The encoded change
must fit 512 KiB, with at most 8,192 computed assertions. Divide large jobs
into smaller stable partitions before the first publication. Rebuild each
independently when a source version, coverage or parameter changes. Use
`diff.affectedKeys` and `diff.staleScopes` to schedule refreshes. List direct
upstream scope keys in `dependencies`. Invalidation also advances the
dependent revision, rejecting a pending writer with the old revision.
Keep source layers stable throughout a job and use unique keys per label.
Reconciliation repairs missing assertions after an endpoint is recreated.
An abort observed after the publication batch cannot undo that batch.
Check `error.execution.committed` and the stored revision before retrying. Recompute in dependency order, and
review the source versions before treating any dependent output as current.

## Explain a link and plan its repair

Use [the planner](../../examples/refresh/lineage.mjs) on a stable, local
snapshot. The CLI uses `relate query --read-only`. Save the complete JSON
output of the proposed `geo-enrich --dry-run --scope … --json` as
`preview.json`. These commands are alternatives.

```sh
node examples/refresh/lineage-cli.mjs out/zoning source b1
node examples/refresh/lineage-cli.mjs out/zoning assertion "$ASSERTION_ID"
node examples/refresh/lineage-cli.mjs out/zoning diff preview.json
```

In a worker, import `explain` from the same module. Pass an open SpatialStore
and either `{source:"b1"}`, `{assertion:id}` from a previous match, or the
diff of a proposed partition change.

```js
const report = await explain(store, {diff: preview.details.diff});
if (report.blocked.length) throw Error(report.blocked.join("\n"));
console.table(report.order);
```

**Why is this building listed?** Inspect `matches` for the two labels,
keys, predicate, measured or reviewed evidence, revision, upstream scopes,
source editions, declared parameters, extent and freshness. Run identity
comes from the last successful, writing geo-enrich run for this scope and
its expected revision. A no-op retry does not replace it. A stale scope's
revision can have advanced since that publication. Missing history gives
a null publication. A hash must have been recorded at ingestion, for
example as `datasets.surveySHA256`. Missing extent or evidence stays
unknown. The CLI example in [test_lineage.py](../../examples/refresh/test_lineage.py)
checks the original digest, extent and run and leaves run counts unchanged.

An ordinary NEAR link appears under `unmanaged`. Its provenance cannot be
recovered from a nearby run alone. A source key may occur under multiple
labels and owners. Use the full assertion ID to disambiguate. A source-only
lookup finds existing associations. To detect new pairs, preview each
potentially affected partition including the old and new extents.

**What changes when the building moves?** The
[executable example](../../browser/test/lineage.test.js) moves the stop's
neighbour from hall to shed. The diff names the join and its direct
dependents. The planner follows the reverse dependency chain through
the inspection list to the published sheet.

```mermaid
flowchart LR
  B["hall moves away, shed moves in"] --> J["1 · 10 m join"]
  J --> L["2 · Inspection list"]
  L --> P["3 · Published sheet"]
  S["Independent review"] --> N["Unchanged owner, revision 1"]
```

The preview order is advisory. Hold source editions stable. Compare the
first observed revision with the current one, rebuild that complete
partition, then reread each dependent. Publication marks direct dependents
stale and increases their revisions. Require the expected invalidation and
unchanged inputs before submitting a child. Recompute it from the new
parent facts. If another writer intervenes, stop, inspect the new revisions
and replan. Never merely increment expectedRevision to defeat a conflict.
Withhold the sheet until every upstream dependency is current. A false
local stale flag alone does not prove the whole chain is fresh.

Missing inputs, stale external dependencies, conflicting revisions and
cycles block the order. A missing live assertion needs an endpoint check
and a complete rebuild of its partition. The example refuses more than
128 scopes, 8,192 live assertions, 1,024 writing enrichment records or
128 unmanaged links at the selected key. The CLI also caps each result
at 32 MiB. Keep smaller partitions or an external provenance index for
larger installations. History and evidence can be sensitive. Keep these
reports local and omit sensitive fields from shared copies.
