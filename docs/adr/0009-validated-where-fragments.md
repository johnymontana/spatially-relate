# 0009. Raw `--where` fragments stay, and are validated

- **Status:** Accepted (plan decision D8)
- **Date:** 2026-11-21
- **Implemented:** yes

## Context

The rule is that user identifiers are backtick-quoted through `ident()` and values travel
as parameters. A `--where`-style flag breaks it by nature: it is a piece of Cypher spliced
into a read statement. It is also the only way to filter the nodes a package reads.

The alternatives were to drop the flags, or to design a structured filter syntax that
could be parameterised (a small language to specify, document and maintain).

## Decision

The flags stay. Every fragment must pass `check_fragment()` before it is spliced. The check
tokenises the fragment and refuses `;`, comments, unbalanced brackets and the keywords
`CREATE`, `MERGE`, `SET`, `DELETE`, `DETACH`, `REMOVE`, `DROP`, `CALL`, `LOAD` and
`FOREACH`. String literals and property names (a word after a `.`) are not inspected, so
`n.set = 'CREATE'` and `STARTS WITH` pass.

## Consequences

- This is the one exception to "values travel as parameters", named in `AGENTS.md`.
- The check is defence in depth, not the boundary: fragments only reach `read_cypher`,
  which refuses any statement that is not a read.
- A fragment runs with the store access of the user who typed it; it cannot do more than
  that user could with `relate query`.
- `CALL` is refused, so a filter cannot use a subquery or a procedure.
