# geo-describe

Describe what a store holds in the geometry-as-properties convention, and how it got there.
Read-only: it writes nothing and records no run.

```
relate run geo-describe [--label <Label>] [--runs N] [--json] -d <store>
```

| Flag | Kind | Default | Meaning |
| --- | --- | --- | --- |
| `--label` | string | all | Describe one label, including a sample of its property names |
| `--runs` | integer | `10` | How many recent run records to list |
| `--json` | boolean | off | Print the description as one JSON object (`details.labels`, `details.relationships`, `details.runs`) |

What it reports:

- **Labels**: node count; how many nodes carry `key`, `loc` and `geom`; whether the label
  follows the convention (every node has a key and a location); geometry types; the extent
  as `[west, south, east, north]`.
- **Relationships**: each `(:From)-[:TYPE]->(:To)` combination with its count.
- **Runs**: the most recent `GeoImportRun` records with their status and message. A run
  that is not `complete` is called out in the headline, with the command that continues it.

```console
$ relate run geo-describe -d ./pdx
1 labels (1 in the geometry convention), 957033 relationships, 2 recorded runs
  label Place: 19689 nodes (19689 Point), extent [-122.69997,45.50001,-122.64001,45.54]
  relationship (:Place)-[:NEAR]->(:Place): 957033
  run d463fa454dd8 geo-enrich [complete] merged 957033 :NEAR relationships (957033 created) …
  run 807a84039012 geo-import [complete] merged 19689 features into :Place (19689 created) …
```

The label and relationship summaries scan the whole store once each; on a store with
millions of relationships that takes a few seconds.
