# Sample a gridded array from a Zarr store

Open one array of a [Zarr](https://zarr.dev) store over HTTP in the browser and
query it with the [raster module](terrain.md#sample-a-grid). Only the chunks that
a query touches are requested. Nothing is written to a graph.

[Typed API](../browser/zarr.d.ts) · [Synthetic stores](../fixtures/zarr) ·
[Tests](../browser/test/zarr.test.js) · [ADR 0081](adr/ADR/0081.md)

## Open an array and sample it

Copy [`fixtures/zarr`](../fixtures/zarr) into your static directory. The array
`tas` holds three months on a 10° grid with 0–360° longitudes.

```js
import { openZarr } from "@johnymontana/spatially-relate/zarr";
import { openRaster } from "@johnymontana/spatially-relate/raster";

const store = await openZarr("/fixtures/zarr/months.zarr", { array: "tas" });
console.log(store.dimensions, store.shape); // ["time", "lat", "lon"], [3, 19, 36]

const { band, pixels } = store.slab({ select: { time: 0 } });
const january = await openRaster(band, pixels);
const { values } = await january.points({ frame: "WGS84", method: "bilinear",
  points: [[-5, 20], [-170, 0], [0, 90]] }, { tileSize: 10 });
console.log(values); // about 15.22, 11.06 and -15 degC
console.log(store.usage.requests); // 5 to open, then one per chunk touched
```

`openZarr` reads the array's metadata and its two coordinate arrays. `slab`
picks a zero-based index along every dimension other than longitude and
latitude, and requests nothing itself. Open the store once and call `slab` for
each plane. All planes share one cache.

The raster module asks for square tiles of `tileSize` cells, 128 by default, and
the reader requests every chunk that a tile overlaps. For a few points in a
store with smaller chunks, set `tileSize` near the chunk size.

## Know what the band is made from

| Band field | Source |
| --- | --- |
| `affine`, `width`, `height` | The coordinate arrays, which hold cell centres, and the array's shape |
| `scale`, `offset` | `scale_factor` and `add_offset`, default 1 and 0 |
| `noData` | `_FillValue`, then `missing_value`, then a version 2 `fill_value`. Where several differ, the reader masks the others |
| `units` | `units`, or `"unknown"` |
| `source`, `layer` | The store address without its query, and the array path |
| `kind`, `datum`, `frame`, `pixel` | `"continuous"`, `"unknown"`, `"WGS84"`, `"center"` |

Replace any of these except the first row in `slab({ band: { … } })`. A field
left `undefined` keeps the store's value. Check
missing values before using a result. As in xarray, a version 2 `fill_value`
counts as missing, so pass `band: { noData: null }` for a version 2 store whose
fill value of 0 is a measurement. In version 3 only the attributes declare
missing values.

The longitude dimension is the one called `lon` or `longitude`, and latitude is
found the same way. Name others in `x` and `y`. Steps must be equal to a
thousandth of a cell, or to single precision. Gaussian, rotated and curvilinear
grids are refused, so regrid them first. For a store without coordinate arrays,
or an array opened by its own address without `array`, pass the transform in
`affine`.

A chunk that the store does not hold reads as the array's fill value, as Zarr
defines. `usage.missingChunks` counts them. Only HTTP 404 means absent, and any
other failure rejects the query. A server that answers every unknown address
with a page and status 200 makes an absent chunk fail to decode.

## Check what can be read

| | Supported | Refused, by name |
| --- | --- | --- |
| Format | Version 3, and version 2 in C order | Memory order F, storage transformers, unknown metadata that must be understood |
| Chunks | Regular grid, one object per chunk | Sharding, rectilinear grids |
| Codecs | `bytes` in either byte order, `gzip`, `zlib` | `blosc`, `zstd`, `lz4`, `crc32c`, `transpose`, `scale_offset`, `cast_value`, version 2 filters |
| Types | 8 to 64 bit integers, `float32`, `float64` | `float16`, booleans, complex numbers, dates, strings |

Python writers compress with Zstandard or Blosc unless told otherwise. Write
gzip for a store that browsers will read. The coordinate arrays need it as well
as the data, so set it on every variable. With xarray:

```python
import zarr

gzip = {"compressors": [zarr.codecs.GzipCodec()]}
ds.to_zarr("tas.zarr", zarr_format=3, encoding={name: gzip for name in ds.variables})
```

For `zarr_format=2`, use `numcodecs.GZip()` in the same place.

For a store you cannot rewrite, supply the decoder. It receives the stored bytes
and returns a `Uint8Array`:

```js
const store = await openZarr(url, { array: "tas", codecs: {
  zstd: (bytes, configuration) => myZstd.decompress(bytes),
} });
```

64-bit integers become doubles, which are exact up to 2^53.

## Verify the objects

Pass `verify` to see the stored bytes of each object before they are decoded.
`sha256Verifier` checks them against a list from store keys to SHA-256 digests.

```js
import { openZarr, sha256Verifier } from "@johnymontana/spatially-relate/zarr";

const { files } = await (await fetch("/packs/tas/manifest.json")).json();
const verify = sha256Verifier(files.map(f => [f.file, f.sha256])); // "tas/c/0/0/0", "9f86d0…"
const store = await openZarr("/packs/tas", { array: "tas", verify });
```

An object that the list lacks is refused. So is a listed one that the store
does not return, which would otherwise read as fill values. Without a verifier
nothing ties the chunks of one store to a single revision. The digests need a
secure context (HTTPS or localhost).

## Read through a storage API

Each object is requested at the store address followed by its key, and a query
on that address is kept. Use `resolve` when keys map to addresses differently.
Return `null` for an object that you know is absent.

```js
const store = await openZarr("https://storage.googleapis.com/my-bucket/tas.zarr", {
  array: "tas",
  resolve: key => "https://storage.googleapis.com/storage/v1/b/my-bucket/o/" +
    encodeURIComponent("tas.zarr/" + key) + "?alt=media",
});
```

The server must allow cross-origin requests. They carry no cookies. Supply
`fetch` to add headers, retries or offline storage.

## Set the limits

| Option | Default | What it bounds |
| --- | ---: | --- |
| `cacheBytes` | 67,108,864 | Decoded chunks kept in memory, least recently used first out. A larger single chunk is refused when the store is opened |
| `maxTransferBytes` | none | Stored bytes received since the store was opened |

Up to six chunks are read at a time for one window, beyond those in the cache.
An object may not decode to more than its declared chunk size. Failed requests
are not retried. The [raster limits](terrain.md#work-with-tiles) and `signal`
apply to each query as usual. Cancelling one query leaves a chunk that another
is waiting for.

Small planes cost least as one chunk each, with the other dimensions at a chunk
length of 1. Each query reads whole chunks, so large chunks make a point sample
expensive.
