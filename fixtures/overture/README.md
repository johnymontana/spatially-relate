# Overture fixtures

**Synthetic** GeoParquet files in the layout of an [Overture Maps](https://overturemaps.org)
release. They are not Overture data: every place, building, division, segment and connector
was invented for the tests, so Overture's licences (CDLA, ODbL) do not apply and the files
carry no restrictions. Like the other fixtures they are placed in downtown Portland, Oregon,
on a 0.001-degree lattice whose origin is (-122.680, 45.520).

What they share with the real thing is the shape `overture-to-graph` reads: an `id` column
(readable ids here, not UUIDs), WKB `geometry`, the `bbox` covering struct with `float`
leaves and the `geo` key-value metadata, `theme` and `type` columns, and each theme's
nested columns (`names`, `taxonomy`, `addresses`, `brand`, `sources`, `hierarchies`,
`connectors`, `access_restrictions`, `speed_limits`, `road_surface`, `road_flags`) with the
field names of the 2026-11-18.0 schema. Row groups are three or four rows, so a `--bbox`
has something to prune.

| File | Rows | Contents |
| --- | --- | --- |
| `places/part-00000.parquet`, `places/part-00001.parquet` | 5 + 6 | Ten places west to east (`place-00` … `place-09`) with names, a category taxonomy and an address; the even ones also have a brand, two websites, a phone and an e-mail. `place-07` has no address. The second file also holds `place-bad`, whose geometry is not WKB |
| `buildings.parquet` | 6 | Square footprints `bldg-00` … `bldg-05`; three are named, some lack a height or a class |
| `divisions/type=division/part-00000.parquet` | 6 | Label points and the hierarchy (below) |
| `divisions/type=division_area/part-00000.parquet` | 5 | The polygons (below) |
| `transportation/type=connector/part-00000.parquet` | 11 | The connectors of the network (below) |
| `transportation/type=segment/part-00000.parquet` | 10 | The segments |

## Divisions

```text
div-country  Testland        country        areas: area-country-sea (maritime, listed first, larger)
 │                                                 area-country-land (land)      <- the one used
 ├─ div-region  North Region   region        area-region
 │   ├─ div-city  Rivertown    locality      area-city      (class city, population 12,345)
 │   │   └─ div-old  Old Quarter  neighborhood   area-old
 │   └─ div-hill  Hillside     locality      no area: keeps its label point
 └─ div-south  South Region    region        NOT IN THE DATA: named only in div-far's hierarchy
     └─ div-far  Farpoint      locality      no area
```

Imported together they give seven `(:Division)` nodes — four polygons, two points and the
stub `div-south` (`stub: true`, named from the `hierarchies` column, no geometry) — and six
`PART_OF` relationships, the stub's own to `div-country` among them.

## The street network

```text
 j=2   c11 ═══════════════════════════════════════ c12     seg-rail (rail, light_rail)

 j=1    c5 ──────── c6 ──────── c7 ──── c13 ┄┄┄┄ (c-gone)  seg-oak (c5 c6 c7), seg-cut (c7 c13 c-gone)
                    │           ┆
 j=0    c1 ──────── c2 ───────▶ c3                          seg-main, seg-first (one-way), seg-walk ┆
        │                       │
 j=-1  c10 ──────────────────── c9                          seg-west, seg-south, seg-east
       i=0         i=1         i=2     2.5     3
```

| Segment | Connectors | What it is | What it tests |
| --- | --- | --- | --- |
| `seg-main` Main St | c1 c2 | `residential`, surface `paved` | a two-way street: two arcs |
| `seg-first` First Ave | c2 c3 | `secondary`, `denied` + `heading: backward`, `designated` + `mode: [bicycle]`, 30 mph | a one-way street with a bike lane: the reverse arc is for feet only |
| `seg-oak` Oak St | c5 c6@0.5 c7 | `tertiary`, 40 km/h, `is_bridge` on its second half | an interior connector (the top of a T): pieces `/0/` and `/1/` |
| `seg-cross` Cross St | c2 c6 | `residential` | the T's stem |
| `seg-walk` | c3 c7 | `footway` | feet only, both ways |
| `seg-east`, `seg-south`, `seg-west` | c3 c9, c9 c10, c10 c1 | `residential`; `seg-south` has a shape point | the way round the block for a car that cannot drive back along First Ave |
| `seg-rail` Lattice Line | c11 c12 | subtype `rail` | not imported by default; with `--subtypes road,rail`, two arcs no street mode may use |
| `seg-cut` Oak St | c7 c13@0.5 c-gone | `residential` | `c-gone` is in no connector file: piece 0 is written, piece 1 is counted in a warning |

Imported with the defaults
(`relate run overture-to-graph fixtures/overture/transportation --theme transportation`)
it gives 9 junctions (`c1 c2 c3 c5 c6 c7 c9 c10 c13`), each `:Connector:Junction`, and 20
`SEGMENT` relationships. On foot `c3` to `c2` is 78 m against the one-way; by car it is
457 m round the block.

## How they were made

By the generator in `extensions/overture-to-graph/src/fixture.rs`, which builds the Arrow
columns from JSON rows and writes them with the `parquet` crate:

```sh
cargo run -p overture-to-graph --example overture-fixture -- fixtures/overture
```

A unit test in `overture-to-graph` reads every committed file back through the workspace's
reader and fails if it differs, feature for feature, from what the generator writes.
