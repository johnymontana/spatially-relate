# How it works

The same Rust code runs in two places: as command extensions of the Relate
CLI, and as WebAssembly in a browser tab. Neither needs a database server.

![A browser app calls spatial WebAssembly and RelateDb. The CLI runs native extensions against a Relate store.](../examples/site/images/architecture.nifdi.svg)

## On the command line

`relate run <extension>` starts the extension as a separate process. The
extension never opens the store. It sends parameterised Cypher to the host
over a pipe, and the host performs every read and write. This is why a run's
counts are the database's own: they come back from the host with each write.

## In the browser

The same package logic is compiled to WebAssembly and runs in a worker
against `@relate/relate-wasm`. A store lives in memory or in the browser's
origin private file system. Files stay on the device.

## The shared parts

| Part | What it does |
| --- | --- |
| [Geometry kernel](../crates/relate-geo/) | Encodes features, measures them, tests predicates, builds indexes and routes |
| [Readers and writers](../crates/relate-geo-io/) | One interface over GeoJSON, CSV, Shapefile, GeoPackage, FlatGeobuf, GeoParquet and GPX |
| [Session layer](../crates/relate-geo-child/) | Counted writes, paged reads, the run record and every Cypher statement |
| [Extensions](../extensions/) | One command each, built from the parts above |

## What a run does

1. **Validate.** Flags are checked before anything is read. A flag that does
   not apply is refused, not ignored.
2. **Read.** Features stream from the source one record at a time.
3. **Write in batches.** Each batch commits on its own, and every write
   merges on a stable key.
4. **Stop cleanly.** A run that reaches a limit, or a store that fills,
   ends with a status and the command that continues it.
5. **Record.** The run stores a `GeoImportRun` node with its counts,
   warnings and status. The printed summary is the same record.

Because writes merge on keys, repeating a run changes nothing, and a
sequence of windows gives the same store as one full run.

## The contract between steps

Every command reads and writes the same properties: `key`, `loc`, `geom`,
`geomType`, `bbox` and measures such as `areaM2`. That shared shape is the
[spatial contract](conventions.md). It lets the output of one step feed the
next. A walk-shed written by `geo-route` is a polygon feature, so
`geo-enrich` can relate places to it like any other polygon.

See [why relationships are stored](why-relationships.md) for the reasoning
and the [decision index](adr/README.md) for individual decisions.
