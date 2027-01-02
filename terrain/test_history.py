"""Tiny public-schema fixtures. No server, private attributes or national archives."""

import json
from struct import pack
import unittest
from urllib.parse import parse_qs, urlsplit

from . import history, vectors
from .vectors import Unsupported, Inconsistent


REGION = [670000, 5120000, 700000, 5150000]


def fpa(url):
    q = parse_qs(urlsplit(url).query)
    spatial = {"wkid": 4269}
    if "returnCountOnly" in q:
        data = dict(count=2)
    elif "returnIdsOnly" in q:
        data = dict(objectIds=[1, 2])
    elif "objectIds" in q:
        if set(q["outFields"][0].split(",")) != set(history.FIELDS):
            raise AssertionError("Changed attribute selection")
        features = [
            dict(attributes=dict(objectid=i, fod_id=i+8, fire_year=2021,
                                 discovery_date=1625788800000, nwcg_general_cause="Natural",
                                 mtbs_id="ID4635911477020210710"),
                 geometry=dict(x=x, y=46.3))
            for i, x in [(1, -114.7), (2, -114.0)]]
        data = dict(geometryType="esriGeometryPoint", spatialReference=spatial, features=features)
    else:
        data = dict(name="Fire_FPA_FOD_7th_Fires", geometryType="esriGeometryPoint",
                    timeInfo=dict(timeExtent=[694224000000, 1735603200000]),
                    extent=dict(spatialReference=spatial),
                    fields=[dict(name=k, type=v) for k, v in history.FIELDS.items()])
    return json.dumps(data).encode()


def tiny_tiff():
    # Two tiles. The last is sparse. A direct offset-zero read would return II*.
    fields = [(256, 4, 1, 2), (257, 4, 1, 4), (258, 3, 1, 8), (259, 3, 1, 1),
              (262, 3, 1, 1), (277, 3, 1, 1), (322, 4, 1, 2), (323, 4, 1, 2)]
    count = len(fields) + 6
    start = 8 + 2 + count * 12 + 4
    fields += [(324, 4, 2, start+96), (325, 4, 2, start+104), (339, 3, 1, 1),
               (33550, 12, 3, start), (33922, 12, 6, start+24), (34735, 3, 12, start+72)]
    return (b"II" + pack("<HIH", 42, 8, count)
            + b"".join(pack("<HHII", *f) for f in fields) + pack("<I", 0)
            + pack("<9d", 250, 250, 0, 0, 0, 0, 670000, 5121000, 0)
            + pack("<12H", 1, 1, 0, 2, 1025, 0, 1, 1, 3072, 0, 1, 26911)
            + pack("<4I", start+112, 0, 4, 0) + bytes([1, 4, 0, 6]))


def mtbs(url):
    if "/exportImage?" in url:
        return tiny_tiff()
    if "/query?" in url:
        data = dict(features=[dict(attributes=dict(objectid=38, name="mtbs_CONUS_2021", year=2021,
                                                   start_time="20210101", end_time="20211231"))])
    elif "/legend?" in url:
        data = dict(layers=[dict(legend=[dict(label=v, values=[v]) for v in history.LEGEND.values()])])
    else:
        data = history.PRODUCT
    return json.dumps(data).encode()


WINDOW = ([670000, 5120000, 670500, 5121000], 26911, 2021, 250)


class FireHistory(unittest.TestCase):
    def test_edition_links_exact_clip_and_date(self):
        scan = history.capture_fpa(REGION, 26911, fetch=fpa)
        records = history.occurrences(scan, REGION, 26911)
        self.assertEqual(len(records), 1)
        self.assertEqual(records[0]["id"], "9")
        self.assertEqual(records[0]["date"], "2021-07-09")
        self.assertEqual(records[0]["mtbs"], "ID4635911477020210710")
        with self.assertRaises(Unsupported):
            history.capture_fpa(REGION, 26911, fetch=lambda url: fpa(url).replace(b"7th", b"8th"))

    def test_restricted_and_duplicate_records(self):
        for layer in ("fpa7", "idwr-parcels"):
            with self.assertRaises(Unsupported):
                vectors.arcgis(layer, REGION, 26911, ["address"], fetch=self.fail)
        for bad in [dict(fod_id=9), dict(address="forbidden"), dict(fire_year=2022)]:
            scan = history.capture_fpa(REGION, 26911, fetch=fpa)
            scan["features"][1]["attributes"].update(bad)
            scan["featuresSHA256"] = vectors.digest(scan["features"])
            with self.assertRaises((Inconsistent, Unsupported)):
                history.occurrences(scan, REGION, 26911)
        with self.assertRaises(Inconsistent):
            history.capture_fpa(REGION, 26911, fetch=lambda url: fpa(url).replace(
                b'"attributes": {', b'"attributes": {"owner": 42, '))

    def test_mosaic_selection_and_gap_semantics(self):
        receipt, raw = history.capture_mtbs(*WINDOW, fetch=mtbs)
        query = parse_qs(urlsplit(receipt["url"]).query)
        self.assertEqual(json.loads(query["mosaicRule"][0])["lockRasterIds"], [38])
        self.assertEqual(query["interpolation"], ["RSP_NearestNeighbor"])
        survey = history.severity(receipt, raw, *WINDOW)
        self.assertEqual(survey["cells"], [[670125, 5120875, 1], [670375, 5120875, 4]])
        self.assertEqual((survey["masked"], survey["unmapped"]), (1, 5))
        with self.assertRaises(Inconsistent):
            history.severity(receipt, raw[:-1], *WINDOW)
        with self.assertRaises(Inconsistent):
            history.capture_mtbs(*WINDOW, fetch=lambda url: mtbs(url)[:-1] if "exportImage" in url else mtbs(url))
        with self.assertRaises(Unsupported):
            history.capture_mtbs(*WINDOW, fetch=lambda url: mtbs(url)[:-1] + bytes([7])
                                 if "exportImage" in url else mtbs(url))

    def test_changed_legend_unknown_edition_permissions_and_no_data(self):
        for old, new in ((b"High", b"Low"), (b"2021", b"2022"), (b"true", b"false")):
            with self.assertRaises(Unsupported):
                history.capture_mtbs(*WINDOW, fetch=lambda url: mtbs(url).replace(old, new))
        with self.assertRaises(Inconsistent):
            history.capture_mtbs(*WINDOW, fetch=lambda url: b'{"features":[]}'
                                 if "/query" in url else mtbs(url))
        with self.assertRaises(OSError):
            history.capture_mtbs(*WINDOW, fetch=lambda _: b'{"error":{"code":404}}')
        with self.assertRaises(Unsupported):
            history._read("https://example.invalid/private")
