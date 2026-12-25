# geo-describe

Describe what a store holds in the geometry-as-properties convention, and how it got there.
Read-only: it writes nothing and records no run.

```
relate run geo-describe [--label <Label>] [--runs N] [--json] -d <store>
```

| Flag | Kind | Default | Meaning |
| --- | --- | --- | --- |
| `--label` | string | all | Describe one label, including a sample of its property names |
| `--field` | repeatable | none | Property to measure on selected nodes or arcs |
| `--rel-type` | string | none | Select directed relationships for coverage instead of a label |
| `--length-weighted` | boolean | off | Also report metres on unique physical pieces |
| `--inferred-field` | string | none | Boolean property indicating an estimate for the selected fields |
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

## Field coverage

```sh
relate run geo-describe --label Building --field height --field numFloors --json -d roads.db
relate run geo-describe --rel-type SEGMENT --field roadSurface --length-weighted \
  --inferred-field estimated --json -d roads.db
```

Select exactly one label or relationship type. Repeat `--field` to request
multiple properties. With no coverage options the original report is unchanged.
The extra read uses pages ordered by internal ID, projected onto the requested
columns. Physical weighting also keeps one entry per source piece and the
observed intervals in memory.

In JavaScript the same flags return `details.coverage.fields[property]` as
[FieldCoverage](../../browser/coverage.d.ts). See the
[worked example](../../docs/recipes/regional-imports.md#directed-roads-and-physical-length).

| Field | Interpretation |
| --- | --- |
| `total`, `known`, `inferred`, `absent` | Directed relationships or individual nodes. Empty strings, empty lists and nulls are absent. Boolean true on the selected inference marker classifies a present value as inferred |
| `zero` | Known rows with a numeric zero scalar or applicable interval value. Boolean false is a present value |
| `fraction` | Known divided by total, or null if empty |
| `pieces`, `totalM` | Eligible physical pieces and sum of their lengths in metres |
| `knownM`, `inferredM`, `absentM` | Lengths covered by reported values, inferred values only, or neither |
| `lengthFraction` | Known metres divided by total metres, or null if empty |
| `invalidIntervals` | Unusable interval entries or payloads for this field |
| `excluded` | Counts of invalid length rows, unidentified rows and ambiguous physical pieces excluded from length weighting |

Length weighting requires a positive finite `lengthM` and a key in the form
`<sourceKey>/<piece ordinal>/f` or `…/r` with a matching `sourceKey` property.
A duplicate direction or a length disagreement exceeding 1 mm makes the piece
ambiguous. Every row remains in the directed counts. For overlapping intervals
and opposite arcs the report takes a union in source order and gives reported
values priority over estimates. Separate source pieces remain separate even if
their coordinates coincide. Rows lacking interval evidence use scalar presence.

For Overture `roadIntervals` v1, choose `width`, `level`, `roadSurface`, `roadFlags`,
`access` or `speed`. Heading-compatible observations count as evidence even
when conditional. This measures availability of source observations. It does
not predict which traffic rules would apply at a particular time.
