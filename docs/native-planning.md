# Plan an Overture import with Relate

With `overture-to-graph` installed, run this command from the checkout
root. It uses synthetic data and leaves the graph and run history unchanged.

```sh
relate run overture-to-graph fixtures/overture/transportation \
  --theme transportation --bbox '-122.6805,45.5185,-122.6775,45.5195' \
  --plan --json -d ./demo
```

Inspect `details.plan.files`. The selected road segments extend beyond
the requested box. The second file's `bbox` covers the full segments so
the importer can find all four connectors, including the two outside the
box. Run `python3 examples/plan_overture.py` to compare the plan and a
bounded import in a temporary database.

To import into your own database, omit `--plan` and set one or more
limits. This command writes three selected segments as directed arcs
and creates junctions at their ends.

```sh
relate run overture-to-graph fixtures/overture/transportation \
  --theme transportation --bbox '-122.6805,45.5185,-122.6775,45.5195' \
  --max-transfer-bytes 65536 --max-decoded-bytes 1048576 \
  --max-features 100 --json -d ./demo
```

Read `details.execution` for the bounded run and `rowsSent` for the
confirmed graph rows. The command builds a fresh plan before writing,
so changes in the source, schema and filters are evaluated again. For
`--release latest`, use the returned `details.release` as the explicit
release ID on the next call. The plan reserves no bytes. Each invocation
gets its own allowance.

## Reading a plan

| Field | Meaning |
| --- | --- |
| `files` | Source names, selected property columns, clips and candidate row groups. Geometry and primary IDs are included automatically. A null projection selects all properties. |
| `uploadBytes` | Total size of selected local files. Local GeoJSON has an unknown row count. |
| `metadataBytes` | HTTP response bytes spent on release discovery, index, listings and footer reads. A small object may fit in its suffix. |
| `projectedBytes` | Compressed Parquet column lengths for the selected groups, including any ranges already fetched with the footer. |
| `transferBytes` | Planned HTTP ranges outside the suffix, including merged gaps, before optional cache hits. |
| `uncompressedBytes` | Uncompressed selected Parquet pages declared by the footers, plus any whole GeoJSON document sizes. |
| `rowUpperBound` | Candidate source rows before exact filtering, summed across all inputs. Null indicates an unknown count. |
| `networkBytes`, `reusedBytes` | Actual HTTP body bytes consumed and verified bytes reused by this invocation. |
| `indexes`, `indexBytes` | [Release index](native-imports.md) decisions and HTTP body cost. |
| `unknown` | Costs that cannot be determined upfront, including peak heap, graph rows and their encoded size. |

A remote request needs a clip and usable GeoParquet bounding-box columns.
A windowed transportation plan can download the selected segment data to
determine the connector extent. This data is already in `transferBytes`.
Use `metadataBytes + transferBytes` to estimate a fresh HTTP read before
retries or [disk cache hits](native-cache.md). The 192 MiB combined
projected-column safeguard applies to the planned transportation and
divisions inputs, including both directories.

A plan of a parcel release, `parcel-to-graph --release … --plan`, has these
fields and also `release`, `manifestSha256` and `openMemoryBytes`. It reads no
column, and its `rowUpperBound` already takes the area index and `--max-rows`
into account. It refuses `--max-features`, which it cannot check.

## Limits and retries

Each flag takes a nonnegative integer. Zero leaves that limit unset.
With no planning or limit flags, the CLI uses its normal streaming importer.

* `--max-transfer-bytes` caps total local input sizes and caps remote
  response bodies including metadata and retries. Known oversized
  projections fail before fetching those data ranges.
* `--max-decoded-bytes` checks local input size, projected uncompressed
  pages and cumulative encoded graph batches independently.
* `--max-features` caps submitted graph rows, including generated arcs,
  junctions and relationships. This count can exceed `rowUpperBound`.
  Use `--max-rows` and `--offset` to window selected source features.

A rejected batch is never submitted. A failed import can have earlier
committed batches and a failed run record. Inspect the error for confirmed
rows and network bytes. Replay a smaller window against the same pinned
release. A failed `--plan` writes no record. The JSON file report is
limited to 768 KiB. Narrow the selection if it grows beyond this size.

## MCP and browser

Start the [MCP adapter](../mcp/README.md) with a local source alias.

```sh
python3 mcp/server.py --database ./demo --source roads=fixtures/overture/transportation
```

Call the `overture-to-graph` tool with these arguments. The adapter plans
by default. To enable an actual import, the server operator must enable
`--allow-writes` and the tool call must explicitly set `plan` to false.

```json
{"source":"roads","theme":"transportation","bbox":"-122.6805,45.5185,-122.6775,45.5195","max-transfer-bytes":65536}
```

The [browser API](browser-imports.md) exposes `store.plan` and passes
execution limits in the options object. The [offline native tests](../tests/e2e/tests/native_planning.rs)
cover local and HTTP inputs, exact budgets and one-byte refusals.
