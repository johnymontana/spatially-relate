# 0018. The agent runs on a model inside the browser tab

- **Status:** Proposed
- **Date:** 2026-11-23
- **Implemented:** yes (`web/src/agent.ts`, the app's Ask tab; WebLLM over WebGPU)

## Context

The app is static: it serves from GitHub Pages with no backend. An agent that answers
questions about the open store needs a language model from somewhere. The plan's first
design called a hosted model API from the page with the visitor's own key. The owner chose
otherwise on 2026-11-23: the model runs in the browser.

The choice is between a hosted model (strong, needs a key in a static page, sends the
visitor's questions and query results to a third party) and an in-browser one (weak by
comparison, needs WebGPU and a download of one to two gigabytes on first use, keeps
everything in the tab).

## Decision

The Ask tab runs its model in the tab with WebLLM (`@mlc-ai/web-llm`), over WebGPU.

- **New network capability.** The app fetches model weights and a compiled model library
  from WebLLM's hosts (Hugging Face and GitHub) the first time a model is loaded; the
  browser caches them. No question, query or result is sent anywhere. The library itself is
  loaded only when the tab is opened.
- **The model never calls a tool directly.** Each turn its output is constrained to one JSON
  action matching a flat schema (`cypher`, `show_layer`, `fly_to`, `reach`, `answer`); the
  loop runs it and returns what happened, for at most six steps.
- **The `cypher` tool only reads.** A statement is refused if, with its strings and
  comments removed, it contains a writing keyword. The engine's browser build has no
  read-only execute, so the guard is the app's.
- **The schema comes from the pack manifest**, which now lists each part's property names:
  the model is told the store's labels, relationship patterns and properties without
  anything having to be loaded first.
- The model sits behind a two-method interface, so the loop is tested with a scripted model
  and another backend can replace WebLLM.

## Consequences

- A static site has an agent with no key and no server, and a visitor's questions stay on
  their machine.
- Quality is bounded by what runs in a tab. A one-to-three-billion-parameter model follows a
  schema and writes simple traversals; it is not reliable on multi-step reasoning or
  unfamiliar Cypher. The design leans on the store for that: spatial questions are already
  relationships, so the model's job is to pick which one to follow.
- Browsers without WebGPU cannot use the tab; it says so and the rest of the app is
  unaffected. Phones mostly cannot hold the models offered.
- The keyword guard is conservative: a read that merely mentions `SET` outside a string
  would be refused. A read-only execute in `@relate/relate-wasm` would replace it.
- This supersedes §9.1 of `relate-spatial-experience-plan.md` (a hosted model with tool
  use).
