# Browser worker results

Chromium 156.0.8078.79 · linux · AMD EPYC 9V74 80-Core Processor · npm 0.4.0. [Raw trials](pages-linux.jsonl) · [Protocol](pages/README.md). Time in ms. Pairs show p50 / p95.

## Production assets

File | bytes | gzip bytes
---|---:|---:
index-D-Zft8Lh.js | 5,295 | 2,625
raster-UkdopCZO.js | 9,661 | 3,800
relate_bg-wOaSh6HY.wasm | 17,328,168 | 5,796,950
relate_geo_raster_bg-CESpyzf4.wasm | 533,409 | 203,830
relate_geo_web_bg-DUjh7XOf.wasm | 11,087,358 | 3,912,041
spatially-relate-BwBstS9u.js | 100,456 | 31,021
worker-CDl0kQDA.js | 3,671 | 1,846

## Startup and release

Cache | runs | first paint | core open | first map pick | raster open | core / raster median WASM transfer bytes
---|---:|---:|---:|---:|---:|---:
new | 9 | 40.0 / 68.0 | 237.4 / 617.9 | 1,227.7 / 1,600.8 | 13.9 / 19.2 | 28,416,126 / 533,709
reopened | 9 | 24.0 / 44.0 | 170.7 / 248.9 | 1,076.8 / 1,188.4 | 8.3 / 12.7 | 28,416,126 / 0
storage | 9 | 24.0 / 32.0 | 92.0 / 117.6 | 1,022.7 / 1,098.8 | 11.1 / 21.1 | 0 / 0

Memory in MiB. GPU allocations and isolated worker heap unavailable.

Cache | page heap before | largest page heap | after GC | linear after load | after sends | after close with raster | RSS before | sampled RSS peak | RSS after
---|---:|---:|---:|---:|---:|---:|---:|---:|---:
new | 1.8 / 1.8 | 16.2 / 32.7 | 1.4 / 1.4 | 38.2 / 39.8 | 38.4 / 40.6 | 39.5 / 41.7 | 428.0 / 430.1 | 711.8 / 794.6 | 506.0 / 512.0
reopened | 2.5 / 2.5 | 14.3 / 29.5 | 1.4 / 1.4 | 38.2 / 39.8 | 38.4 / 40.6 | 39.5 / 41.7 | 501.0 / 506.4 | 748.4 / 771.0 | 516.7 / 522.8
storage | 2.5 / 2.5 | 14.4 / 27.5 | 1.4 / 1.4 | 38.2 / 39.8 | 38.4 / 40.6 | 39.5 / 41.7 | 539.9 / 547.4 | 763.1 / 793.1 | 547.6 / 556.2

## 5 positions per ring · nullable heights

Join query 24.0 / 34.3 ms. Import and enrich 742.9 / 784.3 ms.

Format or limit | sends | payload bytes | buffer bytes | export | transfer | decode | render and pick | usable | timer delay
---|---:|---:|---:|---:|---:|---:|---:|---:|---:
text | 27 | 462,409 | 0 | 58.1 / 88.5 | 0.6 / 1.7 | 1.9 / 9.0 | 20.7 / 32.2 | 66.7 / 132.1 | 3.1 / 30.9
64 | 27 | 208,865 | 172,224 | 88.6 / 139.6 | 0.7 / 4.3 | 0.9 / 11.2 | 13.6 / 19.6 | 100.7 / 163.3 | 1.6 / 23.8
256 | 27 | 208,649 | 172,080 | 44.6 / 68.1 | 0.4 / 0.9 | 0.8 / 2.1 | 18.2 / 27.2 | 64.4 / 90.0 | 0.9 / 16.0
1024 | 27 | 208,595 | 172,044 | 30.6 / 96.3 | 0.4 / 0.8 | 0.5 / 7.1 | 21.6 / 32.4 | 60.9 / 122.3 | 1.5 / 23.1

## 17 positions per ring · nullable heights

Join query 18.4 / 25.5 ms. Import and enrich 863.3 / 974.4 ms.

Format or limit | sends | payload bytes | buffer bytes | export | transfer | decode | render and pick | usable | timer delay
---|---:|---:|---:|---:|---:|---:|---:|---:|---:
text | 27 | 845,945 | 0 | 60.4 / 94.6 | 0.9 / 5.5 | 4.1 / 10.2 | 12.8 / 28.2 | 79.9 / 132.1 | 6.0 / 32.3
64 | 27 | 503,777 | 467,136 | 100.5 / 146.7 | 0.7 / 4.2 | 2.3 / 8.8 | 16.0 / 29.0 | 118.1 / 176.9 | 3.7 / 27.6
256 | 27 | 503,561 | 466,992 | 52.1 / 115.5 | 0.4 / 1.1 | 1.5 / 7.9 | 14.6 / 23.7 | 66.2 / 132.6 | 4.9 / 13.7
1024 | 27 | 503,507 | 466,956 | 35.4 / 84.4 | 0.3 / 1.2 | 1.1 / 11.3 | 22.9 / 31.6 | 63.8 / 112.5 | 1.4 / 23.6

## 5 positions per ring · complete heights

Join query 27.4 / 42.9 ms. Import and enrich 717.5 / 879.4 ms.

Format or limit | sends | payload bytes | buffer bytes | export | transfer | decode | render and pick | usable | timer delay
---|---:|---:|---:|---:|---:|---:|---:|---:|---:
text | 27 | 466,354 | 0 | 48.3 / 91.3 | 0.6 / 1.9 | 2.0 / 4.9 | 17.5 / 28.6 | 66.7 / 117.1 | 4.4 / 24.9
64 | 27 | 208,865 | 172,224 | 96.4 / 141.7 | 0.8 / 1.7 | 0.9 / 3.3 | 15.2 / 20.6 | 114.7 / 160.8 | 2.3 / 11.6
256 | 27 | 208,649 | 172,080 | 41.8 / 84.1 | 0.4 / 1.7 | 0.5 / 1.6 | 19.4 / 27.2 | 64.3 / 100.6 | 1.0 / 6.3
1024 | 27 | 208,595 | 172,044 | 32.3 / 83.1 | 0.3 / 0.8 | 0.4 / 7.0 | 19.9 / 33.1 | 60.7 / 111.7 | 1.6 / 19.3
