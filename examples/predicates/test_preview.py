"""Run after building fixtures with XDG_CONFIG_HOME set to examples/data/xdg."""
from pathlib import Path
import tempfile
import unittest

from check import DATA, join, query, run, shapes
from preview import MAX_BYTES, preview

LEFT, RIGHT = DATA / "items.csv", DATA / "zone.csv"


class PreviewTest(unittest.TestCase):
    def test_filter_and_brute_force(self):
        zone = shapes("zone.csv")["yard"]
        items = shapes("items.csv")
        result = preview(LEFT, RIGHT, frame="Bench")
        candidates = [key for key, g in items.items() if zone.envelope.intersects(g.envelope)]
        self.assertEqual(len(candidates), 11)
        self.assertEqual((result["possible"], result["candidates"], result["refinements"]), (15, 11, 11))
        self.assertEqual((result["pairs"], result["density"], result["dense"]), (9, 0.6, True))
        self.assertEqual(sorted(result["samplePairs"]),
                         sorted([key, "yard"] for key, g in items.items() if zone.intersects(g)))
        self.assertEqual([row["bytes"] for row in result["layers"]], [LEFT.stat().st_size, RIGHT.stat().st_size])
        self.assertFalse(result["sampleTruncated"])
        limited = preview(LEFT, RIGHT, sample=3, frame="Bench")
        self.assertEqual((limited["possible"], limited["pairs"], limited["scope"]), (3, 2, "loaded keys only"))
        filters = dict(from_where="n.key IN ['gate','hole']", to_where="n.key = 'yard'")
        with tempfile.TemporaryDirectory() as tmp:
            db = Path(tmp) / "graph"
            for file, label in [(LEFT, "Item"), (RIGHT, "Zone")]:
                run(db, "geo-import", file, label=label, frame="Bench", key="name", wkt_column="shape")
            history = "MATCH (r:GeoImportRun) RETURN count(r) AS n"
            before = query(db, history)
            result = preview(LEFT, RIGHT, frame="Bench", **filters)
            self.assertEqual(before, query(db, history))
            join(db, "Item", "Zone", "intersects", **filters)
            written = query(db, "MATCH (a:Item)-[:INTERSECTS]->(b:Zone) RETURN a.key AS a, b.key AS b")
            self.assertEqual(result["samplePairs"], [[row["a"], row["b"]] for row in written])

    def test_cancel_and_budget(self):
        remaining = iter([False, False, False, True])
        with self.assertRaises(InterruptedError):
            preview(LEFT, RIGHT, frame="Bench", cancelled=lambda: next(remaining))
        with self.assertRaises(ValueError):
            preview(LEFT, RIGHT, sample=257)
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "huge.csv"
            path.write_bytes(bytes(MAX_BYTES + 1))
            with self.assertRaisesRegex(ValueError, "budget"):
                preview(LEFT, path, frame="Bench")

    def test_dense(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "same.csv"
            path.write_text("name,shape\n" + "".join(f"x{i},POINT(1 1)\n" for i in range(20)))
            result = preview(path, path)
            self.assertEqual((result["pairs"], len(result["samplePairs"])), (400, 300))
            self.assertTrue(result["sampleTruncated"] and result["dense"])


if __name__ == "__main__":
    unittest.main()
