"""Write the synthetic Zarr fixtures: a packed monthly stack on a 0-360 degree grid
with rows on the poles (version 3) and one plane of it (version 2).

    pip install zarr==3.5.0 && python3 fixtures/zarr/make.py
"""
from pathlib import Path
import shutil

import numpy as np
import zarr

ROOT = Path(__file__).resolve().parent
LON = np.arange(36) * 10.0
LAT = 90.0 - np.arange(19) * 10.0
MISSING = -32768


def field():
    """Invented temperatures in hundredths of a degree from 0 degC, as (time, lat, lon) int16."""
    lat, lon = np.meshgrid(np.radians(LAT), np.radians(LON), indexing="ij")
    months = [3000 * np.cos(lat) ** 2 - 1500 + 400 * np.cos(lat) * np.cos(lon + 2 * np.pi * m / 3)
              for m in range(3)]
    data = np.rint(np.stack(months)).astype("int16")
    data[:, 4, 5] = MISSING                # a single missing cell
    data[1, 10:19, 12:24] = MISSING        # a whole chunk, which the store then omits
    return data


def write(name, version, data, dims, chunks, **options):
    shutil.rmtree(ROOT / name, ignore_errors=True)
    group = zarr.open_group(ROOT / name, mode="w", zarr_format=version)
    attrs = {"units": "degC", "scale_factor": 0.01, "add_offset": 0.0, "_FillValue": MISSING}
    for key, values, axis_dims, axis_chunks, extra in [
        ("tas", data, dims, chunks, attrs),
        ("lat", LAT, ("lat",), LAT.shape, {"units": "degrees_north"}),
        ("lon", LON, ("lon",), LON.shape, {"units": "degrees_east"}),
    ]:
        names = {"dimension_names": axis_dims} if version == 3 else {}
        if version == 2:
            extra = {**extra, "_ARRAY_DIMENSIONS": list(axis_dims)}
        array = group.create_array(
            key, shape=values.shape, dtype=values.dtype, chunks=axis_chunks, attributes=extra,
            fill_value=MISSING if key == "tas" else 0, config={"write_empty_chunks": False}, **names, **options)
        array[...] = values


if __name__ == "__main__":
    from zarr.codecs import GzipCodec
    from numcodecs import Zlib
    stack = field()
    write("months.zarr", 3, stack, ("time", "lat", "lon"), (1, 10, 12), compressors=GzipCodec(level=9))
    write("plane-v2.zarr", 2, stack[0].astype(">i2"), ("lat", "lon"), (19, 18), compressors=Zlib(level=9))
