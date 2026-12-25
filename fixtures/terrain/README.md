# Synthetic terrain fixtures

All coordinates and values are invented for this repository. They carry no
claims about the real location beneath the WGS 84 test transform. No survey
or map service is required. `raster.json` describes the plane z = x + 2y and
a flat-ground sight-line test. Both native and browser suites read these
files. `overlay.json` contains one wooded corridor with a clearing, another
overlapping woodland, a river, a wall and a tangent. `crossing.json` places
a surveyed deck and a water level over a ten-metre source span.

The little-endian, unsigned-byte Cloud Optimized GeoTIFF was made from
`ramp.asc` with GDAL 3.10.3. It has a single uncompressed 128 × 128 tile,
four columns, three rows, pixel areas in EPSG:4326 and no-data code 255.

```sh
cd fixtures/terrain
gdal_translate -q -of COG -co COMPRESS=NONE -co BLOCKSIZE=128 -ot Byte -a_srs EPSG:4326 ramp.asc ramp.tif
gdalinfo ramp.tif
```

[The test reader](../../examples/terrain/ramp-reader.mjs) decodes this
specific fixture. Supply a general decoder to handle other TIFF variants.
