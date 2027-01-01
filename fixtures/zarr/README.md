# Synthetic Zarr stores

Invented temperatures on a 10° grid, written by [make.py](make.py) with
zarr-python 3.5.0. No model or observation is involved and no licence applies
beyond the repository's. Longitudes run 0 to 350°, rows run from a row of
samples on the north pole to one on the south pole. The values are hundredths
of a degree Celsius in 16 bits, with −32768 for missing.

| Store | Contents |
| --- | --- |
| `months.zarr` | Version 3, gzip, three months in chunks of 1 × 10 × 12. One cell is missing in every month. In the second month a whole chunk is missing, and the store omits it |
| `plane-v2.zarr` | Version 2, zlib, big-endian, the first month in two chunks |

```sh
pip install zarr==3.5.0
python3 fixtures/zarr/make.py
```

[The browser tests](../../browser/test/zarr.test.js) recompute the same formula
to check what the reader returns.
