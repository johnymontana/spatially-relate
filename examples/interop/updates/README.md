# Refresh a bounded road graph or an Overture selection

Use this local example when a new edition may withdraw a feature or
change a road junction. It takes normalized source rows and compares
actual graphs before making one current. From the repository root with
Relate 1.7 and `osm-to-graph`, `geo-import` and `geo-enrich` installed,
choose an unused output directory.

```sh
python -m pip install -e 'examples/py[updates,test]'
python -m pytest examples/py/tests/test_updates.py
python examples/interop/updates/replay.py /tmp/harbour-editions
```

The two fictional harbours in [scenarios.py](scenarios.py) were authored
for this repository. They contain no downloaded provider records. The
offline script creates small PBF and GeoJSON files with pyosmium 4.4.0
and the standard library. It neither authenticates nor fetches changes.
There are no service pages, throttles or credential-bearing URLs.
Keep provider attribution and original license notices with real extracts.
See [OSM attribution and ODbL](https://www.openstreetmap.org/copyright)
and [Overture attribution](https://docs.overturemaps.org/attribution/).
Verify offline use, combination and redistribution terms per theme and
release. These test results make no claim about live source completeness.

## Change a junction outside the display boundary

`apply_osm` consumes a full source index and one normalized OSC batch.
Start with `harbour` at sequence 40. Preserve the entire intersecting
road network, including endpoints and restriction members beyond the
west display edge at longitude 0. A new way at longitude −0.0005
turns shape node `n6` into a junction, splitting `w10`. Clipping to the
display boundary first would miss this split. Sequence 41 also moves
`n2`, changes `w11` to one-way, removes `w13` and changes `r90` from
a prohibition to an exclusive turn.

For an external extract, preserve the replication region and sequence
number from the same snapshot. Normalize nodes to `n<ID>`, `xy` in
longitude/latitude, ways to `w<ID>` with ordered node references, and
relations to `r<ID>` with from and to ways and one via node. Supply
object versions. This demonstration represents only residential roads,
the three listed unconditional rules and `yes`, `no` or `-1` directions.
Reject unsupported tags, missing halo members, via ways, partial
histories or repeated edits of one object in a batch before import.
A new ID must start at version 1. Do not drop policy-affecting tags
to fit this schema. Use the complete native importer for richer PBFs.

Apply one contiguous sequence at a time, up to 1,000 events and
10,000 objects with at most 1,000 references per way. Pin the before
and after indexes independently. Every digest here uses SHA-256 over
sorted, compact Python JSON, with an 8 MiB limit per encoded value.
Enforce a byte cap on input **before** parsing. This is an in-memory
reference implementation. A digest establishes equality only against
a trusted manifest. Replaying an accepted sequence is a no-op. A gap,
wrong version, digest conflict or missing member raises `RebuildRequired`.
Obtain an independent complete checkpoint and use `recover_osm` with
its trusted digest to invalidate all dependencies and rebuild in a new
generation. Never skip ahead using the failing batch as the checkpoint.

The [replay](replay.py) stages a whole bounded PBF in a fresh store.
It compares junction coordinates and every directed arc and turn,
including properties, with an independent clean import. It uses the
same native semantics for both imports. The assertion also checks
the new split and `NO_TURN` → `ONLY_TURN`. Expect **9 → 11** relationships
and 11 changed keys across the two sets. The manifest lists affected
objects, exact changed relationship keys and stale delivery, snap and
frontage dependencies. Do not serve those cached results until refreshed.

## Replace only affected regional stores

Prepare both pinned [Overture releases](../../../docs/native-imports.md)
with the same selection, assigning each feature to a stable ownership
region. Verify the complete release inventory independently, including
every page or row group. Normalize to regional-1 with CRS84 geometry,
provider IDs as text and exactly the selected attributes. The example
uses the name field on places, buildings and transportation segments.
It compares geometry and property hashes separately. The comparison
is representation-sensitive, so use identical normalization in each
edition. It covers up to 10,000 rows per selection and 8 MiB per
manifest. Keep only public display attributes, attribution and opaque
edition IDs. Never pass connection strings or signed URLs as IDs,
file names, metadata or properties.

`compare` previews three additions and two withdrawals. Building `a`
moves off the road, segment `b` changes name, place `p` disappears
and the reviewed crosswalk identifies the two successors of `s`.
A split requires explicit distinct successors in one scope. Ambiguous
or competing claims need review. Proximity alone establishes no
identity across providers. Preserve manual links in a separate store.
The example rebuilds the west join and creates the north scope. The
unchanged east store is referenced directly. Expect one west `FRONTS`
link before the move and none afterward. Each region is a separate
ownership unit. Cross-region joins require a common reviewed buffer
and invalidation of every dependent region. This example assumes
independent regions and does not build a transport routing network.

A partial window, expired input, duplicate ID, incompatible selection
or changed release under the same ID cannot authorize deletion.
Recover with a verified full replacement under the new policy,
reviewing withdrawals and mappings before switching current.

## Read and recover

Resolve `current.json` once per read. It holds the name of a generation
directory. Under `osm` use that directory's `graph`. Under `overture`,
read its `manifest.json`. A regional content hash resolves beneath the
generation, while `generation/hash` resolves beneath `overture` for a
reused region. Each contains a `graph`. Keep every referenced generation
while readers can still use it.

Use an application-owned private directory, one local writer and a
single filesystem. The writer verifies a candidate and replaces the
pointer with a rename. The exercise interrupts before activation and
reopens the previous graph. A crash after writing an inactive directory
needs inspection before retry. No automatic deletion, multi-writer
arbitration or power-loss durability is claimed. Review disk headroom
for the old, staged and independent control stores before starting.
