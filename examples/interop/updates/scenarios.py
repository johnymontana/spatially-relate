"""Synthetic source manifests. No downloaded observations or service URLs."""

from spatially_relate.updates import digest


def node(x, y=0, version=1):
    return {"xy": [x / 1000, y / 1000], "version": version}


def road(*nodes, direction="no", version=1):
    return {"nodes": ["n" + str(i) for i in nodes], "oneway": direction, "version": version}


def restriction(kind, version):
    return {"from": "w10", "via": "n2", "to": "w11", "rule": kind, "version": version}


def osm():
    common = {
        "n1": node(-1),
        "n3": node(2),
        "n4": node(1, 1),
        "n5": node(0, 1),
        "n6": node(-0.5),
        "w10": road(1, 6, 2),
        "w12": road(3, 4),
    }
    before = {
        **common,
        "n2": node(0),
        "w11": road(2, 3),
        "w13": road(5, 2),
        "r90": restriction("no_right_turn", 1),
    }
    after = {
        **common,
        "n2": node(0, 0.1, 2),
        "w11": road(2, 3, direction="yes", version=2),
        "w14": road(5, 6),
        "r90": restriction("only_straight_on", 2),
    }
    base = {"region": "harbour", "sequence": 40, "objects": before}
    batch = {
        "region": "harbour",
        "sequence": 41,
        "sourceDigest": digest(before),
        "resultDigest": digest(after),
        "events": [
            {"op": "modify", "key": "n2", "row": node(0, 0.1, 2)},
            {"op": "modify", "key": "w11", "row": road(2, 3, direction="yes", version=2)},
            {"op": "modify", "key": "r90", "row": restriction("only_straight_on", 2)},
            {"op": "delete", "key": "w13", "version": 2},
            {"op": "create", "key": "w14", "row": road(5, 6)},
        ],
    }
    return base, batch, after


def overture(release):
    updated = release == "fixture-02"

    def feature(theme, k, kind, coords, title, region="west"):
        return {
            "theme": theme,
            "id": k,
            "region": region,
            "geometry": {"type": kind, "coordinates": coords},
            "properties": {"name": title},
        }

    def building(k, x):
        return feature(
            "buildings",
            k,
            "Polygon",
            [[[x, 0], [x + 0.001, 0], [x + 0.001, 0.001], [x, 0.001], [x, 0]]],
            "Hall",
        )

    features = [
        building("a", 0.002 if updated else 0),
        feature(
            "transportation",
            "b",
            "LineString",
            [[-0.001, 0.0005], [0.0015, 0.0005]],
            "Quay" if updated else "Pier",
        ),
        feature("places", "keep", "Point", [1, 0], "Cafe", "east"),
    ]
    if updated:
        features.extend(
            [
                building("s1", 0.004),
                building("s2", 0.005),
                feature("places", "o", "Point", [2, 0], "Park", "north"),
            ]
        )
    else:
        features.extend([building("s", 0.004), feature("places", "p", "Point", [0, 0], "Ramp")])
    policy = {
        "coverage": ["east", "north", "west"],
        "schema": "regional-1",
        "crs": "CRS84",
        "fields": {k: ["name"] for k in ["places", "transportation", "buildings"]},
    }
    return {
        "release": release,
        "selection": policy,
        "attribution": "Fictional harbour, original test data",
        "available": True,
        "complete": True,
        "features": features,
        "inventory": digest(features),
    }


SUCCESSORS = {"west/buildings/s": ["west/buildings/s1", "west/buildings/s2"]}
