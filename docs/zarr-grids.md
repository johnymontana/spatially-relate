# Sample a gridded array from a Zarr store

Open one array of a [Zarr](https://zarr.dev) store over HTTP in the browser and
query it with the [raster module](terrain.md#sample-a-grid). Only the chunks that
a query touches are requested. Nothing is written to a graph.

[Typed API](../browser/zarr.d.ts) · [Synthetic stores](../fixtures/zarr) ·
[Tests](../browser/test/zarr.test.js) · [ADR 0081](adr/ADR/0081.md) · [ADR 0086](adr/ADR/0086.md)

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
| Codecs | `bytes` in either byte order, `gzip`, `zlib`, `zstd`, `blosc` | `lz4`, `bz2`, `lzma`, `crc32c`, `transpose`, `scale_offset`, `cast_value`, version 2 filters |
| Inside Zstandard | Several frames, skippable frames, checksums, no declared size | Dictionaries |
| Inside Blosc | `lz4`, `lz4hc`, `blosclz`, `zstd`, `zlib`, with byte, bit or no shuffle | `snappy`, the Blosc 2 format |
| Types | 8 to 64 bit integers, `float32`, `float64` | `float16`, booleans, complex numbers, dates, strings |

Python writers compress with Zstandard or Blosc unless told otherwise, and both
open without options. Their decoders are two small JavaScript files of the
package, which a store in `gzip`, `zlib` or no compression never requests. Because
they load on demand, Vite refuses to build a worker that imports this module, for
any store, unless its configuration has `worker: { format: "es" }`. For offline use,
cache them with the rest of the application.

For any other compressor, supply the decoder. It receives the stored bytes and
returns a `Uint8Array`. The coordinate arrays go through it as well. One named
`zstd` or `blosc` replaces the package's own.

```js
const store = await openZarr(url, { array: "tas", codecs: {
  lz4: (bytes, configuration) => myLz4.decompress(bytes),
} });
```

Or rewrite the store. With xarray, set the compressor on every variable:

```python
import zarr

zstd = {"compressors": [zarr.codecs.ZstdCodec()]}
ds.to_zarr("tas.zarr", zarr_format=3, encoding={name: zstd for name in ds.variables})
```

64-bit integers become doubles, which are exact up to 2^53.

## Open a public climate store

The [CMIP6 archive on Google Cloud](https://pangeo-data.github.io/pangeo-cmip6-cloud/)
holds version 2 stores compressed with Blosc and allows cross-origin requests.
This one is the surface altitude of a model on a 1.25° × 1° grid, in one chunk of
100 kB:

```js
const store = await openZarr("https://storage.googleapis.com/cmip6/CMIP6/CMIP/NOAA-GFDL/GFDL-ESM4/" +
  "historical/r1i1p1f1/fx/orog/gr1/v20190726", { array: "orog", version: 2 });
const { band, pixels } = store.slab();
```

Chunks there can be large. The same model's monthly temperature holds 600 months
per chunk, which is 75 MB to fetch and 124 MB decoded. Opening it fails until
`cacheBytes` allows for that. Read such a store in a worker, or write a copy with
smaller chunks. Gaussian and curvilinear model grids are refused. Check the
licence of each store. This one states its own in the `license` attribute of its
root group.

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
An object may not decode to more than its declared chunk size, and a damaged one
is refused under its key. Failed requests are not retried. The [raster limits](terrain.md#work-with-tiles) and `signal`
apply to each query as usual. Cancelling one query leaves a chunk that another
is waiting for.

Small planes cost least as one chunk each, with the other dimensions at a chunk
length of 1. Each query reads whole chunks, so large chunks make a point sample
expensive.
