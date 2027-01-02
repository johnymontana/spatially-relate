import math
import unittest

import numpy as np

from .cartography import Sheet, contours, profile
from .frame import Frame, forward


class CartographyTest(unittest.TestCase):
    def test_paper_scale_and_north(self):
        frame = Frame(26911)
        centre = frame.en((-115, 46))
        north = frame.en(forward((-115, 46), 0, 1000))
        sheet = Sheet(26911, centre, 100000, 540).affine()
        a, b, c, d, e, f = sheet["matrix"]
        x, y = north
        self.assertAlmostEqual(a*x+c*y+e, 270, places=3)
        self.assertAlmostEqual(b*x+d*y+f, 260, places=2)
        self.assertAlmostEqual(math.hypot(a, b)*5000, 50)
        self.assertAlmostEqual(math.hypot(c, d)*5000, 50)
        self.assertGreater(sheet["convergence"], 1)
        with self.assertRaises(ValueError):
            Sheet(4326, (0, 0), 100000, 540).affine()

    def test_pixel_centres_and_mask(self):
        grid = np.tile([0., 10., 20.], (8, 1))
        grid[3, 1] = np.nan
        lines = list(contours(grid, 1, 40, 2, 10))
        self.assertEqual(len(lines), 2)
        self.assertEqual({h for h, path in lines}, {10})
        for h, path in lines:
            self.assertTrue((path[:, 0] == 4).all())
            self.assertTrue((path[:, 1] > 33).all() or (path[:, 1] < 33).all())
        self.assertFalse(list(contours(np.full((2, 2), np.nan), 1, 2, 1, 1)))

    def test_chainage_at_bends_and_voids(self):
        grid = np.tile([0., 10., 20., 30.], (4, 1))
        dx, heights = profile(grid, 0, 4, 1, [[.5, 3.5], [2.5, 3.5], [2.5, 1.5]], 1)
        np.testing.assert_equal(dx, [0, 1, 2, 3, 4])
        np.testing.assert_equal(heights, [0, 10, 20, 20, 20])
        grid[1, 1] = np.nan
        dx, heights = profile(grid, 0, 4, 1, [[-.5, 3.5], [3.5, 3.5]], 1)
        np.testing.assert_equal(np.isfinite(heights), [False, False, False, True, True])
        with self.assertRaises(ValueError):
            profile(grid, 0, 4, 1, [[0, 0], [1, 1]], 0)
