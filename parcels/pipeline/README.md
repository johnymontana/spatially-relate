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

`probe` and `fetch` take one record. Run them for each table record too, or use `run`, which
does.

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

## Memory

Rows are streamed, and each jurisdiction is joined and sorted on its own. `--memory` is what
DuckDB may hold before it uses the disk (4GB by default), and `--threads` how many threads it
uses. To measure a synthetic source of any size:

```sh
python3 parcels/tests/synthetic.py /tmp/synthetic --rows 300000
```
