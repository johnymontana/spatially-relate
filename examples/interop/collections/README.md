# Recover a paged municipal import before publishing

Two adjacent surveys use the same local parcel IDs. A closure in a
projected ArcGIS layer intersects a road. The task is to preserve the
correct identity even after an interrupted page and a retry.

## Replay without an account

The [recordings](recording.py) are synthetic response builders for two
reserved `.example` hosts. No sites, credentials, network calls, upstream
license or private records are required. All input, including an ID above
2^53, is authored for this exercise. They are not captures of real people
or municipal records.

```sh
python -m pip install -e 'examples/py[collections]' pytest
python -m pytest examples/py/tests/test_collections.py -q
python examples/interop/collections/replay.py /tmp/collection-review
```

Use a new folder and installed `geo-import` and `geo-enrich` extensions.
Both sources span two pages. Each yields three distinct records and one
identical duplicate. One record has a hole. A coded value reads `Closed`.
The UTC timestamp retains millisecond precision. Null and zero retain
different meanings.

The [replay](replay.py) runs `--plan` before each staged load, applies
upload, decode and feature limits, and checks the graph before renaming
the directory. Try this in the published graph.

```cypher
MATCH (c:Closure)-[:CLOSES]->(r:Road)
RETURN c.key AS closure, r.key AS road
```

Expect `city/4/9007199254740993` to close `streets/road/1`.
`survey/parcel/1` and `city/4/1` remain distinct. The test joins a
fictional closure geometry, it cannot establish a real road closure.

## Adapt a permitted export

Use [capture](../../py/spatially_relate/collections.py) with a local copy
of the metadata, an explicit spec and a callable like `Recording`. Look
at the normalized `discover(kind, metadata)` before selecting a layer.
For a restricted source, match the generated requests to approved files
in a private directory. For live service use, provide your own authorized
transport. The example has no built-in network client.

```python
from spatially_relate.collections import capture, discover, Incomplete
from recording import Recording  # run alongside this file

source = Recording("ogc")
print(discover("ogc", source.metadata)["format"])
try:
    data = capture("survey.sqlite", source.spec, source.metadata, source,
                   max_pages=10, max_features=500, max_bytes=2_000_000)
except Incomplete as error:
    print("No publishable collection", error)
else:
    print(data["audit"])
```

The transport takes a credential-free HTTPS request and returns
`(status, revision, body_bytes)`. It must independently allowlist the
exact host and path, refuse redirects, enforce a response size and timeout
while reading, and bind responses to the **same** immutable upstream
revision. Use credentials only inside a trusted transport. Never put
tokens into URLs, spec fields, revision strings, logs or saved graph
properties. Select public fields explicitly. The adapter suppresses raw
transport errors, refuses credential-like field names and keeps upstream
URLs out of its checkpoint. It cannot detect arbitrary secrets in business
data. Treat the SQLite contents and generated layers as sensitive.

| Source | Supported contract | Evidence for completion |
| --- | --- | --- |
| [OGC API Features](https://ogcapi.ogc.org/features/) | One collection descriptor, GeoJSON items, advertised CRS84 or EPSG:3857, WGS84 bbox, property projection and increasing numeric `offset` links | Same trusted `numberMatched` on every page, no remaining next link and exactly that many distinct IDs |
| [ArcGIS FeatureServer](https://developers.arcgis.com/rest/services-reference/enterprise/query-feature-service-layer/) | Query-capable layer, object ID field, bounded `returnIdsOnly` response, explicit `outFields` and stable ID chunks limited by `maxRecordCount` | Every requested ID present, no conflicting records, no unresolved `exceededTransferLimit` and the complete inventory accounted for |

For OGC, pass the collection object from discovery, pin its items URL and
copy any HTTP Content-Crs URI into a `contentCrs` member of the replay
envelope. The default is CRS84. Only services supporting this field and
offset selection are applicable. Relative next links may omit filters.
The adapter reconstructs the pinned query and rejects changes to filters,
origin, path or pagination semantics. Unknown totals and opaque continuation
tokens need a different adapter. For ArcGIS, select layer metadata
including field types, domains, extent and ID field. The reader handles XY
points, paths and simple disjoint or nested, closed rings. Intersecting or
touching rings, true curves and Z or M coordinates require preparation.
Normalize geometry to longitude, latitude. Use only 4326 or 3857 here.
Resolve coded labels separately, storing both `CODE` and `CODELabel`.
Dates are UTC milliseconds. Use integer or string IDs through the entire
capture process, before any JavaScript numeric conversion.

## Stop, resume and replace

Run one writer per checkpoint. A page and its continuation are committed
in one SQLite transaction. On retry, the last committed page must still
have the same digest. Earlier pages rely on the transport's pinned revision.
A changed query, inventory, CRS, conflicting duplicate or drift requires a
fresh staged edition. An identical duplicate increments the audit counter.
A transfer-limit page contributes no rows until a smaller request succeeds.
Timeouts and HTTP 429 stop the attempt. Honor the agency's retry interval
and rate limits before retrying. No automatic network retry occurs.

Default caps are 100 completed data pages, 8 MiB input and 10,000 distinct
features. Maximums are 1,000 pages, 32 MiB and 10,000 features, with at most
1,000 rows and 2 MiB per response. The audit byte count covers admitted
data pages. Validation probes, retries and ID discovery also consume the
per-attempt input limit. Projection and feature assembly use memory
beyond the input cap. Choose smaller regions as needed. Never delete
from an active layer on incomplete evidence.

**Browser.** Supply the three generated GeoJSON files to
[importCollection](import.mjs) as `{Parcel, Closure, Road}` using File
objects and an empty store. It uses `store.plan` and per-operation limits.
Check the returned endpoints before making that store active. A failed
attempt must be discarded. This path avoids cross-origin requests and
credential storage in the browser. Live service access depends on CORS,
provider permission, storage and attribution requirements. Record those
terms, the offline retention period, allowed fields, query bounds and
revision with each actual handoff. Recheck the license on refresh.
See [ADR 0061](../../../docs/adr/ADR/0061.md).
