# 0001. Every run measures and stops at a session byte budget

- **Status:** Superseded by [0003](0003-store-capacity-guard.md)
- **Date:** decided in `relate-spatial-t3-implementation-plan.md` §3.3 (against relate
  v0.16.1); superseded 2026-11-21
- **Implemented:** removed

## Context

On relate v0.16.1 an extension session could stream at most 128 MiB to the host over its
whole life, whatever its commit policy. A city-scale import does not fit in that.

## Decision

Every package read the cap from the handshake (`maxStreamBytes`), kept a running byte count
of what it had sent, and stopped at a feature boundary before the host would refuse. It
then recorded a `GeoImportRun` with `nextOffset` and printed the command for the next
session. A large import was therefore a sequence of sessions.

## Consequences

- Windows (`--limit`, `--offset`) were a necessity, not a choice, and every package needed
  correct continuation logic.
- The adversarial review found that logic wrong in several packages: runs that stopped at
  the budget reported success, counted rows they had not written, or resumed from the wrong
  place (findings F-06, F-07, F-30 to F-33, F-36).
- relate v1.2.0 removed the whole-run cap for `per-batch` sessions, so the budget was
  stopping runs at a limit that no longer existed. See 0003.
