# Reconstruct an earlier spatial decision

Install the [native extensions](../../README.md#install-all-eleven-extensions)
and `pip install -e 'examples/py[geo]'`. Run
`python examples/refresh_history.py`. The [example](../../examples/refresh_history.py)
checks an earlier A–B link at 55.66 m, moves B, clears its height,
inserts C and explicitly deletes D. At revision 2 the only link within
100 m is B–C at 22.26 m. The stored IDs, points, properties and distances
agree with an independent full import.

## Accept an ordered delivery

Use a dedicated local file. The first delivery starts at base 0. Keep the
entire source under one contiguous integer sequence across partitions.
Record source and partition names that remain stable across deliveries.

```python
from spatially_relate.history import SourceHistory

ledger = SourceHistory("survey.sqlite")
batch = {
    "source": "survey", "partition": "west", "base": 0, "revision": 1,
    "validFrom": "2027-01-01T00:00:00Z", "dependencies": {},
    "complete": True, "count": 1,
    "changes": [{"op": "insert", "id": "hall",
                 "geometry": {"type": "Point", "coordinates": [-122, 45]},
                 "properties": {"height": 8, "kind": "hall"}}],
}
preview = ledger.apply(batch, preview=True)
print(preview["affectedKeys"])
print(ledger.apply(batch))
```

- **Completeness** comes from the publisher. Check its authenticated manifest,
  coverage, count and final page before setting `complete`. Carry up to 64
  dependencies as a mapping from other source names to required revisions.
  Each must be current and already effective. An identical replay returns
  the original revision with no affected keys. A different body at that
  revision fails. Restore missing editions before retrying a gap.
- **Ownership** stays with the original partition across moves and deletion.
  Neighbouring partitions may read a buffer around their extent, but only
  one partition owns a given ID. Repartitioning requires an explicit new
  baseline. Use distinct namespaces for unrelated owners.
- **Updates** replace only supplied top-level properties. JSON null clears
  a property. A supplied geometry replaces the whole geometry. Omitted
  rows and properties survive. Use `{"op":"delete","id":"hall"}` for a
  tombstone. Only delete a live ID. A later insert can restore it.
- **Limits** are 1–1,024 distinct IDs and 2 MiB of canonical JSON per
  delivery, 512 KiB per resulting feature. Use regional, valid, non-empty
  2D GeoJSON in WGS 84. Split wrapping data upstream. Use a fresh ledger
  for a changed coordinate or identity contract.
- **Recovery** uses one SQLite transaction for changes and checkpoint.
  Reopen and repeat the identical batch after interruption. Inventory
  affected scopes before publishing results. Preview and apply independently
  validate the base so a competing writer cannot silently win both.

## Recover a version

```python
region = {"type": "Point", "coordinates": [-122, 45]}
past = ledger.snapshot("survey", at="2027-01-01T12:00:00Z", intersects=region)
print(past["revision"], past["validFrom"], past["validUntil"], past["features"])
```

The validity interval includes the start and excludes the next revision's
start. The latest end is null. Use `revision=1` instead of `at` for exact
reproduction. This is source validity time, with no backdating or separate
arrival-time history. Spatial selection scans the latest live rows as of
that revision using planar Shapely intersection. A snapshot is materialized
in memory. Keep the selected region within the device budget.

For a graph build, serialize the whole unfiltered collection as GeoJSON.
Use a fresh directory per source revision and preserve each feature ID.
Ordinary additive MERGE can leave removed rows and cleared attributes
behind. Stage a clean graph, check IDs and derived answers, then switch
readers. Keep other owners and local observations separately. For managed
results, record the edition and batch digest in `scope.datasets` and
[refresh complete affected partitions](derived-evidence.md), including
the previous and new extents. A batch digest identifies a delivery only.

Keep all versions by default, including deleted data. Protect ledger
access and backups accordingly. Archive a consistent copy using SQLite's
backup API. Retire the entire old ledger only after a verified replacement
baseline, retention review and release of all dependent readers. See
[ADR 0052](../adr/ADR/0052.md).
