# Normalised parcel files

Reference for schema version **0.1**. The pipeline writes these files and `parcel-to-graph`
reads them. [`columns.json`](columns.json), [`areas.json`](areas.json) and
[`owner_names.json`](owner_names.json) are the source of truth; the two long tables below are
generated from the first two.

## File format

| Item | Rule |
| --- | --- |
| Container | GeoParquet 1.1, every column chunk compressed with zstd |
| Geometry | WKB in the column `geometry`. WGS 84, longitude then latitude (OGC:CRS84), two dimensions |
| Stored form | Valid and not empty. `Polygon`, `MultiPolygon` or `Point`. Coordinates rounded to 7 decimals. Exterior rings counter-clockwise, holes clockwise. A multipolygon of one part is a `Polygon`, and a multipoint of one part a `Point` |
| Bounding box | Top-level struct column `bbox` of four float64 fields, declared as the `covering` in the `geo` metadata, with column statistics |
| Row order | By `jurisdiction`, then along a Hilbert curve over the jurisdiction's extent, then by `key` in byte order. Which Hilbert variant is used is the writer's choice |
| Row groups | At most 20,480 rows, which is ten DuckDB vectors. DuckDB rounds a requested size up to a multiple of 2,048 |
| Columns | A writer emits every column of the profile, in the order of `columns.json`, null where the source has nothing |
| Null | An empty string, a blank and the markers that the source record lists in `nulls` are null, never `""` |

The order of rows in the files is the **release order**: partitions by path in byte order,
parts by number, rows as stored. A reader never sorts. In a published release the manifest
lists the files in this order: see [release.md](release.md).

A reader treats a missing nullable column as null, refuses a file that lacks a required
column, and ignores a column it does not know with a warning. "Null: no" is a rule about
the data. A writer may still declare the Parquet field OPTIONAL.

### Windows

`--offset` and `--max-rows` count the parcels that pass `--area`, `--bbox` and `--polygon`, in
release order. The first has the ordinal 0.

- A parcel that passes the selection has an ordinal, also when it is then skipped for its
  geometry, for example over `--max-vertices`.
- A row that cannot be decoded, its geometry included, has no ordinal. The window that reads
  it skips and reports it.

### File metadata

| Key | Value |
| --- | --- |
| `geo` | GeoParquet metadata: version `1.1.0`, primary column `geometry`, encoding `WKB`, no `crs` member, `geometry_types` sorted and exact, the covering |
| `parcels:schema` | The schema version, `0.1` |
| `parcels:profile` | `public` or `full` |
| `parcels:sources` | A JSON array with one object per source that supplied a row or a joined value |
| `parcels:boundaries` | Optional JSON array of [boundary credits](release.md#sourcesjson) from the prepared layers used to stamp this file. Absent for older files and layers without credits |
| `parcels:inspire` | Required JSON object of [INSPIRE overlaps](#keys) for English and Welsh INSPIRE geometry sources, `{}` if none. Other sources omit it. Each key is the lowercase SHA-256 hex digest of the UTF-8 parcel key, including any suffix. Each value has exactly `aliases` (other originating authority codes, sorted and distinct) and `conflict` (a boolean) |

Each object of `parcels:sources` has exactly these members:

| Member | Type | Meaning |
| --- | --- | --- |
| `id` | string | Id of the source record. Every `source_id` in the file is listed |
| `license_class` | string | `open`, `attribution`, `share-alike`, `presumed` or `restricted`: see [source.md](source.md#licence-classes) |
| `license_url` | string | Where the terms are |
| `attribution` | string or null | The credit the source requires, word for word |
| `retrieved` | string | UTC date of the fetch, `YYYY-MM-DD` |
| `roll_year` | integer or null | The assessment roll it carries |

A file's licence class is the most restrictive among its sources, in the order `open`,
`attribution`, `presumed`. A file in the public profile has no `restricted` source, and a
`share-alike` source only beside others of that class with the same `license_url`. All
parcels of such a file have one `source_id`.

The importer credits every source in this list, for each file it took a parcel from. A table
source is the `source_id` of no row, so the rows do not show it.

### Partition layout

```text
country=<country>/region=<region>/jurisdiction=<jurisdiction>/part-<n>.parquet
country=us/region=wi/jurisdiction=55025/part-0.parquet
```

`<n>` counts from 0 without padding. The three partition columns are also in the file, with
the values of the path. A reader takes them from the file.

A partition says who numbers a parcel, not where it lies. A parcel near a boundary can have
an `area_county` other than its `jurisdiction`. An `--area` selection therefore filters on
the area column. It may skip a file or row group only on column statistics or the release's
area index, never on the path.

## Columns

*Null: no* means every row has a value. *Property* is the property of the `Parcel` node;
*none* means the column is not written there.

| Type | Parquet |
| --- | --- |
| string | STRING (UTF-8) |
| int32, int64 | INT32, INT64 |
| float64 | DOUBLE, never NaN or infinite |
| bool | BOOLEAN |
| date | DATE |
| binary | BYTE_ARRAY |
| bbox | A struct of DOUBLE `xmin`, `ymin`, `xmax`, `ymax`, none null |

`columns.json` also gives each column a `group`: `identity`, `geometry`, `address`, `use`,
`value`, `tax`, `improvements`, `lot`, `sale`, `owner`, `stack`, `area` or `raw`. `--field`
takes the name of a group and limits the properties of the `Parcel` node to the groups named:

- `identity` and `geometry` are always written and are not values of `--field`. Within
  `identity`, `retrieved` still needs `--provenance`.
- `raw` is not a value either: `--raw-props` alone selects it.
- `--field` does not limit `--owners`, `--history` or `--sales`. They read the columns they
  need.
- Without `--field`, every group is written.
- Money is always written with its currency. A run that writes a money property (`landValue`,
  `improvementValue`, `totalValue`, `marketValue`, `taxAmount` or `lastSalePrice`) writes
  `currency` too, whatever `--field` names.

<!-- begin columns -->

| Column | Type | Null | Profile | Property | Meaning | Example |
| --- | --- | --- | --- | --- | --- | --- |
| `id` | string | no | public | none | The merge key again, byte for byte equal to key. It exists because the repository's GeoParquet reader takes a feature's id from a column of this name. | `us/55025/0709-231-0101-4` |
| `key` | string | no | public | `key` | &lt;country&gt;/&lt;jurisdiction&gt;/&lt;parcel_id&gt;, with #2, #3 and so on appended to repeats. Unique in a release and stable from one release to the next. | `us/55025/0709-231-0101-4` |
| `parcel_id` | string | no | public | `parcelId` | The number the jurisdiction gives the parcel, as published, as text: trimmed, and a whole number without a point, exponent or separator. Never empty. It may contain any character, a slash included, and never carries the #2 suffix. | `0709-231-0101-4` |
| `country` | string | no | public | `country` | ISO 3166-1 alpha-2 code, lower case. One of `us`, `ca`, `gb`. | `us` |
| `region` | string | no | public | `region` | Lower case. US: the state's postal code. Canada: the province's postal code. GB: eng, wls, sct or nir. | `wi` |
| `jurisdiction` | string | no | public | `jurisdiction` | Code of the body that assigns the parcel number. US: 5-digit county FIPS, or the 10-digit county subdivision GEOID in any state where numbers are unique only within a town, as in New England. Both are 2020 codes, in Connecticut too. Canada: 7-digit census subdivision code of 2021, or the 2-digit province code where the province assigns the number. GB: the local authority's GSS code as of 1 April 2023. A later recoding does not change it. | `55025` |
| `source_id` | string | no | public | `source` | The id of the source record that supplied the geometry. It names an entry of the file's parcels:sources metadata. | `us-wi-statewide` |
| `roll_year` | int32 | yes | public | `rollYear` | Year of the assessment roll the row's attributes come from. Null when the source states none or carries no roll. | `2026` |
| `retrieved` | date | no | public | `retrieved` with `--provenance` | UTC date on which the geometry source was fetched. | `2027-01-15` |
| `geometry` | binary | no | public | none | WKB, WGS 84, longitude then latitude, two dimensions. A valid, non-empty Polygon, MultiPolygon or Point. The importer derives loc, geom, geomType, areaM2 and perimeterM from it. | `WKB of POLYGON ((-89.4 43.07, -89.399 43.07, -89.399 43.071, -89.4 43.071, -89.4 43.07))` |
| `bbox` | bbox | no | public | none | Bounds of geometry in degrees. The covering column that readers prune on. The importer derives the node's bbox from the geometry, not from here. | `{"xmin": -89.4, "ymin": 43.07, "xmax": -89.399, "ymax": 43.071}` |
| `address` | string | yes | public | `address` | Situs address on one line: number, street and unit, without locality or postcode. As published, or joined from the parts when only the parts are published. | `12 Alder Row Unit 3` |
| `number` | string | yes | public | `number` | House number, a suffix included. Null unless the source publishes it on its own: it is not parsed out of address. | `12A` |
| `street` | string | yes | public | `street` | Street name with its type and direction. Null unless the source publishes it on its own. | `Alder Row` |
| `unit` | string | yes | public | `unit` | Unit, flat or suite. Null unless the source publishes it on its own. | `Unit 3` |
| `locality` | string | yes | public | `locality` | City, town or village of the situs address, as published. | `Exampleton` |
| `postcode` | string | yes | public | `postcode` | Postal code of the situs address, as published. In the US it is a ZIP code, which is not a ZCTA: see area_zcta. | `53703` |
| `use_code` | string | yes | public | `useCode` | The source's own land use or property class code. | `1` |
| `use_desc` | string | yes | public | `useDesc` | The source's own wording for use_code. | `Residential` |
| `use_class` | string | yes | public | `useClass` | The use in a vocabulary common to every source. Null when the source has no use field; unknown when it has one that is blank or not covered by the lookup. One of `residential`, `commercial`, `industrial`, `agricultural`, `vacant`, `public`, `mixed`, `other`, `unknown`. | `residential` |
| `land_value` | float64 | yes | public | `landValue` | Value of the land. In currency; value_kind says what it means. | `85000.0` |
| `improvement_value` | float64 | yes | public | `improvementValue` | Value of the buildings and other improvements. In currency; value_kind says what it means. | `215000.0` |
| `total_value` | float64 | yes | public | `totalValue` | Total value as published. It is not recomputed and need not equal land_value plus improvement_value. In currency; value_kind says what it means. | `300000.0` |
| `value_kind` | string | yes | public | `valueKind` | What land_value, improvement_value and total_value mean. Non-null exactly when one of the three is. market: an estimate of market value. assessed: a value set by the assessor, perhaps a fraction of market value. taxable: after exemptions and caps. acquisition: based on the last purchase price. One of `market`, `assessed`, `taxable`, `acquisition`. | `assessed` |
| `value_year` | int32 | yes | public | `valueYear` | Year the values are for, when the source states it. It can differ from roll_year. | `2026` |
| `market_value` | float64 | yes | public | `marketValue` | The assessor's own estimate of market value, only where it is published beside a total_value of another kind. In currency. | `341000.0` |
| `currency` | string | yes | public | `currency` | ISO 4217 code of every money column in the row: values, tax and sale price. Non-null whenever one of them is. | `USD` |
| `tax_amount` | float64 | yes | public | `taxAmount` | Property tax billed for tax_year, net of credits when the source publishes a net figure. In currency. | `5120.5` |
| `tax_year` | int32 | yes | public | `taxYear` | Year the tax is for. | `2026` |
| `year_built` | int32 | yes | public | `yearBuilt` | Year the main building was built. A source's 0 is null. | `1964` |
| `building_area_m2` | float64 | yes | public | `buildingAreaM2` | Floor area of the buildings in square metres, as the source records it. | `164.5` |
| `building_count` | int32 | yes | public | `buildingCount` | Number of buildings. 0 means the source says there are none. | `1` |
| `units` | int32 | yes | public | `units` | Number of dwelling units. | `2` |
| `bedrooms` | int32 | yes | public | `bedrooms` | Number of bedrooms. | `3` |
| `lot_area_m2` | float64 | yes | public | `lotAreaM2` | Lot area in square metres as the source records it. Distinct from areaM2, which the importer computes from the geometry. | `809.4` |
| `last_sale_date` | date | yes | public | `lastSaleDate` | Date of the most recent sale the source records. Null when the source gives only a year or a month: a day is never made up. | `2024-05-17` |
| `last_sale_year` | int32 | yes | public | `lastSaleYear` | Year of the most recent sale. Set whenever last_sale_date is, and alone when the source gives no more. | `2024` |
| `last_sale_month` | int32 | yes | public | `lastSaleMonth` | Month of the most recent sale, 1 to 12. Set whenever last_sale_date is. Null when last_sale_year is. | `5` |
| `last_sale_price` | float64 | yes | public | `lastSalePrice` | Price of the most recent sale, in currency. A source's 0 is kept: it usually marks a transfer without a sale. | `289000.0` |
| `owner_kind` | string | yes | public | `ownerKind` | Kind of the first owner, set even where the name is withheld. Classified from the name, or mapped from the source's own category. government and company need a positive match; any other name, a trust or an estate included, is individual. unknown: the owner field is blank or redacted, or the source's category does not tell a company from a person. Null: the source has no owner field. One of `government`, `company`, `individual`, `unknown`. | `company` |
| `owner_name` | string | yes | public | none | Name of the first owner. In the public profile it is non-null only when owner_kind is government or company and the name itself is recognised as such. The importer writes it to the Owner node with --owners. | `Alder Row Holdings LLC` |
| `owner_name_2` | string | yes | full | none | Name of the second owner. The importer writes it to a second Owner node with --owners. | `Jordan Example` |
| `owner_mailing` | string | yes | full | none | Mailing address of the owner on one line. The importer writes it to the OWNED_BY relationship with --owners. | `PO Box 12, Exampleton` |
| `stack_id` | string | yes | public | `stackId` | Shared by every parcel of the jurisdiction with the identical geometry: 16 hexadecimal digits. Null when the geometry is unique in the jurisdiction. | `5c1f0b7de2a94c38` |
| `stack_size` | int32 | no | public | `stackSize` | Number of parcels in the stack, this one included. 1 when unstacked. | `1` |
| `stack_lead` | bool | no | public | `stackLead` | True for an unstacked parcel and for the one parcel of each stack with the smallest key in byte order. Adjacency is computed between stack leads only. | `true` |
| `area_state` | string | yes | public | `areaState` | 2-digit state FIPS code. | `55` |
| `area_county` | string | yes | public | `areaCounty` | 5-digit county FIPS code, 2020 vintage. Where the parcel lies: it can differ from jurisdiction. | `55025` |
| `area_place` | string | yes | public | `areaPlace` | 7-digit code of the incorporated place or census designated place. Null outside one. | `5548000` |
| `area_zcta` | string | yes | public | `areaZcta` | 5-digit ZIP Code Tabulation Area, 2020. The Census Bureau's area approximation of a ZIP code, not a ZIP code. Null outside one. | `53703` |
| `area_tract` | string | yes | public | `areaTract` | 11-digit census tract code. | `55025001704` |
| `area_block_group` | string | yes | public | `areaBlockGroup` | 12-digit census block group code. | `550250017041` |
| `area_block` | string | yes | public | `areaBlock` | 15-digit census block code. | `550250017041003` |
| `area_province` | string | yes | public | `areaProvince` | 2-digit province or territory code. | `13` |
| `area_cd` | string | yes | public | `areaCd` | 4-digit census division code. | `1310` |
| `area_csd` | string | yes | public | `areaCsd` | 7-digit census subdivision (municipality) code. | `1310032` |
| `area_ct` | string | yes | public | `areaCt` | Census tract code: 3-digit metropolitan area, 4 digits, a full stop, 2 digits. Null outside a tracted area. | `3200001.00` |
| `area_da` | string | yes | public | `areaDa` | 8-digit dissemination area code. | `13100304` |
| `area_db` | string | yes | public | `areaDb` | 11-digit dissemination block code (2021 vintage: a 3-digit block number after the dissemination area). | `13100304002` |
| `area_fsa` | string | yes | public | `areaFsa` | Forward sortation area: the first 3 characters of a postal code, upper case. | `E3B` |
| `area_country` | string | yes | public | `areaCountry` | GSS code of the country. | `E92000001` |
| `area_region` | string | yes | public | `areaRegion` | GSS code of the English region. Null outside England. | `E12000007` |
| `area_lad` | string | yes | public | `areaLad` | GSS code of the local authority district as of 1 April 2023. Where the parcel lies: it can differ from jurisdiction. | `E09000033` |
| `area_ward` | string | yes | public | `areaWard` | GSS code of the electoral ward. | `E05013806` |
| `area_msoa` | string | yes | public | `areaMsoa` | GSS code of the middle layer super output area. In Scotland, the intermediate zone. | `E02000977` |
| `area_lsoa` | string | yes | public | `areaLsoa` | GSS code of the lower layer super output area. In Scotland, the data zone. | `E01004736` |
| `area_oa` | string | yes | public | `areaOa` | GSS code of the output area. | `E00023938` |
| `area_postcode_district` | string | yes | public | `areaPostcodeDistrict` | Outward part of a postcode, upper case. | `SW1A` |
| `raw` | string | yes | full | none | JSON object, as text, of the source columns that conform does not map. Full profile only, because an unmapped column can hold a person's name. The importer writes it unchanged to the property raw, only with --raw-props. | `{"ZONING":"R-1"}` |

<!-- end columns -->

Rules that involve more than one column:

- Source values are kept as published. Nothing is summed, inferred or filled from another
  source, except by a declared join.
- `value_kind` is set exactly when one of `land_value`, `improvement_value` and
  `total_value` is. `currency` is set when any money column is.
- `last_sale_year` and `last_sale_month` agree with `last_sale_date` when it is set.
- All areas are in square metres and all money is in the major unit of `currency`.

## Areas

`--area` takes `<country>/<kind>/<code>`, for example `us/county/55025`. A code must match
the `pattern` in `areas.json` in full.

<!-- begin areas -->

| Selector | Column | Property | Code | Derived from |
| --- | --- | --- | --- | --- |
| `us/state/55` | `area_state` | `areaState` | 2-digit state FIPS code. | Block that contains the parcel's interior point, first 2 digits. |
| `us/county/55025` | `area_county` | `areaCounty` | 5-digit county FIPS code, 2020 vintage. Where the parcel lies: it can differ from jurisdiction. | Block that contains the parcel's interior point, first 5 digits. |
| `us/place/5548000` | `area_place` | `areaPlace` | 7-digit code of the incorporated place or census designated place. Null outside one. | Block assignment file INCPLACE_CDP: the state code of the block, then PLACEFP. An empty PLACEFP is null. |
| `us/zcta/53703` | `area_zcta` | `areaZcta` | 5-digit ZIP Code Tabulation Area, 2020. The Census Bureau's area approximation of a ZIP code, not a ZIP code. Null outside one. | 2020 ZCTA to tabulation block relationship file, by block code. |
| `us/tract/55025001704` | `area_tract` | `areaTract` | 11-digit census tract code. | Block that contains the parcel's interior point, first 11 digits. |
| `us/block_group/550250017041` | `area_block_group` | `areaBlockGroup` | 12-digit census block group code. | Block that contains the parcel's interior point, first 12 digits. |
| `us/block/550250017041003` | `area_block` | `areaBlock` | 15-digit census block code. | Block that contains the parcel's interior point, the whole code. |
| `ca/province/13` | `area_province` | `areaProvince` | 2-digit province or territory code. | Dissemination block that contains the parcel's interior point, first 2 digits. |
| `ca/cd/1310` | `area_cd` | `areaCd` | 4-digit census division code. | Dissemination block that contains the parcel's interior point, first 4 digits. |
| `ca/csd/1310032` | `area_csd` | `areaCsd` | 7-digit census subdivision (municipality) code. | The census subdivision that contains the dissemination block's interior point. |
| `ca/ct/3200001.00` | `area_ct` | `areaCt` | Census tract code: 3-digit metropolitan area, 4 digits, a full stop, 2 digits. Null outside a tracted area. | The census tract that contains the dissemination block's interior point. |
| `ca/da/13100304` | `area_da` | `areaDa` | 8-digit dissemination area code. | Dissemination block that contains the parcel's interior point, first 8 digits. |
| `ca/db/13100304002` | `area_db` | `areaDb` | 11-digit dissemination block code (2021 vintage: a 3-digit block number after the dissemination area). | Dissemination block that contains the parcel's interior point, the whole code. |
| `ca/fsa/E3B` | `area_fsa` | `areaFsa` | Forward sortation area: the first 3 characters of a postal code, upper case. | Forward sortation area that contains the parcel's interior point: its own point-in-polygon test. |
| `gb/country/E92000001` | `area_country` | `areaCountry` | GSS code of the country. | ONS April 2023 lookup by local authority district. |
| `gb/region/E12000007` | `area_region` | `areaRegion` | GSS code of the English region. Null outside England. | ONS April 2023 lookup by local authority district. |
| `gb/lad/E09000033` | `area_lad` | `areaLad` | GSS code of the local authority district as of 1 April 2023. Where the parcel lies: it can differ from jurisdiction. | ONS lookup by output area code or the council code of the Scottish output area. |
| `gb/ward/E05013806` | `area_ward` | `areaWard` | GSS code of the electoral ward. | Ward that contains the parcel's interior point: its own point-in-polygon test, because wards do not follow output areas. |
| `gb/msoa/E02000977` | `area_msoa` | `areaMsoa` | GSS code of the middle layer super output area. In Scotland, the intermediate zone. | ONS 2021 or NRS 2022 zone lookup by output area code. |
| `gb/lsoa/E01004736` | `area_lsoa` | `areaLsoa` | GSS code of the lower layer super output area. In Scotland, the data zone. | ONS 2021 or NRS 2022 zone lookup by output area code. |
| `gb/oa/E00023938` | `area_oa` | `areaOa` | GSS code of the output area. | Output area that contains the parcel's interior point: the whole code. |
| `gb/postcode_district/SW1A` | `area_postcode_district` | `areaPostcodeDistrict` | Outward part of a postcode, upper case. | The district most of the UPRNs inside the parcel have; the smallest code in byte order on a tie. Null when no UPRN falls inside. |

<!-- end areas -->

- The **interior point** is GEOS `PointOnSurface` of the stored geometry, or the point
  itself for a point parcel.
- A point on the edge of several blocks belongs to the block with the smallest code.
- A parcel in no block has null in every column derived from the block. The pipeline counts
  these and does not assign the nearest.
- Columns of the other countries are null.

## Keys

`key` is `<country>/<jurisdiction>/<parcel_id>`, and `id` repeats it. A parcel number may
contain a slash, so a key is split at its first two slashes only.

Conform applies these steps in order and reports each count:

| Step | Rule |
| --- | --- |
| 1. Non-parcels | Rows that the source record's `non_parcel` marks are dropped |
| 2. Missing key part | Rows whose `parcel_id` is null are dropped, then rows whose `jurisdiction` is null, each with its own count. A lookup that lacks the value gives null |
| 3. Empty geometry | Rows with null geometry, or whose stored form is empty, are dropped. An invalid geometry is repaired and only its polygons are kept, so a spike or a shared edge is lost. What is then neither polygons nor one point has an empty stored form |
| 4. Exact duplicates | Of rows with the same key, identical geometry and the same value in every column that `conform` maps, joined columns included, one stays. Two units with one number and one footprint differ in some column, so both stay |
| 5. Repeats | Rows that still share a key are put in order: largest planar area in square degrees first, then smallest stored WKB in byte order, then by each mapped column in the order of `columns.json` (null first, numbers and dates by value, text in byte order). The full row decides, before the public profile drops a column. The first keeps the key. The next get `#2`, `#3` and so on. A number is skipped when another parcel's own key is that string |

Two geometries are **identical** when GEOS `Normalize` gives the same bytes for their stored
forms. The vertex a ring starts at does not matter.

**INSPIRE overlaps.** In one harvest of `gb-eng-inspire` or `gb-wls-inspire`,
between steps 3 and 4, group rows by INSPIRE ID and identical stored footprint.
For each pair, retain the rows of the lowest authority code and record each
other code as a removal alias. Within that authority, steps 4 and 5 apply as
usual. If an ID has distinct footprints, keep each footprint, flag each as
a conflict and withhold its sale facts. Only rows with an alias or a conflict
have entries in `parcels:inspire`. A rewrite keeps entries for survivors only.
The checker verifies repeated IDs across files. If the English and Welsh
harvests share an ID, a combined release must wait for reconciliation.

**Suppression** removes whole rows after these steps, by key or by owner. To suppress a key
is to suppress its number. Every row goes whose `<country>/<jurisdiction>/<parcel_id>` is the
listed key, or the listed key without a `#2`, `#3` and so on at its end. All rows of the number
may be the same person's, and a suffix can move to another row, or disappear, in a later release:
a list that names `us/55025/X#3` still removes `us/55025/X`. Suppression by owner removes only the rows that name the owner. The suffixes of the
rows that stay do not change, so the repeats of a number may have a gap, the first included.
The stack columns describe the rows that stay.

For INSPIRE, a listed number matches a row under any of its originating
authority codes, including the aliases. This applies to both profiles, to
release checks and to withdrawals. A different footprint that never had
the listed authority code does not match that entry.

`parcel_id` never carries the suffix. The importer writes the key it reads and adds no
suffix of its own.

## Stacks

A stack is a set of parcels in one jurisdiction with identical geometry: condominium units
or parking stalls on one footprint, or units valued at one point.

| Column | Unstacked | In a stack |
| --- | --- | --- |
| `stack_id` | null | The first 16 hexadecimal digits, lower case, of the SHA-256 of the UTF-8 text `<country>/<jurisdiction>/` followed by the little-endian WKB of the normalised geometry |
| `stack_size` | 1 | The number of parcels in the stack |
| `stack_lead` | true | true for the smallest key in byte order, false for the others |

- Stacks are computed after the key steps and after suppression, over the whole jurisdiction.
- Adjacency is computed between polygon parcels with `stack_lead` true.
- `stack_id` changes when the geometry does. It is not a key.

## Profiles

| Profile | Who has it | Owner columns and `raw` |
| --- | --- | --- |
| `public` | Every published file and prebuilt store | `owner_kind`, and `owner_name` under the rule below. `owner_name_2`, `owner_mailing` and `raw` are absent |
| `full` | Written only on the user's own machine | Everything the source has |

The owner rule of the public profile:

- `owner_name` is non-null only when `owner_kind` is `government` or `company` **and** the
  name itself [classifies](#owner-kind) as one of the two. A kind mapped from the source's
  own category can withhold a name. It can never release one. A file may leave the name null
  in any case.
- When any record that contributes to a parcel holds its redaction marker in an owner field,
  `owner_name`, `owner_name_2` and `owner_mailing` are null and `owner_kind` is `unknown`, in
  both profiles. A name that is blank in one record is not filled from another either. See
  [joins](source.md#joins).
- `owner_kind` describes the first owner only.

### Public text

[The word lists](public_text.json) and [public_faults](<__init__.py>) apply to
both the joined line and its parts. Conform compares with both owner names
of every contributing record, including earlier and ambiguous table rows
and duplicate numbers. It uses the owner normalisation above, folds accents
and typographic punctuation for comparison only, and counts initials and
repeated words. Two matching tokens in either order are enough. Generic
company, civic and street terms alone do not identify a company. The test
also checks for names split across fields or written without separators.
A token already withheld in one field can still identify a name split
across two fields.

For every source, a personal name consisting of one distinctive word
also counts when that whole word appears in a text field, including
when it touches a digit. Withhold a use
code or description consisting entirely of a distinctive word from an
individual owner's name. A distinctive word has at least three letters,
contains only letters and is absent from the generic and street word lists.

- Drop the **public row** if the parcel number repeats a name, gives a role
  or looks like prose (a run of four letters, a line break, or over two
  characters with no digit). A name on an unnumbered tract is unsafe even
  without an owner field. Keep the keys of survivors and recompute stacks.
- The four-letter rule has one narrow exception. For `us-wi-statewide`
  in `us/wi`, require an exact, case-sensitive match to a county code and
  its public locality in [`wisconsin_municipalities`](public_text.json).
  In Washington County (`55131`) the four-letter prefix must be followed
  by one ASCII space and six or nine ASCII digits. In Waukesha County
  (`55133`) it must be followed immediately by seven or ten ASCII digits.
  The number must end there. Drop the row if a source withholds the
  address, the locality itself must be withheld, or the prefix alone
  can be assembled from up to four tokens of a contributing owner in
  any order. Also drop it if an owner name contains the prefix after
  folding and removing spaces. The Wisconsin source cannot use a prefix
  split by spaces, punctuation, digits or invisible characters, even
  elsewhere in a number. Dotted initials count separately too.
  All other checks still apply. [ADR 0097](../../docs/adr/ADR/0097.md)
  gives the evidence and limits.
- A second exception covers `us-nj-parcels-modiv` in `us/nj`. A number may end in one of
  [`new_jersey_qualifiers`](public_text.json), `QFARM` or `CONDO`, when the whole number is
  four digits, a block, a lot and the qualifier, joined by `_`. Block and lot are ASCII digits
  with at most one decimal part. The first two digits are the state's code of the county,
  01 to 21, and must agree with the jurisdiction. Drop the row if the qualifier can be
  assembled from the tokens of a contributing owner, as above. All other checks still apply.
  [ADR 0115](../../docs/adr/ADR/0115.md) gives the evidence and limits.
- Withhold the line, number, street and unit together for a name, malformed
  component, role, line break, missing street or trailing state and ZIP
  where a locality or postal code exists. Check the locality and postal
  code separately. A [source redaction](source.md#joins) withholds all six.
- Withhold a use code or description containing a name or role. A protected
  status such as a disability or veterans' exemption withholds both, as does
  a source's own rule. Retain the broad use class.
- Withhold even a recognised organisation name when it repeats a separate
  individual owner. Stage one removes every owner name at release.

A street can be named after someone who appears nowhere in the roll. Text
shape alone cannot distinguish that street from a private name. Review a
sample before release. Use the private reporting route for a suspected leak.

### Owner kind

`owner_kind` is classified from `owner_name` after joins, unless the record maps it. The word
lists are in [`owner_names.json`](owner_names.json) with test cases. `classify_owner` in
`__init__.py` is the reference. The first rule that applies decides:

| Step | The name | Kind |
| --- | --- | --- |
| 1 | Is null, redacted, or empty once [normalised](#owner-key) | `unknown` |
| 2 | Contains one of `separators` as published, such as `&`, `/` or `;`, or a character outside ASCII that is not a letter | `individual` |
| 3 | Has text after a comma that is not one of `company_endings` | `individual` |
| 4 | Contains one of `person_words`, such as `AND`, `ET AL`, `C O`, `TRUST` or `ESTATE` | `individual` |
| 5 | Ends with one of `company_endings`, after at least one other word | `company` |
| 6 | Starts with one of `government_starts`, a leading `THE` aside, or ends with one of `government_endings` | `government` |
| 7 | Is anything else | `individual` |

Steps 3 to 6 compare whole words of the normalised name. The rules lean towards
`individual`: `Sample & Sons Ltd` and `Example Real Estate LLC` are withheld.

## Graph

One `Parcel` node per row, merged on `key`. Its properties are those of the column table,
plus `loc`, `geom`, `geomType`, `bbox`, `srid` (always 4326), `areaM2` and `perimeterM` as
[the convention](../../docs/conventions.md) defines them, computed by the importer. A null
column writes no property. A point parcel has no `areaM2` or `perimeterM`, and no parcel
has `sourceSrid`, because the file is in WGS 84. Dates are strings, `YYYY-MM-DD`.

`address`, `number`, `street`, `unit`, `locality` and `postcode` have the names and meaning
of the `Address` label. `country` and `region` do not: here they are lower-case codes.

**A second import** of a parcel merges on its key. A column that is null in the file removes
the property that an earlier run stored, for the columns this run selected. Properties that
the run did not select stay as they are. With `--owners`, `OWNED_BY` links to owners that the
file no longer names are removed. The `Owner` node stays, with its name, until the store is
built anew. Assessments and sales accumulate.

### Provenance

| Property | Written | From |
| --- | --- | --- |
| `source` | Always | `source_id` |
| `rollYear` | Always, when not null | `roll_year` |
| `retrieved` | Only with `--provenance` | `retrieved` |
| `releaseId` | Only with `--provenance`, when the input is a [release](release.md) | `release` in `manifest.json` |

`releaseId` is a string such as `2027.01`. It belongs to the group `identity` and no column
holds it: `columns.json` describes it under `manifest_properties`. A run with `--provenance`
whose input is not a release removes a stored `releaseId`, as a null column would. A run
without `--provenance` leaves `retrieved` and `releaseId` as an earlier run wrote them.

### Related nodes

Three options add nodes. They have no geometry.

| Option | Node | Key | Properties | Relationship | Written when |
| --- | --- | --- | --- | --- | --- |
| `--owners` | `Owner` | `owner/<jurisdiction>/<hash>` | `name`, `kind` | `(:Parcel)-[:OWNED_BY {rank, mailing}]->(:Owner)` | `owner_name` is not null; again for `owner_name_2` |
| `--history` | `Assessment` | `<parcel key>/<roll_year>` | `year` (from `roll_year`), `landValue`, `improvementValue`, `totalValue`, `valueKind`, `valueYear`, `marketValue`, `currency`, `taxAmount`, `taxYear` | `(:Parcel)-[:HAS_ASSESSMENT]->(:Assessment)` | `roll_year` is not null and a value or `tax_amount` is not null |
| `--sales` | `Sale` | `<parcel key>/<when>` | `date`, `year`, `month`, `price`, `currency` | `(:Parcel)-[:HAS_SALE]->(:Sale)` | `last_sale_year` is not null |

- `rank` is 1 for `owner_name` and 2 for `owner_name_2`. `mailing` is `owner_mailing`, on
  rank 1 only. When both names give one key, only rank 1 is written.
- `name` is the name as published. When several spellings share a key, the last in release
  order stays. `kind` is `owner_kind`. The owner from `owner_name_2` is written without a
  `kind`, and a `kind` already stored is left alone.
- `<when>` is `last_sale_date` as `YYYY-MM-DD`. Without a date it is `YYYY-MM` from the year
  and month, or `YYYY` from the year alone. `date` is written only from `last_sale_date`.
- The parcel keeps its current values as properties whether or not the options are given.

### Owner key

`<hash>` is the first 16 hexadecimal digits, lower case, of the SHA-256 of the normalised
name in UTF-8. To normalise a name:

1. Convert it to upper case (Unicode default case conversion).
2. Delete every `.` and `'`.
3. Replace each run of other ASCII characters that are not letters or digits, white space
   and control characters included, with one space.
4. Remove spaces at the start and end. If nothing is left, there is no owner.

Characters outside ASCII are kept as step 1 leaves them.

| Name | Normalised | Key in jurisdiction 99001 |
| --- | --- | --- |
| `Alder Row Holdings LLC` | `ALDER ROW HOLDINGS LLC` | `owner/99001/ef97b6c2d676dc1c` |
| `ALDER ROW HOLDINGS, L.L.C.` | `ALDER ROW HOLDINGS LLC` | `owner/99001/ef97b6c2d676dc1c` |
| `  O'Example & Sons  Ltd.` | `OEXAMPLE SONS LTD` | `owner/99001/08ffd0a5787b40ae` |
| `Ferme de l'Érable Inc` | `FERME DE LÉRABLE INC` | `owner/99001/70e4f5d8e25c7f41` |
| `Strasse/Straße Sample` | `STRASSE STRASSE SAMPLE` | `owner/99001/664cd966e66cd827` |

## Versions

The version is `<major>.<minor>`.

- A minor version may add a nullable column, an area kind, a metadata key or a word in
  `owner_names.json`. A reader of an
  older minor version still reads the file.
- Anything else is a major version: a column removed or renamed, a type or meaning changed,
  a new enum value, a change to the key, stack or owner-key rules.
- The importer refuses a file whose major version it does not know, and a file with no
  `parcels:schema`.
- The layout of a release has [its own version](release.md#versions).
