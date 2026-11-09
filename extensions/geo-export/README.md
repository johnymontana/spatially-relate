# geo-export

A labelled set, a relationship set, or a route back to a file (plan §6.7).

```
relate run geo-export (--label L | --rel-type R) --format geojson|csv --out FILE [flags]
```

| Flag | Default | Meaning |
| --- | --- | --- |
| `--label` | — | Export nodes of this label (geometry from `geom`) |
| `--rel-type` | — | Export relationships (their own `geom`, or endpoint lines) |
| `--where` | — | Read-only `WHERE` fragment (host plan-classifies it) |
| `--format` | `geojson` | `geojson` or `csv` (WKT column). GeoParquet/FlatGeobuf writers land with the arrow chunk |
| `--out` | required | Output path |
| `--props` | all | Property allow-list |
| `--rels-as-lines` | `false` | A relationship without its own `geom` exports as a two-point line between endpoint `loc`s |
| `--bbox` | — | Clip the export |

Import → export → re-import of the same file is a fixed point (pinned by the e2e suite).
