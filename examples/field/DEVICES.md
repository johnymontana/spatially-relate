# Device recovery and capture modes

Take the [verified viewer](OFFLINE.md) and the [Hall 3 assignment](INSPECTION.md)
to a controlled trial. Use a dedicated profile and fictional notes.
A successful feature probe establishes only what this instance exposes.
Requalify after changing the browser, managed policy, origin, OS, runtime
or wrapper. No phone, tablet or managed kiosk is qualified here.

## Which mode can I use?

| Mode | Gate | Procedure |
|---|---|---|
| Viewer | Readable catalog | Choose the read-only reference list when memory is tight. Expected IDs are precomputed. A fresh route requires verified WASM and worker checks. |
| Assisted training | Writer lock, usable IndexedDB, secure controller, quota, UUID support and a definite persistence response | If persistence is denied, explicitly opt in per page session with independent paper or protected digital backup. Export after each save. If status is unknown, writes are blocked. |
| Disconnected recording | Persisted storage plus physical shift and recovery evidence reviewed by the crew for this exact configuration | None approved. The offline indicator describes local graph checks only. |

Open **Offline projects and backups → Check device capabilities**.
The check reads storage estimates, probes the origin-private filesystem
root and queries available permission states. It never opens a camera,
collects a location or requests an OS permission. The journal uses
IndexedDB. OPFS availability is useful when evaluating the separate
explorer. Check readiness and run an actual save on a disposable
profile before trusting an API presence flag. A download prompt
does not prove the file can be found, opened or restored.

## Qualification lanes

Use the following proposed targets or record exact replacements.
All rows start **unverified**, including backup, retention and locks.
Each row needs its own values, logs and reviewer. Never copy browser
results into the corresponding installed app or wrapper row.

| Target and mode | Check separately |
|---|---|
| Pixel 6a, 6 GiB, Android Chrome | Stable profile, battery saver on and off, camera and location denied, browser process terminated in system settings |
| Same phone, intended managed Android System WebView | Record host app build, WebView provider and version, interception policy, HTTPS origin, download handler and file chooser. Require a successful private export and import, including outside the app sandbox. Without these use the viewer. |
| iPhone 13 Safari tab and private tab | Test each separately. Private sessions are viewer only. Test Files export, eviction and a new tab on the same origin. |
| Same iPhone, Home Screen standalone | Install from the reviewed HTTPS origin. Verify launch mode and initial provisioning inside this storage container. |
| iPad (10th generation), Safari tab, private tab and Home Screen | Run each separately. Test split screen, rotation, touch-only, keyboard-only and storage after lock. |
| Managed ChromeOS single-app kiosk on Lenovo 300e Gen 3 | Record board, policy revision, ephemeral profile, idle reset, allowed origins, download path and keyboard escape policy. If data is cleared on logout or exports are disabled use the viewer. |

Use a stable dedicated HTTPS origin. The package supplies a scoped
web manifest. Installation availability and retention depend on the
actual runtime. Do not grant broad file access or load via a file URL.
Turn off private mode for all capture testing. Never assume an app can
read an adjacent browser's stored observations. Do not switch origins
mid-assignment.

## Execute for each runtime

1. Log OS build, hardware and RAM, browser engine and wrapper versions,
   management and power policy, build and receipt digest, screen scale,
   runtime mode, network status, initial battery, thermal state and free
   bytes. Record capability text privately. Verify the grid, source
   credits, visits, 1,000 m route, 1,600 m bypass and failed return. Test
   keyboard and touch separately, rotate and check the same selection.
2. Activate v1, deny camera and location and follow the manual inspection.
   Confirm the single pending ID in a protected log. Back up to a
   separate device. Interrupt an attempted second save. Reject false
   success. Keep a second reader open, suspend and lock the first device,
   then verify no competing writer. Terminate the first writer, recover
   the lock in the surviving context and reacquire after restart.
3. Disconnect all radios and physically disconnect the provisioning
   server. Do 20 closed-process launches with no requests to external
   services. On Android include Force stop for Chrome and separately
   for the wrapper. On iOS/iPadOS terminate from the app switcher and
   include a reboot. Include a managed kiosk logout and restart.
   Record milliseconds to verified list and route, exact event count,
   pending or acknowledged state and route IDs after every launch.
4. Revoke permissions mid-task. Apply low storage and memory pressure
   in a disposable test profile. The viewer must explain unavailable
   storage, avoid false success and leave a recoverable backup. Pause
   the v2 update, kill the process, verify v1 and resume. Verify the
   changed footprint, conflict, repeated receipt and rollback in the
   inspection procedure.
5. Hide the grid or disable accelerated graphics. The field viewer uses
   SVG and text. For the separate WebGL explorer, trigger context
   loss and restoration as in [the accessibility checks](../../web/ACCESSIBILITY.md).
   Require a usable attributed graphic or readable result list and
   functional input after recovery.
6. On an expendable copy only, confirm a backup restores before testing
   eviction. Clear that copy's origin data. Expect loss of its cached
   shell. Reprovision the identical release, import the protected backup
   and compare every event ID once. Repeat around a browser and OS
   upgrade. An untested upgrade boundary stays unverified.
7. Record per-hour battery loss, thermal state and throttling, frame
   misses, memory and writes over a shift. On Android capture per-app
   memory and frame statistics including child renderers. On Apple
   platforms use Instruments on approved test builds where available.
   Record unavailable measurements explicitly. Redact diagnostics before
   sharing. Any missing acknowledged ID or duplicated logical operation
   disqualifies capture regardless of speed.

Record each run separately, including failures. Use opaque event
references in any circulated report.

```text
Target / runtime / management policy / OS build / exact browser and host build
Release / receipt SHA-256 / workload SHA-256 / display and power settings
Capabilities / permission changes / quota / persistence / filesystem
Run 01–20 / cold ms / IDs match / event count and state / requests / lock recovered
Backup opened and restored / eviction / interrupted update / upgrade / graphics
Peak memory / storage writes / thermal peak / battery per hour / frame misses
Reviewer / date / pass, fail or unverified by check / approved mode / corrective action
```
