# Can someone get from the plaza to the first-floor hall?

The building is four metres away in plan view. A reached road junction
at the plaza and a hull covering the destination give no evidence about
the gate. Try the [fictional civic building](../../examples/routing/access.cypher)
in an empty database with a matching checkout installed. All measurements
and policy values are illustrative. There is no real facility survey.

```sh
relate query -d civic "$(cat examples/routing/access.cypher)"
relate run geo-route -d civic --mode access --network-revision civic-1 \
  --request @examples/routing/access.json --json
```

Inspect `details.result`. The plaza is the start of the surveyed walk.
The fence blocks the nearest direct link. The closer south entrance has
only stairs. The gate and the hall have the same x and y and different
levels. Going upstairs requires the directed elevator link.

| Request from plaza to hall | Selected links | Metres | Seconds | Evidence |
| --- | --- | ---: | ---: | --- |
| `walk` | short → steps | 8 | 8 | Walk allowed, stairs present |
| `wheelchair` | north → west → elevator | 27 | 50 | All required measurements within policy |
| `wheelchair`, allow unknowns with 5 s penalty | unrated → elevator | 9 | 37 | Missing curb height, still unknown |
| `wheelchair`, 49 s limit | None | — | — | No verified path in budget |

Use the same JSON request with MCP or a checkout build of the browser
package. Load the fixture with `store.query` first. Published browser
0.4.0 predates this mode.

```js
const { details } = await store.run("geo-route", {
  mode: "access", "network-revision": "civic-1",
  request: JSON.stringify({ from: "plaza", to: "hall", profile: "wheelchair",
    maxWalkS: 120, unknown: "exclude" })
});
const route = details.result;
if (route.ok) console.table(route.links);
console.table(route.review);
```

## Evaluate the evidence

- Use keys for the actual start and end. A building centre or nearby
  junction is never snapped to a door. See the [graph contract](../conventions.md#directed-access).
- Both profiles require no barrier and explicit permission for the chosen
  mode. The wheelchair example also requires no stairs, at least 0.9 m
  clear width, at most 2 cm curb height and at most 8% absolute grade.
  A signed grade describes the link in travel direction. Test both directions.
- `verified` means that recorded attributes meet this particular policy.
  It cannot guarantee an open door or working lift. Check survey freshness,
  local requirements and individual needs before offering travel guidance.
- `unknown` defaults to `exclude`. `penalize` admits missing measurements
  or permission with `unknownPenaltyS` extra seconds per affected link
  (default 120, range 1–3600). The answer remains `unknown` if any chosen
  link is uncertain. A recorded prohibition always wins.
- Minimize full seconds including the allowance. `maxWalkS` defaults to
  1,800 and accepts 1–14,400. Results contain the directed links and levels,
  the source for each measurement, total length, travel and penalty seconds.
  `review` lists up to 32 blocked or uncertain links across the loaded graph,
  ordered by key. `reviewTruncated` flags a longer list. `linkCounts` covers
  the full graph. A failed search can reflect missing links or the budget.
- Keep the region small. The loader rejects more than 10,000 points,
  20,000 links, invalid measurement types or a response over 768 KiB.
  The read-only command does not persist a path or a run record. Endpoints
  and access constraints may be sensitive. Keep the returned data local.
