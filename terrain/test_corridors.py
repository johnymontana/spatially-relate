from unittest import TestCase
from shapely import LineString, MultiLineString
from .corridors import corridors


class Membership(TestCase):
    def test_overlap_halo_and_empty(self):
        lines = dict(b=LineString([(5, 15), (25, 15)]),
                     a=MultiLineString([[(0, 20), (0, 0)], [(30, 20), (30, 0)]]),
                     c=LineString([(40, 10), (50, 10)]))
        result = list(corridors(lines, nw=[0, 20], shape=[2, 3], cell_m=10, radius_m=5))
        self.assertEqual(result, [('a', [0, 2, 3, 5]), ('b', [0, 1, 2]), ('c', [])])
        with self.assertRaises(ValueError):
            list(corridors(lines, nw=[0, 20], shape=[2, 3], cell_m=10, radius_m=-1))
