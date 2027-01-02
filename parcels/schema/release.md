# Parcel releases

Reference for version **0.1** of the release layout. A **release** is a fixed set of
[normalised parcel files](parcel.md) with an index, published under one address. The
pipeline writes releases and `parcel-to-graph --release` reads them.

[`release.schema.json`](release.schema.json) (JSON Schema draft 2020-12) is the
machine-readable form of the four JSON files, one entry of `$defs` for each: `latest`,
`manifest`, `sources` and `stores`. [`release.py`](release.py) holds the rules that are
algorithms. A complete synthetic release is in
[`fixtures/parcels/release/`](../../fixtures/parcels/README.md).

## Layout

```text
<base>/
  latest.json                                    the current release
  2027.01/                                       one release
    manifest.json                                every data object, with size and digest
    areas.parquet                                which objects hold which area
    sources.json                                 whom the data comes from, on what terms
    ATTRIBUTION.md                               the same for people
    country=us/region=wi/jurisdiction=55025/part-0.parquet
    share-alike/us-xx-example/country=us/region=xx/jurisdiction=99007/part-0.parquet
    stores.json                                  prebuilt stores, when there are any
    stores/relate-1.7.0/us-county-55025-9f2c51d07ab3.tar.gz
```

A **base** is an `https://` URL or a local directory. A public bucket cannot be listed
without credentials, so every file is found through `latest.json` and `manifest.json`. A
reader never needs a directory listing.

| Item | Rule |
| --- | --- |
| Release id | The year and month of publication, `2027.01`. Later releases of the month are `2027.01.1` to `2027.01.9`, then `2027.01.91` to `2027.01.99`. Ids sort by time as text |
| One use | An id names one release for ever. The id of a new release sorts after `release` and after every id in `withdrawn` of the `latest.json` it replaces, so the id of a deleted release is not used again |
| Immutable | After `latest.json` has named a release, no file in it changes, except that `stores.json` may appear or be replaced and archives may be added under `stores/`. Any other change is a new release |
| Paths | Relative to the release directory, except `manifest` in `latest.json`, which is relative to the base. They match the patterns of the schema, which allow no `..`, no leading slash, no URL and no character that a URL must escape |
| JSON | UTF-8 without a byte order mark. Member names are in snake case |
| Keys | A parcel `key` occurs once in a release. So a jurisdiction lies under one prefix only |
| Profile | Every data object has the public profile. The full profile is never published |

### How `--release` is read

| Value | Means |
| --- | --- |
| A base: `https://data.example.org/parcels`, `./mirror` | The release that `<base>/latest.json` names |
| A base and a release id: `https://data.example.org/parcels/2027.01` | That release, **pinned**. `latest.json` is not read |
| `latest`, or a release id alone | The same two, at the project's own base, `https://parcels.spatially-relate.org`. A local directory with such a name is written `./2027.01` |

- A slash at the end is ignored. The value is pinned exactly when its last segment matches
  the pattern of a release id.
- A URL with a query or a fragment is refused. So is `http://`, except to `localhost`,
  `127.0.0.1` or `[::1]`, because the digests are worth what the connection is worth.
- `--release` and `PATH_OR_URL` exclude each other. `--release` needs `--area`, `--bbox` or
  `--polygon`, except with `--list-areas`.
- `--offset` above 0 needs a pinned release. Otherwise a new release between two windows
  would leave out some parcels and repeat others. A run that ends early names the pinned
  release in the command that continues.
- `PATH_OR_URL` can still name the directory of a downloaded release. Its data files are
  then read without the manifest, and no release id is known.

For New Brunswick use only the assessment map. The registry map is a
local recipe even when offered on its own. Its numbers can refer to
different land under the same key in jurisdiction 13. See
[ADR 0099](../../docs/adr/ADR/0099.md). No Canadian source is currently
cleared for publication.

## `latest.json`

| Member | Type | Meaning | Example |
| --- | --- | --- | --- |
| `version` | string | [Version](#versions) of this layout | `"0.1"` |
| `release` | string or null | Id of the current release, null after total withdrawal | `"2027.01"` |
| `manifest` | string | Path of its manifest from the base. Always `<release>/manifest.json` | `"2027.01/manifest.json"` |
| `manifest_bytes` | integer | Size of that file | `4018` |
| `manifest_sha256` | string | SHA-256 of that file, 64 hexadecimal digits, lower case | `"1cae45e8…"` |
| `withdrawn` | array of strings | All [retired](#takedown) ids in order, including any still being deleted. Each new `latest.json` keeps the ids of the one it replaces. Never holds `release`. `[]` when there are none. No reason is given | `["2026.10"]` |

When `release` is null, omit all three manifest fields and keep a nonempty,
sorted `withdrawn` list. No manifest or parcel file is current. A reader
of this pointer stops without a manifest request. An older reader may
reject the pointer outright. Neither client may substitute an earlier
release. A new id must sort after every withdrawn id even when the pointer
has no current release. A pinned request for a withdrawn id still reports
the withdrawal and the absence of a current release.

## `manifest.json`

| Member | Type | Meaning | Example |
| --- | --- | --- | --- |
| `version` | string | Version of this layout | `"0.1"` |
| `release` | string | Id of this release. The same as its directory | `"2027.01"` |
| `created` | string | UTC date on which the release was assembled, `YYYY-MM-DD` | `"2027-01-20"` |
| `profile` | string | Always `public` | `"public"` |
| `parcel_schema` | string | The `parcels:schema` of every data object, the same in all | `"0.1"` |
| `gate.lifted` | array of strings | Exact exceptions allowed at assembly, whether or not used. An empty list means the default gate. Absence in an older manifest means unknown. A replacement retains the original declaration | `[]` |
| `totals.objects` | integer | Number of entries in `objects` | `6` |
| `totals.bytes` | integer | Sum of their `bytes` | `174802` |
| `totals.rows` | integer | Sum of their `rows`, which is the number of parcels | `61` |
| `totals.jurisdictions` | integer | Number of different pairs of `country` and `jurisdiction` | `5` |
| `totals.sources` | integer | Number of parcel sources in `sources.json` | `6` |
| `files.areas` | object | `path` (always `areas.parquet`), `bytes`, `sha256` and `rows` | |
| `files.sources` | object | `path` (always `sources.json`), `bytes` and `sha256` | |
| `files.attribution` | object | `path` (always `ATTRIBUTION.md`), `bytes` and `sha256` | |
| `objects` | array | One entry for each data object, in release order | |

`stores.json` is not in the manifest, because stores are built from a published release.

### Objects

| Member | Type | Meaning | Example |
| --- | --- | --- | --- |
| `path` | string | Path from the release directory. Unique | `"country=us/region=wi/jurisdiction=55025/part-0.parquet"` |
| `bytes` | integer | Size of the file | `61521` |
| `sha256` | string | SHA-256 of the file, 64 hexadecimal digits, lower case | `"62f8c675…"` |
| `rows` | integer | Number of parcels, at least 1 | `31` |
| `bbox` | array of 4 numbers | `[xmin, ymin, xmax, ymax]` in degrees: the bounds of the `bbox` column over all rows, not rounded. `xmin` is never greater than `xmax`, so a file with parcels on both sides of the 180th meridian has a box around the globe | `[-87.5, 43.2, -87.494, 43.205]` |
| `country`, `region`, `jurisdiction` | string | The values of the partition, which every row repeats | `"us"`, `"wi"`, `"55025"` |
| `license_class` | string | The [class](source.md#licence-classes) of the file: `open`, `attribution`, `presumed` or `share-alike` | `"open"` |
| `source_ids` | array of strings | The ids in the file's `parcels:sources`, in byte order | `["us-wi-statewide"]` |
| `retrieved` | string | The earliest value of the `retrieved` column | `"2027-01-15"` |
| `roll_year` | integer or null | The latest value of the `roll_year` column. Null when every row is null | `2026` |

**Release order** is the order of `objects`: by directory in byte order with the closing
slash included, then by part number. A reader takes the order of the array and does not
sort. `--offset` and `--max-rows` [count in it](parcel.md#windows).

## `areas.parquet`

The index that finds the objects of an area. It is a plain Parquet file without geometry,
one row for each `country`, `kind`, `code` and `path` with at least one parcel. Every area
kind of [`areas.json`](areas.json) is in it.

| Column | Type | Null | Meaning | Example |
| --- | --- | --- | --- | --- |
| `country` | STRING | no | As in the selector | `us` |
| `kind` | STRING | no | Area kind, as in the selector | `county` |
| `code` | STRING | no | The code, as in the area column | `55025` |
| `name` | STRING | yes | Official name, without the kind where the publisher leaves it out. The same in every row of one area. Null when none is known. Names are not unique | `Dane County` |
| `path` | STRING | no | `path` of a data object of the manifest | `country=us/region=wi/jurisdiction=55025/part-0.parquet` |
| `parcels` | INT64 | no | Number of rows of that object whose area column holds the code | `218857` |
| `bbox` | struct of DOUBLE `xmin`, `ymin`, `xmax`, `ymax` | no | Bounds of the `bbox` column over those rows | `{"xmin": -89.84, "ymin": 42.84, "xmax": -89.0, "ymax": 43.3}` |

- Columns are in this order. "Null: no" is a rule about the data, as in
  [parcel.md](parcel.md#file-format).
- Rows are sorted by `country`, `kind`, `code`, `path`, each in byte order.
- Row groups hold at most 20,480 rows, are compressed with zstd and have statistics on
  `country`, `kind`, `code` and `name`. A census block is an area, so a national index has
  millions of rows. With the statistics a reader fetches only the row groups that can hold a
  code, and a search by name skips the kinds without names.
- The file metadata has `parcels:release` (the release id) and `parcels:release-schema` (the
  version of this layout).

## `sources.json`

`version` and `release` are as in the manifest. `sources` has one entry for each source that
is named by a data object, in byte order of `id`. An entry never names a source that gave
nothing.

| Member | Type | Meaning | Example |
| --- | --- | --- | --- |
| `id` | string | Id of the [source record](source.md) | `"us-wi-statewide"` |
| `role` | string | `geometry` when it is the `source_id` of parcels, `table` when it only adds columns | `"geometry"` |
| `coverage.country`, `coverage.region` | string | From the source record | `"us"`, `"wi"` |
| `coverage.jurisdictions` | array of strings | The jurisdictions whose objects name it, in byte order | `["55025", "55079"]` |
| `license_class` | string | As in `objects` | `"open"` |
| `license_url` | string | The page the terms were read on | `"https://example.org/licence"` |
| `license_text` | string | The terms, word for word. Lines are separated by `\n` | `"There are no use restrictions."` |
| `attribution` | string or null | The credit the source requires, word for word. Never null for the class `attribution` | `"Example Land Office"` |
| `retrieved` | string | UTC date of the fetch | `"2027-01-15"` |
| `roll_year` | integer or null | The roll it carries | `2026` |
| `url` | string | `access.url` of the source record. `{part}` stays as written there. [Without a credential](source.md#urls): the writer refuses one | `"https://example.org/parcels.zip"` |
| `parcels` | integer | For `geometry`, the parcels whose `source_id` it is. For `table`, the parcels in the objects that name it: an upper bound, because not every parcel has a row in the table | `3511148` |

`id`, `license_class`, `license_url`, `attribution`, `retrieved` and `roll_year` equal the
entry in `parcels:sources` of every object that names the source. So a release holds one
retrieval of a source. A source with the protocol `file` has no `url` and is not released.

An optional `boundaries` array holds the union of `parcels:boundaries` from all data objects,
sorted by `id` then `retrieved`. Omit the array when empty. Each entry credits one boundary
file or layer with its `id`, `license_class` (open or attribution), `license_url`, `attribution`,
`retrieved` date and a null `roll_year`. These credits come from the
[boundary catalogue](../pipeline/boundary.py). They are separate from parcel source ids,
licence classes and counts. A replacement release recomputes the union over surviving objects.

## `ATTRIBUTION.md`

`attribution()` in [`release.py`](release.py) writes the file from `sources.json` and the
manifest's `created`. It is the reference, to the byte. The file holds, in this order:

1. The heading, the release id and the date, and the duty to keep the credits.
2. What the data must not be used for, and how to ask for a parcel's removal.
3. A section for each licence class that occurs, in the order `open`, `attribution`,
   `presumed`, `share-alike`, with a sentence that says what the class means.
4. In it a section for each source, in byte order of `id`: credit, licence URL, source URL,
   date of retrieval, roll year, coverage and number of parcels, then the terms word for
   word as a quotation.
5. When present, the boundary sources in array order, with their credit, retrieval date,
   class and licence URL.

## Licences

- **One class for an object.** It is the most restrictive of its sources, in the order
  `open`, `attribution`, `presumed`.
- **Share-alike stays apart.** An object with a `share-alike` source has sources of that
  class only, all with the same `license_url`. Two URLs are two licences. It has one geometry
  source, which is the `source_id` of every row, and lies under `share-alike/<id>/` with the id of
  that source. No other object lies there. A jurisdiction whose sources cannot meet this is not in
  the release.
- `object_class()` in [`release.py`](release.py) gives the class of an object from its
  `parcels:sources`, or refuses them.
- **Restricted sources never appear**, in an object, in `sources.json` or in a store.
- **The importer credits every source of every object it took a parcel from**, table sources
  included. It reads them from the object's `parcels:sources`, so it does not need
  `sources.json`. It prints the credits and stores the source ids, their classes and credits
  with the run. [The same rule](parcel.md#file-metadata) holds for local files.
- A selection can cross classes. The importer then says that some of the parcels are
  share-alike and names their sources. By default the importer keeps them. With `--no-share-alike` it excludes the entire object before counting the window.

## How the importer reads a release

| Step | Request | The run stops, before anything is written, when |
| --- | --- | --- |
| 1 | `latest.json`, unless the release is pinned. At most 64 KiB | It is missing, is not JSON, has an unknown major version, or its `manifest` is not `<release>/manifest.json` |
| 2 | `manifest.json`. At most 64 MiB | It is missing (see [Takedown](#takedown)). Its size or digest differs from `latest.json`. Its `release` is not the one asked for. Its major version is unknown. A path does not match its pattern, occurs twice, disagrees with the share-alike class or names an unlisted source |
| 3 | For `--area` and `--list-areas`, `areas.parquet` | It fails the checks below, or a row that was read names a path that is not in the manifest |
| 4 | The footer of each object that is left after [pruning](#selection) | An object fails the checks below, or its `parcels:schema` or columns do not pass the checks for a local file |
| 5 | The column chunks that the selection needs | During the import: a failed read ends the run with an error, as in any remote import |

**What is verified.** A file that is read whole must have the `bytes` and the `sha256` of its
manifest entry. A file that is read by ranges cannot be checked against its digest. For it:

- The total length that the server states with a range must equal `bytes`.
- The footer must parse, and its number of rows must equal `rows`.
- A data object must have `parcels:profile` `public`, and the `parcels:schema` and the ids in
  `parcels:sources` that the manifest states.
- The class that the rules of [Licences](#licences) give for its `parcels:sources` must be the
  `license_class` of the manifest. An object whose sources they refuse, such as one with a
  `restricted` source, is an error too.
- `areas.parquet` must have the `parcels:release` of the manifest.
- Later ranges must come from the same version of the file, by its `ETag`, as the remote
  reader already requires.

A difference is an error and never a warning or a skipped object: the file is not the one the
manifest describes. A local release is checked in the same way, and the importer may check
the digest of the objects it reads.

### Selection

The manifest and the index only say what need not be read. A parcel is selected by its own
row, by the same tests as in a local file, so the result does not depend on the pruning.

| Selector | Objects to read | Row groups to read | Rows |
| --- | --- | --- | --- |
| `--area` | The paths in the index rows for the selector. Several areas are a union. An object's directory says nothing: a parcel numbered by one county can lie in another | Those whose `bbox` statistics meet a box of these index rows. One box around them all will do | The area column equals the code |
| `--bbox` | Those whose manifest `bbox` meets the box. Shared edges count | Those whose `bbox` statistics meet it | The parcel's bounds meet it |
| `--polygon` | As `--bbox`, with the bounds of the polygon | As `--bbox` | The parcel intersects the polygon |

- With several selectors an object or row group must pass each. With `--area` and a box, an
  object is left out when none of its index rows meets the box.
- `--no-share-alike` leaves out the objects under `share-alike/`, with every selector. The plan
  does not count their parcels.
- An area with no row in the index has no parcel in the release. The run warns and names it.
  When nothing is left to read, the run succeeds with 0 parcels.
- For one area, the sum of `parcels` is the exact number that `--area` selects. For several
  it is an upper bound, because areas can overlap.

### Listing areas

`--list-areas` is a boolean flag. `--area-name <text>` is a string flag that goes with it and
searches by name: `--list-areas --area-name Madison`.

- With no selector it answers from the index alone: for each area its `name` and the sum of
  `parcels`. With `--area`, `--bbox` or `--polygon` it counts the selected parcels, as it does
  for local files, and takes the names from the index.
- `--area-name` keeps the areas whose name contains the text, both in Unicode lower case. It
  chooses none of them. An area without a name never matches. The flag is refused without
  `--list-areas`, and without `--release`, because a file holds no names.
- Kinds are in the order of `areas.json`, which has `us`, then `ca`, then `gb`. Codes of a
  kind are in byte order.
- The output is limited as for local files: it gives the number of areas of each kind, and lists
  the first 500 of each. So a bare `--list-areas` on a national index, with its millions of
  blocks, has a short answer.

### Plan and budgets

`--plan` needs a selector, as an import does. It takes steps 1 to 4 and reads no column data, so
it is cheap and less exact than the plan of local files, which reads the rows. Its
`details.plan` has the fields of [native planning](../../docs/native-planning.md). They cover the
objects and row groups left after pruning. In a plan of a release:

| Field | Meaning |
| --- | --- |
| `release`, `manifestSha256` | The release id, and the digest of its manifest |
| `metadataBytes` | Bytes received for `latest.json`, the manifest, the index and the footers |
| `transferBytes` | Bytes the import would fetch in step 5 |
| `rowUpperBound` | At most this many parcels are selected. The least of: the rows of the row groups left, the sum from the index when `--area` is given, and `--max-rows` when it is |
| `openMemoryBytes` | 2,900 bytes for each of these |
| `unknown` | Also `parcels`, `nodes`, `relationships` and `writeRows`, which the plan then leaves out |

| Budget | Counts | Refuses |
| --- | --- | --- |
| `--max-transfer-bytes` | Every response body of the run, the metadata files and retries included. For a local release, the sizes of the files it opens | Before step 5, when the bytes received and `transferBytes` exceed it. Later, at the read that would exceed it |
| `--max-decoded-bytes` | As for local files. The metadata files do not count | Before step 5, when the uncompressed pages exceed it |
| `--max-features` | The rows sent to the store, as for local files. `rowUpperBound` is never compared with it | At the batch that would exceed it. Refused with `--plan` on a release, which cannot know this number |

### What the run records

The run's `source` is the address of the release directory, `<base>/<release>`. Its details
have the release id and the SHA-256 of the manifest it read. With `--provenance`, each parcel
gets [`releaseId`](parcel.md#provenance). The command includes the source
credits in its JSON details. The stored `GeoImportRun` has no details
property, so the credits travel in its `message`. Preserve this field
when copying the run.

## `stores.json`

The catalogue of prebuilt stores of this release. The importer does not read it. `version`
and `release` are as in the manifest, and `stores` has one entry for each store, in byte
order of `id`. Without the file there are no stores. Unlike the other files it may be
replaced, because a store is tied to the Relate version that wrote it. An archive never
changes. A store built again has other bytes and so another path.

| Member | Type | Meaning | Example |
| --- | --- | --- | --- |
| `id` | string | The area selector with `-` for `/` | `"us-county-55025"` |
| `area` | string | The selector whose parcels it holds | `"us/county/55025"` |
| `path` | string | `stores/relate-<relate_version>/<id>-<digest>.tar.gz`, from the release directory. `<digest>` is the first 12 digits of `sha256`. The archive holds a directory named `<id>`, which is the store, and the file `ATTRIBUTION.md` | `"stores/relate-1.7.0/us-county-55025-9f2c51d07ab3.tar.gz"` |
| `bytes`, `sha256` | integer, string | Size and digest of the archive | |
| `relate_version` | string | The Relate version that wrote it | `"1.7.0"` |
| `parcels` | integer | Number of `Parcel` nodes, from the run record | `218857` |
| `parcels_left_out` | integer | Parcels of the area that the release has under `share-alike/` and the store lacks | `0` |
| `relationships` | object | Number of relationships of each type, from the run records. `{}` when there are none | `{"TOUCHES": 1703952}` |
| `layers` | array | What it holds, a data set each | |
| `layers[].name` | string | Lower-case name | `"buildings"` |
| `layers[].origin` | string | The data set and its version | `"overture 2026-11-18.0"` |
| `layers[].nodes` | integer | Nodes of the layer, from the run record | `91000` |
| `layers[].credits` | array of objects | `id`, `license_class`, `license_url`, `attribution`, `retrieved` and `roll_year` of each source of the layer, with the meaning they have in `sources.json`. In a layer from another data set, `id` is a name for it and `roll_year` is null | |
| `memory_estimate_bytes` | integer | **An estimate** of the memory it takes to open the store: 2,900 bytes for each parcel, or 5,700 when it has `TOUCHES`. Measured on one US state, with no other layer in the store. Layers add to it by an amount that has not been measured | `1247484900` |

**The parcels of a store are never share-alike.** A store leaves out the parcels that lie under
`share-alike/`, and `parcels_left_out` says how many. An area with no other parcels gets no
store. This holds until the publication policy settles the terms of a mixed store.

The parcels layer appends the release's boundary credits after its parcel source credits.
The `ATTRIBUTION.md` of an archive travels with the store. It names the release and the area,
gives `parcels_left_out`, and then, for each layer, its `name`, `origin` and every member of
its `credits`.

Each layer keeps its own terms, and this file states them. It does not say under what licence
the combined store is offered. A store with a layer that is not from this release, such as
Overture buildings under the ODbL, is not published before the publication policy has settled
that.

## Takedown

1. For a [suppression](parcel.md#keys), build a replacement with the remaining
   rows. If none remain, prepare a null pointer instead.
2. For every replacement, upload any new release first, with its manifest
   last. Then update `latest.json` and confirm the pointer at the origin.
   Record the previous release and every earlier edition in `withdrawn`.
3. Retire all these editions and their stores from the origin, manifest
   first. A retry uses the same withdrawal list to finish interrupted deletes.
   A store catalogue update for the current id leaves that edition intact.
4. Purge the host's cache and confirm deletion at controlled mirrors separately.

Neither file says which parcel was suppressed or why. Whoever holds an old copy can find out by
comparing, which no layout prevents.

An importer pinned to a deleted release finds no manifest: status 404, or 403 from a bucket
that hides what is missing. It then reads `<base>/latest.json` for the message alone, writes
nothing and ends with an error:

```text
release 2027.01 was withdrawn from https://data.example.org/parcels. The current release is 2027.01.1
```

- When `withdrawn` does not list the id: `there is no release 2026.07 at <base>. The current
  release is 2027.01.1`. When `latest.json` cannot be read, the second sentence is left out.
- It never reads another release in place of the one asked for.
- When a release is deleted while a run reads it, the run ends with an error. The parcels
  written so far stay. The next run starts again at offset 0 of the new release, because
  ordinals belong to one release.
- A store that was filled earlier keeps the suppressed parcels: an import removes nothing that
  a new release lacks. Documentation tells users to build the store again.

## Publishing

| Item | Rule |
| --- | --- |
| Before the legal review | A release holds only US sources, none of the class `presumed` except the sources that [ADR 0116](../../docs/adr/ADR/0116.md) lists, and `owner_name` is null in every row. Names of organisations, other `presumed` sources and sale prices of the United Kingdom wait for the review. The synthetic fixture shows the whole format and does not keep this rule |
| Order | Data objects, then `areas.parquet`, `sources.json` and `ATTRIBUTION.md`, then `manifest.json`, then `latest.json`. So a reader never sees an address that does not work yet |
| Range requests | The host answers them, and sends a strong `ETag` and no `Content-Encoding` |
| `Cache-Control` | `max-age` of at most 60 seconds on `latest.json` and `stores.json`, and of at most one day on the rest. A longer time would keep a deleted object alive in caches. Not `no-store` or `private`, which turn off the importer's range cache |

Before publishing, the pipeline checks that every file agrees with the others as this page
says. `parcels/tests/test_release_contract.py` makes the same checks on the fixture.

## Versions

The version of this layout is `<major>.<minor>`. It is the `version` of all four JSON files
and does not follow the version of the parcel files.

- A minor version adds optional members, or columns to `areas.parquet`, and nothing else. A
  reader ignores a member or column it does not know.
- Anything else is a major version: a member removed or renamed, a type or meaning changed, a
  new required member, a new licence class, another path layout.
- The importer refuses a `latest.json` or `manifest.json` whose major version it does not know,
  and one without a version. It names the version and asks for a newer `parcel-to-graph`.
- The schema describes one version and refuses unknown members, so that a writer's spelling
  mistake is found. Readers do not validate against it.
