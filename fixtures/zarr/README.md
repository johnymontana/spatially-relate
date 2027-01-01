# Synthetic Zarr stores

Invented temperatures on a 10° grid, written by [make.py](make.py) with
zarr-python 3.5.0 and numcodecs 0.18.0. No model or observation is involved and no licence applies
beyond the repository's. Longitudes run 0 to 350°, rows run from a row of
samples on the north pole to one on the south pole. The values are hundredths
of a degree Celsius in 16 bits, with −32768 for missing, unless the table says
otherwise.

| Store | Contents |
| --- | --- |
| `months.zarr` | Version 3, gzip, three months in chunks of 1 × 10 × 12. One cell is missing in every month. In the second month a whole chunk is missing, and the store omits it |
| `plane-v2.zarr` | Version 2, zlib, big-endian, the first month in two chunks |
| `codecs-v2.zarr` | Version 2, the first month once per compressor: Zstandard with and without a checksum, and Blosc with each of its five compressors and three shuffle modes. The one chunk of 250 × 270 cells is mostly fill, and large enough for Blosc to write several blocks |
| `codecs-v3.zarr` | Version 3, the first month in one chunk of 19 × 36: Zstandard with and without a checksum, and Blosc as a plain copy, with lz4 and with zstd in blocks of 512 bytes |
| `codecs-f4.zarr`, `codecs-f8.zarr` | Version 2, the first month divided by seven as `float32` and `float64`, in one chunk of 250 × 270 like `codecs-v2.zarr`. Blosc with lz4, which splits blocks by byte, and with zstd, which does not, each with byte and bit shuffle |

```sh
pip install zarr==3.5.0 numcodecs==0.18.0
python3 fixtures/zarr/make.py
```

The script reads every array back with zarr-python. The tests of the
[reader](../../browser/test/zarr.test.js) and its
[decoders](../../browser/test/zarr-codecs.test.js) recompute the same formula
to check what the browser package returns. Running the script again rewrites the
time stamps inside the gzip chunks of `months.zarr`.
