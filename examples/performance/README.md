# What does a reusable spatial link cost?

A crew checks which neighbours of a site need inspection and which yard is responsible.
The answer changes when a site moves. Use the [observations](dashboard.md) to distinguish
a one-off lookup, a repeatedly queried shift and a refresh. These are synthetic controls.
For larger historical feeds see the [older release table](../../docs/benchmarks.md).

At 25,000 sites the v2 median NEAR build took 3,857 ms in the published in-memory
graph and 93 ms to create and index the directed SQL rows. The latter was 33,639 ms
with the v1 query plan. Both produced the same 49,650 unordered pairs. This comparison
is sensitive to optimizer decisions. Check the SQL plan before inferring a product gap.
Within the graph the conservative initial radius recovery estimate was about 175,500
queries, well beyond the 50 queries measured per trial. A direct query is a useful
starting point for a short shift.

## Reproduce

Run from this directory on Linux with Node 24, Python 3.12, Rust per the workspace
manifest, and the [Relate 1.7.0 CLI](https://github.com/relatedb/relate/releases/tag/v1.7.0). Use a disposable output
directory. The CLI test stages local binaries under a temporary XDG configuration.
Installation needs network access. The trials use generated inputs only.

```sh
python -m venv .venv
. .venv/bin/activate
python -m pip install -r requirements.txt
python -c "import duckdb; duckdb.sql('INSTALL spatial')"
npm ci --ignore-scripts
python -m unittest test_performance
cargo build --locked -p geo-import -p geo-enrich -p gtfs-to-graph -p geo-route
mkdir run
# Set BENCH_DISK and BENCH_POWER to the actual medium and power mode if known.
python run.py run/grid.jsonl
python native.py run/native.jsonl ../../target/debug
python report.py run/native.jsonl run/grid.jsonl > results.md
```

For a short run use `--trials 1 --sizes 1000` with run.py and
`--trials 1 --ceiling 1000` with native.py. CI uses the published npm lock and
native release builds for correctness only. It does not install the DuckDB Spatial
plugin or assert timings. For release profiling build with `--release` and pass
`../../target/release`. Disable neither Python assertions nor native error checks.
The JSONL header records software, checksums, host limits, profile and command.
Replace the recorded relative path to the binaries with your build directory.
The native sample used the 0.4.0 workspace code as of a0a21f7, Rust 1.99 debug
binaries with checksums in the header, and Relate 1.7.0. It is separate from the
published npm 0.4.0 and @relate/relate-wasm 1.7.0. No browser or dedicated disk
was involved. Cloud power mode is unknown. Other jobs shared the machine.

## What is measured

- One independent process for each engine, size and trial, reversing engine order
  each trial. Five paired warmups precede 50 paired keys, reversing query order
  each iteration. Probes use a fixed stride of 83. The SQL engine uses one thread,
  a unique ID index, geometry R-trees and indexes on the materialized joins.
  Relate uses the importer's default key and point indexes. Index availability
  does not guarantee planner use. V2 requires a spatial join for the SQL build.
  In v1 (023915b) the additional ID condition caused a nested loop. V2 isolates
  the distance join before excluding self. The direct queries are unchanged.
- A 100-column Cartesian grid with 10 m spacing, an inclusive 11 m radius, no self,
  and ten disjoint yards. Strict interior membership has no boundary ties.
  The independent arithmetic oracle checks total counts, ordered string keys,
  distances within 0.0000001 m and two-hop yard IDs for the probes and edge cases
  before timing and after each update. Timed results are consumed and checked.
  No claim of exhaustive pair verification. Graph relationships are traversable
  in both directions. SQL stores both orders. 1,000 / 10,000 / 25,000 points give
  1,890 / 19,800 / 49,650 unordered pairs.
- A 1% edit moves column 9 by 6 m into the next yard. The graph deletes affected
  nodes and incident links before reimport and re-enrichment. SQL updates points
  and rebuilds both joins. A second empty database receives a full replacement.
  Direct methods pay for the source edit. Stored methods pay for the complete
  shared refresh, including yard membership even for the radius task.
- Cost curves sum open, initial local module read where recorded, relevant imports
  and indexes, required link builds, optional edit or replacement phases and Q
  times the **base** warm median latency. They omit module import, process launch,
  verification, checkpoints, export and shutdown except where included in a measured
  phase. Replacement uses an already loaded engine. Curves do not measure queries
  against the edited distribution. Phase timings came from shared runs, so cache
  effects and unrelated indexes can affect them. Raw storage fields distinguish
  SQL checkpoint sizes, exported CSV bytes and graph link JSON bytes. The in-memory
  graph has no persistent database file.
- For each paired trial use the smaller of the difference of medians and the
  2.5th percentile of bootstrapped median per-key savings (2,000 draws, seed 617).
  Divide the largest observed extra preparation cost by the smallest such saving,
  rounding up. Require three or more trials and positive savings throughout.
  This is a sensitivity check for the fixed workload. Adjacent queries are correlated.
  Three runs cannot establish a population confidence interval or a general speedup.
  Query p50 uses the pooled median and p95 uses nearest rank. For three native trials
  p95 equals the maximum. Use the range and raw samples too.
- Native v2 adds local CSV fetch, cached byte access and independent CSV decoding,
  geometry candidate and refinement counts, and a full key check on reopen. The
  first consumer read can hit the OS cache. No WAN or cold disk latency is implied.
  Native v1 (4140452) includes the same dense, network and GTFS controls without
  the polygon case. Each native phase starts a fresh CLI process. Twenty route
  requests share one load. The 10 m chain has known directed lengths. The shuttle
  has two calls per trip, a 60 s initial wait and 120 s ride. Dense coincident
  joins reach 79,800 pairs at 400 sites. Database bytes include host metadata.
  Sampled resident memory at approximately 10 ms intervals can miss short-lived
  children or count shared pages twice. Combined peak uses simultaneous samples.
  Zero means no resident bytes observed. The monitor, OS caches and input generator
  are outside that total.
- Default grid ceilings are 25,000 sites, 100,000 logical links, 1,536 MiB and
  180 s. Native defaults to 10,000 rows, a 100,000-pair dense ceiling, 1,024 MiB
  and 120 s per phase. Larger 100k and 1M controls are reported as skipped.
  Consider available RAM and free space before raising limits. Polling cannot
  prevent every allocation. Stops and failures remain visible and do not enter
  summaries. A skipped or stopped trial provides no scaling evidence.

Regenerate the committed dashboard with
`python report.py observations/{polygon-linux,spatial-node24,linux-node24,host-linux}.jsonl > dashboard.md`
in Bash. Keep historical observations and add new files for changed builds, hosts or
workloads. Do not pool the historical M4 timings with these synthetic measurements.
