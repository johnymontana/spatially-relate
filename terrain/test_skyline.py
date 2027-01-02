"""Small local half-cell controls for horizon and unsigned USGS downloads."""

import math
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import numpy as np
from . import skyline


class SkylineTests(unittest.TestCase):
    def test_seamless_cache_integrity(self):
        header = {
            "Content-Length": "3",
            "ETag": '"900150983cd24fb0d6963f7d28e17f72"',
            "Last-Modified": "Thu, 01 Jan 2026 00:00:00 GMT",
        }
        with TemporaryDirectory() as root, patch.object(skyline, "_read") as read:
            read.side_effect = [(header, b""), (header, b"bad")]
            with self.assertRaises(ValueError):
                skyline.usgs_arcsecond(47, 115, root)
            read.side_effect = [(header, b""), (header, b"abc"), (header, b"")]
            record = skyline.usgs_arcsecond(47, 115, root)
            self.assertEqual(record, skyline.usgs_arcsecond(47, 115, root))
            self.assertEqual(read.call_count, 5)
            self.assertIn("n47w115", record["url"])
            with self.assertRaises(ValueError):
                skyline.usgs_arcsecond(-47, 115, root)

    def test_vertical_angles_and_nested_support(self):
        grid = np.zeros((5, 5))
        grid[0, 2] = 4
        distances = [1, 2, 3]
        shape = [(grid, 0, 5, 1), (np.zeros((11, 11)), -3, 8, 1)]
        eye = (2.5, 2.5, 2)
        bearings = [0, 90, 180, 270]
        result = skyline.sweep(shape, eye, bearings, distances, [1, 3])
        self.assertAlmostEqual(result[0, 1, 0], math.degrees(math.atan(1 - 1 / 6378137)))
        np.testing.assert_array_equal(result[:, 1, 1], [2, 3, 3, 3])
        np.testing.assert_array_equal(result[:, 0, 1], [1, 1, 1, 1])
        grid[0, 2] = np.nan
        missing = skyline.sweep(shape, eye, bearings, distances, [1, 3])
        self.assertTrue(np.isnan(missing[0, 1]).all())
        self.assertTrue(np.isfinite(missing[1:]).all())
        self.assertTrue(np.isfinite(missing[0, 0]).all())

    def test_unmeasured_extent_or_invalid_intervals(self):
        terrain = [(np.zeros((3, 3)), 0, 3, 1)]
        eye = (1.5, 1.5, 1)
        self.assertTrue(np.isnan(skyline.apparent(terrain, eye, 180, [2])[0, 0]))
        for samples, ends in [([0, 1], [1]), ([1, 2], [3]), ([2, 1], [2]), ([1, 2], [2, 1])]:
            with self.subTest(samples=samples), self.assertRaises(ValueError):
                skyline.sweep(terrain, eye, [0], samples, ends)
