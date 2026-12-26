# Spatial question benchmark: results

66 questions over the `pdx` store (question set version 1; ground truth computed 2026-11-23 from a store of 157,403 nodes and 304,059 relationships). 50 questions have a ground truth that reads something `geo-enrich` or `geo-route` wrote; the other 16 are controls whose ground-truth Cypher runs unchanged on the raw view.

**The model arms have not been run.** There is no model result of any kind in this table: the rows marked *not run* are empty, not zero. The two rows that are filled in are the harness checking itself, and need no model.

| Arm | State | Correct | Accuracy | walkshed-count | walkshed-attribute | network-distance | containment | earliest-arrival | walk-and-ride | Needs enrichment (50) | Controls (16) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| oracle (the ground truth replayed) | run | 66/66 | 100 % | 12/12 | 11/11 | 14/14 | 12/12 | 9/9 | 8/8 | 50/50 | 16/16 |
| null (a constant per answer type) | run | 0/66 | 0 % | 0/12 | 0/11 | 0/14 | 0/12 | 0/9 | 0/8 | 0/50 | 0/16 |
| model alone | not run | – | – | – | – | – | – | – | – | – | – |
| model + read_cypher, raw store | not run | – | – | – | – | – | – | – | – | – | – |
| model + read_cypher, enriched store | not run | – | – | – | – | – | – | – | – | – | – |

A cell is correct answers over graded answers. `oracle` replays the ground truth and must be 100 %; `null` answers a constant per answer type and must be 0 %. If either is off, the scorer or the question file is broken and no other row means anything.

## The number this benchmark is for

Raw versus enriched on the enrichment questions. **Not measured: those arms have not been run.**

## Running the model arms

Read the [paired trial protocol](protocol.md) for the full-store, opt-in and budget checks. A key alone (`ANTHROPIC_API_KEY=...`) does not authorize spending. Keep credentials private.

The default model is `claude-opus-5-5` with adaptive thinking at effort `high` (`--model`, `--effort`). `raw` and `enriched` get the same system prompt and the same two tools (`get_schema`, `read_cypher`, served by `relate serve --mcp stdio --read-only`); only the store differs. A run resumes where it stopped, and `runs/latest/transcripts/` holds every message and tool call.

## What a result here would and would not show

- One store, one city, one walk-shed origin. The enrichment in `pdx` is two walk-shed bands from one point, the joins of places, buildings and tax lots to them, and tax lots within their county. A store with more enrichment would support more kinds of question.
- 16 of the 66 questions are controls: division `PART_OF` chains and the timetable are written by the importers, so both stores hold them and the two tool arms should agree there. A gap on the controls would point at noise or at the harness.
- The raw view keeps what importers derive (street arcs, `PART_OF`, the timetable, the stop-to-junction `WALK`). It is the store before `geo-enrich` and `geo-route`, not geometry alone (`raw_store.py` lists what it removes).
- A count is graded within 5 % because the walk-shed polygon is itself a hull approximation; names, lists and timetable times are graded exactly (times within a minute). `scorer.py` has the rules.
- The ground truth is what this store says. A model that knows Portland better than Overture does is marked wrong where they differ.

## Paired first repetitions

Only question IDs attempted by both arms enter these denominators. Failures count as unsuccessful. Totals omit unavailable timings or charges. Costs use the supplied upper rates, including cache usage. Wilson intervals use one result per ID.

| Group | Arm | Paired / eligible | Accuracy (95% interval) | Abstentions | Failures | Seconds (known) | USD upper (known) |
|---|---|---|---|---|---|---|---|
| enrichment | raw | 0 / 50 | unrun | 0 | 0 | — | — |
| enrichment | enriched | 0 / 50 | unrun | 0 | 0 | — | — |
| walkshed-count | raw | 0 / 12 | unrun | 0 | 0 | — | — |
| walkshed-count | enriched | 0 / 12 | unrun | 0 | 0 | — | — |
| walkshed-attribute | raw | 0 / 11 | unrun | 0 | 0 | — | — |
| walkshed-attribute | enriched | 0 / 11 | unrun | 0 | 0 | — | — |
| network-distance | raw | 0 / 14 | unrun | 0 | 0 | — | — |
| network-distance | enriched | 0 / 14 | unrun | 0 | 0 | — | — |
| controls | raw | 0 / 16 | unrun | 0 | 0 | — | — |
| controls | enriched | 0 / 16 | unrun | 0 | 0 | — | — |
| containment | raw | 0 / 12 | unrun | 0 | 0 | — | — |
| containment | enriched | 0 / 12 | unrun | 0 | 0 | — | — |
| earliest-arrival | raw | 0 / 9 | unrun | 0 | 0 | — | — |
| earliest-arrival | enriched | 0 / 9 | unrun | 0 | 0 | — | — |
| walk-and-ride | raw | 0 / 8 | unrun | 0 | 0 | — | — |
| walk-and-ride | enriched | 0 / 8 | unrun | 0 | 0 | — | — |
