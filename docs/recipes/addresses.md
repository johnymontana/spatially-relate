# Recipe: start from a street address

*Where is 110 Main St, which building is it in and what is nearest? Import
address points once. A lookup is then an ordinary match on stored
properties, and the address joins the rest of the graph.*

This recipe runs offline on the [synthetic Overture fixtures](../../fixtures/overture/README.md)
with the 0.4.0 packages and Relate 1.7.0. The output below was recorded
from those commands. For real data, replace each path with
`--release <id> --bbox <box>`.

## 1. Import addresses, buildings and places

```console
$ relate run overture-to-graph fixtures/overture/addresses --theme addresses -d ./town
merged 6 addresses into :Address (6 created) from fixtures/overture/addresses; run: d2e937fd2237
$ relate run overture-to-graph fixtures/overture/buildings.parquet --theme buildings -d ./town
merged 6 buildings into :Building (6 created) from fixtures/overture/buildings.parquet; run: 2f47da6b9680
$ relate run overture-to-graph fixtures/overture/places --theme places -d ./town
merged 10 places into :Place (10 created) from fixtures/overture/places; skipped 1 source records; …
```

The places fixture holds one deliberately unreadable row, so one record is
skipped. Each `(:Address)` is a point with `number`, `street`, `unit`,
`postcode`, `country`, the administrative `levels` and a one-line `address`.

## 2. Look up an address

```cypher
MATCH (a:Address {number: '110', street: 'Main St'})
RETURN a.key AS key, a.address AS address, a.locality AS locality,
       a.loc.longitude AS lon, a.loc.latitude AS lat
```

| key | address | locality | lon | lat |
| --- | --- | --- | --- | --- |
| `addr-01` | 110 Main St | Rivertown | -122.6795 | 45.5202 |

Matching is exact. Normalise typed text in the query, and pass it as a
parameter in an application.

```cypher
MATCH (a:Address) WHERE toLower(a.address) = toLower('120 main st apt 2')
RETURN a.key, a.levels, a.postcode
```

This returns `addr-03` with levels `["TL-NR", "Rivertown"]` and postcode `97200`.

## 3. Relate addresses to buildings and places

```console
$ relate run geo-enrich --from Address --to Building --predicate within -d ./town
merged 5 :WITHIN relationships (5 created) from 6 :Address nodes (:Address → :Building); run: 9bd9b7542859
$ relate run geo-enrich --from Address --to Place --predicate knn --k 1 --props distanceM -d ./town
merged 6 :NEAR relationships (6 created) from 6 :Address nodes (:Address → :Place, 1 nearest); run: 02e219c635f8
```

## 4. Ask

```cypher
MATCH (a:Address)
OPTIONAL MATCH (a)-[:WITHIN]->(b:Building)
RETURN a.key AS key, coalesce(a.address, '-') AS address, b.key AS building
ORDER BY key
```

| key | address | building |
| --- | --- | --- |
| `addr-00` | 100 Main St | `bldg-00` |
| `addr-01` | 110 Main St | `bldg-01` |
| `addr-02` | 120 Main St | `bldg-02` |
| `addr-03` | 120 Main St Apt 2 | `bldg-02` |
| `addr-04` | Main St | `bldg-04` |
| `addr-05` | 150 Main St | none |

Two addresses share `bldg-02`, one has no number and one stands on the
street outside any footprint. The nearest place to `addr-03` is Corner
Grocer, 26 m away in a straight line.

```cypher
MATCH (a:Address {key: 'addr-03'})-[n:NEAR]->(p:Place)
RETURN p.name, round(n.distanceM) AS metres
```

To route from an address, pass its coordinates to `geo-route --origin lon,lat`
after importing a street network.

## Limits

- **No fuzzy matching.** `110 Main Street` does not match `110 Main St`.
  There is no abbreviation table and no interpolation between numbers.
- **Coverage varies** by country and release. A lookup that finds nothing
  does not show the address is absent on the ground.
- **Levels differ by country.** `region` is the first level and `locality`
  the last. Query `levels` where that does not fit.
- **A point is not an entrance.** The address point can sit at a rooftop
  or parcel centre. See [entrances](entrances.md) before treating it as a door.

See [ADR 0073](../adr/ADR/0073.md) for the decision.
