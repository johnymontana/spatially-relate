"""No provider access. Test the RGB extraction with a synthetic georeferenced grid."""

import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from . import ortho


URL = "https://naipeuwest.blob.core.windows.net/naip/example.tif"
BOUNDS = [600003, 4999994, 600006, 4999997]


def grid(spacing=0.3):
    return {
        "geoTransform": [600000, spacing, 0, 5000000, 0, -spacing],
        "size": [40, 40], "stac": {"proj:epsg": 26911},
        "bands": [dict(type="Byte", colorInterpretation=b) for b in ("Red", "Green", "Blue")],
    }


class OrthoTests(unittest.TestCase):
    def setUp(self):
        self.enterContext(patch.object(ortho, "signed", return_value=URL + "?sig=temporary"))
        self.enterContext(patch.object(ortho, "_metadata", return_value=(5000, '"rev"')))

    def test_aligned_native_grids(self):
        for step, n in [(0.3, 10), (0.6, 5)]:
            self.assertEqual(ortho._window(grid(step), 26911, step, BOUNDS), (n, n, n, n))

    def test_no_fallback_to_warp_clamp_or_resample(self):
        for bad in [
            dict(stac={"proj:epsg": 32611}), dict(stac={}),
            dict(geoTransform=[600000, 0.3, 0.1, 5000000, 0, -0.3]),
            dict(geoTransform=[600000, 0.3, 0, 5000000, 0, 0.3]),
            dict(geoTransform=[600000.01, 0.3, 0, 5000000, 0, -0.3]),
            dict(size=[19, 40]), dict(bands=grid()["bands"][::-1]),
            dict(bands=[dict(grid()["bands"][0], noDataValue=0), *grid()["bands"][1:]]),
            grid(0.6),
        ]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                ortho._window(grid() | bad, 26911, 0.3, BOUNDS)
        with self.assertRaises(ValueError):
            ortho._window(grid() | {"size": [6000, 6000]}, 26911, 0.3,
                          [600000, 4998500, 601500, 5000000])

    @patch.object(subprocess, "run")
    def test_credentials_only_in_env_and_failure_is_redacted(self, run):
        run.side_effect = [subprocess.CompletedProcess([], 0, json.dumps(grid()).encode()),
                           subprocess.CalledProcessError(1, ["temporary"], stderr=b"temporary")]
        with self.assertRaises(ValueError) as exc:
            ortho.crop(URL, epsg=26911, spacing=0.3, bounds=BOUNDS)
        self.assertNotIn("temporary", str(exc.exception))
        self.assertEqual(run.call_count, 2)
        for call in run.call_args_list:
            self.assertNotIn("temporary", repr(call.args))
            self.assertEqual(call.kwargs["env"]["VSICURL_QUERY_STRING"], "sig=temporary")
            self.assertEqual(call.kwargs["env"]["GDAL_HTTP_HEADERS"], 'If-Match: "rev"')
            self.assertEqual(call.kwargs["stderr"], subprocess.DEVNULL)

    @unittest.skipUnless(shutil.which("gdal_translate") and shutil.which("gdalinfo"), "requires GDAL")
    def test_native_gdal_preserves_rgb_row_order_and_registration(self):
        # Pixel colour encodes its column and row, so a flip or offset is observable.
        pixels = bytes(c for y in range(8) for x in range(8) for c in (x, y, 27))
        with tempfile.TemporaryDirectory() as work:
            source = str(Path(work) / "grid.tif")
            subprocess.run(["gdal_translate", "-q", "-of", "GTiff", "-a_srs", "EPSG:26911",
                            "-a_ullr", "600000", "5000000", "600008", "4999992",
                            "/vsistdin/", source], input=b"P6\n8 8\n255\n" + pixels, check=True)
            run = ortho._gdal

            def local(env, *args):
                return run(env, *(source if arg == "/vsicurl/" + URL else arg for arg in args))

            with patch.object(ortho, "_gdal", local):
                png, record = ortho.crop(URL, epsg=26911, spacing=1, bounds=BOUNDS)
            output = Path(work) / "decoded.ppm"
            subprocess.run(["gdal_translate", "-q", "-of", "PNM", "/vsistdin/", output],
                           input=png, check=True)
            decoded = output.read_bytes()
        expected = bytes(c for y in range(3, 6) for x in range(3, 6) for c in (x, y, 27))
        self.assertEqual(decoded[-len(expected):], expected)
        self.assertEqual(record["firstPixelCenterM"], [600003.5, 4999996.5])
        self.assertEqual(record["sha256"], hashlib.sha256(png).hexdigest())
        self.assertNotIn("temporary", json.dumps(record))
        self.assertNotIn(source, json.dumps(record))
