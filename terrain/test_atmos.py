"""Local fixtures, including optional synthetic GRIB2 and NetCDF containers."""
from datetime import datetime, timedelta, timezone
from importlib.util import find_spec
from unittest import TestCase, skipUnless
from unittest.mock import patch

import numpy as np

from . import atmos
from .frame import Frame

TIME = datetime(2024, 7, 25, 2, tzinfo=timezone.utc)
KEY = ("GLM-L2-LCFA/2024/207/02/"
       "OR_GLM-L2-LCFA_G18_s20242070200000_e20242070200200_c20242070200215.nc")
INDEX = """1:0:d=2024072502:UGRD:250 mb:anl:
2:100:d=2024072502:UGRD:10 m above ground:anl:
3:322:d=2024072502:VGRD:10 m above ground:anl:
"""
LAMBERT = (6371229, 38.5, 38.5, 262.5, 38.5, 237.280472, 21.138123, 1)
STATION = (683465.49, 5129718.35)


class AtmosphericTest(TestCase):
    def test_hour_and_rollover(self):
        valid = "2025-01-01T01:00:00+01:00"
        prior = atmos.cycle_for_rain(valid)
        self.assertEqual(atmos.iso(prior), "2024-12-31T23:00:00Z")
        self.assertTrue(atmos.hrrr_url(prior, 1).endswith(
            "hrrr.20241231/conus/hrrr.t23z.wrfsfcf01.grib2"))
        with self.assertRaises(ValueError):
            atmos.hour("2024-07-25T01:00:00")
        with self.assertRaises(ValueError):
            atmos.hour(TIME + timedelta(seconds=1))
        with self.assertRaises(ValueError):
            atmos.glm_url(KEY + "?untrusted=1")

    def test_field_level_offsets_and_invalid_index(self):
        fields = ["UGRD", "VGRD"]
        self.assertEqual(atmos.ranges(INDEX, 460, TIME, 0, fields),
                         {"UGRD": (100, 322), "VGRD": (322, 460)})
        for bad in (INDEX.replace("UGRD", "TMP"), INDEX.replace("250 mb", "10 m above ground"),
                    INDEX.replace("3:322", "4:322"), INDEX.replace("2502", "2501"),
                    INDEX.replace("3:322", "3:77")):
            with self.assertRaises(ValueError):
                atmos.ranges(bad, 460, TIME, 0, fields)

    def test_interval_and_reset(self):
        index = "1:0:d=2024072502:APCP:surface:0-1 hour acc fcst:"
        self.assertEqual(atmos.ranges(index, 50, TIME, 1, ["APCP"]), {"APCP": (0, 50)})
        for invalid, lead in ((index, 0), (index.replace("0-1 hour", "0-0 day"), 1),
                              (index.replace("0-1 hour", "0-2 hour"), 2)):
            with self.assertRaises(ValueError):
                atmos.ranges(invalid, 50, TIME, lead, ["APCP"])

    def test_bounded_fetch_rejects_truncation(self):
        with (patch.object(atmos, "_metadata", return_value=(460, '"v1"')),
              patch.object(atmos, "_read", side_effect=[({}, INDEX.encode()), ({}, b"GRIB")]) as read):
            with self.assertRaisesRegex(ValueError, "Incomplete GRIB2"):
                atmos.fetch_hrrr(TIME, 0, ["UGRD"])
            self.assertEqual(read.call_args.kwargs, {"window": (100, 460, '"v1"'), "limit": 222})

    def test_rotation_and_round_trip(self):
        np.testing.assert_allclose(atmos.rotate(0, 4, -90), [-4, 0], atol=1e-12)
        np.testing.assert_allclose(atmos.rotate(7, 0, 90), [0, -7], atol=1e-12)
        np.testing.assert_allclose(atmos.rotate(*atmos.rotate(2, 6, 33), -33), [2, 6])

    def test_signed_offsets_quality_and_gaps(self):
        ids = [1, 2, 3, 4, 5, 6, 7]
        qf = [0, 0, 1, np.nan, 0, 0, 0]
        lat = [46, 45, 46, 46, 46, 46, 46]
        lon = [-114, -114, -114, -114, -114, -114, np.nan]
        first = [-.3, 0, 0, 0, 3, np.nan, 0]
        last = [0, 0, 0, 0, 2, 0, 0]
        frame = Frame(26911)
        result = atmos.flash_rows([ids, qf, lat, lon], TIME, [first, last],
                                  frame, frame.en((-114, 46)), 3000)
        self.assertEqual(len(result), 1)
        self.assertEqual(result[0]["offsetMs"], -300)
        self.assertEqual(result[0]["utc"], "2024-07-25T01:59:59.700Z")

    def test_missing_rain_and_invalid_humidity(self):
        data = {k: b"fixture" for k in atmos.FIELDS if k != "APCP"}
        grid = dict(epsg=26911, nw=STATION, shape=(2, 2), cell_m=3000)
        def read(blob, name, cycle, lead):
            return LAMBERT, np.broadcast_to(104.0 if name == "RH" else 0.0, (1799 * 1059,))
        with patch.object(atmos, "_read_message", side_effect=read):
            result = atmos.surface(TIME, data, **grid)
        self.assertEqual(result["rainMm"], [None] * 4)
        self.assertEqual(result["rhPct"], [None] * 4)
        self.assertFalse(result["complete"])

    @skipUnless(find_spec("eccodes"), "Install ecCodes for the GRIB fixture")
    def test_grib2_sensor_and_level_checks(self):
        import eccodes as ec

        msg = ec.codes_grib_new_from_samples("GRIB2")
        try:
            setup = dict(gridType="lambert", Nx=1799, Ny=1059, jScansPositively=1,
                         latitudeOfFirstGridPointInDegrees=21.138123,
                         longitudeOfFirstGridPointInDegrees=237.280472, LoVInDegrees=262.5,
                         Latin1InDegrees=38.5, Latin2InDegrees=38.5, LaDInDegrees=38.5,
                         DxInMetres=3000, DyInMetres=3000, shapeOfTheEarth=6,
                         dataDate=20240725, dataTime=200, shortName="2t", uvRelativeToGrid=1)
            for k, v in setup.items():
                ec.codes_set(msg, k, v)
            ec.codes_set_values(msg, np.full(1799 * 1059, 291.0))
            content = ec.codes_get_message(msg)
        finally:
            ec.codes_release(msg)
        grid, values = atmos._read_message(content, "TMP", TIME, 0)
        self.assertEqual(grid, LAMBERT)
        self.assertEqual(values[0], 291)
        with self.assertRaises(ValueError):
            atmos._read_message(content, "RH", TIME, 0)
        with self.assertRaises(ValueError):
            atmos._read_message(content, "TMP", TIME - atmos.HOUR, 0)

    @skipUnless(find_spec("netCDF4"), "Install netCDF4 for the lightning fixture")
    def test_packed_flash_and_fill(self):
        from netCDF4 import Dataset

        ds = Dataset("fixture", "w", memory=1024)
        ds.createDimension("number_of_flashes", 4)
        ds.dataset_name = KEY.split("/")[-1]
        ds.time_coverage_start = atmos.iso(TIME)
        ds.time_coverage_end = atmos.iso(TIME + timedelta(seconds=20))
        ds.platform_ID = "G18"

        def field(name, units, values, packed=False):
            v = ds.createVariable("flash_" + name, "i2", ("number_of_flashes",), fill_value=-1)
            v.units = units
            if packed:
                v.scale_factor = .001
                v.add_offset = -5.
                v._Unsigned = "true"
            v[:] = values
        field("id", "1", [1, 2, 3, 4])
        field("quality_flag", "1", [0, 0, 1, -1])
        field("lat", "degrees_north", [46, 46, 46, 46])
        field("lon", "degrees_east", [-114, -1, -114, -114])
        for edge in ("first", "last"):
            field(f"time_offset_of_{edge}_event", "seconds since 2024-07-25 02:00:00.000",
                  [.351, 8, 3, 4], True)
        content = bytes(ds.close())
        centre = Frame(26911).en((-114, 46))
        flashes = atmos.glm(content, KEY, epsg=26911, centre=centre, radius_m=100)
        self.assertEqual(len(flashes), 1)
        self.assertEqual(flashes[0]["offsetMs"], 351)
        with self.assertRaises(ValueError):
            atmos.glm(content, KEY.replace("G18", "G17"), epsg=26911, centre=centre, radius_m=100)
