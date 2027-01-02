"""The browser and this independent GEOS reference use identical cases."""
import json
from pathlib import Path
import unittest

from .footprints import FootprintIndex

FIXTURE = json.loads(Path(__file__).with_name("footprints.json").read_text())
LAYER = FIXTURE["layer"]


class Footprints(unittest.TestCase):
    def test_contact_matrix(self):
        for name, params, coverage, rows, *replacements in FIXTURE["cases"]:
            with self.subTest(name=name):
                index = FootprintIndex(LAYER)
                for tile, version in replacements:
                    index.replace_tile(tile, version)
                result = index.query(dict(params, frame=LAYER["frame"]))
                self.assertEqual(result["generation"], len(replacements))
                self.assertEqual(result["coverage"], coverage)
                hits = result["hits"]
                self.assertEqual([h["id"] for h in hits], [r[0] for r in rows])
                for hit, (key, relation, distance) in zip(hits, rows):
                    self.assertEqual(hit["relation"], relation)
                    self.assertAlmostEqual(hit["distanceM"], distance, delta=1e-6)
                    source = next(f for f in LAYER["features"] if f["id"] == key)
                    for k, v in source.items():
                        self.assertEqual(hit[k], v)

    def test_invalid_and_absent(self):
        bad = dict(LAYER["features"][0], polygons=[[[[0, 0], [8, 8], [8, 0], [0, 8], [0, 0]]]])
        q = dict(frame=LAYER["frame"], start=[35, 95])
        for inputs in (dict(features=[bad]), dict(features=None), dict(outline=[])):
            self.assertEqual(FootprintIndex({**LAYER, **inputs}).query(q)["coverage"], "unknown")
        index = FootprintIndex(LAYER)
        for bad in (dict(frame="other"), dict(driftM=-1), dict(radiusM=float("nan"))):
            with self.assertRaises(ValueError):
                index.query({**q, **bad})
