# Compare two files before opening a project

This example imports the first 1–256 rows per layer into a new temporary
store, previews a topology join and discards the store. It accepts local
GeoJSON and CSV with WKT. Use a unique, non-null key per file. Duplicate
keys can merge, so check input row counts against the selected node counts.
Use the same frame for both files. Omit the frame for WGS 84.

## CLI

Build [the current native commands](../../README.md) including
`geo-import` and `geo-enrich`. The script uses Python's standard library.
With the fixture configuration installed, run from the checkout root.

```sh
export XDG_CONFIG_HOME="$PWD/examples/data/xdg"
python examples/predicates/preview.py fixtures/predicates/items.csv fixtures/predicates/zone.csv \
  --frame Bench --wkt shape --key name --sample 32 --predicate intersects
```

Add `--from-where "n.key IN ['gate','hole']" --to-where "n.key = 'yard'"`
to reduce the result to `gate → yard`. Use trusted predicates. Press Ctrl+C
to cancel. The script stages at most 2 MiB per file under private temporary
names and removes the directory on normal return, failure or interruption.
It has no caller database argument.

## Dedicated module worker

Build and install the [current package tarball](../../browser/README.md)
in a Vite project. Copy [preview.mjs](preview.mjs) and
[preview.worker.mjs](preview.worker.mjs) beside the entry point. Pass
two local File objects from file inputs. Keep the worker separate from
persistent storage so a UI can terminate even a synchronous WASM call.

```js
const job = new Worker(new URL("./preview.worker.mjs", import.meta.url), {type:"module"});
cancelButton.onclick = () => job.terminate();
job.onmessage = ({data:{report, warning, error}}) => {
  job.terminate();
  if (error) return console.error(error);
  if (warning) console.warn(warning);
  console.table(report.samplePairs);
  console.log(report);
};
job.onerror = event => { job.terminate(); console.error(event.message); };
job.postMessage({left, right, options:{frame:"Bench", wkt:"shape", key:"name",
  predicate:"intersects", sample:32}});
```

Use `fromWhere` and `toWhere` for filters. The module function also accepts
an AbortSignal for cooperative cancellation between stages. The worker
uses an in-memory graph and accepts no persistent URI.

## Read the report

| Stage | Yard result | Meaning |
| --- | ---: | --- |
| Input | 540 + 83 bytes | File lengths, independent of decoded size |
| Possible | 15 × 1 | Filtered nodes in the two imported prefixes |
| Candidates | 11 | The target box index removes four disjoint boxes |
| Refinements | 11 | Test each surviving geometry pair. The hole and notch fail |
| Pairs | 9 | Exact intersections on stored coordinates |
| Density | 60% | Nine matches divided by fifteen possibilities |

The example pins contact tolerance to zero. At 25% density or higher
the example warns about large output. This is a planning heuristic.
`atLimit` means more rows **may** exist, even if the input length
equals the requested limit. `sampleTruncated` indicates a separate cap
of 300 returned pairs. Counts remain exact for the loaded, filtered keys.
A prefix is not a random sample. No whole-file estimate is extrapolated.
The byte and row caps bound input and pair count (65,536 possible pairs).
Complex polygons can still be expensive. Reduce `sample` or simplify a
copy for an initial inspection.

For an existing store, `geo-enrich --dry-run --json` includes
`details.search` for topology and full-geometry radius joins. An expanded
box is used for tolerant contact and radius searches. On a self-join
candidates include identity hits, refinements exclude them, and a
symmetric operation can test both orientations before storing one pair.
Point-index operations do not report these box statistics.

The [native tests](test_preview.py) compare against a Shapely scan and a
filtered write. [WASM tests](../../browser/test/preview.test.js) check
cancellation, budget errors, store isolation and a 400-pair result. The
[archive test](../../web/scripts/test-package.mjs) runs the worker in Chrome.
