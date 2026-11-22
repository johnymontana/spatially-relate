# 0006. Overture connectors are `:Connector:Junction`

- **Status:** Accepted (plan decision D5)
- **Date:** 2026-11-21
- **Implemented:** yes

## Context

Overture calls the points where segments meet *connectors*; OpenStreetMap importers here
call them junctions. With `Connector` as the only label, every `geo-route` default, recipe
and starter query written for `Junction` found nothing on Overture data.

## Decision

`overture-to-graph` writes each connector with both labels, `:Connector:Junction`.

## Consequences

- `geo-route` and the recipes work unchanged on either source.
- `Connector` still tells Overture nodes apart when a store holds both sources.
- Keys differ by source (GERS ids for Overture, `n<node id>` for OpenStreetMap), so the two
  networks do not merge into one graph; importing the same area from both gives two
  disconnected networks under one label.
