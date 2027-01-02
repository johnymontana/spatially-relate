import math
import unittest

from .frame import Frame, forward, grid_to_true, inverse, scene


class FrameTest(unittest.TestCase):
    def test_equator(self):
        origin = (-117, 0)
        frame = Frame(32611)
        self.assertAlmostEqual(frame.en(origin)[0], 500000)
        self.assertEqual(scene((1, 4, 5), (0, 1, 2)), (1, 3, -3))
        with self.assertRaises(ValueError):
            Frame(4326)
        for angle in (0, .1, 90, 180, 270, 359.9):
            point = forward(origin, angle, 500)
            back = frame.geographic(frame.en(point))
            azi, distance = inverse(origin, back)
            self.assertLess(abs(math.remainder(azi-angle, 360)), .00001)
            self.assertAlmostEqual(distance, 500, places=4)
        self.assertAlmostEqual(grid_to_true(359, 2), 1)
        with self.assertRaises(ValueError):
            inverse(origin, origin)
