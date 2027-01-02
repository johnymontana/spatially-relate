"""No network. Use injectable, deliberately inconsistent ArcGIS and GNIS replies."""
import io
import json
import unittest
import zipfile
from urllib.parse import parse_qs, urlsplit

from .vectors import (Inconsistent, Unsupported, arcgis, display_geometry,
                      gnis, native_geometry, projector, read)


class Service:
    def __init__(self, ids=(3, 1), edit=300):
        self.ids, self.edit = ids, edit
        self.requests, self.pages = [], []

    def __call__(self, url):
        q = parse_qs(urlsplit(url).query)
        self.requests.append(q)
        if "returnIdsOnly" in q:
            reply = dict(objectIds=self.ids)
        elif "returnCountOnly" in q:
            reply = dict(count=len(self.ids))
        elif "objectIds" in q:
            batch = q["objectIds"][0]
            self.pages.append(batch)
            reply = dict(geometryType="esriGeometryPolyline", spatialReference=dict(wkid=26911),
                         features=[dict(attributes=dict(id=int(n), name="08"),
                                        geometry=dict(paths=[[[1, 2, 77, 8], [4, 3, 2, 1]]]))
                                   for n in reversed(batch.split(","))])
        else:
            reply = dict(geometryType="esriGeometryPolyline", maxRecordCount=2,
                         extent=dict(spatialReference=dict(wkid=26911)),
                         editingInfo=dict(lastEditDate=self.edit),
                         fields=[dict(name="id", type="esriFieldTypeOID"),
                                 dict(name="name", type="esriFieldTypeString")])
        return json.dumps(reply).encode()


def survey(service):
    return arcgis("nfs-trails", [1, 1, 2, 4], 26911, ["name"], service)


def change(service, step, update):
    def get(url):
        response = json.loads(service(url))
        if len(service.requests) == step:
            update(response)
        return json.dumps(response)
    return get


class TestVectors(unittest.TestCase):
    def test_membership_and_native_parts(self):
        service = Service((4, 1, 2))
        data = survey(service)
        self.assertEqual(service.pages, ["1,2", "4"])
        self.assertEqual(data["ids"], [1, 2, 4])
        self.assertEqual(service.requests[1]["inSR"], ["26911"])
        self.assertNotIn("outSR", service.requests[3])
        self.assertEqual(data["features"][0]["geometry"]["paths"][0][0], [1, 2, 77, 8])
        self.assertEqual(data["features"][0]["attributes"]["name"], "08")

    def test_short_duplicate_extra_and_wrong_id(self):
        for mutate in (lambda d: d["features"].pop(),
                       lambda d: d["features"].append(d["features"][0]),
                       lambda d: d["features"][1]["attributes"].update(id=3),
                       lambda d: d["features"][1]["attributes"].update(id=9),
                       lambda d: d.update(exceededTransferLimit=True),
                       lambda d: d["spatialReference"].update(wkid=4326)):
            with self.assertRaises(Inconsistent):
                survey(change(Service(), 4, mutate))
        with self.assertRaises(Inconsistent):
            survey(Service((3, 3)))
        with self.assertRaises(Inconsistent):
            survey(change(Service(), 3, lambda d: d.update(count=7)))

    def test_changed_revision_even_when_count_same(self):
        with self.assertRaises(Inconsistent):
            survey(change(Service(), 7, lambda d: d["editingInfo"].update(lastEditDate=301)))
        with self.assertRaises(Inconsistent):
            survey(change(Service(), 5, lambda d: d.update(objectIds=[1, 4])))
        blank = Service(edit=None)
        self.assertEqual(survey(blank)["scans"], 2)
        self.assertEqual(blank.pages, ["1,3", "1,3"])
        with self.assertRaises(Inconsistent):
            survey(change(Service(edit=None), 5,
                          lambda d: d["features"][1]["attributes"].update(name="09")))

    def test_empty_unavailable_unsupported(self):
        self.assertEqual(survey(Service(()))["features"], [])
        def empty(url):
            if "returnIdsOnly" in url:
                return '{"objectIds":null}'
            return Service(())(url)
        self.assertEqual(survey(empty)["features"], [])
        with self.assertRaises(Inconsistent):
            survey(change(Service(()), 2, lambda d: d.pop("objectIds")))
        with self.assertRaises(OSError):
            survey(lambda url: '{"error":{"code":503}}')
        with self.assertRaises(Unsupported):
            survey(change(Service(), 1, lambda d: d.update(geometryType="esriGeometryMultiPatch")))
        result = survey(change(Service(), 4, lambda d: d["features"][0].update(geometry={"curvePaths": [[]]})))
        self.assertEqual(result["unsupported"], [3])
        with self.assertRaises(Unsupported):
            native_geometry(result["features"][1]["geometry"])
        with self.assertRaises(Unsupported):
            read("https://example.org/MapServer/0")

    def test_hole_and_multipart_projection(self):
        outer = [[0, 0], [0, 10], [10, 10], [10, 0], [0, 0]]
        inner = [[2, 2], [6, 2], [6, 6], [2, 6], [2, 2]]
        other = [[x + 15, y] for x, y in outer]
        geom = native_geometry(dict(rings=[inner, outer, other]))
        self.assertEqual(geom.area, 184)
        small = display_geometry(geom, [1, 0, 21, 11], 0.01)
        self.assertEqual([len(p) for p in small["coordinates"]], [2, 1])
        with self.assertRaises(Unsupported):
            native_geometry(dict(rings=[inner, other]))
        lines = native_geometry(dict(paths=[[[-117, 46], [-117, 46.1]], [[-117, 45.9], [-117, 45.99]]]))
        projected = projector(4269, 26911)(lines)
        self.assertAlmostEqual(projected.bounds[0], 500000, places=4)
        clipped = display_geometry(projected, [490000, 5070000, 510000, 5100000])
        self.assertEqual(len(clipped["coordinates"]), 2)
        self.assertIsNone(display_geometry(projected, [0, 0, 10, 10]))

    def test_gnis(self):
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as archive:
            archive.writestr("Text/DomesticNames_ID.txt", "\ufefffeature_id|feature_name|feature_class|"
                             "prim_lat_dec|prim_long_dec\n001|North|Ridge|46|-115\n002|East|Gap|35|-110\n")
            archive.writestr("DomesticNames_ID_Text.xml",
                             "<meta><pubdate>20260102</pubdate><horizdn>North American Datum of 1983</horizdn></meta>")
        data = gnis("ID", [-116, 45, -114, 47], lambda url: buf.getvalue())
        self.assertEqual(data["date"], "2026-01-02")
        self.assertEqual([r["feature_id"] for r in data["features"]], ["001"])
        with self.assertRaises(Unsupported):
            gnis("../", [], lambda url: buf.getvalue())
