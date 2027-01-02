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
| `coverage.jurisdiction` | one of three | As the `jurisdiction` column, when one body numbers every parcel. Otherwise `conform.jurisdiction` maps it or `access.parts` lists it. A geometry source has exactly one of the three. On a table source it limits the rows to parcels of that jurisdiction | `55025` |
| `status` | yes | `candidate`: not probed or not reviewed, never harvested in CI. `verified`: probed, and its licence read by a person. `broken`: was verified, now fails. `retired`: no longer used, kept for old releases | `verified` |
| `access.protocol` | yes | `http`: a file to download. `esri`: an ArcGIS REST layer to page. `file`: a local path | `http` |
| `access.url` | yes | An `http` or `https` URL. It is published in `sources.json`, so it has no user information and [no credential](#urls). For `file`, a path relative to the directory of the record | `https://example.org/parcels.gdb.zip` |
| `access.format` | yes | `fgdb`, `gpkg`, `shapefile`, `geojson`, `flatgeobuf`, `geoparquet`, `gml` or `csv`; `esri-json` with the protocol `esri` and only there. A `.zip` in the URL needs no mention | `fgdb` |
| `access.layer` | no | Layer name. Needed when the file has several | `PARCELS` |
| `access.where` | no | Row filter in the source's own field names, applied while reading | `STATUS = 'ACTIVE'` |
| `access.parts` | no | For a source with one file per jurisdiction. An object from `jurisdiction` code to the text that replaces `{part}` in `access.url`, which must contain it. The code becomes the `jurisdiction` of the rows. In a table source, a part's rows attach only to parcels of its jurisdiction | `{"12001": "Alachua"}` |
| `access.encoding` | no | The encoding of the text of a `csv` or a `shapefile`: `utf-8`, `utf-16`, `iso-8859-1`, `iso-8859-15`, `windows-1250`, `windows-1252`, `mac-roman`, `cp437` or `cp850`. Not allowed otherwise. Without it a `csv` is `utf-8`, and a shapefile has the encoding that its `.cpg` file or `.dbf` header names, or `utf-8` when neither does. A declared encoding goes before those two. A byte order mark at the start is not part of the text. See [conform](#conform) | `windows-1252` |
| `access.header` | no | Column names in order for a headerless comma-separated file. The first row is data | `["TX","PID"]` |
| `access.ignore_case` | no | Resolve mapped fields, joins and markers without case. More than one match fails. Values remain case sensitive | `true` |
| `access.year` | with `{year}` | Vintage to substitute into URL, part text and layer. A probe also tries the next URL when different. It never changes the chosen vintage | `2024` |
| `access.geometry` | for a geometry source in `csv` | The fields that hold the geometry, in `conform.srs`: `x` (easting or longitude) and `y`, or `wkt`. Not allowed otherwise. A row with a blank in one has no geometry | `{"x": "LONGITUDE", "y": "LATITUDE"}` |
| `cadence` | yes | How often the source changes: `daily`, `weekly`, `monthly`, `quarterly`, `annual`, `irregular` or `unknown` | `annual` |
| `license` | yes | See [licence classes](#licence-classes) | |
| `owners.present` | yes | Whether the source carries owner names. When false, no owner name or mailing column may be mapped. `owner_kind` may be, when the source publishes a category | `true` |
| `owners.upstream_redaction` | no | The exact text the source prints in place of a withheld name, or a list of such texts. Tested in every field mapped to `owner_name`, `owner_name_2` or `owner_mailing` | `NOT AVAILABLE` |
| `withheld.address.markers` | no | Additional redaction texts to check in every mapped address field, alongside the owner's redaction markers | `["PROTECTED"]` |
| `withheld.address.fields` | no | Withhold all address columns when these source fields are blank together | `["SITE"]` |
| `withheld.use` | no | Exact `values` or a whole-value regular expression `pattern` on the mapped use code or description, or both. `scope` defaults to `row`. With `jurisdiction`, one hit withholds both columns for the jurisdiction | `{"values":["X9"]}` |
| `nulls` | no | Texts that mean "no value" in every mapped field of the source. Case counts | `["N/A", "UNKNOWN"]` |
| `non_parcel` | no | One rule or a list of rules for roads, gaps or water. Any matching field in any rule excludes the row. Each has `field` (one name or a list), and either `values` (exact matches) or `pattern` (a regular expression that must match the whole value) | `{"field": "PARCELID", "values": ["ROW"]}` |
| `joins` | no | Makes this a table source: the `id` of the geometry source it adds columns to. Several table sources may join one geometry source | `us-fl-parcels` |
| `join_key` | with `joins` | The matching fields: `table` in this source, `geometry` in the joined one. A field name each, or lists of equal length | `{"table": "PARCEL_NO", "geometry": "PARCELID"}` |
| `manual` | no | Join this table only when explicitly selected with `--table` | `true` |
| `via` | no | Translate this table's key using another table before joining (below) | `{"source":"gb-link","field":"TX","unique":true}` |
| `latest` | no | On a table source, the mapped column that picks one of several rows with one key: `roll_year`, `value_year`, `tax_year`, `last_sale_date` or `last_sale_year`. See [joins](#joins) | `last_sale_date` |
| `conform` | yes | See [conform](#conform) | |
| `notes` | no | Free text for a maintainer | |

### URLs

`access.url`, except of the protocol `file`, and `license.url` are `http` or `https` URLs
without white space. They have no user information before the host. They have no parameter whose
name contains `token`, `secret`, `password`, `signature` or `credential`, ends in `key`, or is
`sig`, `auth` or `pwd`, in any case. A source that needs such a parameter cannot be described.

## Licence classes

| Class | Meaning | Public release |
| --- | --- | --- |
| `open` | An explicit grant with no conditions | Yes |
| `attribution` | An explicit grant that asks for credit | Yes, with `attribution_text` |
| `share-alike` | A grant that binds derived data to the same terms | Separate files, never merged with other terms |
| `presumed` | Public with a disclaimer and no licence. A person read the terms and found nothing that forbids redistribution | After a legal review [of that source](../../docs/adr/ADR/0116.md), flagged, removed on request |
| `restricted` | The terms forbid redistribution, resale or commercial use | Never. The record is a recipe for the user's own machine |

When the sources of a jurisdiction have classes that may not share a public file (a
`restricted` source, a `share-alike` source beside one of another class, or two `share-alike`
sources with different `license.url`), the jurisdiction gets no public file, and the report names the reason. The full profile is still written.
[release.md](release.md#licences) says how a release keeps the classes apart.

| Field of `license` | Required | Meaning |
| --- | --- | --- |
| `class` | yes | One of the above |
| `url` | yes | The page the terms were read on. An `http` or `https` URL, as [above](#urls) |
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
| A list | The fields joined by one space. Nulls and blanks are left out. Not allowed for `owner_name` and `owner_name_2`: it would join two owners into one name. The second owner goes to `owner_name_2` | `["HOUSENO", "STREET"]` |
| `fallback` | For parcel numbers only, take the first nonblank field after null handling, retaining leading zeros | `{"fallback":["PID","PIN"]}` |
| `sum` | Add numeric fields before scaling. Skip blanks and declared nulls. No terms or an invalid number gives null | `{"sum":["A","B"],"kind":"assessed"}` |
| An object with `field` | The field, or a list as above, then the steps below | `{"field": "ACRES", "scale": 4046.8564224}` |
| An object with `value` | A constant. Not allowed for `owner_name` and `owner_name_2` | `{"value": 2026}` |

| Member | Meaning |
| --- | --- |
| `nulls` | Texts that mean "no value" in this field, added to the record's own `nulls` |
| `lookup` | An object from source value to schema value, or the name of a shared table `parcels/sources/lookups/<name>.json` with that object in it. The source value is compared as [text](#source-values-as-text), case included. A value not in the table gives null and is counted; for `use_class` and `owner_kind` it gives `unknown`, as a blank does |
| `formats` | Try the date formats in order until one succeeds. Mutually exclusive with `format` |
| `null_years` | Year numbers identifying placeholder dates, checked after parsing |
| `pivot` | Inclusive last short year in the 2000s. With 26, 26 means 2026 and 27 means 1927. A short year or a `%y` date without a pivot gives null and increments `twoDigitYears` |
| `format` | How a text date is written, in `strptime` codes. Without it the text must be `YYYY-MM-DD`. A format must hold the day (`%d` or `%j`): a sale known by month is mapped to `last_sale_year` and `last_sale_month` instead |
| `scale` | A factor the number is multiplied by, for units |
| `kind` | Only on `land_value`, `improvement_value` and `total_value`: sets `value_kind`. The kinds of one record must agree. The alternative is to map `value_kind` itself |

- Text is trimmed, and blank text is null, before any step. Then the redaction markers are
  tested, then `nulls`, and then the steps run in the order `lookup`, `format`, `scale`.
- A value that does not convert to the column's type gives null and is counted.
- Text that the source's encoding cannot decode is null and counted. In an owner field it
  withholds the owner, as a redaction marker does. In a field of a `join_key` it is an error
  that stops the run, because a row that withholds a name could fail to join.
- A mapped `value_kind` that is blank or not in its lookup makes `land_value`,
  `improvement_value` and `total_value` null in that row, and the row is counted. A number
  whose meaning is unknown is not published.
- `year_built` 0 is null. Any other 0 is kept.
- When `address` is not mapped and its parts are, it is `number`, `street` and `unit` joined
  by one space. The parts are never parsed out of `address`.
- `owner_kind` is classified from `owner_name` after joins, unless it is mapped. A mapped
  category that does not tell a company from a person, such as "private", is `unknown`. A
  mapped kind never releases a name: see [the owner rule](parcel.md#profiles).
- `last_sale_year` and `last_sale_month` come from `last_sale_date` when it is mapped, and
  are not mapped beside it.
- `currency` follows the country: `USD`, `CAD` or `GBP`.

### Source values as text

Every value that becomes text or is compared as text has one form, `source_text` in
`__init__.py`. This covers `parcel_id`, join keys, `non_parcel`, `lookup`, `nulls` and
redaction markers.

| Source value | Text |
| --- | --- |
| Text, and every field of a `csv` | Trimmed. Leading zeros stay, so a `csv` is read without type detection |
| A whole number, of any numeric type | Decimal digits with no point, exponent or separator: `1234.0` is `1234` |
| Any other number | The shortest decimal that reads back as the same float64, without an exponent: `12.5` |
| A float64 of 2^53 or more in size, NaN or infinity | Null, and counted: its digits are not reliable |

## Joins

A part can be an object such as `{"part":"east","srs":"EPSG:6507"}` for geometry
or `{"part":"south","join_key":{"table":"LOC","geometry":"ALT"}}` for a table.
The replacements apply only in that jurisdiction. When the file reports a
coordinate system it must agree with the declared horizontal system. When
absent, the declaration supplies it. The GML reader ignores schema URLs,
schema imports and adjacent publisher-supplied schemas.

For an indirect join, declare an unpartitioned lookup table with empty
`conform`, no owner fields, no jurisdiction and the same `joins` target.
The value table's `via.source` names this lookup. Match the value table's
`join_key.table` to `via.field` on the lookup. The lookup's `join_key.table`
then matches the `join_key.geometry` common to both records. Either match can
use several columns. Identical pairs count once. With `via.unique`, ignore
an origin with multiple targets. Only a table of sale facts without owner
or withholding fields can request this. Discarding an ambiguous pair from
another kind of table could also discard a redaction. Otherwise attach to
each target. Apply
the same ambiguity, withholding and attribution rules as for direct joins.
A contributing lookup is credited along with the value table.


- The key fields are compared as [text](#source-values-as-text), case included, before the rows of the
  geometry source are dropped or renumbered.
- A table row attaches to every feature with its key, so two features with one number carry
  the same values.
- When several rows of one table share a key, rows that are equal in every mapped column
  count as one. Of the others, `latest` takes the row with the greatest value of its column,
  nulls last and the first in the file on a tie. Without `latest` none of them attaches, and
  the key is counted: one unit's values are never shown as the whole parcel's.
- Columns merge by their `group` in `columns.json`, and a group comes whole from one source.
  So a value keeps its own kind and year, and a price its own date. The table wins over the
  geometry source. Of several tables, the one with the smallest `id` in byte order wins.
  `roll_year` is a group by itself.
- A source has a group when one of its columns is not null for the row. Constants, `unknown`,
  `value_kind`, `value_year` and `tax_year` do not count.
- **The owner group has one more rule.** Look at the geometry source's row and every table row
  with the key, those that `latest` passed over included. If one holds a redaction marker in
  an owner field, or its source maps `owner_name` and it is null there, then `owner_name`,
  `owner_name_2` and `owner_mailing` are null and `owner_kind` is `unknown`. A name that one
  source withholds is never taken from another.
- **Withholding an address or use survives a join.** A mapped address line
  left blank (or street where no line is mapped), a redaction marker,
  unreadable address field or declared blank group blocks all public address
  fields. Any protected or declared use blocks the public code and description.
  These rules include losing and ambiguous rows, and propagate to repeats of
  the same number. The full profile keeps the winning values, apart from
  markers. [Public text](parcel.md#public-text) describes the remaining checks.
- A table row that matches nothing, and a parcel with no table row, are counted.
- `source_id` and `retrieved` stay those of the geometry source. `parcels:sources` lists
  both, and [parcel.md](parcel.md#file-metadata) says which classes may share a file.

### Not in this version

A record cannot express these cases. Each needs a new table or a later version:

- A table row that becomes a parcel of its own, such as strata units on one land coordinate.
  Its key has several rows, so nothing attaches unless `latest` is set.
- Several sales or several roll years for one parcel from one source. History accumulates
  from one release to the next.
