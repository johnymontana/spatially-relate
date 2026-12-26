# One geofence on a constrained sensor

Run `python examples/field/sensor/replay.py` from the checkout with
Shapely 2, a C11 `cc`, Relate 1.7 and the installed geo-import and
geo-enrich commands. Use a trusted checkout with the pinned Hall 3
survey files. The simulator uses a temporary local graph and SQLite
database, discards them on exit and makes no radio calls.

## Sensor contract

This training rule lets a fixture report which approach to review at
the gate. Only a gateway can confirm a route. The gateway checks both
source SHA-256 values against `../packs/sha256.json`, checks the
rectangle and links, then prepares exactly one 40-byte little-endian
record for each edition. The deployment would deliver its digest
independently through a trusted manifest. The simulation holds this
pin in the gateway process, injects truncation and bit damage and
verifies the bytes before handing them to C. Raw C input is trusted.
Use authenticated transport and a protected monotonic counter on
actual hardware. A digest accompanying an untrusted payload is
insufficient.

| Byte | Field |
|---|---|
| 0 | ASCII SRF1 |
| 4, 6 | u16 frame 1 (Lab east/north from A), u16 ticks per metre (10) |
| 8, 12, 16 | u32 survey revision, UTC seconds from Unix epoch inclusive, expiry exclusive |
| 20, 22 | u16 zone 1 (Building long), u16 bypass 1 (up then down) |
| 24, 32 | two sets of four i16 ticks in min east, min north, max east, max north order for coverage and zone |

Only the two fictional editions and this local grid are supported.
Round to nearest 0.1 m, at most 0.05 m per axis per value. Expand
reported fix uncertainty (round up to ticks) by a further two ticks
for both operands. If the box crosses coverage, stop and request a
larger survey. If it touches the boundary, send for gateway review with
the original fix retained locally. A nominal intersection alone cannot
authorize travel. For a definite hit suggest the 1,600 m bypass. For a
definite miss suggest road/0/f, 1,000 m. Reject unknown time or stale
versions and request refresh. This is a zone policy for choosing a
candidate, independent of whether a road intersects the polygon.

## Measured control and modeled cost

The host simulator on Linux x86-64, GCC 14.2 at -O2, measured 4.95 ns
CPU time per call for one million evaluations (includes loop overhead),
212 bytes of device state including both slots and eight queued reports.
The 58 checks against the revision 2 graph gave 26 direct and 9 bypass
decisions, all agreeing with geo-enrich. Of 22 flagged for review, 17
nominally intersected, including boundary points. One fell outside.
An interrupted replacement kept revision 1 active. Duplicate and older
versions failed. The ninth report met backpressure. Two uploads of eight
left eight events keyed by device and event ID, one from revision 1 and
seven from revision 2. Conflicting reuse fails. Require stable IDs across
resets and persist queues until an acknowledged commit in a deployment.
Here both slots and the queue are volatile.

```sh
cd examples/field/sensor
clang -target arm-none-eabi -mcpu=cortex-m0plus -mthumb -ffreestanding \
  -Oz -fstack-usage -c rule.c -o /tmp/micro.o
llvm-size /tmp/micro.o
cat /tmp/micro.su
```

Clang 19 produced 846 bytes of text, zero static data in the object
(the caller owns device state), largest single frame 56 bytes, with
nested evaluate adding another 48. This excludes firmware, runtime,
interrupts, transport, flash management and integrity checks. For an
RP2040-class Cortex-M0+ scenario, assume 3.3 V and 20 mA active for
1 ms each second and 1 mA otherwise. Average **3.36 mW** before
sensors and radio, from 3.3 × (20 × 0.001 + 1 × 0.999). These inputs
are hypothetical. Measure duty cycle, radio bursts and sleep current
at the supply before sizing a battery. No board, flash durability or
device energy measurement has been verified.
