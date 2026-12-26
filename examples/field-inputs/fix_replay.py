"""Two fictional replays, printing only aggregate quality diagnostics."""

from spatially_relate.observations import gpx, replay, summary

NOW = "2026-01-01T00:03:00Z"
STREET = b"""<gpx xmlns="http://www.topografix.com/GPX/1/1" version="1.1" creator="test">
<trk><trkseg>
<trkpt lat="0" lon="0"><time>2026-01-01T00:02:45Z</time></trkpt>
<trkpt lat="0" lon="0.0001"><time>2026-01-01T00:02:46Z</time></trkpt>
</trkseg><trkseg><trkpt lat="0" lon="0.001"/></trkseg></trk></gpx>"""


def fix(i, x=2, frame="yard-A", floor="ground", transform="v1"):
    return {
        "device": "forklift-2",
        "event": f"obs-{i}",
        "sensor": f"2026-01-01T00:02:{i:02}Z",
        "received": NOW,
        "clock": "gateway",
        "xy": [x, 0],
        "frame": frame,
        "transform": transform,
        "level": floor,
        "accuracy": 0.4,
        "bearing": 90,
        "segment": "trip-1",
    }


def warehouse():
    return [fix(0), fix(1, 20), fix(2, floor=None), fix(3, frame="yard-B"), fix(44, transform="v2")]


def street():
    return gpx(STREET, device="walk-3", revision="gnss-1", received=NOW)


if __name__ == "__main__":
    for source in (street, warehouse):
        print(source.__name__, summary(replay(source(), now=NOW, speed_mps=4)))
