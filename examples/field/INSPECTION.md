# Rehearse a disconnected inspection

This is a **fictional training assignment**. It uses no real device
locations or road closures. Desktop simulation does not qualify a
mobile device. Follow [offline provisioning](OFFLINE.md) and use a
tested private profile. On an unqualified device keep an independent
record. Stop the exercise if a saved ID cannot be recovered.

## Leave coverage

1. Open **Hall 3 · warehouse v1**. Check coverage, dates and the
   100 m context margin. In **Offline projects and backups**, check
   device capabilities. Request persistence. If it returns false, opt
   in to assisted training only with a separate backup. This choice
   lasts until reload. Unknown persistence requires read-only use.
   Activate
   the edition. Check the writer status. Disconnect and reload. If
   necessary acquire the writer again.
2. Verify visits `long` and `shared` at gate B. Both sections intersect
   both buildings. One visit per building means two jobs. The direct
   route is 1,000 m from A. **Close direct road** for exercise C-01.
   Detour via C is 1,600 m, an extra 600 m. The round trip fails on
   zero-based leg 1 because the bypass cannot be driven backwards.
   The scenario control is separate from the observation record.
   Reopening the road does not erase evidence.
3. Under **Inspection journal**, choose task `C-01`, building `long`
   and **Lane closure**. Enter the check-in manually at gate B,
   1,000 m east, 0 m north from A. Use 2 m accuracy, bearing 90°,
   ground level 0 and `survey-1` in this exercise. Leave device time
   blank to use now. The editor records no automatic device position.
   It remains usable with permission denied. The yard coordinates
   are schematic offsets from the depot and are not geographic GPS.
4. **Review fix** lists candidate anchors, elapsed seconds, level and
   transform issues. Missing accuracy, age over 60 seconds, uncertainty
   over 12 m, a future clock, wrong level or transform needs review.
   Bearing agreement is within 45° when supplied. At [500,72] the
   parallel rails compete. No candidate assigns a building automatically.
   **Replay noisy walk** demonstrates a 20 m zone with a 2 m margin and
   two consecutive fixes whose entire 1 m uncertainty disk is across
   the threshold. Expect entry at 6 s and exit at 12 s. See [the test](../../browser/test/field-records.test.js).
5. **Save locally**. Record the event UUID and check for one pending item.
   A failed transaction cannot confirm a save. Close the browser, reopen
   offline, acquire the writer and check that same UUID. Back up privately.
   An immutable correction or deletion marker references an earlier event
   for the same task. The journal keeps both versions. Do not put names,
   passwords or private access links in notes.
6. Activate warehouse v2. Building `long` moved 35 m north. Only
   `shared` remains assigned. The original entry is flagged for review.
   A field correction can explicitly relink it. To follow the receiving
   drill below leave the original unchanged.

## Return a private file

**Export counts** omits positions, event IDs, timestamps and notes.
**Export private pending events** includes exact evidence and requires
confirmation. Protect the file and backup with the OS, an encrypted
transfer method and authorized access. Retain a separate copy until the
recipient confirms durable custody. The browser never transmits it.
Do not use the shared public directory for exchange. The receiver takes
a trusted local file from one operator at a time. Use a private directory
outside the served application.

```sh
umask 077
node examples/field/receive.mjs ./private/desk warehouse2.json ./private/outbox.json
```

Inspect `state.json` under the desk directory privately. The `events`
table keeps every original measurement. `review` identifies competing
children, missing parents, a deletion alongside a correction, missing
assets and changed or withdrawn assignments. Device clocks do not break
ties. Replaying the file produces one record per event ID. A different
payload under the same ID is refused. A receipt is available only after
the recipient replaces its state file. It acknowledges receipt of
evidence, even when a decision remains pending.

Record an operator decision in `./private/decision.json`. Substitute
the actual UUID. The resolution refers to this task's full set of
observations and the current source edition.

```json
{"C-01":{"event":"REPLACE-WITH-UUID","feature":"shared"}}
```

```sh
node examples/field/receive.mjs ./private/desk warehouse2.json ./private/outbox.json ./private/decision.json
node examples/field/receive.mjs ./private/desk warehouse2.json ./private/outbox.json
```

Check one current `facts` row at `shared`, one log decision and an
unchanged original at `long`. A repeated batch cannot reopen that
decision. A new event or edition triggers fresh review. Accept
`receipt.json` only from the authorized desk. **Apply receipt** verifies
each event and its digest. Reapplying it does not duplicate the event.
Receipts do not authenticate a sender. Roll back to v1 and confirm the
same ID, then return to v2. The rebuilt visit list should agree with
the [independent notebook](evaluate.ipynb).

`FIELD_SOURCES` selects an independently verified corpus directory
for a larger exercise. Only set `FIELD_DEPENDENCIES` to the exact
current pack digest after verifying dependent graph revisions.
Otherwise `repair` is empty. It lists tasks eligible for managed
refresh. It never changes unrelated graph owners. The example
reconstructs the regional graph on activation. The desk supports
one project, up to 512 events and an 8 MiB input file. The device
journal is bounded to 512 events and 1 MiB. Archive and reconcile before
reaching those caps. No automatic deletion or remote queue runs.
Apply a documented retention period to the profile, recipient,
exports and backups. Deletion markers preserve history. They cannot
erase copies already handed off.

## Verify and report

Run `node browser/test/field-records.test.js` and the [fresh-process
test](OFFLINE.md#audit) with at least two restarts. Record physical
results separately. Use opaque project IDs and remove coordinates
and personal data from any support report.

| Check | Expected | Observed, evidence and failure notes |
| --- | --- | --- |
| Device, OS, browser or wrapper, time and build | Exact versions, verified receipt, network off | Unverified |
| Visits, closure and failed leg | Two → one, +600 m, return unreachable | Unverified |
| Denied location and interrupted save | Manual possible, no false success | Unverified |
| Termination, pending ID and restored backup | Same UUID exactly once | Unverified |
| Changed footprint, conflict and receipt replay | Original retained, one current decision | Unverified |
| Recovery and rollback | Old and new IDs available, no lost edits | Unverified |
| Shift resources, heat, storage and power | Measure on named hardware | Unverified |
