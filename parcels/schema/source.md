# Source records

Reference for the JSON records of the source catalogue, one file per upstream source at
`parcels/sources/<country>/<region>/<name>.json`. [`source.schema.json`](source.schema.json)
is the machine-readable form (JSON Schema draft 2020-12). An unknown field is an error. The
JSON keys use the spelling `license`, as OpenAddresses does.

## Fields

| Field | Required | Meaning | Example |
| --- | --- | --- | --- |
| `id` | yes | Unique in the catalogue. Lower case, starts with the country. Becomes `source_id` | `us-wi-statewide` |
| `coverage.country` | yes | `us`, `ca` or `gb` | `us` |
| `coverage.region` | yes | As the `region` column | `wi` |
| `coverage.jurisdiction` | one of two | As the `jurisdiction` column, when one body numbers every parcel. Otherwise `conform.jurisdiction` maps it. A geometry source has exactly one of the two | `55025` |
| `status` | yes | `candidate`: not probed or not reviewed, never harvested in CI. `verified`: probed, and its licence read by a person. `broken`: was verified, now fails. `retired`: no longer used, kept for old releases | `verified` |
| `access.protocol` | yes | `http`: a file to download. `esri`: an ArcGIS REST layer to page. `file`: a local path | `http` |
| `access.url` | yes | An `http` or `https` URL. For `file`, a path relative to the directory of the record | `https://example.org/parcels.gdb.zip` |
| `access.format` | yes | `fgdb`, `gpkg`, `shapefile`, `geojson`, `flatgeobuf`, `geoparquet`, `gml` or `csv`; `esri-json` with the protocol `esri` and only there. A `.zip` in the URL needs no mention | `fgdb` |
| `access.layer` | no | Layer name. Needed when the file has several | `PARCELS` |
| `access.where` | no | Row filter in the source's own field names, applied while reading | `STATUS = 'ACTIVE'` |
| `cadence` | yes | How often the source changes: `daily`, `weekly`, `monthly`, `quarterly`, `annual`, `irregular` or `unknown` | `annual` |
| `license` | yes | See [licence classes](#licence-classes) | |
| `owners.present` | yes | Whether the source carries owner names. When false, no owner name or mailing column may be mapped. `owner_kind` may be, when the source publishes a category | `true` |
| `owners.upstream_redaction` | no | The exact text the source prints in place of a withheld name | `NOT AVAILABLE` |
| `non_parcel` | no | Rows that are roads, gaps or water: `field`, and either `values` (exact matches) or `pattern` (a regular expression that must match the whole value) | `{"field": "PARCELID", "values": ["ROW"]}` |
| `joins` | no | Makes this a table source: the `id` of the geometry source it adds columns to | `us-fl-parcels` |
| `join_key` | with `joins` | The matching fields: `table` in this source, `geometry` in the joined one. A field name each, or lists of equal length | `{"table": "PARCEL_NO", "geometry": "PARCELID"}` |
| `conform` | yes | See [conform](#conform) | |
| `notes` | no | Free text for a maintainer | |

## Licence classes

| Class | Meaning | Public release |
| --- | --- | --- |
| `open` | An explicit grant with no conditions | Yes |
| `attribution` | An explicit grant that asks for credit | Yes, with `attribution_text` |
| `share-alike` | A grant that binds derived data to the same terms | Separate files, never merged |
| `presumed` | Public with a disclaimer and no licence. A person read the terms and found nothing that forbids redistribution | After the legal review, flagged, removed on request |
| `restricted` | The terms forbid redistribution, resale or commercial use | Never. The record is a recipe for the user's own machine |

| Field of `license` | Required | Meaning |
| --- | --- | --- |
| `class` | yes | One of the above |
| `url` | yes | The page the terms were read on |
| `text` | yes | The terms, word for word |
| `attribution` | yes | Whether credit is required |
| `attribution_text` | when `attribution` is true | The credit line, word for word |
| `share-alike` | yes | Whether derived data takes the same terms. True for the class `share-alike` |
| `reviewed` | when `status` is `verified` | `by` (who read the terms) and `on` (the date) |

## Conform

`conform` maps columns of [the parcel schema](parcel.md#columns) to source fields. The other
columns are derived and cannot be mapped: `columns.json` marks each with `mapped`.

A geometry source needs `srs` (`EPSG:<code>`, the coordinate system of the source) and
`parcel_id`. A table source has neither, nor `jurisdiction`.

| Mapping | Meaning | Example |
| --- | --- | --- |
| A string | The value of that field | `"PARCELID"` |
| A list | The fields joined by one space. Nulls and blanks are left out | `["HOUSENO", "STREET"]` |
| An object with `field` | The field, or a list as above, then the steps below | `{"field": "ACRES", "scale": 4046.8564224}` |
| An object with `value` | A constant | `{"value": 2026}` |

| Member | Meaning |
| --- | --- |
| `lookup` | An object from source value to schema value, or the name of a shared table `parcels/sources/lookups/<name>.json` with that object in it. The source value is compared as trimmed text, case included. A value not in the table gives null and is counted; for `use_class` it gives `unknown` |
| `format` | How a text date is written, in `strptime` codes. Without it the text must be `YYYY-MM-DD` |
| `scale` | A factor the number is multiplied by, for units |
| `kind` | Only on `land_value`, `improvement_value` and `total_value`: sets `value_kind`. The kinds of one record must agree. The alternative is to map `value_kind` itself |

- Text is trimmed, and blank text is null, before any step. The steps run in the order
  `lookup`, `format`, `scale`.
- A value that does not convert to the column's type gives null and is counted.
- `year_built` 0 is null. Any other 0 is kept.
- When `address` is not mapped and its parts are, it is `number`, `street` and `unit` joined
  by one space. The parts are never parsed out of `address`.
- `owner_kind` is classified from `owner_name` unless it is mapped.
- `currency` follows the country: `USD`, `CAD` or `GBP`.

## Joins

- The key fields are compared as trimmed text, case included, before the rows of the
  geometry source are dropped or renumbered.
- A table row attaches to every feature with its key, so two features with one number carry
  the same values.
- When several table rows have one key, the first in the file is used and the rest are
  counted.
- A non-null value from the table wins over the geometry source's value for that column.
- A table row that matches nothing, and a parcel with no table row, are counted.
- `source_id` and `retrieved` stay those of the geometry source. `parcels:sources` lists
  both, and [parcel.md](parcel.md#file-metadata) says which classes may share a file.
