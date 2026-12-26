# Parallel-road evaluation

The public ladder is wholly synthetic. No observation, direction,
coordinate, road identifier or timestamp in the files comes from a real
trip. The two opposing one-way roads and six connecting streets were
invented for this test. The five eastbound blocks on the lower street
form the reference. Eleven fixes five seconds apart include deliberate
errors of up to 13 m. The missing-road test removes block three in
a disposable graph, leaving the upper road intact.

Install the [example environment](../tools/README.md#requirements),
`examples/py[geo]` and the native commands. Run
`python examples/trace/corridor.py` from the root. Set `XDG_CONFIG_HOME`
to the absolute path of `examples/data/xdg` if using that installation.
Hashes pin the CSV and PBF. CI runs without a network. Only regenerating
the synthetic files with `generate.py` requires the `osmium` Python
package. Review any new digest and edge changes before updating `case.json`.

## A local field test

To use a recording you have permission to process, work outside this
checkout and outside all site or CI directories. Keep the case and
outputs private even after removing identifiers. A distinctive route
can still identify a journey.

1. Record permission, provider, licence, edition, mapped area, sampling
   interval and any reported horizontal accuracy locally. Remove both
   endpoints with enough margin to hide origins and destinations.
   Exclude unique identifiers, dates, payloads and sensitive stops.
2. Save a bounded OSM road PBF, filtered to necessary tags, and
   `fixes.csv` with exactly `second,longitude,latitude`. Use increasing
   integer relative seconds and WGS84. Treat every outage or clock
   reset as a separate case. This example uses time for ordering only.
3. On a map independent of the predictions, mark junctions crossed,
   direction, unresolved branches and the confidence of each reference
   block. Match the annotated itinerary to `SEGMENT.key` in the drive
   import before inspecting any reconstruction. Exclude disputed cases
   or label them separately. The corridor score tests direction and
   membership. It cannot validate exact timing or lane position.
4. Create `case.json` following the synthetic example, using the local
   PBF basename, its SHA-256, the CSV digest, the directed key list and
   one reference piece prefix ending in `/` for removal. Replace
   `synthetic` with `rightsReviewed: true` and `endpointsRemoved: true`
   **only after** completing the checks. These flags record an operator
   decision. The program cannot infer permission or anonymity.
5. Use a local Python session with `examples/trace` on the import path.
   Do not replace tracked files or publish the returned maps.

```python
from corridor import evaluate

for missing in (False, True):
    metrics, roads, observations, layers, competing, gaps = evaluate(
        missing=missing, folder="/private/case"
    )
    print(metrics.round(3))
```

Use the mapping cell in notebook 16 locally to review the returned
layers. Count each directional off-corridor traversal, divide by reported
traversals and pair that rate with movement coverage. Unmatched metres
are summed WGS84 chords for uncovered movements of at least ten metres.
The same 24 m radius and 190 m transition limit apply to both network
editions. Leave failed transitions open. Inspect competing candidates
before accepting the result.
