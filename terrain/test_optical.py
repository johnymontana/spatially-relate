"""Synthetic native quadrants and invalid scene classes."""

from io import BytesIO
import json
import unittest
from unittest.mock import patch

import numpy as np
from PIL import Image
from . import optical


def bands(value):
    return {key: np.full((10, 10), value, np.uint16) for key in ("B02", "B03", "B04", "B08")} | {
        "SCL": np.full((5, 5), 4, np.uint8)
    }


def clear(source):
    return optical.clear_surface(source, offset=-1000, quantification=10000)


class OpticalTests(unittest.TestCase):
    def test_registration_and_restricted_signature(self):
        url = optical.IMAGERY[1] + "tile_B04_10m.tif"
        asset = {"url": url, "gsd": 10}
        info = dict(
            stac={"proj:epsg": 32611},
            geoTransform=[500000, 10, 0, 200, 0, -10],
            bands=[dict(type="UInt16", noDataValue=0)],
            size=[32, 32],
        )
        output = BytesIO()
        Image.fromarray(np.full((4, 4), 1402, np.uint16)).save(output, format="PNG")
        with (
            patch.object(optical, "signed", return_value=url + "?sig=temporary"),
            patch.object(optical, "_metadata", return_value=(123, '"revision"')),
            patch.object(optical, "_gdal") as run,
        ):
            run.side_effect = [json.dumps(info), output.getvalue(), json.dumps(info)]
            data, record = optical.band_window(asset, "B04", 32611, [500010, 150, 500050, 190])
            self.assertTrue((data == 1402).all())
            self.assertNotIn("temporary", json.dumps(record))
            self.assertNotIn("temporary", repr(run.call_args.args[1:]))
            self.assertEqual(run.call_args.args[0]["GDAL_HTTP_HEADERS"], 'If-Match: "revision"')
            with self.assertRaises(ValueError):
                optical.band_window(asset, "B04", 32611, [500011, 150, 500050, 190])

    def test_cloud_shadow_snow_buffer_and_missing_subpixel(self):
        for reject in (0, 1, 2, 3, 7, 8, 9, 10, 11):
            source = bands(1300)
            source["SCL"][2, 2] = reject
            source["B02"][0, 1] = 0
            values, _, _ = clear(source)
            self.assertTrue(np.isnan(values[0, 0]).all())
            self.assertTrue(np.isnan(values[2, 2]).all())
            self.assertEqual(bool(np.isnan(values[1, 1]).all()), reject in (3, 8, 9, 10))
            self.assertAlmostEqual(values[4, 4, 0], 0.03)
        source["B03"] = source["B03"][:2]
        with self.assertRaises(ValueError):
            clear(source)

    def test_median_validity_and_conservative_water(self):
        first, second, third = bands(1100), bands(1300), bands(2000)
        for s in first, second, third:
            s["SCL"][1, 1] = 11
            s["B08"][:, :] = 2200
        first["SCL"][4, 4] = 6
        second["SCL"][0, 1] = 0
        pixels, count, wet, green = optical.composite(list(map(clear, (first, second, third))))
        self.assertTrue(np.isnan(pixels[1, 1]).all())
        self.assertEqual(count[1, 1], 0)
        self.assertEqual(count[0, 1], 2)
        self.assertAlmostEqual(pixels[0, 1, 0], 0.055)
        self.assertAlmostEqual(pixels[0, 0, 0], 0.03)
        self.assertAlmostEqual(green[0, 0], 0.6, places=6)
        self.assertTrue(wet[4, 4])
        self.assertEqual(green[4, 4], 0)
