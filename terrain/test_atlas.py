import tempfile
import unittest

import numpy as np
from .atlas import Region, grid_sample, pack_heights, pyramid


class AtlasTest(unittest.TestCase):
    def region(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        return Region(temp.name, frame="metric", datum="metres", engines={"renderer": "1"},
                      credits=["fixture"], omissions=["one void"])

    def test_edges_and_determinism(self):
        def sampler(x, y):
            return np.where((x == 3) & (y == 1), np.nan, 100 + x + 2*y)
        def build():
            region = self.region()
            pyramid(region, sampler, (0, 0), cells=4, levels=2, finest=1, scale=.1,
                    offset=0, sources=["plane"])
            def read(name):
                buf = (region.root / name).read_bytes()
                h = np.frombuffer(buf, "<u2", 49).reshape(7, 7)
                mask = np.unpackbits(np.frombuffer(buf, "u1", offset=98),
                                     bitorder="little")[:49].reshape(7, 7)
                return h, mask
            a, mask = read("z1-2-1.bin")
            b, _ = read("z1-3-1.bin")
            self.assertTrue(np.array_equal(a[:, -3:], b[:, :3]))
            self.assertEqual(mask[4, 4], 0)
            self.assertEqual(region.files["z1-2-1.bin"]["maxErrorM"], .05)
            self.assertIn("z0-2-1.bin", region.files["z1-2-1.bin"]["depends"])
            return region.finish()
        self.assertEqual(build(), build())

    def test_dependency(self):
        region = self.region()
        with self.assertRaises(ValueError):
            region.add("a", b"x", kind="report", depends=["b"])
        region.add("station", {"east": 1}, kind="position")
        region.add("edges", b"abc", kind="derived", depends=["station"])
        replacement = self.region()
        replacement.add("station", {"east": 2}, kind="position")
        region.files["station"] = replacement.files["station"]
        (region.root / "station").write_bytes((replacement.root / "station").read_bytes())
        with self.assertRaisesRegex(ValueError, "Stale"):
            region.finish()

    def test_range(self):
        for z in [-.2, 6554]:
            with self.assertRaises(OverflowError):
                pack_heights(np.array([z]), .1, 0)
        values = grid_sample(np.arange(4).reshape(2,2), 0, 2, 1,
                             np.array([1, 0]), np.array([1, 1]))
        self.assertEqual(values[0], 1.5)
        self.assertTrue(np.isnan(values[1]))

    def test_control_spacing_and_halo(self):
        from .atlas import focus_grid
        e, n = np.meshgrid(np.arange(-25, 26)*64., np.arange(-25, 26)*64.)
        x, y = focus_grid(e, n, 64, dict(anchor=(0,0), target=(20,-15), radius=23, spacing=8))
        self.assertEqual((x[25,25], y[25,25], x[25,26]), (20,-15,28))
        self.assertTrue((np.diff(x, axis=1) > 0).all() and (np.diff(y, axis=0) > 0).all())
        self.assertTrue(np.array_equal(x[:3], e[:3]))
        self.assertTrue(np.array_equal(y[:,:3], n[:,:3]))
