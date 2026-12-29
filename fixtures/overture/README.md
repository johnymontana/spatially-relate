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
| `addresses/part-00000.parquet` | 6 | Address points `addr-00` … `addr-05` on Main St, each inside the footprint of the same index except `addr-05`. `addr-03` is a unit of `addr-02`'s building, `addr-04` has no number and `addr-05` has no levels |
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

A unit test in `overture-to-graph` reads each committed feature extract back
through the workspace reader and compares it with the generator output.

## Regional extracts

The same generator writes the independent `regional/` subtree. Its five Base
layers contain a stream, wall, lift station, rock, forest with a clearing and
a car park. The building layer contains two footprints, with two parts
referencing one of them and one orphan overlapping the other. The `revised/`
extract changes the tower footprint and feature version. The Places row has
two synthetic sources, fake contact details and no reported operating status.
The transportation variant puts a short bridge, surfaces, width, level and
conditional speed on the two-piece Oak Street. See the [regional import
examples](../../docs/recipes/regional-imports.md).

## Release index

[`collections.parquet`](collections.parquet) is a separate six-row metadata
fixture for the [browser release planner](../../docs/browser-imports.md).
It uses the STAC collection name, `assets.aws.href`, an unused Azure URL
and a nullable bounding box. The asset names refer to a fictional release
`2000-01-01.0`. The [execution tests](../../browser/test/execution.test.js)
intercept those requests locally.

For the box `-123,45,-122,46`, building file `a` overlaps, `c` touches a
corner and `d` has unknown bounds. The planner retains all three and skips
the footer of distant file `b`. The remaining rows belong to the segment
and connector collections. An unreadable index triggers a bounded listing
of the requested prefix.

Regenerate the index from the repository root with
[`make_index.py`](make_index.py) in a Python environment with PyArrow.

```sh
python3 -m pip install pyarrow==27.0.0
python3 fixtures/overture/make_index.py
```
