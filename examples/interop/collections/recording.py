"""Fictional captures on reserved origins. No HTTP, credentials or agency data."""

from urllib.parse import urlsplit, parse_qs

from spatially_relate.collections import WEB, encode

OGC = "https://one.example/collections/parcel/items"
ARC = "https://two.example/FeatureServer/4/query"
BIG = 9007199254740993
BBOX = [0, 0, 0.01, 0.01]


def square(x, side=40):
    return [[x, 10], [x + side, 10], [x + side, 10 + side], [x, 10 + side], [x, 10]]


def parcel(k, x):
    return {
        "type": "Feature",
        "id": str(k),
        "properties": {"name": "Îlot " + str(k), "internal": "omit"},
        "geometry": {"type": "Polygon", "coordinates": [square(x)]},
    }


def municipal(k, x):
    rings = [square(x)]
    if k == BIG:
        # The first ring is the hole and both wind in the same direction.
        rings.insert(0, [[x + 10, 20], [x + 20, 20], [x + 20, 30], [x + 10, 30], [x + 10, 20]])
    return {
        "attributes": {
            "OBJECTID": k,
            "CODE": 1 if k != 2 else None,
            "WHEN": 1799625600123 if k != 2 else None,
            "HEIGHT": None if k == 2 else 0,
            "internal": "omit",
        },
        "geometry": {"rings": rings},
    }


class Recording:
    def __init__(self, kind):
        self.history = []
        self.spec = {
            "kind": kind,
            "provider": "survey" if kind == "ogc" else "city",
            "layer": "parcel" if kind == "ogc" else "4",
            "revision": "edition-1",
            "url": OGC if kind == "ogc" else ARC,
            "limit": 2,
            "bbox": BBOX.copy(),
            "fields": ["name"] if kind == "ogc" else ["CODE", "WHEN", "HEIGHT"],
        }
        if kind == "ogc":
            self.metadata = {
                "id": "parcel",
                "crs": [WEB],
                "links": [{"href": OGC, "rel": "items", "type": "application/geo+json"}],
            }
            self.spec["crs"] = WEB
            self.pages = {
                "0": {
                    "type": "FeatureCollection",
                    "features": [parcel(2, 100), parcel(1, 10)],
                    "numberMatched": 3,
                    "contentCrs": WEB,
                    "links": [{"rel": "next", "href": "?offset=2"}],
                },
                "2": {
                    "type": "FeatureCollection",
                    "features": [parcel(1, 10), parcel(3, 200)],
                    "numberMatched": 3,
                    "contentCrs": WEB,
                    "links": [],
                },
            }
        else:
            self.metadata = {
                "id": 4,
                "geometryType": "esriGeometryPolygon",
                "objectIdField": "OBJECTID",
                "fields": [
                    {"name": "OBJECTID", "type": "esriFieldTypeOID"},
                    {
                        "name": "CODE",
                        "type": "esriFieldTypeInteger",
                        "domain": {
                            "type": "codedValue",
                            "codedValues": [{"code": 1, "name": "Closed"}],
                        },
                    },
                    {"name": "WHEN", "type": "esriFieldTypeDate"},
                    {"name": "HEIGHT", "type": "esriFieldTypeDouble"},
                ],
                "capabilities": "Query,Extract",
                "maxRecordCount": 2,
                "extent": {"spatialReference": {"wkid": 102100, "latestWkid": 3857}},
            }
            sr = {"wkid": 3857}
            self.pages = {
                "list": {"objectIdFieldName": "OBJECTID", "objectIds": [BIG, 2, 1]},
                "1,2": {"features": [municipal(2, 100), municipal(1, 10)], "spatialReference": sr},
                str(BIG): {
                    "features": [municipal(2, 100), municipal(BIG, 200)],
                    "spatialReference": sr,
                },
                "1": {"features": [municipal(1, 10)], "spatialReference": sr},
                "2": {"features": [municipal(2, 100)], "spatialReference": sr},
            }

    def __call__(self, url):
        query = parse_qs(urlsplit(url).query)
        key = query.get("offset", query.get("objectIds", ["list"]))[0]
        self.history.append(key)
        page = self.pages[key]
        return 200, self.spec["revision"], encode(page).encode()
