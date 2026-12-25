# OSM fixtures

`contract.osm.pbf` is a **synthetic** street network in OpenStreetMap PBF format. It is not
OpenStreetMap data: every node, way and relation was invented for the tests, so the ODbL
does not apply and the file carries no licence restrictions. It is placed in downtown
Portland, Oregon, like the other fixtures, on a 0.001-degree lattice whose origin is
(-122.680, 45.520).

It is small (24 nodes, 12 ways, 4 relations, about 1.3 kB) and exercises every rule of the
network contract in `docs/conventions.md`:

```text
 y=3   20 ── 21 ── 22                     motorway (w105), on its own

 y=2   11 ── 12 ══ 13                     Elm St (w107), steps (w106)
        │           ┆
 y=1    1 ── 2 ──── 3 ──── 4 ──── 5 ⟲ 31 ── 33 ┄┄ 14
                    │      │
 y=0    6 ── 7 ──── 8 ──── 9
```

| Way | Nodes | Tags | What it tests |
| --- | --- | --- | --- |
| w100 Main Street | 1 2 3 | `residential`, `maxspeed=30 mph` | a two-way street; node 2 is a shape point |
| w110 Main Street | 3 4 5 | `residential`, `maxspeed=50` | split at node 4, where w102 meets it mid-way (a T-intersection) |
| w101 Oak Avenue | 8 3 | `residential`, `oneway=yes` | a one-way street |
| w102 Pine Lane | 4 9 | `residential`, `oneway=-1` | traffic runs against the digitised direction, 9 to 4 |
| w103 | 3 13 | `footway` | no cars, no bicycles |
| w106 | 13 12 | `steps` | feet only |
| w107 Elm Street | 12 11 1 | `residential`, `oneway=yes`, `oneway:bicycle=no` | a one-way street bicycles may use both ways |
| w108 | 5 30 31 32 5 | `tertiary`, `junction=roundabout` | a closed way, one-way by implication |
| w109 East Road | 31 33 | `tertiary` | joins the roundabout mid-way |
| w104 | 33 14 | `service`, `access=private` | not routable: no arcs, and node 14 is not a junction |
| w111 South Street | 6 7 8 9 | `residential` | split at node 8 |
| w105 | 20 21 22 | `motorway`, `maxspeed=DE:motorway` | cars only, implied one-way, a zone speed limit |

| Relation | Members | Tags | Stored as |
| --- | --- | --- | --- |
| r900 | from w101, via node 3, to w100 | `restriction=no_left_turn` | `(n8)-[:NO_TURN]->(n1)` |
| r901 | from w100, via node 3, to w110 | `restriction=only_straight_on` | `(n1)-[:ONLY_TURN]->(n4)` |
| r902 | from w101, via node 3, to w110 | `restriction:conditional=no_right_turn @ (Mo-Fr 07:00-09:00)` | skipped (conditional) |
| r903 | from w100, via **way** w110, to w100 | `restriction=no_u_turn` | skipped (via way) |

| Tagged node | Tags | |
| --- | --- | --- |
| 40 | `amenity=cafe`, `name=Corner Cafe`, `key=…` | a place by default; its `key` tag is stored as `src_key` |
| 41 | `shop=bakery`, `name=Oak Bakery` | a place by default |
| 42 | `tourism=viewpoint` | a place by default |
| 43 | `historic=memorial`, `name=Elm Memorial` | a place only with `--tags historic` |
| 3 | `highway=traffic_signals` | a junction, never a place |

Imported with the defaults (`relate run osm-to-graph fixtures/osm/contract.osm.pbf`) it
gives 13 junctions (`n1 n3 n4 n5 n6 n8 n9 n12 n13 n20 n22 n31 n33`) and 27 `SEGMENT`
relationships: two per piece, except the motorway's single arc. A car can drive from `n6`
to `n33`; the motorway (`n20`, `n22`) is deliberately disconnected from the streets.

## How it was made

By the generator in `extensions/osm-to-graph/src/fixture.rs` (function `contract()`), which
also holds the minimal PBF writer:

```sh
cargo run -p osm-to-graph --example osm-fixture -- contract fixtures/osm/contract.osm.pbf
```

The output is deterministic, and a unit test in `osm-to-graph` fails if this file is not
byte for byte what the generator writes. The blobs are uncompressed (`Blob.raw`), which
the format allows and the `osmpbf` crate reads.

The same generator makes street grids of any size for the window and memory tests; those
are written to a temporary directory by the tests and not committed:

```sh
cargo run -p osm-to-graph --example osm-fixture -- grid 60 /tmp/grid-60.osm.pbf
```

The selected road tag checks use `w110` with cobblestones, an 18 ft width,
directional lane counts, bridge and layer tags, and raw keys named `key` and
`geom`. Way `w101` has a nonnumeric width and an unfamiliar surface.
Way `w102` has a metric width and tunnel tag. The additional in-memory test
in [pipeline.rs](../../extensions/osm-to-graph/src/pipeline.rs) crosses two
roads at identical coordinates with separate node IDs.
