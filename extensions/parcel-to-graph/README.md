# parcel-to-graph

Land parcels from normalised parcel files → `Parcel` nodes in the shape of
[docs/conventions.md](../../docs/conventions.md#parcels). A **parcel** is one piece of land
as a land or tax office records it. A **normalised** file is a GeoParquet file in
[the parcel schema](../../parcels/schema/parcel.md), which gives every source the same
columns, keys and units.

A **release** is a published set of such files with a
[manifest](../../parcels/schema/release.md), a list of them with their sizes and digests.
No public parcel release exists yet. The files and the release in this repository are
[synthetic](../../fixtures/parcels/README.md). For parcels in any other format, use
[`geo-import`](../geo-import/README.md).

```
relate run parcel-to-graph <PATH> [flags] -d <store>
relate run parcel-to-graph --release <ADDRESS> --area <AREA> [flags] -d <store>
```

The [guide](../../docs/parcels.md) goes through an import and three queries.

## Flags

From `package/extension.json`:

| Flag | Kind | Default | Meaning |
| --- | --- | --- | --- |
| `PATH_OR_URL` | positional | — | One normalised GeoParquet file, or a directory laid out as `country=/region=/jurisdiction=/part-<n>.parquet`. A URL is refused: use `--release` |
| `--release` | string | — | Read a [published release](#reading-a-release) by its `https` address, or from a local directory. Needs `--area`, `--bbox` or `--polygon`, except with `--list-areas` |
| `--area` | repeatable | — | Import the parcels that lie in this area: `<country>/<kind>/<code>`, such as `us/county/55025`. Repeats are a union. The [area kinds](../../parcels/schema/parcel.md) are the schema's |
| `--bbox` | string | — | `minLon,minLat,maxLon,maxLat`. Keeps parcels whose bounds meet the box |
| `--polygon` | string | — | WKT, or a file of GeoJSON or WKT polygons, in WGS 84. Keeps parcels that intersect one of them |
| `--no-share-alike` | boolean | `false` | Leave out the files with a share-alike source, whose terms bind what is derived from them. `details.shareAlikeFilesLeftOut` of `--json` counts them. Does not apply to `--list-areas` |
| `--list-areas` | boolean | `false` | Count the selected parcels in each area and write nothing |
| `--area-name` | string | — | With `--list-areas` and `--release`: list the areas whose name contains this text, in any case. It selects none of them |
| `--max-rows` | integer | `0` | Parcels per run. `0` is all of them |
| `--offset` | integer | `0` | The first parcel of this run, counted after the selection. Above 0 with `--release`, the address must name the release |
| `--label` | string | `Parcel` | The node label |
| `--field` | repeatable | — | Keep only these [property groups or columns](#choosing-properties) |
| `--owners` | boolean | `false` | Also write owners, where the file holds a name |
| `--history` | boolean | `false` | Also write the assessment of the roll year |
| `--sales` | boolean | `false` | Also write the last sale |
| `--raw-props` | boolean | `false` | Keep the unmapped source columns as the JSON text `raw`. Only full-profile files hold them |
| `--provenance` | boolean | `false` | Keep the day the source was retrieved, as `retrieved`, and the id of the release, as `releaseId`. Without a release, a stored `releaseId` is removed |
| `--simplify-m` | integer | `0` | Simplify boundaries with this tolerance in metres |
| `--max-vertices` | integer | `50000` | Skip and name a parcel with more vertices than this. `0` is no cap |
| `--plan` | boolean | `false` | Estimate the import and write nothing |
| `--max-transfer-bytes` | integer | `0` | Refuse files that are larger than this together. With `--release`, every byte received counts, retries included |
| `--max-decoded-bytes` | integer | `0` | Refuse to decode more column bytes, or send more row bytes, than this |
| `--max-features` | integer | `0` | Refuse to send more rows than this. Owners, assessments and sales are rows too, and so is the check of a parcel's stored owner links. Refused with `--plan` on a release |
| `--strict` | boolean | `false` | Fail on the first parcel that cannot be read or stored |
| `--json` | boolean | `false` | Print the run summary as one JSON object |

## Reading a release

`--release` takes the address of the directory that holds `latest.json`, or that and a
release id. The first reads the current release. The second **pins** it: the run reads that
release or fails.

```console
$ relate run parcel-to-graph --release https://data.example.org/parcels --list-areas --area-name madison -d ./parcels
$ relate run parcel-to-graph --release https://data.example.org/parcels/2027.01 --area us/county/55025 -d ./parcels
```

`data.example.org` stands for a host. `--release latest` and a bare id such as `2027.01` read
this project's own address, `https://parcels.spatially-relate.org`. Nothing is published there
yet, so both end with an error until the first release. `http` is accepted for this machine only, and an address with a query, a
fragment or a user name is refused. A local directory works in the same way: pass
`./mirror`, or `./2027.01` for one release.

- **What is fetched.** `latest.json` unless the release is pinned, `manifest.json`, the area
  index `areas.parquet` for `--area` and `--list-areas`, the footer of each file that can
  hold a selected parcel, and then the needed columns of the row groups that can. A file of
  at most 256 KiB is fetched whole. No directory is listed and nothing is sent but the
  requests.
- **From where.** Only the host in the address, or this project's for `latest` and a bare id. A redirect is not followed and ends the run,
  so give the address that it leads to. An `http` address on this machine is read directly,
  also when the environment names a proxy.
- **What is checked.** Before anything is written, each file must be the one the manifest
  describes: its size, its number of rows, its profile, its schema version, its sources and
  the licence class they give. A file that is read whole must also have the manifest's
  SHA-256 digest. A difference ends the run.
- **Windows.** A run of the current release that ends early prints a command that names the
  release, so the next window reads the same one.
- **A release that is gone.** If `latest.json` names no current release (`"release": null`),
  an unpinned run stops before fetching any manifest. When a pinned manifest is missing,
  the run consults `latest.json` to say whether that id was withdrawn and which release,
  if any, is current. It does not read another release in its place.
- **`--list-areas`** without a selector answers from the index, with the areas' names, and
  reads no parcel. It lists the first 500 areas of each kind and the number of all.
- **`--plan`** reads no parcel either, so it gives the most there can be: `rowUpperBound`
  parcels, `transferBytes` still to receive, and the memory to open a store of that many.
  Of each data file it fetches the exact footer and nothing else, in two requests, and so
  checks no digest of one. `transferBytes` counts a file of at most 256 KiB whole, without
  its footer, because the import fetches it so.
  It leaves out `parcels`, `nodes`, `relationships` and `writeRows`, which it cannot know.

`details.release` and `details.manifestSha256` of `--json` say what was read. The run record's
`source` is the address of the release. The layout and the checks are in
[the release contract](../../parcels/schema/release.md).

## What it writes

| Shape | When |
| --- | --- |
| `(:Parcel {key, parcelId, country, region, jurisdiction, source, …})` plus `loc`, `geom`, `geomType`, `bbox`, `srid`, and `areaM2` and `perimeterM` for a polygon | Always. A parcel that its source publishes as a point has no area |
| `(:Parcel)-[:OWNED_BY {rank, mailing}]->(:Owner {key, name, kind})` | `--owners`, where the file holds a name. `rank` is 1 or 2 |
| `(:Parcel)-[:HAS_ASSESSMENT]->(:Assessment {key, year, totalValue, …})` | `--history`, where the row has a roll year and a value or a tax |
| `(:Parcel)-[:HAS_SALE]->(:Sale {key, date, year, month, price, currency})` | `--sales`, where the row has the year of a sale |

[The schema](../../parcels/schema/parcel.md) lists every property, the keys and the owner
key's hash. Some of its points matter when you query:

- **A value is not comparable between places.** `valueKind` says whether `totalValue` is a
  market, assessed, taxable or acquisition value. `currency` says in what money.
- **Units of one building can share a footprint.** Such parcels form a *stack*. Filter on
  `stackLead` to count or measure each footprint once, and before you compute adjacency.
- **`jurisdiction` numbers the parcel and an `area…` property says where it lies.** They can
  differ.
- **An owner belongs to one jurisdiction.** The same name in two jurisdictions makes two
  `Owner` nodes, because a shared name does not prove a shared owner.

Indexes: a range index on `key` for each label written, and a point index on `loc`.

## Owners

`ownerKind` is on every parcel with an owner. Names are written only with `--owners`. A file
of the **public** profile names companies and public bodies and leaves a person's name null,
so no `Owner` is written for a person. A file of the **full** profile, which you make
yourself, can hold people's names and mailing addresses. Treat a store made from one as
personal data.

Each run with `--owners` makes the links of the parcels it imports equal to what the file
says: a link to an owner that the file no longer gives is taken away. Only owners this
package wrote are touched. The former `Owner` node stays, with its name, even when no parcel
links to it. Start a new store to remove a name for good.

## Choosing properties

`--field` takes the groups `address`, `use`, `value`, `tax`, `improvements`, `lot`, `sale`,
`owner`, `stack` and `area`, or single columns such as `total_value`. `address` is a group
and a column, and the name means the group. Identity and geometry are always written.
A property that holds money always comes with `currency`.
`--field` does not limit what `--owners`, `--history` and `--sales` write.

A null in the file writes no property. On a second import it removes a value that the first
one wrote. Properties that a run leaves out of its selection stay as they are.

## Selection, windows and re-runs

- `--area` reads the parcel's area code, never the directory names, so a parcel that is
  numbered by one county and lies in another is found where it lies. `--area`, `--bbox` and
  `--polygon` combine: a parcel has to pass each one given.
- `--bbox` and `--polygon` skip the row groups whose box statistics lie outside. A **row
  group** is the part of a Parquet file that can be read on its own. `--area` alone reads
  every row group of a local file; add a box to read less. With `--release` the area index
  narrows it.
- Files are read by path in byte order, parts by number, rows as stored. `--max-rows` and
  `--offset` count the parcels that pass the selection in that order. The run prints the
  command that continues, and the windows together equal one full run.
- Every write merges on the key. Running the same command again changes nothing.
- A parcel of an earlier file that a later file lacks is kept.
- When the store runs out of room the run stops with status `capacity` and prints the
  command that continues, as the other importers do.

## Before you import

```console
$ relate run parcel-to-graph fixtures/parcels/normalised --area us/county/99003 --list-areas -d ./parcels
12 parcels in 9 areas of fixtures/parcels/normalised: us/state/99 (12), us/county/99003 (12), …
$ relate run parcel-to-graph fixtures/parcels/normalised --area us/county/99003 --plan -d ./parcels
estimate: 12 parcels from fixtures/parcels/normalised would be 12 nodes and 0 relationships, …
```

For local files, `--plan` counts the parcels, nodes and relationships a first import would write. It reads
what the import reads and leaves out the same parcels.

`details.plan.writeRows` of `--json` is the number of rows the import would send to this
store, so it is a value to give `--max-features`. When the store already holds owner links,
`--owners` sends one more row for each parcel, to take former links away, and the plan
counts them. Plan against the store you will import into.

The plan also estimates the memory it takes to open the store, at 2.9 GB per million parcels. That figure
was measured on one US state without owners, assessments, sales or adjacency. A store with
parcel adjacency took about twice as much.

## What it refuses and what it skips

- It reads the footer of every file before it writes anything. It refuses a file with no
  `parcels:schema` metadata, one of an unknown major version, one that lacks a required
  column and one whose geometry is not WGS 84. An unknown column is ignored with a warning.
- A row whose geometry is missing or does not decode, or a parcel over `--max-vertices`, is
  skipped, counted in `skipped` and named in the warnings. `--strict` makes the first one fatal. A
  boundary is never simplified unless you pass `--simplify-m`, and neighbours that were
  simplified can stop touching.
- It refuses a label that holds features in a [local frame](../../docs/conventions.md#local-frames).

The run's message, which the store keeps, names every source of each file that a written parcel
came from, with its licence class and the credit it requires. That includes sources that gave
only owners or values. `details.sources` of `--json` has the whole records. Both keep the credit
word for word, with any address in it. When some of the parcels are share-alike and others are
not, a warning says so and names their sources.

See [ADR 0083](../../docs/adr/ADR/0083.md) for the reasons behind the defaults.
