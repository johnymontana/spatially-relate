from pathlib import Path
import tempfile
import unittest

import numpy as np

from .projected import derivatives, mosaic, product, window

DATUM = "NAVD88 metres"


class GridTest(unittest.TestCase):
    def test_plane(self):
        row, col = np.mgrid[:5, :6]
        z = 10 + col * 2. + row * 2.
        slope, aspect = derivatives(z, 2)
        np.testing.assert_allclose(slope, 54.7356103)
        np.testing.assert_allclose(aspect, 315)
        z[2, 1] = np.nan
        self.assertTrue(np.isnan(derivatives(z, 2)[0][2, 1]))

    def test_priority_and_datum(self):
        a = np.array([1., np.nan, np.nan])
        b = np.array([3., 4., np.nan])
        result, mask = mosaic([a, b], [DATUM, DATUM])
        np.testing.assert_equal(result, [1., 4., np.nan])
        np.testing.assert_equal(mask, [1, 2, 0])
        for other in ("ellipsoid", None):
            with self.assertRaises(ValueError):
                mosaic([a, b], [DATUM, other])
        xml = b"<m><title>USGS 1 Meter 11 x7y1 A</title><utmzone>11</utmzone><gridsysn>NAD83 / UTM zone 11N</gridsysn></m>"
        with self.assertRaisesRegex(ValueError, "height reference"):
            product(xml, dict(zone=11, cell=[7, 1], survey="A"))

    def test_nearest_and_halo(self):
        with tempfile.TemporaryDirectory() as d:
            asc = Path(d) / "classes.asc"
            asc.write_text("ncols 3\nnrows 3\nxllcorner 670000\nyllcorner 5120000\n"
                           "cellsize 2\nNODATA_value -9\n1 3 1\n3 -9 3\n1 3 1\n")
            tile = dict(path=str(asc), datum=DATUM, epsg=26911)
            bounds = [670000, 5120000, 670006, 5120006]
            grid = window([tile], bounds)
            self.assertEqual(set(grid[np.isfinite(grid)]), {1, 3})
            self.assertTrue(np.isnan(grid[2:4, 2:4]).all())
            inner = window([tile], [670001,5120001,670005,5120005])
            np.testing.assert_equal(inner, grid[1:-1,1:-1])
