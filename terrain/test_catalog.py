import json
from pathlib import Path
import tempfile
import unittest

from .catalog import PROJECT, TNM, SEARCH, plan, products


class SurveyTest(unittest.TestCase):
    def test_paged(self):
        def fetch(url):
            i = int(url.split("offset=")[1])
            return json.dumps(dict(total=2, items=[{"downloadURL": str(i)}]))
        self.assertEqual(list(products([0, 0, 1, 1], fetch)), ["0", "1"])

    def test_inventory_fallback(self):
        cells = [[x, y] for x in range(67, 70) for y in range(513, 516)]
        bbox = [-115, 46, -114, 47]
        spec = dict(zone=11, sheet="n47w115", bbox=bbox, cells=cells,
                    priority=["A", "B"], imagery=[dict(collection="naip", bbox=bbox, dates="2023/2025")])

        def fetch(url):
            if url.startswith(TNM):
                raise TimeoutError
            if url.startswith(PROJECT):
                name = url.split("/")[-2]
                return "\n".join(f"{PROJECT}{name}/TIFF/USGS_1M_11_x{x}y{y}_{name}.tif"
                                 for x, y in cells if x == 69 or name == "A").encode()
            image = dict(href="https://naipeuwest.blob.core.windows.net/naip/image.tif?sig=PRIVATE")
            old = "page=2" in url
            row = dict(id="old" if old else "new", properties=dict(datetime="2023" if old else "2025"),
                       assets={} if old else {"image": image}, bbox=bbox)
            return json.dumps(dict(features=[row], links=[] if old else
                                   [dict(rel="next", href=SEARCH + "?page=2")]))
        with tempfile.TemporaryDirectory() as d:
            cache = Path(d) / "manifest"
            result = plan(spec, cache, live=True, fetch=fetch,
                          lookup=lambda *a: {"A": [], "B": []}, head=lambda _: (120, '"v1"'))
            self.assertEqual(len(result["tiles"]), 12)
            for y in range(513, 516):
                self.assertEqual(["A", "B"], [row["survey"] for row in result["tiles"]
                                              if row["cell"] == [69, y]])
            self.assertEqual(result["gaps"], ["old/image"])
            self.assertEqual(result["knownObjectBytes"], 1440)
            self.assertEqual(result["unknownSizes"], 1)
            self.assertNotIn("PRIVATE", cache.read_text())
            self.assertEqual(plan(spec, cache, fetch=lambda _: self.fail()), result)
            with self.assertRaises(ValueError):
                plan(dict(spec, zone=12), cache)
