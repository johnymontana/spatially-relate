# Protect location evidence and share a support record

Treat a graph, journal, local command output, screenshot, downloaded file
and its backup as private. A footprint, schedule or stable ID can identify
a person even after removing names. Use a separate OS account, encrypted
storage, screen lock and minimum application permissions. Do not publish a
project folder, browser profile or notebook output as a diagnostic bundle.

## Make a reduced report

Use a private working directory. With the checkout's Python helper
installed, pipe a single JSON summary to the support filter. The tool
reads at most 8 MiB. Only stdout from the filter is for review.

```sh
umask 077
export DO_NOT_TRACK=1 RELATE_TELEMETRY=0
relate run geo-describe --json -d "$PRIVATE_STORE" 2>private-error.log |
  python -m spatially_relate.privacy >support.json
```

Check for command errors before sharing. A malformed or oversized record
is refused. The `support-counts-v1` result identifies itself as a derivative,
names omitted categories and passes only recognized tool/status values,
bounded counters and a truncated source digest. Messages, coordinates,
queries, paths, warnings, samples and timestamps do not pass through.
A digest can link repeated runs and can be guessed for known sources.
Remove it and suppress identifying counts if necessary. The field
viewer's **Export counts** applies an even smaller list to its journal.

## Retention by surface

| Surface | What remains private | Controls and recovery |
| --- | --- | --- |
| CLI and WASM graphs | Authorized feature data, properties, derived facts, argument metadata, extents, timing and run history | Back up privately. Use a fresh store to retire older run history. Rebuild derived facts from authorized sources. |
| Terminal and jobs | Local paths in invocation, executable continuation, stderr, history, log collectors, environment and process inspection | Use reviewed local filenames and a restricted account. Pass supported JSON requests via `@file`. Disable shell tracing. Never pass a secret on the command line. |
| Browser and worker | In-memory selections, uploaded names, execution reports, browser URL, devtools, cache, OPFS, IndexedDB, downloaded exports | Use a dedicated secure origin. Export and verify a protected backup before clearing origin data. A private window can lose work on close. |
| Field viewer | Original positions, device times, optional notes, decision and receipt journal, staged and rollback sources | Precise exports require an explicit action. Removal and rollback keep the journal. Reconcile pending events before retiring a profile. |
| Python and notebooks | Original frames, plots, exception context, temporary inputs, SQL or Cypher results, IPYNB outputs and checkpoints | Work offline in a private directory. Clear outputs and review embedded HTML, paths, maps and attachments before distribution. |
| MCP | Configured database, approved source aliases, trusted client's requests, tool output, progress tokens and client logs | Use local stdio and the [scoped example](../mcp/README.md#limit-an-import-to-one-source-and-label). Protect the client as well as the server. A hosted client can transmit the whole response. |
| Parcel files and stores | Downloads from agencies, files of the full profile, stores made with `--owners` or `--raw-props`, and the suppression list. They can name people and where they live | Keep the suppression list outside every checkout. To remove an owner for good, build a fresh store. See [parcel data](#parcel-data). |

Set a retention deadline and identify the custodian before capture. Include
source and derived snapshots, histories, sync files, receipts, application
logs, exports, backup rotations and sync-provider trash. Verify a restore
into a separate authorized profile, then remove expired copies under your
organization's policy. A deletion marker does not erase the original.
Browser deletion alone cannot erase a workstation copy or guarantee
physical erasure from flash storage.

## Parcel data

A parcel file of the **public profile** names no person who owns land. It still
holds the address, value and last sale of homes. A file of the **full profile**
has everything the agency published, owners and their mailing addresses
included. The [pipeline](../parcels/pipeline/README.md) writes it on your
machine only. Do not publish it or share a store made from it. You take on the
duties that the agency's terms and privacy law attach to it.

`parcel-to-graph` writes `Owner` nodes only with `--owners`. With `--raw-props` it
stores the source columns that the schema does not map, as the property `raw`.
Those can hold a person's name too, even without `--owners`.

Importing again does not clean a store. A later import with `--owners` removes
links to former owners, but their `Owner` nodes keep the name. An import without
`--owners` leaves the old links, with the mailing addresses on them. An import
without `--raw-props` leaves `raw`. No import removes a parcel that a newer
release lacks. Build a fresh store to remove an owner, or after a parcel has been
withdrawn.

No parcel release exists yet. Reading one from its host will show that host your
IP address and the files you read, and so the county you are interested in.
A downloaded release avoids this on later runs.

[What the project publishes](parcel-data-policy.md) and [how to ask for a
removal](parcel-removal.md) are separate pages. Never put a name, a parcel
number or an address into a public issue or a support record.

## What the checkout masks

Newly stored run metadata replaces recognized absolute, home and explicitly
relative local paths and HTTP(S) or S3 references carrying a query,
fragment or user information with opaque references. The source token
is a short SHA-256 digest. Matching references in messages and warnings
are suppressed. Recognized credential argument keys are omitted. Retain
the input privately to continue a local window. A stored continuation
can contain a placeholder. With a signed URL, use `nextOffset` and
rebuild the request privately. Full local continuation output can still
contain an executable path. Older records are unchanged. Revoke exposed
credentials and handle old copies as sensitive.

These safeguards cannot identify every secret in arbitrary user data,
paths embedded in free text, relative filenames, headers, provider error
messages, query results or custom keys. Keep credentials out of all
source names and properties. The public readers use anonymous requests.
For private services, download through an authorized separate tool into
a protected local file. Use a credential manager. Avoid signed URLs in
terminal history, screenshots or shared browser URLs. The application
does not encrypt a graph or a downloaded backup.

## Disconnected operation

Use [the separate field viewer](../examples/field/OFFLINE.md) for local
mode. It preloads local dependencies and refuses external fallback.
The online demonstration can contact mapping services. Provisioning,
downloading models and requesting live public data can disclose IP,
URL, edition and extent information. Downloading a model before offline
inference is a network operation. A hosted inference call can share
prompt text, context and tool results. The viewer offers neither.

For Relate 1.7.0 set both environment controls shown above before starting
the native host. The stdio adapter also sets them on its children.
They are host telemetry controls. Enforce device network policy independently.
Tests cover the [shared run boundary](../crates/relate-geo-child/src/privacy.rs),
[retry and cancellation](../browser/test/execution.test.js),
[reduced reports](../examples/py/tests/test_privacy.py) and
[the MCP write boundary](../tests/e2e/tests/spatial_mcp.rs).
