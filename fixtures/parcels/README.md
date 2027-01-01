# Parcel fixtures

**Synthetic** parcels in the form of [the parcel schema](../../parcels/schema/parcel.md).
Every parcel, name, address and code is invented. The US ones lie on open water in Lake
Michigan, the Canadian ones in the Gulf of St Lawrence and the British ones in the Irish
Sea. State 99, province 99, region `zz` and postcode district `ZZ99` are not places.

`python3 fixtures/parcels/make.py` writes everything here except this file. Its output
depends on nothing but the script and the library versions.

| Path | Rows | Contents |
| --- | --- | --- |
| `normalised/country=us/…/jurisdiction=99001` | 31 | Public profile. A lattice of 6 by 5 cells of 0.001 degrees: a stack of three (`022-101` to `022-103`), a multipolygon (`043-100`), a repeated number (`030-100` and `030-100#2`), a parcel with no address (`000-100`), one with no value, tax or sale (`004-100`), every `owner_kind` and every `use_class`. Values are `assessed`, with `market_value` beside them |
| `normalised/country=us/…/jurisdiction=99003` | 12 | A lattice of 4 by 3 cells that shares its west side with 99001. Parcel numbers contain a slash. Values are `market`; no tax. Sales have a year and month, or only a year, and no date |
| `normalised/country=ca/…/jurisdiction=9901001` | 6 | Four polygons, and two assessed units published as points. No owners |
| `normalised/country=gb/…/jurisdiction=E09999001` | 6 | Title extents: identity, polygon and area codes only |
| `full/country=us/…/jurisdiction=99001` | 31 | The same parcels in the full profile, with invented names of people, second owners, mailing addresses and `raw` |
| `raw/parcels.gpkg` | 17 | A source as an agency publishes it, layer `PARCELS` in EPSG:3071: two roads numbered `ROW`, one number on two footprints, two units with one number and one footprint, one feature twice, a stack of three, one empty geometry, one redacted owner, one county that the lookup lacks. `COFIPS` is a number |
| `raw/tax-roll.csv` | 11 | A table keyed on the parcel number. One number has two rows, one row matches no parcel, one number has no row, and one owner is redacted here but not in the GeoPackage |
| `raw/blocks.gpkg` | 3 | Census-style blocks (`GEOID20`) in EPSG:4269. One parcel is in none |
| `sources/us/zz/` | 2 | Source records for the geometry and the table |
| `release/latest.json` | | Names the release `2027.01` |
| `release/2027.01/` | 61 | A whole [release](../../parcels/schema/release.md): the four files of `normalised/`, byte for byte, and `share-alike/us-zz-commons/…/jurisdiction=99007`, six parcels in two parts from a geometry and a table source. The parcel `us/99007/C-1` lies in the county 99001. The store in `stores.json` leaves it out, and its archive does not exist. `latest.json` names a deleted release, `2026.12`, which is invented |
| `expected.json` | | What an import of each normalised file should count, what conform should report for the raw source, and the keys and public owner names it should write |

Row groups are 10 rows, so that a `--bbox` has something to prune.

In `expected.json`, `owners` counts distinct `Owner` nodes and `ownedBy` relationships with
`--owners`, `assessments` and `sales` the nodes of `--history` and `--sales`.
`touchingLeadPairs` counts unordered pairs of polygons with `stack_lead` true that touch, at
an edge or a corner. `normalised/us` is both US files imported together.

`release` says what a reader of `release/` must find. Its `objects` are in release order, and
`areaRows` is the number of rows of `areas.parquet`. Each selection has the `objects` left
after pruning, the `keys` it selects in release order, and the `sources` to credit.
