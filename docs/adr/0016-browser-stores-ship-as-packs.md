# 0016. Curated browser stores ship as packs, loaded part by part

- **Status:** Proposed
- **Date:** 2026-11-23
- **Implemented:** yes (`examples/tools/dump_pack.py` writes a pack; `web/src/store/pack.ts` reads it; the committed `fixtures` pack is the tests' store)

## Context

The showcase shipped each curated store as one Cypher replay script: a statement per node
and per relationship, replayed through `RelateDb.executeScript` (design decision D1 of
`docs/design/spatial-showcase/design.md`). The first real build of the `pdx` store showed
that this does not reach a browser:

- The store is 157,403 nodes and 304,059 relationships, three times the design's sizing
  target. Its script was 150 MB and 461,466 statements. GitHub Pages refuses files over
  100 MB.
- Each relationship statement matched its endpoints as `MATCH (a {key: …}), (b {key: …})`,
  with no label, so every one of 304,059 statements scanned every node.

Measured in Node against `@relate/relate-wasm` 1.2.0, the same store loaded as batched,
label-anchored statements takes 42 s and 554 MB of wasm memory for everything, and
queries then answer in milliseconds. So the engine can hold the store; the script format
could not deliver it, and loading all of it before showing anything is too slow.

The alternatives were to shrink the flagship store until one script fits (and lose the
cross-domain story it exists for), to split it into several stores (Cypher cannot join
across them), or to wait for a snapshot-from-bytes API in the engine (not available).

## Decision

A curated store ships as a **pack**: a directory of static files that loads through the
engine's public API (`execute` with parameters), as before, but in parts.

- `manifest.json` lists the parts: one per distinct node label set, one per
  (start label, relationship type, end label). Each entry carries what is needed to load it
  and to list it before it is loaded: labels, row count, bytes, which properties are points
  or temporals, how many rows carry geometry, and which node parts a relationship part
  needs first.
- A part is JSON Lines, gzip-compressed (the committed `fixtures` pack is written plain so
  it diffs). A node row is its property map; a relationship row is its endpoints' keys and
  its properties. Points are written as coordinate arrays and temporals as ISO strings; the
  manifest names them so the loader rebuilds them.
- A part loads in batches of 2,000 rows: `UNWIND $rows AS row CREATE (n:Label) SET n = row`
  for nodes, and for relationships a `MATCH` of both endpoints on their label and `key`,
  backed by a range index created before the part loads.
- **Parts load on demand.** Opening a store loads what its registry entry names as its
  first view (a small pack loads whole). After that a part loads when something names it: a
  story step's query, a layer switched on, a statement typed into the console. The labels
  and relationship types in a statement decide; a relationship type that joins several
  label pairs loads only the pairs the statement also names.
- The store is still persisted in OPFS. On reopening, two counts of what the store holds
  tell which parts earlier visits loaded. A pack whose manifest differs from the one the
  store was loaded from replaces it.

## Consequences

- The `pdx` pack is 23 MB in 26 parts, none over 6.5 MB. In a browser it opens in about
  9 s (six parts, 39,000 nodes), a story step that needs another part loads it in well
  under a second, and a persisted store reopens in about 4 s.
- A query with no label and no type (`MATCH (n) RETURN count(n)`) sees only what is
  loaded. The top bar says how many parts are loaded and offers to load the rest.
- A relationship part that stopped half-way is deleted and loaded again, since
  relationships have no key to merge on. If a visitor has added relationships of the same
  pattern to a curated store by hand, a reload of that part would drop them. Their own data
  belongs in the workspace store, which is not a pack.
- `dump_replay.py` and the `.cypher` scripts are gone. The dumper, its tests and the app's
  tour validator all read the one format; `test_dump_pack.py` carries a Python twin of the
  loader, so the manifest's contract is checked from both sides.
- Rows are written in key order and the gzip stream carries no timestamp, so rebuilding an
  unchanged store gives the same bytes.
- This supersedes decisions D1 and D6 of the showcase design (the script format and its
  dumper). Loading through the public API, which D1 chose over snapshot injection, stands.
- Full `pdx` in a tab is about 550 MB of engine memory. Phones will not hold it; they can
  still hold the parts one story needs.
