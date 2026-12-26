# Can a worker hand a usable map to the main thread?

Run from the repository root with Node 24, Python 3.12, Chrome or Chromium
and the two checked-in npm locks. The runner builds a temporary Vite production
bundle, serves it on loopback and profiles the published package. Use a new
output path. No external map services, location data or GPU counters are required.

```sh
npm ci --prefix web
cd examples/performance
npm ci --ignore-scripts
# Set CHROME_BIN if the default Chrome channel is absent.
node ../../web/scripts/profile-pages.mjs my-pages.jsonl
python page_report.py my-pages.jsonl > my-results.md
```

Append `--smoke` to the Node command for a 64-building correctness check only.
The summary requires the full sweep. [Recorded browser results](../pages-results.md)
use an x86 Linux cloud host. Treat them as a starting point for device tests.

## Read the result

- Each of three contexts per fixture starts with a fresh page, reloads and opens
  another worker, then repeats with the two core modules explicitly prepared
  in Cache Storage. That last step excludes cache seeding. Raster stays a
  separate dynamic import until after the transfers. A reload can refetch
  large binaries. Inspect actual Resource Timing entries in the raw JSONL.
  Zero transfer refers to this worker, including the preloaded case.
- The reference uses 1,024 buildings, 128 sections and 2,048 distinct links.
  Each building has two roads within 40 m. Half have courtyards. Vary one factor
  at a time, subdividing edges into four segments or replacing missing heights
  with numbers. For every send check all coordinates within 0.000000051 degrees,
  ring structure, string IDs above 2⁵³, null and zero heights, the two expected
  source IDs and a 20–25 m distance band. Each worker sends each format three
  times, reversing order across rounds and trials.
- Query measures a separate ordered association scan. Export includes the public
  exporter or page call, including its internal query and encoding. Those substeps
  are unavailable separately. Transfer spans postMessage through receipt,
  including scheduling. Decode reconstructs drawable polygons. Render includes
  canvas paths, two animation frames and a synthetic hit test returning the first
  building ID. First paint is the page shell. First pick includes import, join,
  the control scan and the first send. Usable measures one send through pick.
  Timer delay measures maximum lateness of a 10 ms pulse, a responsiveness proxy.
  This is a canvas control, not a complete WebGL viewer or physical input test.
- Payload is UTF-8 text or transferred buffers plus the JSON byte size of string
  key arrays. It excludes structured clone framing. Buffer bytes are the actual
  detached ArrayBuffers. V8 serialization in the [Node control](../../../docs/column-benchmark.md)
  measures a different boundary. Page limits bound each read. This experiment
  batches all pages into one message and holds the full result for drawing.
- The page heap is sampled after each send. Worker WASM memory counts exported
  linear buffers, including unused capacity. After closing the store the worker
  can still hold those buffers. After termination, clearing canvas state and a
  forced page collection, sample again after 200 ms. Linux RSS sums the browser
  processes reported by Chromium every 100 ms, including shared pages. Brief
  peaks may be missed. It cannot identify retained memory of one class. GPU
  allocations and isolated worker heap are unavailable. Do not add the heap and
  WASM figures to RSS.
- The [reduced entry proposal](https://github.com/johnymontana/spatially-relate/issues/44)
  should compare its actual production bundle against the two core WASM files
  and rerun first pick under identical cache conditions. On this machine those
  two files accounted for 28,415,526 raw bytes. Changing a page limit cannot
  remove that startup cost.

On the five-position nullable control a page of 256 read four pages, moved
172,080 buffer bytes and used about 55% fewer estimated payload bytes than text.
Its median usable time was 64.4 ms against 66.7 ms for text. A limit of 64
increased median usable time to 100.7 ms. Start with 256 for this dataset and
measure tail latency, memory and coverage before choosing a different limit.
These small trials do not establish a general speed advantage.
