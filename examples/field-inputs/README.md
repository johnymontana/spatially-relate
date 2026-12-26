# Review a recorded walk or indoor journey offline

From the repository root, run these commands with Python 3.10 or newer.

```sh
python -m pip install -e 'examples/py[observations,test]'
python examples/field-inputs/fix_replay.py
python -m pytest examples/py/tests/test_observations.py
```

[fix_replay.py](fix_replay.py) contains original fictional measurements,
revision 1, for a street and two warehouses. No device or service
account is required. There are no external reads, rate limits or
provider data. Keep real captures private and obtain consent and
appropriate offline rights before processing them.

## Preserve original evidence

Call `spatially_relate.observations.replay(events, now=...)` on one
bounded window of 1–2,048 records. Supply all keys in the [example
fix](fix_replay.py). Use opaque pseudonyms up to 64 ASCII letters,
digits, hyphens or underscores. `device` plus `event` identifies one
measurement. Use an independent `segment` for every break in tracking.
`sensor` and `received` are zoned ISO timestamps, `clock` names the
sensor time source. `xy` is longitude and latitude for `WGS84` and
metres in a unique building frame otherwise. Keep the versioned
`transform`, `level`, horizontal `accuracy` in metres and clockwise
`bearing` in degrees from north. Use null for unknown sensor time,
clock, transform, floor, accuracy or bearing. Never reuse a local
frame ID across buildings.

`gpx(raw, device=..., received=..., revision=...)` accepts at most
1 MiB of GPX 1.1 bytes with track segments. The input order and
immutable file digest identify each point. Rewriting the file changes
those identities. Keep the original bytes privately for audit.
It reads track times and positions, preserving missing times. It
does not infer metric accuracy from HDOP. No GPX extensions or external
entities are required. Bound reads before buffering. Normalize larger
sources into independent, complete segment windows offline and retain
an ID index across windows if retries can span them.

## Decide what needs review

An exact replay retains one source record with the earliest receipt.
Conflicting measurements under one ID stop the batch. Rows are sorted
by device, sensor time and event ID. Untimed rows sort last. A changed
frame, transform, level, segment or gap interrupts continuity. A speed
check uses a spherical distance outdoors and Euclidean distance indoors
with both fixes' accuracy allowances. Its threshold is illustrative.
A stale or future fix, ambiguous floor, implausible speed, missing
metadata or receipt reversal is flagged. Even a clean candidate
requires matching against a current asset and transform before use.
The module never assigns an asset. Keep `sources` private and annotate
the parallel `decisions` separately. Use the [matching recipe](../../docs/recipes/gps-trace.md)
only for eligible observations in one compatible frame and segment.

The street replay retains three observations, all with unknown
accuracy. The warehouse retains five and reports two frame changes,
one transform change and a gap. Reversing arrival order and doubling
the input yields identical results. Set `retain_s` for the permitted
receipt-age window (default 86,400 seconds). The filter only controls
the returned view. Purge expired originals, backups and exports
separately under your retention policy. `summary` exports quality
counts and omitted field categories. It retains no identifiers,
times or coordinates. Suppress small counts before external sharing
if they could identify participants.
