"""Hermetic checks for the radial reference planes and their on-disk cursor."""

from pathlib import Path
import tempfile
import unittest

import numpy as np

from terrain.viewshed import Observer, bake, overlaps


class ViewshedTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.path = self.root / "dem.f32"

    def prepare(self, values, observers=None, **options):
        grid = np.asarray(values, dtype="<f4")
        grid.tofile(self.path)
        return bake(self.path, self.root / "job", grid.shape, 10,
                    observers or [Observer("A", 0, 0, 2)], **options)

    def test_wall_above_eye_and_monotonic_counts(self):
        run = self.prepare([[0, 0, 6, 0, 0]])
        np.testing.assert_allclose(np.load(run.paths["A"]), [[0, 0, 0, 8, 10]])
        counts, missing = overlaps(run, [0, 8, 9, 10], {"single": ["A"]}, tile_size=2)
        self.assertEqual([v["single"] for v in counts.values()], [3, 4, 4, 5])
        self.assertEqual(missing, {"single": 0})

    def test_hill_interpolation_and_diagonal(self):
        grid = np.zeros((4, 5))
        grid[1, 1] = 6
        result = np.load(self.prepare(grid).paths["A"])
        self.assertEqual(result[2, 2], 10)
        self.assertEqual(result[2, 1], 4)
        self.assertEqual(result[1, 2], 4)
        self.assertEqual(result[0, 3], 0)

    def test_curved_surface(self):
        run = self.prepare([[0, 0, 0]], [Observer("A", 0, 0, .5)],
                           curvature=1, radius_m=100)
        np.testing.assert_allclose(np.load(run.paths["A"]), [[0, 0, .5]])

    def test_void_propagates_only_along_dependent_planes(self):
        grid = np.zeros((5, 6))
        grid[0, 2], grid[2, 0] = np.nan, -9999
        run = self.prepare(grid, nodata=-9999)
        result = np.load(run.paths["A"])
        self.assertTrue(np.isnan(result[0, 2:]).all())
        self.assertTrue(np.isnan(result[1, 3]))
        self.assertTrue(np.isnan(result[3, 0]))
        self.assertEqual(result[3, 3], 0)
        counts, missing = overlaps(run, [0, 100], {"a": ["A"]}, tile_size=3)
        self.assertGreater(missing["a"], 0)
        self.assertEqual(counts[0]["a"], counts[100]["a"])
        self.assertEqual(counts[0]["a"] + missing["a"], grid.size)

    def test_pause_in_each_observer_repeats_exact_bytes(self):
        grid = np.arange(48, dtype="<f4").reshape(6, 8) % 9
        grid[3, 1] = np.nan
        posts = [Observer("a", 0, 0, 10), Observer("b", 5, 7, 10), Observer("c", 2, 4, 10)]
        full = self.prepare(grid, posts, curvature=1)
        completed = set()
        for _ in range(100):
            part = bake(self.path, self.root / "resumed", grid.shape, 10, posts,
                        curvature=1, rows_per_batch=2, max_batches=1)
            completed.add(part.completed_observers)
            if part.complete:
                break
            self.assertEqual(part.paths, {})
            with self.assertRaises(ValueError):
                overlaps(part, [0], {"single": ["a"]})
        self.assertEqual(completed, {0, 1, 2, 3})
        self.assertEqual(part.paths.keys(), full.paths.keys())
        for key in full.paths:
            self.assertEqual(part.paths[key].read_bytes(), full.paths[key].read_bytes())
        groups = {"ab": ["a", "b"], "abc": ["a", "b", "c"]}
        counts, gaps = overlaps(part, [0, 100], groups, tile_size=2)
        self.assertGreaterEqual(counts[0]["ab"], counts[0]["abc"])
        self.assertGreaterEqual(gaps["abc"], gaps["ab"])
        self.assertEqual((counts, gaps), overlaps(full, [0, 100], groups))

    def test_invalid_eye_and_stale_resume(self):
        with self.assertRaisesRegex(ValueError, "Eye"):
            self.prepare([[2, 3]])
        with self.assertRaisesRegex(ValueError, "Missing observer"):
            self.prepare([[np.nan, 3]])
        self.prepare([[0, 1, 0]], max_batches=1, rows_per_batch=1)
        with self.assertRaisesRegex(ValueError, "Changed"):
            self.prepare([[0, 1, 0]], [Observer("A", 0, 0, 3)])
        with self.assertRaisesRegex(ValueError, "Changed"):
            self.prepare([[0, 1, 1]])
        with self.assertRaisesRegex(ValueError, "digest"):
            self.prepare([[0, 1, 0]], expected_sha256="changed")

    def test_missing_threshold_file_does_not_count_as_a_complete_run(self):
        run = self.prepare([[0, 3]])
        run.paths["A"].unlink()
        with self.assertRaises(FileNotFoundError):
            self.prepare([[0, 3]])

    def test_resume_does_not_zero_fill_a_truncated_threshold(self):
        grid = np.zeros((6, 5))
        paused = self.prepare(grid, max_batches=1, rows_per_batch=1)
        self.assertFalse(paused.complete)
        path = self.root / "job" / "threshold-0.npy"
        path.write_bytes(path.read_bytes()[:-8])
        with self.assertRaises(ValueError):
            self.prepare(grid)
