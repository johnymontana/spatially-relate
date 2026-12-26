# Field qualification report

Use the [device protocol](DEVICES.md), [crew assignment](INSPECTION.md)
and [Linux gateway](GATEWAY.md) for replication. This is a software
control. No mobile, gateway or kiosk configuration has been approved
for disconnected recording.

## Proposed acceptance limits

Confirm with the crew before a trial. On each bounded workload require
20 consecutive cold starts offline, at most 5 s each to the verified
list, diagram and route, selection p95 at most 200 ms, every warm reroute
within 1 s, and at least 30% available working memory throughout the shift.
Also require zero off-origin application requests, a successful recoverable
backup, zero missing acknowledged records, zero duplicate outcomes, correct
IDs and no thermal shutdown or out-of-memory termination. On 4 GiB the
whole-system working set allowance is 2.8 GiB. Include the OS and all
clients. Summed browser RSS alone cannot determine this. Record exceptions
and review any workload size or threshold change as a new trial.

## Workloads and support

| Workload | What is included | Scope and decision |
|---|---|---|
| warehouse1 | Hall 3 local frame, one inventory point and four drive arcs | Desktop timing checked. Physical unverified. |
| region1 | Same inspection corridor, 100 m context, 10,000 synthetic assets | Desktop timing checked. Physical unverified. The street network remains small. |
| Full Portland showcase | Local reference manifest, 157,352 nodes, 303,800 relationships, 23,075,808 part bytes | Unsupported in this field viewer. Use the explorer on a workstation. A production field export would need separately licensed, bounded sources and a validated boundary margin. |

Portland reference manifest SHA-256
`aab23b6c88e47ee3ad6993b7655a647b38f121e4a4d67657cda3acac9e8d0fb6`.
This identifies the local manifest inspected for sizing. It does not
authenticate all underlying downloads. Each bounded input hash is in
the raw samples. The inspection projection omits Asset from graph joins
and retains separate on-demand pages. All runs use drive from A to B.

| Device or runtime | Warehouse | 10k region | Portland | Shift and recovery |
|---|---|---|---|---|
| Linux x86-64 Chromium | See desktop samples | See desktop samples | Unsupported | Software recovery pass, shift unverified |
| x86-64 native pipe | [20 launches](gateway-x86.json) | Unverified | Unsupported | Forced worker exit pass, power unverified |
| 4 GiB ARM64 Debian gateway | Unverified | Unverified | Unsupported | No board test |
| 6 GiB Android Chrome | Unverified | Unverified | Unsupported | No device test |
| Android WebView | Unverified | Unverified | Unsupported | Host and policy unverified |
| iPhone and iPad, browser and installed | Unverified | Unverified | Unsupported | Separate upgrade and eviction trials required |
| Managed kiosk | Unverified | Unverified | Unsupported | Policy and retention unverified |

## Measured desktop controls

Debian 13 Linux x86-64, AMD EPYC 9V74, 16 GiB cgroup limit, Chromium
156.0.8078.79, headless, 390 × 844 CSS pixels. Relate WASM 1.7.0
and spatial 0.4.0. Each block alternates the two workloads and the
two modes for 80 launches. One control used the development bridge
(59,684,718 bytes) and receipt
`e573064eb14561aea94e6dbbdd27b01c0fe64c16822443858193313143d308e5`.
The later build includes the device checks and attribution, the
optimized bridge (11,588,321 bytes) and receipt
`e861227557d5ead3aabc98fe2244720cff22ca5f125837e7b3716ac00940f36b`.
Use within-build comparisons. Concurrent builds and background load
can affect latency. The development run discarded an exploratory
multi-tab attempt before collecting the single-tab data.

Run the [Linux profile](OFFLINE.md#profile-on-linux). The harness
closes extra restored tabs, shuts down the origin server, refuses a
zero RSS reading, checks each visit list and exercises both directions.
After round one the pending event must return once. Round two updates
the edition, reconciles, acknowledges twice and rolls back. Each later
launch rechecks that event exactly once in the warehouse. This tests one
event across restarts, not a full shift of region edits. Run the summary
against the [development](desktop.jsonl) and [optimized](optimized.jsonl)
readings. Check the process exit and external request count as well.

```sh
python examples/field/summarize.py examples/field/desktop.jsonl
python examples/field/summarize.py examples/field/optimized.jsonl
```

Each row below covers 20 starts and 200 measurements of each operation.
Times are milliseconds. p95 uses nearest rank. Memory shows median
and maximum of each launch's sampled browser-tree peak in MiB. See
[the sampler definitions](OFFLINE.md#profile-on-linux) for exclusions.

| Build | Site | Graph | Cold median / max | Reopen median | Selection p95 | Reroute p95 / max | RSS median / max | Timing |
|---|---|---|---|---|---|---|---|---|
| Dev | region | full | 2994.5 / 4042 | 2458.0 | 3.3 | 2.6 / 8.3 | 959.5 / 1000.5 | pass |
| Dev | region | visits | 2063.5 / 3108 | 1382.5 | 3.2 | 4 / 13.3 | 938.6 / 1003.9 | pass |
| Dev | warehouse | full | 1917.5 / 2746 | 1400.5 | 3.1 | 4.3 / 9.1 | 976.6 / 1002.0 | pass |
| Dev | warehouse | visits | 2002.5 / 2687 | 1380.0 | 3.7 | 3.9 / 38.4 | 924.4 / 1003.0 | pass |
| Optimized | region | full | 2982.5 / 4093 | 2064.0 | 2.2 | 2 / 9.3 | 873.1 / 911.1 | pass |
| Optimized | region | visits | 1715.5 / 3174 | 896.0 | 4.1 | 4.7 / 14.5 | 842.1 / 897.8 | pass |
| Optimized | warehouse | full | 1730.5 / 2384 | 920.0 | 3.9 | 2.7 / 38.1 | 852.7 / 897.0 | pass |
| Optimized | warehouse | visits | 1683.5 / 2829 | 912.5 | 4.2 | 4.7 / 12.5 | 860.9 / 891.3 | pass |

Both runs ended with zero external requests and passed the timing gates.
With the optimized build and the regional workload, the inspection
projection shortened median readiness by 1,267 ms (42%) and reduced
median sampled peak RSS by 31 MiB. Maximum sampled RSS fell by 13.3 MiB.
On the tiny warehouse workload the median rose 8.2 MiB. Prefer the full
graph there when the inventory matters. These are observations from
one host and do not establish a general memory bound.

The regional graph input fell from 326,381 to 1,247 bytes. Four page
requests transferred 28,179 bytes, retaining 14,308 bytes in the
two-entry worker cache. Warehouse transfers were 136 bytes from one
34-byte page. The grid was enabled. The browser still installs the full
source for backup. The smaller payload provides no hard guarantee on
process peaks. Stop if the device cannot maintain headroom, reduce layers,
choose a smaller project or use the catalog list without graph operations.

## Failure evidence

| Injection | Software control | What to verify again on hardware |
|---|---|---|
| Low disk and interrupted replacement | [Storage tests](../../web/scripts/test-vault.mjs) refuse activation, preserve v1, resume v2, abort migration and recover | Real quota, flash exhaustion and recovery from power loss |
| Corrupt or missing files | [Field tests](../../web/scripts/test-field.mjs) reject changed bytes, report missing island, retain warehouse and diagram without grid | Eviction and interrupted installation |
| Two tabs, suspended or lost writer | Frozen writer excludes competitor, new page reclaims after close | OS suspension, lock, wrapper and forced stop |
| Revoked or missing APIs | Denied location uses manual entry. Unknown persistence prevents writes in the optimized run. | Revocation during a save, camera controls and managed export restrictions |
| Stale service or clock | [Route tests](../../browser/test/routes.test.js) reject wrong service day and disregard expired or future updates | Device clock drift, timezone and date rollover |
| Stale fix or floor mismatch | [Observation tests](../../browser/test/field-records.test.js) require review of stale, future, cross-level and ambiguous positions | Real accuracy and floor transitions |
| Save failure and duplicate receipt | [Journal tests](../../web/scripts/test-journal.mjs) abort before success, restore backup, retain one ID after replay | Power interruption while committing and restoring |
| Memory pressure | Admission stops a one-MiB budget, then the list and inspection-only modes work | OS kill and recovery under a real workload |

No eight-hour shift, isolated device GPU memory, sustained temperature,
system pressure, storage writes, frame misses or external battery readings
were measured. Those remain unverified. Capture timestamped raw device
measurements at fixed intervals, include thermal throttling and energy
per hour, and inspect the minimum free working set across the shift.
An unsupported tier cannot be promoted by passing a desktop simulation.
