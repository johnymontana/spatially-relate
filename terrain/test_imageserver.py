"""Synthetic LF2025 GeoTIFF and legend. No service or full grids required."""

import json
from struct import pack
import unittest

import numpy as np
from shapely.geometry import Polygon

from . import fuels
from .imageserver import decode, export_url
from .vectors import Inconsistent, Unsupported


INFO = dict(name="Landfire_LF2025/LF2025_FBFM40_CONUS", noDataValue=-9999,
            pixelSizeX=30, pixelSizeY=30, bandCount=1, pixelType="S16",
            extent=dict(xmin=0, ymin=0, xmax=300, ymax=300, spatialReference=dict(wkid=5070)),
            maxImageWidth=3, maxImageHeight=3, allowAnalysis=True, allowCopy=True)
BOX = [30, 60, 90, 120]


def tiny_tiff(codes=(183, -9999, 162, 99)):
    # Little-endian IFD, four signed int16 samples. GeoTIFF keys describe a
    # PixelIsArea EPSG:5070 grid with northwest corner 30,120 and 30 m spacing.
    count = 13
    start = 8 + 2 + count*12 + 4
    fields = [(256, 4, 1, 2), (257, 4, 1, 2), (258, 3, 1, 16), (259, 3, 1, 1),
              (262, 3, 1, 1), (273, 4, 1, start+96), (277, 3, 1, 1), (278, 4, 1, 2),
              (279, 4, 1, 8), (339, 3, 1, 2), (33550, 12, 3, start),
              (33922, 12, 6, start+24), (34735, 3, 12, start+72)]
    return (b"II" + pack("<HIH", 42, 8, count)
            + b"".join(pack("<HHII", *f) for f in fields) + pack("<I", 0)
            + pack("<9d", 30, 30, 0, 0, 0, 0, 30, 120, 0)
            + pack("<12H", 1, 1, 0, 2, 1025, 0, 1, 1, 3072, 0, 1, 5070)
            + pack("<4h", *codes))


def fixture(url):
    if url.endswith(".csv"):
        return b"VALUE,FBFM40\n-9999,Missing\n183,TL3\n162,TU2\n99,NB9\n"
    if url.endswith(".xml"):
        return (b"<LF><title>2025 (FBFM40) CONUS</title><pubdate>20260430</pubdate>"
                b"<useconst>CC0 1.0</useconst></LF>")
    if url.endswith("pjson"):
        return json.dumps(INFO).encode()
    return tiny_tiff()


class NativeTests(unittest.TestCase):
    def test_nearest_and_masks(self):
        grid, report = fuels.landfire("FBFM40", BOX, fixture)
        self.assertIn("interpolation=RSP_NearestNeighbor", report["request"])
        self.assertIn("size=2,2", report["request"])
        self.assertEqual(grid.tolist(), [[183, -9999], [162, 99]])
        self.assertEqual(report["legend"][162], "TU2")
        self.assertEqual(report["scale"], 1)
        self.assertEqual(report["release"], "20260430")

    def test_outside_or_unregistered_window(self):
        for box in [[1, 0, 61, 60], [0, 0, 120, 60], [30, -30, 90, 30], [0, 0, 31, 30]]:
            with self.assertRaises(ValueError):
                export_url("example", INFO, box)
        for bounds, epsg in [(BOX, 32611), ([60, 60, 120, 120], 5070)]:
            with self.assertRaises(Inconsistent):
                decode(tiny_tiff(), bounds, 30, epsg)
        with self.assertRaises(Unsupported):
            export_url("example", dict(INFO, allowCopy=False), BOX)
        with self.assertRaises(Unsupported):
            fuels.landfire("unregistered", BOX, fixture)

    def test_unlisted_code_or_changed_rights(self):
        with self.assertRaises(Inconsistent):
            fuels.landfire("FBFM40", BOX, lambda url:
                           tiny_tiff((100, 162, 99, -9999)) if "exportImage" in url else fixture(url))
        with self.assertRaises(Unsupported):
            fuels.landfire("FBFM40", BOX, lambda url:
                           fixture(url).replace(b"CC0", b"Private") if url.endswith(".xml") else fixture(url))

    def test_seams_and_noninterpolation(self):
        source = [0, 0, 120, 120]
        classes = np.array([[183, 183, 162, 99]] * 4)
        aligned = classes[fuels.nearest_index(source, source, 5070)]
        # Two extractions share a 30 m column. Both must agree with the
        # unsplit grid, including 15 m cells whose centres are near an edge.
        left = classes[fuels.nearest_index(source, [0, 0, 90, 120], 5070, 15)]
        right = classes[fuels.nearest_index(source, [60, 0, 120, 120], 5070, 15)]
        np.testing.assert_array_equal(aligned, classes)
        np.testing.assert_array_equal(left[:, -2:], right[:, :2])
        np.testing.assert_array_equal(np.c_[left, right[:, 2:]][::2, ::2], classes)
        with self.assertRaises(ValueError):
            fuels.nearest_index(source, [-30, 0, 60, 60], 5070)

    def test_slope_halo_missing_support(self):
        dem = np.tile(np.arange(15)*10., (15, 1))
        z, slope, aspect = fuels.aggregate_terrain(dem, [0, 0, 150, 150], 10, [0, 0, 150, 150])
        self.assertEqual(z[2, 1], 40)
        self.assertAlmostEqual(slope[2, 2], 45)
        self.assertAlmostEqual(aspect[2, 2], 270)
        self.assertTrue(np.all(np.isnan(slope[[0, -1]])))
        dem[4, 5] = np.nan
        lost, slope, _ = fuels.aggregate_terrain(dem, [0, 0, 150, 150], 10, [30, 30, 120, 120])
        self.assertTrue(np.isnan(lost[0, 0]))
        self.assertTrue(np.isnan(slope[0, 1]))

    def test_water_holes_and_missing_coverage(self):
        polygon = Polygon([(0, 0), (90, 0), (90, 90), (0, 90)],
                          [[(30, 30), (60, 30), (60, 60), (30, 60)]])
        grid = [0, 0, 90, 90]
        hydro = fuels.water_centres([(polygon, True)], grid, grid)
        self.assertEqual(hydro[1, 1], 0)
        self.assertEqual(hydro[1, 0], 2)
        self.assertTrue(np.all(fuels.water_centres([], None, grid) == -9999))
        self.assertTrue(np.all(fuels.water_centres([], grid, grid) == 0))
