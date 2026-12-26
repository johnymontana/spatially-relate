"""Build and independently check the fictional field corpus."""

import argparse
from hashlib import sha256
import json
from pathlib import Path

from pyproj import Transformer
from shapely.geometry import Polygon, LineString, Point
from shapely import transform
from shapely import to_wkt, from_wkt

ROOT = Path(__file__).resolve().parent
SITES = {
    "city": ("Helsinki · Helsingfors", 24.94, 60.17, "Koulu · Skola"),
    "island": ("Ísøy · Север", 179.999, 71.0, "Höfn · 港"),
    "warehouse": ("Hall 3", None, None, "Ascenseur · 升降机"),
}


def build(site, rev, large=False):
    title, lon, lat, display = SITES[site]
    local = lon is None
    crs = "local:Lab" if local else "OGC:CRS84"
    projection = "Lab" if local else f"+proj=aeqd +lat_0={lat} +lon_0={lon} +datum=WGS84 +units=m"
    to_world = None if local else Transformer.from_crs(projection, 4326, always_xy=True)

    def encode(geom):
        if not local:
            geom = transform(geom, to_world.transform, interleaved=False)
        return to_wkt(geom, rounding_precision=3 if local else 7)

    def box(x, y, w, h):
        return [(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)]

    # The island's harbour is west of the seam. Only the two buoys straddle it.
    shift = -1000 if site == "island" else 0

    def rect(x, y, w, h):
        return box(x + shift, y, w, h)

    def line(x, y, u, v):
        return LineString([(x + shift, y), (u + shift, v)])

    sections = [
        ["east", "B", encode(line(500, 0, 1000, 0))],
        ["west", "A", encode(line(0, 0, 500, 0))],
    ]
    buildings = [
        ["long", display, encode(Polygon(rect(450, -5 if rev == 1 else 30, 100, 10)))],
        ["shared", "Ångström", encode(Polygon(rect(480, -12, 40, 24), [rect(490, 3, 6, 5)]))],
        ["far", "", encode(Polygon(rect(300, 160, 30, 20)))],
    ]
    junctions = [
        ["a", "Depot", encode(Point(shift, 0))],
        ["b", "Gate", encode(Point(shift + 1000, 0))],
        ["c", "Bypass", encode(Point(shift + 500, 500))],
    ]
    roads = [
        ["road/0/f", "a", "b", 1000],
        ["road/0/r", "b", "a", 1000],
        ["up", "a", "c", 800],
        ["down", "c", "b", 800],
    ]
    # A separate access graph has a ground-floor entrance and alternative lift.
    access = [
        ["gate", "stairs", 0, 1, 8, False],
        ["gate", "lift", 0, 0, 24, True],
        ["lift", "stairs", 0, 1, 26, True],
    ]
    points = [["1", "Entrée", encode(Point(shift + 1000, 0))]]
    if large:
        points.extend(
            [
                [str(i + 2), "", encode(Point(shift + (i % 100) * 10, (i // 100) * 4))]
                for i in range(9999)
            ]
        )
    layers = {
        "Junction": junctions,
        "Building": buildings,
        "Section": sections,
        "Asset": points,
        "Rail": [
            ["1", "", encode(line(0, 70, 1000, 70))],
            ["2", "", encode(line(0, 74, 1000, 74))],
        ],
    }
    if site == "island":
        layers["Buoy"] = [["east", "", "POINT (-179.9999 71)"], ["west", "", "POINT (179.9999 71)"]]
        layers["Coast"] = [["shore", "", encode(line(0, -90, 1000, -80))]]
    return {
        "format": 1,
        "project": "region" if large else site,
        "title": title,
        "revision": rev,
        "date": f"2026-01-0{rev}",
        "source": "original fictional survey",
        "crs": crs,
        "projection": projection,
        "origin": [lon, lat] if not local else None,
        "frame": "Lab" if local else "WGS84",
        "displayOffset": shift,
        "extentM": [shift - 100, -100, shift + 1100, 600],
        "marginM": 100,
        "coverage": "fixture only",
        "layers": layers,
        "roads": roads,
        "access": access,
        "service": {"trip": "Nuit", "depart": "23:59:00", "arrive": "24:13:00"},
        "expected": {
            "visits": ["long", "shared"] if rev == 1 else ["shared"],
            "stage": "b",
            "directM": 1000,
            "detourM": 1600,
            "failedLeg": 1,
            "display": display,
        },
    }


def control(pack):
    layers = pack["layers"]
    shapes = {k: {key: from_wkt(wkt) for key, _, wkt in rows} for k, rows in layers.items()}
    visits = sorted(
        k
        for k, b in shapes["Building"].items()
        if any(b.intersects(s) for s in shapes["Section"].values())
    )
    assert visits == pack["expected"]["visits"]
    assert len(shapes["Building"]["shared"].interiors) == 1
    assert all(g.is_valid for group in shapes.values() for g in group.values())
    assert pack["crs"] == ("local:Lab" if pack["frame"] == "Lab" else "OGC:CRS84")
    m = {key: cost for key, _, _, cost in pack["roads"]}
    assert m["up"] + m["down"] - m["road/0/f"] == 600
    assert sum(a[-2] for a in pack["access"] if a[-1]) == 50
    if "Buoy" in shapes:
        from pyproj import Geod

        assert 7 < Geod(ellps="WGS84").inv(179.9999, 71, -179.9999, 71)[2] < 8
    return visits


def read(path, expected):
    raw = path.read_bytes()
    if sha256(raw).hexdigest() != expected:
        raise ValueError("unexpected digest")
    data = json.loads(raw)
    control(data)
    return data


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path, default=ROOT / "packs")
    parser.add_argument("--large", action="store_true")
    args = parser.parse_args()
    args.output.mkdir(exist_ok=True)
    index = {}
    for site in SITES:
        for rev in (1, 2):
            for large in [False, True] if args.large and site == "warehouse" else [False]:
                data = build(site, rev, large)
                control(data)
                path = args.output / (data["project"] + str(rev) + ".json")
                raw = (
                    json.dumps(data, ensure_ascii=False, indent=None if large else 2) + "\n"
                ).encode()
                path.write_bytes(raw)
                index[path.name] = sha256(raw).hexdigest()
                print(path.name, len(raw), len(data["layers"]["Asset"]), data["expected"]["visits"])
    (args.output / "sha256.json").write_text(json.dumps(index, indent=2) + "\n")
