# Native regional imports

For offline DuckDB Spatial preparation, partition ownership and separate
geometry and routing margins, see [two adjacent regions](../examples/interop/region/README.md).

## Overture release index

Use a pinned public Overture release with a bounding box or an exact
WGS84 polygon. This example reads public data over the network and
imports matching buildings into the named database.

```sh
relate run overture-to-graph -d demo --theme buildings \
  --release 2026-12-16.0 --bbox -122.68,45.52,-122.67,45.53 --json
```

To use a [corridor](native-geometry.md#use-the-corridor-as-a-bounded-import)
pass its MultiPolygon in `--polygon`. The envelope controls pruning and
the final geometry test still checks the actual polygon. To use
`--release latest`, read `details.release` from the first run and pass
that ID on subsequent windows. The importer resolves `latest` once per
invocation.

For a clipped public release directory of the form
`s3://overturemaps-us-west-2/release/<id>/theme=<theme>/type=<type>/`,
the reader tries
`https://stac.overturemaps.org/<id>/collections.parquet` first. Only
AWS objects in the requested release and type enter the candidate list.
Disjoint known files receive no footer or data requests. Assets with
unknown extents and assets touching the selection boundary stay in
sorted key order. An entirely disjoint collection is a valid empty result.
Each pass selects against its own extent, including the expanded area
needed to find connectors outside the original box. Split a query that
crosses the antimeridian into two boxes and deduplicate by key.

The native reader retains at most two parsed indexes per process.
Index responses are limited to 8 MiB, 50,000 rows and 64 MiB of declared
uncompressed row groups. Missing collections, unreadable indexes,
unexpected assets and unsupported schemas fall back to listing the same
prefix, bounded at 32 pages per release listing. Cancellation and
transfer limits stop the operation. They never trigger a fresh listing.

Inspect `details.reader.indexes` for `prefix`, `candidates` and
`skippedFooters`, or a `fallback` reason. `indexBytes` counts index
response bytes within `bytesFetched`. For multi-type imports inspect
each member of `details.readersByType`. Transportation reports
`details.reader.segments` and `details.reader.connectors`.
The [offline STAC fixture](../fixtures/overture/collections.parquet)
exercises the same [selection rules](browser-imports.md) in the native
reader and browser.

## Refresh an offline edition

[Replay normalized OSM changes or compare complete Overture selections](../examples/interop/updates/README.md)
before activating a replacement. The example tests deletions, split roads,
changed restrictions and rollback in independent regional stores.

## Plan an import and set limits

Use `--plan --json` with `geo-import`, `osm-to-graph`, `gtfs-to-graph`,
`overture-to-graph` or `parcel-to-graph`. Read `details.plan` before running the same selection
without `--plan`. Planning leaves no graph data or run record. Reapply
all limits on the actual import. Each command checks the source afresh,
so use immutable inputs and a pinned release for the whole job.

```sh
relate run geo-import examples/roadside/public/sections.geojson -d demo \
  --label Section --key section --plan --max-transfer-bytes 65536 --json
relate run geo-import examples/roadside/public/sections.geojson -d demo \
  --label Section --key section --max-transfer-bytes 65536 \
  --max-decoded-bytes 1048576 --max-features 20 --json
```

| Flag | Native accounting |
| --- | --- |
| `--max-transfer-bytes` | Local source sizes, including Shapefile sidecars, or HTTP response body bytes. |
| `--max-decoded-bytes` | Local file sizes, selected uncompressed Overture pages when known and cumulative serialized graph batch bytes. Each measure has its own check against the same limit. |
| `--max-features` | Cumulative submitted rows including generated links and arcs. A refused batch never starts. Earlier confirmed batches may have committed. |

Zero disables a limit. Negative values fail. For source windows continue
to use the package's ordinary offset and window flags. A row budget may
stop an import in the middle of its input window. It cannot serve as the
next source offset. Reissue that window with a larger allowance or a
smaller selection.

Local upload plans size the files without decoding their contents. They
include all top-level text tables in an unpacked GTFS feed. A generic
remote `geo-import --plan` does no network I/O and lists the unmeasured
costs in `unknown`. Generic remote execution applies the response body
and graph batch limits. A compressed file size cannot predict expanded
heap usage. For projected column costs and multi-pass dependencies use
[Overture planning](native-planning.md). For retries see
[range reuse](native-cache.md).

## Observe and cancel a native operation

Use a private directory and two fresh paths for each job. In a shell
with a running import, create the stop file to request cancellation.

```sh
job=$(mktemp -d)
RELATE_GEO_PROGRESS_FILE="$job/events.jsonl" RELATE_GEO_CANCEL_FILE="$job/stop" \
  relate run geo-import examples/roadside/public/sections.geojson \
  --label Section --key section --json -d demo &
pid=$!
# For a long-running job, request cancellation with touch "$job/stop"
wait "$pid"
cat "$job/events.jsonl"
```

Progress is opt-in. The command creates the event file exclusively and
emits newline-delimited JSON. Events include `operationId`, `tool`, `phase`,
`unit`, `completed`, `rowsSent` and `rowBytes`. Intermediate events are
throttled to ten per second. A terminal event includes the phase counts
and `nextOffset` if the command has established a continuation. Paths,
flags and track coordinates stay out of the event stream.

Cancellation is cooperative. A stop file present at startup prevents
execution. Later checks occur between host requests, during routing search
and HTTP retries, and before reporting success. A synchronous decoder,
in-flight host request or terrain kernel can finish its current call
first. Cancellation exits unsuccessfully. For a writing operation, inspect
confirmed counts and the latest completed window before retrying. The
per-batch policy preserves earlier writes. A failed writing run can
record a failed `GeoImportRun`. A read-only command never does.

The [MCP server](../mcp/README.md) manages these paths per call. The
[browser API](browser-imports.md) accepts `signal`, `onProgress` and
`limits` through its execution options.

## Service collections

Use the [offline service collection replay](../examples/interop/collections/README.md)
to validate projected OGC Features and ArcGIS pages before starting a replacement.
