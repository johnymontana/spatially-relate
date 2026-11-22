# 0011. `osm-to-graph --network` defaults to `all`

- **Status:** Proposed
- **Date:** 2026-11-21
- **Implemented:** yes. Chosen during implementation; the owner has not ruled on it

## Context

`--network` selects which OpenStreetMap ways are imported: `all`, `drive`, `walk` or
`bike`. In 0.1 the default was `drive`. Since 0004 every arc carries
`foot`, `bike` and `car` whichever network is selected, and `geo-route` picks its profile
at query time.

With `drive` as the default, a first import followed by a walking isochrone, the project's
headline recipe, runs on a graph with no footways, paths or steps and gives a plausible but
wrong walk-shed without any error.

## Decision

The default is `all`: every routable way somebody may use.

## Consequences

- Any profile works on a default import.
- A default import is larger than a `drive` import of the same extract, by the footways,
  paths, cycleways and steps it now includes.
- `osm-to-graph` has only been run on synthetic PBF files so far, so the size difference on
  a real city has not been measured.

To reject: change `default_network()` in `extensions/osm-to-graph/src/lib.rs` and the
manifest default back to `drive`, and have the walk recipes pass `--network all`.
