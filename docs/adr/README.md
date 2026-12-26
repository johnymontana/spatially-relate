# Architecture decision records

This [Relate Markdown vault](https://relatedb.ai/docs/guides/storage/obsidian-vault/) records why spatially-relate works the way it does. The [architecture overview](../../README.md#architecture) shows how the pieces fit together. The [geometry convention](../conventions.md) defines the graph that users can query.

The notes follow the [freestyle-biathlon format](https://github.com/johnymontana/freestyle-biathlon/tree/main/docs/adr). Each file in [ADR/](ADR/) is a decision. The [ontology](ontology.yaml) defines the properties and typed links between them.

## Decision index

| ID | Area | Decision |
| --- | --- | --- |
| [0001](ADR/0001.md) | Session | Every run measures and stops at a session byte budget |
| [0002](ADR/0002.md) | Extensions | The reference host is the released relate binary |
| [0003](ADR/0003.md) | Session | A store-capacity guard replaces the byte budget |
| [0004](ADR/0004.md) | Routing | One SEGMENT per traversable direction, with per-mode flags |
| [0005](ADR/0005.md) | Routing | Computed routes are RoutePath; Route stays with GTFS |
| [0006](ADR/0006.md) | Routing | Overture connectors are :Connector:Junction |
| [0007](ADR/0007.md) | Import | ring is allowed for remote reads, behind the remote feature |
| [0008](ADR/0008.md) | Convention | The convention change ships as 0.2.0, before the first tag |
| [0009](ADR/0009.md) | Extensions | Raw --where fragments stay, and are validated |
| [0010](ADR/0010.md) | Import | Remote reads use a synchronous HTTP range reader, not object_store |
| [0011](ADR/0011.md) | Routing | osm-to-graph --network defaults to all |
| [0012](ADR/0012.md) | Routing | Overture access rules for other vehicle classes are counted, not applied |
| [0013](ADR/0013.md) | Import | overture-to-graph has no default vertex cap |
| [0014](ADR/0014.md) | Browser | The browser reads remote GeoParquet over fetch, and decodes zstd through zstd-sys's wasm shim |
| [0015](ADR/0015.md) | Browser | geo-enrich, geo-route and geo-describe run in the browser bridge |
| [0016](ADR/0016.md) | Browser | Curated browser stores ship as packs, loaded part by part |
| [0017](ADR/0017.md) | Examples | A Python helper reads the convention with Cypher of its own |
| [0018](ADR/0018.md) | Browser | The agent runs on a model inside the browser tab |
| [0019](ADR/0019.md) | Convention | Features may live in a local coordinate frame |
| [0020](ADR/0020.md) | Examples | Examples may call a hosted model with the reader's own key |
| [0021](ADR/0021.md) | Extensions | Ship spatial commands in a standalone Cargo workspace |
| [0022](ADR/0022.md) | Convention | Pair a representative point with one WKT geometry |
| [0023](ADR/0023.md) | Import | Bundle SQLite for native GeoPackage reads |
| [0024](ADR/0024.md) | Import | Keep feature identity stable across retries and windows |
| [0025](ADR/0025.md) | Session | Build summaries and run records from the same write counts |
| [0026](ADR/0026.md) | Enrichment | Preserve the direction of spatial predicates in self-joins |
| [0027](ADR/0027.md) | Routing | Measure street routes between snapped junctions |
| [0028](ADR/0028.md) | Transit | Aggregate a service day and make the timetable optional |
| [0029](ADR/0029.md) | Browser | Serve stories and personal imports from one static app |
| [0030](ADR/0030.md) | Browser | Give one tab ownership of the browser stores |
| [0031](ADR/0031.md) | Browser | Keep basemap and place search separate from graph data |
| [0032](ADR/0032.md) | Browser | Limit the data held for multi-pass Overture imports |
| [0033](ADR/0033.md) | Browser | Read self-contained GeoPackage uploads with SQLite in WebAssembly |
| [0034](ADR/0034.md) | Browser | Expose the nine shared spatial commands as an npm package |
| [0035](ADR/0035.md) | Browser | Describe each spatial store with a managed Relate ontology |
| [0036](ADR/0036.md) | Import | Import selected Overture layers and join building parts by GERS ID |
| [0037](ADR/0037.md) | Routing | Preserve source road evidence separately from routing decisions |
| [0038](ADR/0038.md) | Extensions | Account for directed features and physical road coverage separately |
| [0039](ADR/0039.md) | Routing | Measure local and geographic lines by horizontal distance |
| [0040](ADR/0040.md) | Routing | Offer query-local positions on directed roads |
| [0041](ADR/0041.md) | Enrichment | Separate route encounters from crossing evidence |
| [0042](ADR/0042.md) | Browser | Load raster analysis separately and bound tile reads |
| [0043](ADR/0043.md) | Browser | Plan and control reads per browser operation |
| [0044](ADR/0044.md) | Enrichment | Publish derived geographic assertions by complete partition |
| [0045](ADR/0045.md) | Convention | Ship the expanded graph convention and browser archive as 0.4.0 |
| [0046](ADR/0046.md) | Extensions | Share spatial queries across native commands, MCP and browser workers |
| [0047](ADR/0047.md) | Browser | Publish the tested browser archive to npm and GitHub |
| [0048](ADR/0048.md) | Enrichment | Use the stored longitude interval for geographic joins |
| [0049](ADR/0049.md) | Examples | Load notebook maps on demand with local widget assets |
| [0050](ADR/0050.md) | Enrichment | Expose the exact inverse of covers as coveredBy |
| [0051](ADR/0051.md) | Extensions | Bound rejection reports independently of import windows |
| [0052](ADR/0052.md) | Examples | Retain source changes outside the working graph |
| [0053](ADR/0053.md) | Geometry | Compute bounded geometry derivatives without changing stored features |
| [0054](ADR/0054.md) | Examples | Export a warehouse graph for simulation only |

`status` tracks review. `availability` tracks implementation. An implemented proposal still needs a maintainer decision. Check the linked code and tests for current behavior.

Records 0002–0009 capture the eight [remediation decisions](../../relate-spatial-remediation-plan.md) accepted on 2026-11-21. Records 0021–0032 backfill earlier design choices, so ID order differs from decision date. The original [session budget](ADR/0001.md) is historical. The [capacity guard](ADR/0003.md) replaced it.

## Query the graph

Run these commands from the repository root with the [Relate CLI](https://github.com/relatedb/relate/releases/tag/v1.7.0). Read-only queries open the Markdown files directly. No server or import step is needed.

List the records and read one in full. Keep the inner quotes around the ID to preserve its leading zeros.

```sh
relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl \
  'MATCH (a:ADR) RETURN a.name, a.title, a.status, a.availability ORDER BY a.name'

relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl \
  --param 'id="0004"' 'MATCH (a:ADR {name: $id}) RETURN a.title, a.body'
```

Before changing routing, trace which decisions rely on directed street segments. Then find the records that govern a specific file.

```sh
relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl \
  'MATCH (a:ADR)-[r]->(:ADR {name: "0004"}) RETURN a.name, a.title, type(r) ORDER BY a.name'

relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl \
  --param 'file="extensions/geo-route/src/lib.rs"' \
  'MATCH (a:ADR) WHERE $file IN a.governs RETURN a.name, a.title ORDER BY a.name'
```

Find implemented proposals awaiting review or follow a replacement back to the original decision.

```sh
relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl \
  'MATCH (a:ADR {status: "proposed", availability: "implemented"}) RETURN a.name, a.area, a.title ORDER BY a.name'

relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl \
  'MATCH (a:ADR)-[:SUPERSEDES]->(b:ADR) RETURN a.name, a.title, b.name, b.title'
```

## Add a record

Write an ADR before merging a change to the convention, a hard rule in [AGENTS.md](../../AGENTS.md), a dependency outside pure Rust, a new network or filesystem capability, or a default that changes stored data or route semantics. A fix that restores documented behavior needs no ADR.

1. Read the related decisions and inspect the current code. Close writable vault sessions before editing the Markdown.
2. Use the next four-digit ID above the highest file in [ADR/](ADR/). Keep the filename, quoted `name`, heading and index in sync. Never reuse an ID.
3. Create `ADR/NNNN.md` from the template below. Choose an existing area where possible. List the repository paths the decision governs and link the evidence for each one.
4. Add only relevant typed links. Include ordinary relative links to the same records for readers on GitHub. Add a row to the index and run the checks below.

```markdown
---
type: ADR
name: "NNNN"
title: "Short decision title"
status: proposed
area: routing
availability: planned
governs:
  - extensions/geo-route/src/lib.rs
DEPENDS_ON:
  - "[[ADR/0004]]"
---

# ADR NNNN — Short decision title

## Context

What constraint or measurement prompted the choice?

## Decision

What should the project do?

## Reason

Why does it fit? Discuss alternatives where useful.

## Consequences

What changes for users? Which costs and limits follow?

## Evidence

[Routing implementation](../../../extensions/geo-route/src/lib.rs) · [ADR 0004](0004.md)
```

## Review and replace

- `DEPENDS_ON` points to a prerequisite. `REFINES` adds detail to a decision that still applies. `SUPERSEDES` points from a replacement to the earlier decision.
- Begin with `status: proposed`. Only a maintainer can mark a record `accepted` or `rejected`. Record `decided: "YYYY-MM-DD"` and `decided_by: maintainer` with the review. Use `"not recorded"` for an unknown historical date or decider. Omit both fields on proposals.
- Preserve accepted decisions. When a replacement is accepted, mark the older decision `superseded`, retain its original metadata and body, and link to the replacement. For a partial change, identify which parts still apply.
- Set `availability` independently to `planned`, `implemented` or `historical`.

## Verify

Run [the vault checks](../../tests/check_adr.py) with Python 3 and the Relate CLI on your path. They open the graph read-only, check each note against the index and the files it governs, and verify that typed links resolve. To inspect the ontology, run the second command.

```sh
python3 tests/check_adr.py
relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl 'CALL db.ontology.get()'
```

The [vault configuration](relate.yaml) enables ontology preview. Commit only Markdown, `relate.yaml` and `ontology.yaml` in this vault. Keep generated indexes, locks, logs and local state out of Git.
