# overture-to-graph

Overture Maps themes from local GeoParquet (plan §6.4).

```
relate run overture-to-graph <PATH> --theme transportation|places|buildings|divisions [flags]
```

| Flag | Default | Meaning |
| --- | --- | --- |
| `PATH` | required | A parquet file or a theme directory (walked for `*.parquet`) |
| `--theme` | required | Which theme the files carry |
| `--bbox` | — | `minLon,minLat,maxLon,maxLat`; uses the parquet `bbox` covering column for row-group skipping when present |
| `--connect-places` | `false` | (reserved for `ON_SEGMENT` snapping) |
| `--max-rows`, `--offset` | — | Window |

**Remote reads (`s3://`, `https://`) are deferred**: download the theme locally first. With the
AWS CLI against the public bucket (no credentials needed):

```console
$ aws s3 cp --no-sign-request --recursive \
    s3://overturemaps-us-west-2/release/2026-01-22.0/theme=transportation/ ./transportation
```

Graph (§6.4):

```cypher
(:Connector {key: gersId, loc})-[:ENDPOINT {at}]->(:Segment {key, geom, bbox, lengthM})
(:Connector)-[:SEGMENT {key, lengthM, class, geom, bbox}]->(:Connector)   // split at interior connectors
(:Place {key, loc, name, …})
(:Building {key, geom, …})
(:Division {key, geom, …})-[:PART_OF]->(:Division)
```

Segments split at every interior connector (linearly referenced `connectors[{connector_id,
at}]`), so the derived graph routes with `geo-route --node-label Connector`.
