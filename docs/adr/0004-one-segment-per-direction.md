# 0004. One `SEGMENT` per traversable direction, with per-mode flags

- **Status:** Accepted (plan decision D3)
- **Date:** 2026-11-21
- **Implemented:** yes

## Context

In 0.1 the two street importers disagreed. One wrote a single relationship per street and
left direction to a `oneway` property; the other wrote different properties altogether. A
plain Cypher traversal could drive the wrong way down a one-way street, and `geo-route` on
Overture data reached two junctions from a downtown origin.

The alternatives were one relationship per street with direction in properties (compact,
but every query must interpret it), one relationship per mode and direction (simple
queries, three times the relationships), or one per direction with mode flags.

## Decision

There is one `SEGMENT` relationship per direction of travel that any mode may use:
`(a:Junction)-[:SEGMENT]->(b:Junction)` means *you can travel from a to b*. Each carries
`foot`, `bike` and `car` booleans for that direction. Its key is
`<sourceKey>/<piece>/f` or `/r`. The contract is the Network section of
`docs/conventions.md`, written by both importers through the shared arc builder
(`relate_geo::arcs`) and one statement module (`statements/network.rs`).

## Consequences

- `(a)-[:SEGMENT {car: true}]->(b)` is a legal drive in plain Cypher, with no knowledge of
  one-way rules.
- A two-way street is two relationships, so the graph has about twice the arcs of 0.1.
- A one-way street people may walk against has a reverse arc with `car: false`.
- Relationship keys changed from 0.1; stores need a re-import (see 0008).
- Rail and water segments, when imported, have all three flags false: present, not routed.
