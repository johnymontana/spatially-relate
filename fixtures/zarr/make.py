"""Write the synthetic Zarr fixtures: a packed monthly stack on a 0-360 degree grid
with rows on the poles (version 3) and one plane of it (version 2). The codecs stores
repeat that plane in one array for each compressor and option, the last two as floats.

    pip install zarr==3.5.0 numcodecs==0.18.0 && python3 fixtures/zarr/make.py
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


def write(name, version, data, dims, chunks, arrays=None, **options):
    """One array `tas`, or the same data once per name in `arrays`, which gives each compressor."""
    shutil.rmtree(ROOT / name, ignore_errors=True)
    group = zarr.open_group(ROOT / name, mode="w", zarr_format=version)
    attrs = {"units": "degC", "scale_factor": 0.01, "add_offset": 0.0, "_FillValue": MISSING}
    for key, values, axis_dims, axis_chunks, extra in [
        *((key, data, dims, chunks, attrs) for key in arrays or ["tas"]),
        ("lat", LAT, ("lat",), LAT.shape, {"units": "degrees_north"}),
        ("lon", LON, ("lon",), LON.shape, {"units": "degrees_east"}),
    ]:
        names = {"dimension_names": axis_dims} if version == 3 else {}
        if version == 2:
            extra = {**extra, "_ARRAY_DIMENSIONS": list(axis_dims)}
        array = group.create_array(
            key, shape=values.shape, dtype=values.dtype, chunks=axis_chunks, attributes=extra,
            fill_value=0 if key in ("lat", "lon") else MISSING, config={"write_empty_chunks": False}, **names,
            **{**options, **({"compressors": arrays[key]} if arrays and key in arrays else {})})
        array[...] = values
        assert np.array_equal(zarr.open_group(ROOT / name, mode="r")[key][...], values), (name, key)


if __name__ == "__main__":
    from zarr.codecs import BloscCodec, GzipCodec, ZstdCodec
    from numcodecs import Blosc, Zlib, Zstd
    stack = field()
    write("months.zarr", 3, stack, ("time", "lat", "lon"), (1, 10, 12), compressors=GzipCodec(level=9))
    write("plane-v2.zarr", 2, stack[0].astype(">i2"), ("lat", "lon"), (19, 18), compressors=Zlib(level=9))
    plane = {"data": stack[0], "dims": ("lat", "lon")}
    shuffles = {"none": Blosc.NOSHUFFLE, "byte": Blosc.SHUFFLE, "bit": Blosc.BITSHUFFLE}
    # A chunk much larger than the grid is mostly fill, so it stays small. Blosc needs its 135,000
    # bytes to write more than one block: 128 KiB, which some compressors split by byte, or twice
    # 64 KiB for Zstandard, and then 1,964 values, which are too few by four to shuffle by bit.
    write("codecs-v2.zarr", 2, **plane, chunks=(250, 270), compressors=Blosc(), arrays={
        "zstd": Zstd(level=3), "zstd-checksum": Zstd(level=19, checksum=True),
        **{f"blosc-{cname}-{name}": Blosc(cname, 5, shuffle, blocksize=65536)
           for cname in ("blosclz", "lz4", "lz4hc", "zlib", "zstd") for name, shuffle in shuffles.items()}})
    write("codecs-v3.zarr", 3, **plane, chunks=(19, 36), compressors="auto", arrays={
        "zstd": ZstdCodec(level=0), "zstd-checksum": ZstdCodec(level=19, checksum=True),
        "blosc-copy": BloscCodec(clevel=0), "blosc-lz4-byte": BloscCodec(cname="lz4", shuffle="shuffle"),
        "blosc-zstd-bit": BloscCodec(cname="zstd", shuffle="bitshuffle", blocksize=512)})
    # The same layout in elements of 4 and 8 bytes. A seventh fills every byte of a float.
    for width in (4, 8):
        values = np.where(stack[0] == MISSING, MISSING, stack[0] / 7).astype(f"<f{width}")
        write(f"codecs-f{width}.zarr", 2, values, ("lat", "lon"), (250, 270), compressors=Blosc(), arrays={
            f"blosc-{cname}-{name}": Blosc(cname, 5, shuffles[name], blocksize=65536)
            for cname in ("lz4", "zstd") for name in ("byte", "bit")})
