# Find and review rejected features

Use a **fixed local snapshot**. Start with inspection. It reads the
source without writing a graph, repairing input or recording a run.
These flags apply to general feature readers, excluding OSM PBF and GTFS.

```sh
relate run geo-inspect fixtures/geometry/rejections.csv --wkt-column shape \
  --key name --validate --full --report-limit 2 --json
```

The first page has rows 2 and 4. Repeat with `--report-offset 2` to get
rows 5 and 6. `details.rejections.nextOffset` is null at the end.
The four errors are a missing key, unreadable record, out-of-range
coordinate and self-crossing polygon. The [fixture](../fixtures/geometry/rejections.csv)
still contains all seven rows.

## Download just the report

The [CLI exporter](../examples/conversions/rejections.py) writes one JSON
object per rejection. Check the exit code and discard partial output on
error. Use a new destination. Each page scans the source again. Keep its
revision, sidecars, selected layer, order, CRS, key and filters fixed.

```sh
python examples/conversions/rejections.py fixtures/geometry/rejections.csv \
  --key name --wkt-column shape --page-size 2 > survey-errors.jsonl
```

In a browser with a file picker, select the destination from a user
gesture and pass its handle to the worker. Copy the
[writer](../examples/conversions/rejections.mjs) beside the worker.
Use a local File from a file input. The writer checks page order, stops
on an incomplete scan, closes on success and aborts on failure or cancel.

```js
// In the click handler, send the selected source file and destination.
const handle = await window.showSaveFilePicker({suggestedName:"survey-errors.jsonl"});
worker.postMessage({file, handle});
```

```js
// In the worker that owns the open graph
import {saveRejections} from "./rejections.mjs";
self.onmessage = async ({data:{file, handle}}) => {
  const count = await saveRejections(graph, file, await handle.createWritable(),
    {key:"name", "wkt-column":"shape", "report-limit":100});
  self.postMessage({rejected:count});
};
```

Where the picker API is unavailable, send one `details.rejections` page
at a time for download or use the CLI exporter. Keep full command output
private. History, source names, warning text and sample values can contain
sensitive data. Use neutral filenames and credential-free inputs.

## What a page means

- `version: 1` uses a one-based reader row ordinal. Count decoded features
  and record errors, excluding file headers. This can differ from a text
  line number, particularly with quoted newlines, reader-level spatial
  pruning and formats that omit null geometries. For a directory the
  ordinal spans the ordered stream. Null geometry filtered by the reader
  is counted separately in `reader.rowsWithoutGeometry` on import.
- Each entry gives `row`, `layer`, `code`, `field`, `severity` and `hint`.
  Simple layer identifiers are retained, otherwise `selected` or `default`
  identifies the layer context. No source path, property values, feature
  IDs, raw exception text or coordinates enter these entries.
- `total` and `counts` describe the full considered portion. `entries`
  contains at most `--report-limit` (1–100, default 20). `truncated`
  indicates that this page alone omits some entries. Follow `nextOffset`
  even when the input cursor is null. Never feed the report offset to
  `--offset`. Page offsets start at zero.
- Inspection samples unless given `--full`. Use `--validate` to check
  topology and encoding beyond the row-size sample. Import validation
  checks 2D geometry after reprojection and clipping, before simplification
  and rounding. An import can still fail on a vertex limit, H3, a schema
  error or a write. A fatal source error or `--strict` stops the command.
  Use non-strict inspection to obtain a full report first.
- For `invalid_geometry` the `hint` names the rule that was broken, such
  as a ring that crosses itself or two parts that overlap. A strict
  import puts the same words in its error.
- Topology is checked on the coordinates as written. Sides along ±180°
  or a pole are ordinary edges, and a region cut in two at the
  antimeridian is valid. A polygon with an edge across the antimeridian
  is checked as one continuous shape. A ring that goes round the globe
  without sides along ±180° and the pole is rejected, because either
  side of it could be the inside.
- `record_decode` and `crs_transform` happen before selection.
  `missing_key`, `invalid_geometry` and `geometry_encoding` follow selection.
  Only the latter three consume feature offsets. Capacity stops exclude
  errors belonging to the retry. A complete report for one window is
  still only about that window. Check the import status and continuation.
- The default keeps the existing import policy. Add `--validate` to
  reject invalid topology. With `--strict` the first rejection is fatal.
  Validation never infers a repair. It cannot recover Z/M, establish
  survey accuracy or infer a floor connection.

## Check the actual import

```sh
relate run geo-import fixtures/geometry/rejections.csv --label Survey \
  --wkt-column shape --key name --validate --json -d ./checked-survey
```

Expect three feature rows, four skips and the same four reason codes.
Ordinary retries merge stable keys and record another run. To get a
second report page without another write, use the inspection exporter
on the matching snapshot. Inspecting reads each page again, so select
a larger page when possible. Only the retained diagnostics are bounded
here. Input buffers, graph storage, key tracking and column analysis
have their own costs.

For browser `windowSize`, the last returned command summary describes
the final window. Use `details.execution.committed`, `execution.skipped`,
`execution.rejections` and `execution.windows` under `details` to check
cumulative writes, the combined rejection page and per-window counts.
A final empty window cannot erase earlier errors. A cancellation can leave
confirmed batches on disk. Check the attached execution report and
verify keys before resuming on the same snapshot.

## Repair only on request

[The review example](../examples/conversions/review_repair.py) uses Shapely
on the synthetic bow tie. The first command quarantines it in the report.
The second creates a **new** candidate containing two polygons and an
audit entry with the source key, revision, operation, version, result and
review status. The script refuses to overwrite a candidate and never
imports it. Check the actual boundary, area and affected links before
accepting any replacement.

```sh
python examples/conversions/review_repair.py
python examples/conversions/review_repair.py --repair proposal.json
```
