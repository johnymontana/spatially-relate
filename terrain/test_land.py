"""Offline native land survey checks."""
import json
import unittest
from urllib.parse import parse_qs, urlsplit

from shapely import LineString, Point, box

from .land import intersections, project_records, survey
from .vectors import Inconsistent, Unsupported, digest


class Service:
    def __init__(self, fault=None):
        self.fault = fault
        self.pages = []
        self.revision = 0

    def __call__(self, url):
        q = parse_qs(urlsplit(url).query)
        if "returnCountOnly" in q:
            row = {"count": 0 if self.fault == "empty" else 3}
        elif "returnIdsOnly" in q:
            row = {"objectIds": [] if self.fault == "empty" else [3, 2, 1]}
        elif "objectIds" in q:
            ids = list(map(int, q["objectIds"][0].split(",")))
            self.pages.append(ids)
            features = [dict(attributes={"OBJECTID": i, "MGMT_AGNCY": "State", "AGNCY_NAME": "State"},
                             geometry=dict(rings=[[[i, 0], [i, 1], [i + 1, 1], [i + 1, 0], [i, 0]]]))
                        for i in ids]
            if self.fault == "truncated" and 3 in ids:
                features.pop()
            if self.fault == "private":
                features[0]["attributes"]["address"] = "unexpected"
            row = dict(geometryType="esriGeometryPolygon", spatialReference={"wkid": 26911},
                       features=features)
        else:
            self.revision += 1
            row = dict(geometryType="esriGeometryPolygon", maxRecordCount=2,
                       extent={"spatialReference": {"wkid": 26911}},
                       drawingInfo={"renderer": self.revision},
                       editingInfo={"lastEditDate": self.revision if self.fault == "edited" else 1},
                       fields=[{"name": "OBJECTID", "type": "esriFieldTypeOID"}] + [
                           {"name": f, "type": "esriFieldTypeString"}
                           for f in ("MGMT_AGNCY", "AGNCY_NAME")])
        return json.dumps(row).encode()


def fetch(service):
    return survey("id-sma", [0, 0, 4, 2], 26911, fetch=service)


class TestLand(unittest.TestCase):
    def test_paging_coverage_and_changes(self):
        service = Service()
        record = fetch(service)
        self.assertEqual(service.pages, [[1, 2], [3]])
        self.assertEqual(record["ids"], [1, 2, 3])
        self.assertEqual(len(list(project_records(record, 26911, tolerance=0))), 3)
        self.assertEqual(fetch(Service("empty"))["ids"], [])
        for error in ("truncated", "private", "edited"):
            with self.assertRaises(Inconsistent, msg=error):
                fetch(Service(error))
        with self.assertRaises(Unsupported):
            survey("other-parcel-layer", [0, 0, 4, 2], 26911, fetch=service)
        with self.assertRaises(OSError):
            fetch(lambda _: self.fail_service())

    @staticmethod
    def fail_service():
        raise OSError("Unavailable layer")

    def test_self_contact_requires_opt_in_and_conserved_area(self):
        record = fetch(Service())
        ring = [[1, 1], [1, 0], [0, 0], [0, 1], [1, 1], [1, 2], [2, 2], [2, 1], [1, 1]]
        record["features"][0]["geometry"]["rings"] = [ring]
        record["featuresSHA256"] = digest(record["features"])

        def first(enabled):
            return next(project_records(record, 26911, tolerance=0.1, allow_touching=enabled))

        with self.assertRaises(Unsupported):
            first(False)
        _, shape, _, touched = first(True)
        self.assertTrue(touched)
        self.assertEqual(shape.area, 2)
        self.assertEqual(len(shape.geoms), 2)
        ring[:] = [[1, 0], [0, 0], [1, 1], [0, 1], [1, 0]]
        record["featuresSHA256"] = digest(record["features"])
        with self.assertRaises(Unsupported):
            first(True)
        ring[1] = [3, 3]
        with self.assertRaises(Inconsistent):
            first(True)

    def test_matrix_retains_boundary_overlaps_and_trail_crossings(self):
        left = {"edge": Point(1, 0.5), "trail": LineString([(0, 0.2), (2, 0.2)]),
                "gap": Point(3, 0)}
        right = {"b": box(1, 0, 2, 1), "a": box(0, 0, 1, 1)}
        self.assertEqual(intersections(left, right), {
            "edge": ["a", "b"], "trail": ["a", "b"], "gap": [],
        })
