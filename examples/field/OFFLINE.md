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
