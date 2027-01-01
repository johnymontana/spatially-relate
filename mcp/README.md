# Run the spatial tools over MCP

Relate 1.7 has two different uses for MCP. A command extension is a client of
the Relate host. The normal [Relate MCP endpoint](../docs/recipes/mcp-agent.md)
offers schema and Cypher tools to an agent. It does not expose installed
commands. This local stdio server lets an MCP client invoke the spatial
commands through `relate run`. Only Relate opens the graph.

## Start a read-only session

Use Python 3.10 or newer with its standard library, the matching checkout
and [installed native extensions](../README.md#quick-start). The server reads
flag types from this checkout. Put `relate` on the server's PATH or set
`RELATE_BIN`. For example, configure a desktop MCP client with absolute paths.

```json
{
  "mcpServers": {
    "spatially-relate": {
      "command": "python3",
      "args": ["/path/to/spatially-relate/mcp/server.py", "--database", "/path/to/roadside"]
    }
  }
}
```

From the 0.5.0 release on, you can run the same server without a checkout once
the [package](PYPI.md) is on PyPI. Set `"command": "uvx"` and
`"args": ["spatially-relate-mcp", "--database", "/path/to/roadside"]`.
Use the version that matches the installed extensions.

Use a trusted local client. It can read the configured graph and any
sources you expose. The server serializes commands to one store. Avoid
concurrent writers, including a separate Relate server holding that store.
The host can initialize a missing database. Read-only tools make no graph
changes and leave no `GeoImportRun`, including on invalid requests.

| MCP tool | Arguments |
| --- | --- |
| [geo-analyze](../extensions/geo-analyze/README.md) | `operation` and a JSON object in `request`. Covers [geometry derivatives](../docs/derivatives.md), lines, encounters, crossings, feature pages and grid analysis. |
| [geo-route](../docs/native-routing.md) | `mode` of `waypoints`, `alternatives`, `match-track` or [`access`](../docs/recipes/entrances.md), a `request` object and optional network, snapping and cost flags. |
| [geo-describe](../extensions/geo-describe/README.md) | Optional `label`, `field` list, `rel-type`, `length-weighted`, `inferred-field` or `runs`. |
| [geo-enrich](../docs/recipes/derived-evidence.md) | `from` and `to` with optional match thresholds, distance, extent and cursor. The default predicate is `match`. Writing predicates require `--allow-writes`. |
| geo-inspect | Select a configured local `source`. |
| geo-import, osm-to-graph, gtfs-to-graph, overture-to-graph, parcel-to-graph | Select a configured `source` and supply command flags. Each defaults to a read-only plan. Execution requires `--allow-writes` **and** `"plan": false`. |

Use `tools/list` for the exact schema for this session. Use CLI names
without leading dashes, arrays for repeatable flags, and JSON booleans for
switches. Pass a JSON string for CLI fields such as `scope`, `facts` or
`polygon`. The server sets `--json`. It rejects arbitrary paths, command
names, database overrides, raw query predicates and output files. Use the
CLI directly for file exports. A track can contain GPX text or a GeoJSON
object. A file reference such as `@trace.gpx` is a CLI-only input.

## Limit an import to one source and label

From the repository root, allocate a disposable graph and make a single
local import writable. The checked-in transcript supplies a plan, then
requests one write. Neither another source or label nor an enrichment
write is available in this session.

```sh
demo=$(mktemp -d)
DO_NOT_TRACK=1 RELATE_TELEMETRY=0 python3 mcp/server.py \
  --database "$demo/graph" --source sections=examples/roadside/public/sections.geojson \
  --allow-import sections=Section < examples/mcp/scoped.jsonl
```

Check that call 3 is a plan, call 4 has `recorded: true` and call 5
is rejected. `--allow-import` and the broader `--allow-writes` are
mutually exclusive. The fixed label still permits updating existing
keys under that label. Choose a graph and a trusted file you control.
Child processes disable host telemetry. No release alias is configured.
See [retention and support exports](../docs/privacy.md).

## Try it without a client application

The two transcripts below include the initialization handshake and use
MCP revision 2025-06-18. Run from the repository root with a disposable
database. The first example requires only `geo-analyze`.

```sh
demo=$(mktemp -d)
python3 mcp/server.py --database "$demo/graph" < examples/mcp/analysis.jsonl

python3 mcp/server.py --database "$demo/graph" --allow-writes \
  --source sections=examples/roadside/public/sections.geojson \
  --source buildings=examples/roadside/public/buildings.parquet \
  < examples/mcp/roadside.jsonl
```

The [analysis transcript](../examples/mcp/analysis.jsonl) returns a 3 m
substring. In the [roadside transcript](../examples/mcp/roadside.jsonl),
calls 3 and 4 plan the reads. Calls 5 and 6 import the two inputs and
call 7 writes a 100 m geometry join. Call 8 returns keys `long` and
`shared` with four associations. Compare the [browser worker](../examples/roadside/worker.js).
The transcript assumes the supplied fixtures. An interactive client should
inspect each result and stop on errors before submitting dependent calls.

For a network-backed Overture source, explicitly bind a published release
when starting the server, for example `--release-source atlas=2026-12-16.0`.
Then pass `"source":"atlas"` with a theme, extent and limits to
`overture-to-graph`. Only this tool can use a release alias. Arbitrary
URLs and `latest` are unavailable through this adapter. Even planning can
make network requests. See [preflight and byte limits](../docs/native-planning.md)
and [optional verified range reuse](../docs/native-cache.md).

## Results, progress and cancellation

Each input and output is one UTF-8 JSON-RPC object per line. The maximum
input line is 32 MiB including protocol framing. Requests use private
temporary files for the duration of their calls. The server removes the
files when the call ends. Take the same privacy precautions with client
transcripts and temporary storage as with the original data.

A successful call returns the CLI summary in `structuredContent` and as
JSON text in `content[0].text`. Check `status` for a partial window or
capacity stop. Use `details.result` for analyses and routes and
`details.plan` for preflight. A rejected tool call returns `isError: true`.
An extension failure includes the last available progress event with
host-confirmed counts.

Supply `params._meta.progressToken` for `notifications/progress`. The
progress number counts events. Send `notifications/cancelled` with
`params.requestId` to cancel queued or running work. The server can queue
up to 16 calls within 64 MiB of input. A queued cancellation skips execution.
An active cancellation stops at the next [native checkpoint](../docs/native-imports.md#observe-and-cancel-a-native-operation).
Previously confirmed batches remain committed.
