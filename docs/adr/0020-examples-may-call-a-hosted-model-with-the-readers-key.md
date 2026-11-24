# 0020. Examples may call a hosted model with the reader's own key

- **Status:** Proposed
- **Date:** 2026-11-23
- **Implemented:** yes (`examples/bench/harness.py`, `examples/notebooks/18-an-agent-with-a-map.qmd`);
  no model call has been made from this repository's work: there was no key.

## Context

ADR 0018 keeps the browser app off hosted model APIs: its agent runs on a model inside the
tab, and the app has no key and no backend. That decision is about the app.

The plan's §9.2 and §9.3 ask for two things outside the browser that need a capable model:
an agent notebook, and a benchmark whose point is the difference between a model querying a
store of raw features and the same model querying the enriched store. A small in-browser
model cannot stand in for either; the benchmark's number would measure the small model, not
the enrichment.

Both send data to an outside service: the system prompt, the questions, the store's schema
text and the rows a query returns. That is a network capability this repository did not
have, and `anthropic` is a dependency that is not pure Rust.

## Decision

Code under `examples/` may call a hosted model API, under these rules:

- **Examples only.** No package in `extensions/`, no crate in `crates/` and nothing in
  `web/` calls a model API. ADR 0018 stands for the app.
- **The reader's key, from the environment.** The SDK reads `ANTHROPIC_API_KEY`. No file in
  the repository holds, prints or stores a key. Without the key every such cell and command
  says it did not run and exits or skips cleanly; a notebook still executes top to bottom.
- **Reads only.** The tools a model is handed are `get_schema` and a `read_cypher` that is
  read-only by construction (the store is served `--read-only`; the notebook's tool refuses
  a writing statement before it reaches the engine). A model is never handed a write tool.
- **Results are never invented.** A results table says "not run" for an arm that was not
  run. The harness's own checks (an oracle arm that must score 100 % and a null arm that
  must score 0 %) need no model.
- **The dependency stays in the examples.** `anthropic` is installed for the examples'
  Python environment, not by any package.

One more thing this record covers: `examples/bench/raw_store.py` deletes the relationships
and nodes that `geo-enrich` and `geo-route` wrote from a **clone** of a store, with its own
Cypher through `relate-db`. ADR 0017 says the Python helper writes nothing; that still
holds for the helper. The benchmark's raw view is a scratch copy made for one comparison,
and the script refuses to run on anything but the clone it made.

## Consequences

- What a reader's run sends to the model provider is the benchmark's questions, the
  `pdx` store's schema and query results (public data: Overture, TriMet, Metro RLIS) and
  the prompts in the repository. Nothing about the reader is sent by this code. The SDK's
  tool runner may keep a conversation server-side for a short time by default; the notebook
  says so.
- The benchmark's three model arms have not been run. `examples/bench/RESULTS.md` says so
  and gives the commands; running them costs money and the cost has not been measured.
- The site build executes every notebook: `site.yml` must install `anthropic` (or skip
  notebook 18) before the site is rendered, and without a key in CI the agent cell prints
  its "not run" notice.
- If the owner rejects this record, the harness's model arms and notebook 18's agent cell
  come out; the questions, the ground truth, the scorer, the oracle and null arms and the
  MCP recipe do not depend on it.
