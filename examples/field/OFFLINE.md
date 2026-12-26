# A local inspection viewer

The [field corpus](README.md) has a separate worker application.
Use it on a dedicated, trusted origin. The ordinary demonstration
website can use external services. It does not install this worker.

## Build and distribute

Use Node 22 or newer, the [browser build requirements](../../browser/README.md#development)
and matching workspace commits. Prepare on a connected workstation.
At the repository root, choose an unused directory. The optional
`--large` exercise also needs the Python dependencies in the corpus guide.

```sh
npm ci --prefix web
npm ci --prefix browser
npm run build --prefix browser
work=$(mktemp -d)
python examples/field/corpus.py --output "$work/sources" --large
node web/scripts/field-pack.mjs build "$work/crew" "$work/sources"
node web/scripts/field-pack.mjs verify "$work/crew"
tar -C "$work" -czf "$work/crew.tgz" crew
```

Omit the source directory argument to build the six committed editions.
The large exercise adds two 10,000-asset editions. Compare the printed
SHA-256 of `receipt.json` using an independent trusted channel. Copy
the archive by USB or download it from an authenticated distributor.
Inspect and extract into a new directory. Before serving, set
`FIELD_RECEIPT` to the independently supplied value and repeat the
verify command on the receiving workstation. The receipt covers
`sw.js` and `catalog.json`. They pin the service worker bootstrap,
application and source bytes. An adjacent checksum alone cannot
authenticate a replacement bundle. The example uses no signing key.

Review the catalog before installation. It records format 1, Relate
1.7.0, spatial package 0.4.0, dates, training expiry, local projection,
extent, margin, source, layer counts, expected visits, asset lengths
and hashes. Disk payload excludes the small bootstrap files, HTTP
metadata, decoded graph, memory copies, backups and updates.
Keep the whole directory together under a stable path ending in `/`.
Use a trusted HTTPS server or local loopback for a desktop rehearsal.

```sh
python -m http.server 8765 --bind 127.0.0.1 --directory "$work"
```

Open `http://127.0.0.1:8765/crew/` using the same browser profile
each time. Do not expose the build workspace on a public interface.
When serving an extracted copy, serve its parent containing only
the reviewed viewer. Serve JavaScript modules and WASM with appropriate
MIME types. No installation from `file:`. Do not reuse the scope for a
different application.

## Preflight

1. Review coverage, bytes, editions and attribution. Select **Install for
   offline use**. Wait for **Installed**. Installation checks each required
   file and places it under a cache name containing the scope and catalog
   digest. Unsupported formats stop at schema validation.
2. Select an edition and **Check readiness**. Confirm the expected gate,
   footprint IDs, coordinate frame and 1,000 m route. Close the direct
   road. Confirm 1,600 m outbound and an unreachable return. Reopen it.
3. Disconnect, close the browser completely and relaunch the same URL.
   Check again before departing. A viewer without a controlling service
   worker cannot claim offline readiness. Restore missing files by
   reprovisioning from a verified copy on the same trusted origin.
   Do not clear origin storage containing unsent work.
4. The optional grid is a single fictional PNG at zoom 0 in a PMTiles v3
   file, independently decoded by the package validator. No geographic
   reference map is implied. A missing grid leaves the SVG diagram and
   result list. The ontology is bundled in the worker. Icons, SVG
   symbols, system fonts and style are local. No remote sprites, glyphs,
   terrain, live source or inference are required. The viewer makes no
   elevation claims.

On the first installation the browser reads local assets from its own
origin. Afterwards the service worker serves cache entries only and
rejects external requests. A secure context, supported browser storage
and Web Crypto are required. A browser can evict caches and independently
check for service worker updates. Use OS networking controls where the
device itself must remain disconnected. Test each runtime separately.

## Audit

```sh
node web/scripts/test-field.mjs "$work/crew" 20
```

The test uses Playwright with Chrome or an explicit `CHROME_BIN`.
It binds loopback on an ephemeral port under `/crew/`, exercises every
edition at 390 px, then stops the server and starts new offline browser
processes with one profile. It checks known IDs, geometry joins,
UTF-8 export, directed routing, closure, pan, reload and missing-file
fallbacks. It rejects changed bytes of identical length, unsupported
formats, missing dependencies and inadequate routing margin. The audit
counts application requests visible to Playwright. Browser background
traffic and OS connectivity require separate device-level measurement.
CI runs a two-restart smoke test with a small package.

For local native preparation with Relate 1.7, set `DO_NOT_TRACK=1` and
`RELATE_TELEMETRY=0` before launching the CLI or MCP process. Use the
[read-only stdio configuration](../../mcp/README.md#start-a-read-only-session)
with a fixed disposable or read-only database and no release aliases.
The field viewer does not launch a native process. Preparing public
data or models separately can disclose client IP, URL, requested
bounding boxes or model IDs to providers. Hosted inference can transmit
prompts, tool outputs and location data. Neither hosted inference nor
a model download occurs in this exercise.

### Desktop result

On Debian 13 x86-64 with Chromium 156.0.8078.79 the eight-edition
debug build occupied 77,755,341 payload bytes. Catalog SHA-256 was
`76d37d90451b72056564fcfbbc73788f824de72d24df862ac108f089ddaad7bd`.
The [20 fresh-process results](restarts.csv) alternate between warehouse
and regional editions. Time includes launching Chromium, loading the
page, selecting the edition, checking the graph and getting a route.
The ten warehouse runs took 1,311–2,875 ms with median 2,186.5 ms.
The ten regional runs took 2,822–3,808 ms with median 3,222 ms.
Every route and visit check passed. The request monitor saw zero
third-party requests. The optional grid returned the expected local
503 after intentional eviction. The island failed with its missing
filename while the warehouse stayed usable. This is a desktop control
before adding observation storage. Mobile runtimes, battery, thermals,
privileged browser traffic and real power interruption remain unverified.

## Retain a project and recover a previous edition

The shell contains immutable exercise inputs. **Check readiness** creates
a disposable graph. In **Offline projects and backups**, **Activate or
resume** retains the selected project for editing. The list shows
available editions in the selector, active and staged projects, previous
edition, pending records and checkpoint. Storage figures are bytes.
Current combines both retained source copies. Transfer is the selected
part, often already available in the installed cache. Decoded uses an
eightfold source allowance for parsing, excluding engine memory.
Journal is serialized observation size. Backup allows twice the
retained inputs and journal. The preflight asks for three copies of
the selected part, two of the journal and the larger of 8 MiB or a
30% working reserve. These are planning estimates. A later write can
still fail. A low estimate or failed commit cannot acknowledge a save.

- Request persistence if allowed. Back up even when granted. Private
  browsing, eviction, profile loss and clearing origin data may remove
  everything. Do not use an unqualified browser for sole custody.
- The writer verifies the complete small local file first, then
  checkpoints 64 KiB pieces. **Pause** leaves a verified prefix. Resume
  rechecks the source and saved pieces. This resumes local application
  of a provisioned file. There is no HTTP range downloader. **Cancel
  stage** discards only staging. The previous graph stays current
  until the candidate IDs, counts, joins and route pass.
- **Acquire writer** reopens the active snapshot with the current
  catalog. One tab holds the project lock. A second can view an
  independent copy. A revision notice marks that reader stale. Refresh
  and check again or acquire after the original writer closes. Never
  force a suspended tab to yield. **Close writer** drains the current
  operation and frees the graph. If a context dies, retry after the
  browser releases its lock. Unsupported locks, quota or storage leave
  the disposable viewer available without confirming writes.
- **Roll back** validates and swaps the previous and current editions.
  **Forget previous** discards the inactive copy after confirmation.
  Keep independent backups before pruning. The test migration reads
  a version-0 record with one `current` slot and checks it in a worker
  before saving version 1. Other storage versions are rejected.
- **Back up** downloads a private JSON file containing verified edition
  sources, optional rollback data and the observation journal. It is
  unencrypted and excludes unfinished staging. Use OS-protected,
  encrypted storage. Keep the verified viewer archive separately.
  Check the download and its destination. **Remove project** confirms
  the pending count and clears only source editions, keeping observations
  and the package cache. Restore into an empty project slot with the
  same catalog. Verify the backup's origin. Its checksum detects damage
  and does not prove authorship. A differing local journal requires
  reconciliation before restore. A separate journal commit can survive
  an interrupted project restore. Retry with the same file.
- Reinstall a verified shell after full eviction, then restore the
  backup. If independent backups and local storage are both lost,
  the application cannot reconstruct unsent observations.

The [two-tab exercise](../../web/scripts/test-vault.mjs) runs during
the first offline restart. It checks competing writers, stage replay,
a stale client, ownership after reload and close, rollback, backup
and restore, a revoked quota, an incompatible record and injected
transaction aborts at activation and migration. These are software
faults in Chromium. Test real suspension and power loss separately.

## Working memory and layers

Before loading, set **Available memory budget** to a measured allowance
after reserving space for the OS, other tabs, background apps and safety
margin. The initial 1,792 MiB is a desktop rehearsal allowance. The
planning estimate reserves 1,280 MiB for the browser and engine, twice
the WASM bytes, eight times the selected JSON size, 8 KiB per graph row
for indexes, 16 MiB for the tiny training network and 32 MiB for display.
These are conservative scenario inputs. A transfer limit or this
admission check cannot prevent an OS from reclaiming a process.

* **Full graph** includes Asset. For a smaller region choose the
  warehouse edition. These selections change the synthetic workload.
  A different area requires a prepared pack with verified context.
* **Inspection graph** keeps all junctions, roads, sections, footprints,
  date-line controls, original extent and 100 m margin. Asset is absent
  from graph queries. **Next asset page** requests a verified page of up
  to 256 features, 64 KiB maximum, with two pages retained in the worker.
  The display replaces the previous page. The full source, indexes and
  projections consume extra disk space. Backup and durable staging still
  use the original bytes. Missing optional pages do not erase the graph.
* **Read-only reference list** shows expected IDs from the catalog.
  There is no fresh query, routing answer or local save in this mode.
  Back up unsent work before reducing storage or changing profiles.

**Inspect first visit** queries the current graph. Close and reopen
the road to reuse its drive snapshot. Project changes, remote tab
updates, expired editions, budget and layer changes require a fresh
check. Release the writer before swapping a deployment. Rebuild older
packages that lack pinned projections.

### Profile on Linux

```sh
FIELD_PROFILE=1 node web/scripts/test-field.mjs "$work/crew" 80 > "$work/field.log"
grep '^SAMPLE ' "$work/field.log" | cut -c8- > "$work/samples.jsonl"
```

Use the large build for 20 starts of each workload and mode. The harness
alternates warehouse and region, two full graph runs then two inspection
runs. It stops the server after installation. Each fresh process checks
join IDs and route, pans, changes closures, runs ten selections and ten
warm reroutes, reads four pages with bounded cache churn, then rebuilds
the graph. The grid is on. The final corruption test also runs without
it. The short CI run exercises budget refusal, list mode, reduced
queries, layer pages, stale-selection suppression and the backup path.

`ms` includes process launch, automated control selection and readiness.
`reopenMs` includes worker replacement. Selection and reroute times are
handler-to-DOM milliseconds excluding a paint. `rssKiB` samples the
browser process tree with procps about every 150 ms through reopen,
before separate failure tests. Summed RSS includes duplicate shared
pages and can miss transient peaks. CDP `usedSize` and
`backingStorageSize` are main-page bytes after reopening, excluding the
dedicated worker heap. `input` is one graph payload transfer, `reads`
counts feature page bytes read into the worker, `transfers` counts page
bytes sent to the UI and `retained` measures the worker page cache just
before reopening. These exclude shell provisioning, shared WASM,
messages and rendered objects. Compare the same build on the same
device before changing an allowance.

Use the [runtime and recovery checklist](DEVICES.md) before training on a new device.
