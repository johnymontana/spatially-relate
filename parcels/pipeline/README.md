# Run the parcel pipeline

The pipeline turns an upstream parcel file into the files that
[`parcel.md`](../schema/parcel.md) describes. It runs on your machine and needs Python 3.11
or newer and GDAL 3.8 or newer (`ogr2ogr` and `ogrinfo` on your path).

## Run the fixture source

From the repository root:

```sh
pip install -r parcels/requirements.txt
python3 -m parcels.pipeline run fixtures/parcels/sources/us/zz/parcels.json \
  --work /tmp/parcels --blocks fixtures/parcels/raw/blocks.gpkg
```

The command prints one JSON report. `"ok": true` means that the output keeps the contract.
The fixture has 17 features and 12 of them become parcels. The report says why each of the
others was dropped. The tax roll beside the record joins without being named, because its
record says `"joins": "us-zz-raw-parcels"`.

The work directory then holds:

| Path | Contents |
| --- | --- |
| `normalised/` | The public profile, one file per jurisdiction |
| `full/` | The full profile, with the names of people. Do not publish it |
| `records/<source id>.json` | The source records as `conform` read them |
| `reports/<stage>.json` | The counts and warnings of each stage |
| `raw/<source id>/` | What `fetch` downloaded, and `state.json` with its date, validators and SHA-256 |
| `conformed/`, `stamped/` | Files between stages, with the names of people |

## Stages

Each stage also runs alone: `python3 -m parcels.pipeline <stage> ... --work <dir>`. Add
`--help` for its options.

| Stage | What it does |
| --- | --- |
| `probe <record>` | Asks whether the source can be reached and whether it changed since the last fetch. `changed` is null when the source gives nothing to compare |
| `fetch <record>` | Downloads what changed, and goes on with a download that was cut off. It pages an ArcGIS layer by object id. It waits `--delay` seconds between requests |
| `conform <record>` | Converts with GDAL, maps the columns, joins the tables, drops and numbers rows by the steps of [`parcel.md`](../schema/parcel.md#keys), classifies owners and finds stacks |
| `stamp <record> --blocks <file>` | Finds the block of each parcel's interior point and writes the area codes that follow from it |
| `write <record>` | Writes both profiles: sorted, partitioned GeoParquet. A jurisdiction whose licences may not share a public file gets none, and the report says why |
| `suppress` | Takes the parcels of a private list out of both profiles |
| `check` | Tests the whole output against the contract. Exit status 1 when a rule is broken |
| `run <record>` | All of the above in this order |

`run` stops there. A release is made on purpose, with the stages of
[Release](#release).

`probe` and `fetch` take one record. Run them for each table record too, or use `run`, which
does.

## Check for sensitive text

Run `check --work <dir>` with both profiles. For a separate public tree
use `check <public-tree> --full <full-tree> --work <dir>`. The checker
compares public text with the private names and checks that each value
was present in the matching full row. It also reads the private decisions
in `privacy/` beside `full/`. These retain a fingerprint of each affected
key and the fields to withhold, so a losing join row still protects a
parcel after suppression. Keep this directory private too.

`withoutFullProfile`, `withoutPrivacyDecisions` and `notChecked` describe
missing evidence. A standalone file still gets the shape, role, use and
owner checks that its own columns allow. Reports count faults without
printing keys. Re-run conform on older work directories before writing.

## Source selection and downloads

By default, the pipeline joins the active, automatic tables beside a geometry
record. Use `--table RECORD` once per desired table, including any `via`
lookup it needs, to replace that list. A recipe with `manual: true` is opt-in.
Use `--no-tables` for geometry-only diagnostics with `conform` or `run`.
Do not release a diagnostic run that omits tables with redactions.
Each table reports `parcelsWithoutRow`. The total `parcelsWithoutTableRow`
counts distinct parcels matched by none of the requested tables.

For an English or Welsh [INSPIRE harvest](../sources/README.md#united-kingdom),
`inspireDuplicates` counts rows discarded from other authorities for identical
ID and footprint pairs. `inspireConflictingIds` counts IDs with multiple
footprints. Inspect the `conflict` flags in
[`parcels:inspire`](../schema/parcel.md#keys) before computing totals.
Run all authorities of one region together so the pipeline can record every
removal alias. A release takes at most one work directory per regional
INSPIRE source. Rebuild older local INSPIRE files before use. The release
gate stays in force.

A fetch shares unchanged bytes for identical download URLs within a work
directory. Cookies live only for one client session. A metadata request
that gets 404 on HEAD tries a ranged GET. A refusal ends the request.
For a record with `access.year`, `probe` reports `nextVintage` separately
when the next year gives a different URL. Inspect a new vintage before
changing the year. See the [record contract](../schema/source.md#joins)
for per-part settings and indirect joins.

## Files that cannot be read

GDAL opens a download only as the `access.format` of its record, and a GeoPackage with a
virtual table of SpatiaLite is refused. Otherwise the content of a download could make GDAL
read another file of your machine.

These stop a run: an `access.where` that fails or names an unknown field, a JSON file beside
the record that does not parse, and a join field with a value that cannot be read. Each of
them could hide a table row that withholds a name. An `access.where` that matches no row is a
warning.

The text of a `csv` or a shapefile is decoded with the record's `access.encoding`. Without it
a `csv` is UTF-8, and a shapefile has the encoding that its `.cpg` file or `.dbf` header names,
or UTF-8. A named encoding that is not known stops the run and asks for `access.encoding`.

Any other value whose text cannot be decoded, or that is a list or an object, becomes null and
is counted as `unreadableValues`. In an owner field it withholds the owner.

A record whose URL carries a user name, a password, a token or a key is refused before
anything is requested. The message says which field it is and does not repeat the URL.

## Prepare boundaries for a region

Prepare once for each region that supplies parcels. This stage runs separately from `run`.
Use a work directory outside the repository. The same directory holds several regions,
prepared one at a time.

```sh
python3 -m parcels.pipeline areas us wi --work /work/boundaries
```

Read `reports/areas.json` after each run. Pass the strings of `stampOptions` as separate
arguments to `stamp` or `run` for each source of that region. For example, after `conform`:

```sh
a=/work/boundaries/areas/us/wi
python3 -m parcels.pipeline stamp "$record" --work "$work" --blocks "$a/blocks.parquet" \
  --assign "place=$a/assign.csv,block,place" --assign "zcta=$a/assign.csv,block,zcta"
```

Each `areas/<country>/<region>/` holds WGS 84 GeoParquet with polygon and row group bounds,
`assign.csv` with one row per block, `names.csv` and `sources.json`. The last gives the
upstream URLs, terms, retrieval dates and SHA-256 digests. The report's `areaNames` is the
combined `areas/area-names.csv` for `release --area-names`. The prepared layers carry the
boundary credits into the stamped files and both profiles. Confirm all terms before publication.

- `us` takes a two-letter state code. TIGER/Line 2020 blocks join to the place assignment
  and ZCTA relationship files. State, county and place code lists and the ZCTA to tract
  file supply names. The national block relationship file is read in byte ranges. Its
  cached digest covers the rows retained for the state. A build stops on a changed file,
  mismatched assignment coverage or a different set of ZCTAs.
- `ca` takes a two-letter province or territory code. Statistics Canada's 2021 digital
  boundaries supply dissemination blocks, subdivisions, tracts where present and the
  separate forward sortation area layer. The latter gives a census approximation of the FSA.
- `gb` takes `eng`, `wls` or `sct`. ONS 2021 output areas and lookups cover England and
  Wales. Scotland uses NRS 2022 output areas and zones. The district, country and English
  region lookups are from April 2023, the ward polygons from May 2023. Postcode districts
  stay null. No output area layer is configured for Northern Ireland.

The stage uses the transport, delay and raw cache of `fetch`. On ArcGIS layers without an
edit date it warns when reusing a cached copy with the same row count. For a local copy
of an official file, repeat `--file` with the boundary id and path, for example
`--file us-census-blocks-wi=/data/blocks.zip`. Its modification date supplies the retrieval
date. ArcGIS layers require the service. Keep the raw cache for another run.

In a Wisconsin trial the 203,059 blocks included 100,060 with a place (49.28%) and
202,224 with a ZCTA. With six downloaded inputs supplied locally and the ZCTA ranges
cached, the build took 113.49 seconds and peaked at 1,326,652 KiB resident memory.

## Area codes beyond the block

The block gives the codes that are a prefix of its own. The others need a file each. Without
one the column stays null and the report says so.

```sh
python3 -m parcels.pipeline stamp <record> --work <dir> --blocks tabblock20.zip \
  --assign place=BlockAssign_INCPLACE_CDP.txt,BLOCKID,PLACEFP \
  --assign zcta=tab20_zcta520_tabblock20.txt,GEOID_TABBLOCK_20,GEOID_ZCTA5_20
```

`--area-layer fsa=<file>,<field>` and `--area-layer ward=<file>,<field>` name a boundary
layer for the two kinds that blocks do not nest in. `area_postcode_district` is not written
yet: it needs the address points inside each parcel.

## Suppression list

The list is a CSV file with a header and a column `key`, `owner_hash` or both. A key removes
every parcel of its number: `us/55025/X` and `us/55025/X#3` both remove `X`, `X#2` and all
the others, because a suffix can move from one release to the next. An owner hash removes
the parcels that name the owner. It is the [owner key](../schema/parcel.md#owner-key) or the
16 digits at its end, and needs the full profile, which has the names.

Give its path with `--list` or in `PARCELS_SUPPRESSION_LIST`. Keep it outside the
repository, because it identifies the people it protects. The stage refuses a list inside
the repository, and no report repeats an entry. Without a list the stage changes nothing and
says so. If a list was given and the stage fails, it removes `normalised/`. `run` reads the
list before it fetches anything. After `suppress` has run, `write` needs a new `conform`, and
`suppress` must follow again.

## Release

A release is a directory of public files with an index, in the form of
[`release.md`](../schema/release.md). A **base** is the directory that holds `latest.json` and
the releases.

| Stage | What it does |
| --- | --- |
| `release <work>... --base <dir>` | Writes the next release from the `normalised/` of one or more work directories, and points `latest.json` at it. It reads the result back and compares every number and digest with the data before it gives the directory its name |
| `store --release <dir or URL> --area <selector> --out <dir>` | Builds one prebuilt store with the installed extensions |
| `stores <dir> --base <dir>` | Checks archives and updates the catalogue, `stores.json`. Keeps stores for other areas |
| `publish --base <dir>` | Copies the release that `latest.json` names to a bucket, with its stores |
| `withdraw --base <dir> --list <file>` | Replaces the published release by one without the listed parcels and deletes those that hold one |

Each also takes `--work <dir>` for its report and its temporary files.

```sh
python3 -m parcels.pipeline release /work/us-wi /work/us-ct --base /releases \
  --work /work/release --list /private/suppressed.csv --area-names names.csv
```

The id is the month of `--created`, which is today without the flag, with the first suffix that
sorts after the current release and every withdrawn one. They come from the `latest.json` of the
base. Give the published one with `--replaces <path or URL>` when the base does not have it.
`publish` refuses a release that forgets a withdrawn id or goes back.

`--area-names` is a csv with the columns `area` and `name`, such as
`us/county/55025,Dane County`. Areas not in it have no name.

These stop the stage: a source whose licence nobody has reviewed, a source with the protocol
`file`, two retrievals of one source, one jurisdiction from two inputs, and, when a suppression
list is given, a work directory it was not applied to or that still holds a listed parcel. For
owner hashes the stage reads the names in `full/` of the work directory, and stops when it is
not there.

### What waits for the legal review

By default a release holds US sources with an explicit licence, and `owner_name` is null in every
row. The stage refuses anything else and names it. It leaves nothing out in silence, except the
names, which it counts as `organisationNamesWithheld`. Each flag lifts one part:

| Flag | Then the release may hold |
| --- | --- |
| `--allow-countries ca,gb` | Sources of these countries |
| `--allow-presumed` | Sources of the class `presumed` |
| `--publish-organisation-names` | The names of governments and companies that the owner rule lets through |
| `--allow-uk-sale-prices` | `last_sale_price` in parcels of `gb` |
| `--allow-other-layers` (of `stores`) | Stores with a layer that is not from the release |

The release workflow gives `--allow-presumed`, and no other flag, when a harvest holds a source in
`PRESUMED_CLEARED` of [`operations.py`](../operations.py). The harvest refuses every other
`presumed` source. [ADR 0116](../../docs/adr/ADR/0116.md) names the sources and says how to add one.

The stage report lists the flags given under `gate.lifted`. The release itself has no place for
them.

### Publish

Install the client with `pip install -r parcels/requirements-publish.txt`. The settings come from
these variables and from no flag or file:

| Variable | Contents |
| --- | --- |
| `PARCELS_S3_ENDPOINT` | The S3 endpoint, an `https` URL |
| `PARCELS_S3_BUCKET` | The bucket. The base is its root, so it holds releases and nothing else |
| `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` | A key that may read, write, list and delete in this bucket |
| `PARCELS_PUBLIC_BASE` | The public address of the bucket's root, an `https` URL |

When one is missing or blank, `publish` does nothing, says which, and exits with 0.

`latest.json` goes last. Before that the stage reads the manifest and the start of one data object
from the public address, and stops when the address does not answer range requests or sends no
strong `ETag`. To go on after a stop, run the stage again: a file that is there already, with the
same size and SHA-256, is not sent twice.

### Take a parcel down

```sh
python3 -m parcels.pipeline withdraw --base /releases --work /work/withdraw \
  --list /private/suppressed.csv --full /work/us-wi
```

`--full` is a work directory with the full profile of the same harvest. A list with owner hashes
needs one for every jurisdiction it can apply to, because a release has no names of people.

1. The stage takes the release that the bucket names and downloads it when the base lacks it.
2. It replaces the current release without the listed parcels. When no rows
   remain, it writes a pointer with a null release and no manifest fields.
   Readers stop there. The next harvest allocates a fresh release id.
3. Every replacement, including a routine publication, retires the earlier
   editions and their stores at the origin. The stage checks the pointer
   before deleting anything from the previous release. The list of withdrawn
   ids lets a retry finish a partial deletion without a new upload.

A legacy origin can still hold earlier editions. Until the first replacement,
withdrawal checks them for listed keys and current matches. It cannot find
historical owners from public data alone. Resolve those keys privately.

Run it again after a stop. It fails when a variable is missing, so that a takedown which did
nothing does not look done. It cannot clear the host's cache, reach a mirror or build the stores
anew, and its report says so. Put the entry on the list that `suppress` reads as well, or the next
harvest brings the parcel back.

### Build a county store

Use the same Relate version that will open the database. The commands below
build a store locally from the synthetic release. On Linux or macOS, run them
from the repository root with Relate 1.7.0 on `PATH` or in `RELATE_BIN`.

```sh
cargo build --release -p parcel-to-graph -p geo-enrich
python3 -m parcels.pipeline store --work /tmp/build-county \
  --release fixtures/parcels/release --area us/county/99001 \
  --binaries target/release --out /tmp/archives
```

With `--binaries`, the builder installs only the extensions it needs in a temporary
configuration. Without it, install those extensions first. The stage writes
`us-county-99001.tar.gz` with the database and `ATTRIBUTION.md`, plus a separate
`us-county-99001.json` for [the catalogue](#describe-the-stores). The archive
contains the 31 eligible parcels. One parcel of the county has share-alike
terms and stays out. An area with only share-alike parcels gets no archive.

- **Release address.** Pass a local directory or HTTPS base, with or without a
  release id. The builder resolves the id once and checks the same manifest
  digest at planning and import. It reads the manifest, area index and source
  table, then lets the importer read the selected objects. As for the manifest,
  the limit for the source table is 64 MiB. A store records the
  release address. Keep stores built from local paths private. Use a public
  HTTPS release address for a distributable archive.
- **Area.** Select a US county or place, a Canadian census subdivision, or a
  British local authority district or ward. The area column determines membership.
  A place spanning counties includes the whole place.
- **Size.** The builder refuses a plan exceeding 75% of machine memory or 12 GB,
  whichever is smaller. Use `--max-memory` in decimal GB for a smaller budget.
  The estimate uses 5,700 bytes per parcel with adjacency and 2,900 without.
  For a large county, try a suggested place code. Suggestions use shared files
  and do not guarantee that the place lies inside the county.
- **Adjacency.** By default `geo-enrich` writes `TOUCHES` with `sharedBoundaryM`.
  Both ends must be polygon stack leads. Look up a unit's `stackId` to find its
  lead. Pass `--no-adjacency` to omit these links.
- **Optional layers.** For local study only, also build `overture-to-graph`.
  Add `--buildings`, `--addresses` or both. Each layer covers the eligible
  parcels' bounding box and links features within a parcel to its stack lead.
  Use `--overture-release` to pin the Overture version. Both layers use the same
  version even with `latest`. Both cost extra memory beyond the estimate.
  Their credits travel in the report and archive. Check the underlying source
  licences before any further use. Publication awaits the legal review.
- **Measurements.** `reports/store.json` records the elapsed milliseconds,
  host counts, omitted parcels, store and archive sizes, and peak resident bytes
  of a fresh process reopening the database. It compares the stored parcel and
  relationship counts with the host summaries before making an archive.
  It also reports each extension's elapsed time and peak process memory.

### Describe the stores

The [protected workflow](../../docs/parcel-operations.md) accepts up to 200
areas per dispatch. It verifies and retains previously catalogued archives
of the current release, including credits and share-alike omissions. It
checks every new upload by reading it back before switching the catalogue.
It does not change the release pointer. Keep a single writer and inspect
the origin before retrying an interrupted batch.

`stores` reads a directory with two files for each store. `us-county-55025.tar.gz` holds the
directory `us-county-55025` and `ATTRIBUTION.md`. `us-county-55025.json` holds what the builder
counted:

```json
{
  "release": "2027.01",
  "area": "us/county/55025",
  "relate_version": "1.7.0",
  "parcels": 218857,
  "relationships": {"TOUCHES": 1703952},
  "layers": []
}
```

`layers` has the layers beside the parcels, each in the form of
[`stores.json`](../schema/release.md#storesjson). The stage adds the layer `parcels` with its
credits, the parcels left out because their terms are share-alike, and the memory estimate. It
refuses an archive whose `ATTRIBUTION.md` lacks one of the credits.

## Site catalogue

The [parcel catalogue](../../docs/parcel-catalogue.md) lists published files
and stores. With nothing published, reproduce the page from the repository root
with `python3 -m parcels.catalogue`. To preview the [synthetic release](../../fixtures/parcels/README.md)
without downloading anything, run

```sh
python3 -m parcels.catalogue --mirror fixtures/parcels/release \
    --public-base https://data.example.org/parcels
```

After an approved publication, store change or withdrawal, take a fresh local
copy of the public `latest.json`, the manifest if it names one and that release's
`stores.json` if present. Preserve their relative paths. Run the same command
with that directory and the approved HTTPS base. Check the output against the
published files before replacing `docs/parcel-catalogue.md`. Update the release
status in the import guide, source matrix and attribution generator together.
The renderer checks the manifest digest and metadata, and never opens a parcel
file or tests whether an archive is available. The publish checks cover those.

## Memory

Rows are streamed, and each jurisdiction is joined and sorted on its own. `--memory` is what
DuckDB may hold before it uses the disk (4GB by default), and `--threads` how many threads it
uses. To measure a synthetic source of any size:

```sh
python3 parcels/tests/synthetic.py /tmp/synthetic --rows 300000
```
