# Recipe: getting Overture Maps data

[Overture Maps](https://overturemaps.org) publishes places, buildings, a street network and
administrative divisions as GeoParquet in a public bucket. A whole theme is large:

| Theme / type | Files | Size (release 2026-11-18.0) |
| --- | --- | --- |
| places / place | 16 | 12.0 GB |
| divisions / division_area | 8 | 4.6 GB |
| transportation / connector | 32 | 25.0 GB |
| transportation / segment | 128 | 72.8 GB |
| buildings / building | 512 | 277.6 GB |

You never need to download one. Give a bounding box and only the part inside it is
fetched.

## 1. Straight from the bucket

```console
$ BB="-122.70,45.50,-122.64,45.54"        # minLon,minLat,maxLon,maxLat: downtown Portland

$ relate run overture-to-graph --theme places --release 2026-11-18.0 --bbox $BB -d ./pdx
merged 19690 places into :Place (19690 created) from s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/type=place/; run: b967a62d890b

$ relate run overture-to-graph --theme buildings --release 2026-11-18.0 --bbox $BB -d ./pdx
merged 13150 buildings into :Building (13150 created) from s3://…/theme=buildings/type=building/; run: c79c5a8c49af

$ relate run overture-to-graph --theme transportation --release 2026-11-18.0 --bbox $BB -d ./pdx
merged 21652 junctions (21652 created) and 63507 SEGMENT arcs (63507 created) from 13059 segments, in s3://…/theme=transportation/type=segment/; run: a69e3c85b40a

$ relate run overture-to-graph --theme divisions --release 2026-11-18.0 --bbox $BB -d ./pdx
merged 27 divisions (9 created), 34 division areas (34 created), 0 stub parents (0 created), 31 PART_OF relationships (31 created) from s3://overturemaps-us-west-2/release/2026-11-18.0; run: 3f82bac8b101
```

Wall time on a home connection (75 ms round trip): places 8 s, buildings 23 s,
transportation 24 s, divisions 10 s. `--release latest` picks the newest release.

What happens on the wire: the package lists the theme's part files, reads each file's
footer (concurrently), uses the row-group statistics on the `bbox` column to find the few
row groups that can intersect the box, and fetches only those groups' needed columns with
HTTP range requests. For the places run above that was 26 requests and 64 MB out of 12 GB,
nearly all of it footers; the summary's `details.reader` has the numbers
(`--json`).

Rules:

- A remote read needs `--bbox`. Without one the run is refused before any request.
- Access is anonymous. Private buckets are not supported.
- The box test is on each feature's bounding box, so a street or building that straddles
  the edge is included whole.

`geo-import` reads the same way, for any GeoParquet file or prefix, when you want the raw
columns under your own label rather than the Overture-specific shapes:

```console
$ relate run geo-import s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/type=place/ \
    --label Place --bbox $BB -d ./raw
```

And `geo-inspect` tells you what a file or prefix holds before you import it.

## 2. Through a DuckDB extract

If you want a local copy to re-import or share, or you want to filter with SQL first,
extract with DuckDB and import the file:

```sql
INSTALL httpfs; LOAD httpfs; INSTALL spatial; LOAD spatial; SET s3_region='us-west-2';
COPY (SELECT * FROM read_parquet(
        's3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/type=place/*',
        hive_partitioning=1)
      WHERE bbox.xmax >= -122.70 AND bbox.xmin <= -122.64
        AND bbox.ymax >= 45.50 AND bbox.ymin <= 45.54)
TO 'places.parquet' (FORMAT PARQUET);
```

```console
$ relate run overture-to-graph places.parquet --theme places -d ./pdx
```

For transportation, extract `type=segment` and `type=connector` to two files and pass
`--segments segments.parquet --connectors connectors.parquet`, or put them in
`type=segment/` and `type=connector/` subdirectories of one directory and pass that.

## What you get

| Theme | Nodes and relationships | Properties worth knowing |
| --- | --- | --- |
| places | `(:Place)` | `name`, `category`, `basic_category`, `address`, `locality`, `region`, `postcode`, `country`, `brand`, `website`, `phone`, `confidence` |
| buildings | `(:Building)` polygons | `name`, `height`, `numFloors`, `class`, `subtype`, `areaM2` |
| divisions | `(:Division)` polygons, `(child)-[:PART_OF]->(parent)` | `name`, `subtype`, `class`, `country`, `region` |
| transportation | `(:Connector:Junction)`, `(a)-[:SEGMENT]->(b)` per direction of travel | `class`, `foot`, `bike`, `car`, `oneway`, `maxspeedKph`, `name`, `lengthM` |

Keys are Overture's GERS ids, so re-importing or importing an overlapping box merges
rather than duplicates. See [the convention](../conventions.md#network) for the network
shape and `extensions/overture-to-graph/README.md` for every flag.
