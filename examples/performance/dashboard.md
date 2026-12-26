# Workload observations

Read the [protocol](README.md) before comparing engines. Curves model repeated median latencies. Throughput beyond the measured probes is extrapolated. Bounds require positive paired savings in every trial including a bootstrap sensitivity check. See the protocol for limitations.

## host-v2 · spatial 0.4.0 · AMD EPYC 9V74 80-Core Processor

[Raw trials](observations/polygon-linux.jsonl) · Linux x86_64 · {'duckdb': '2.0.1', 'psutil': '7.2.2'} · cloud overlay · unknown power mode

Host Relate v1.7.0 · debug · 1024 MiB · 120 s per phase · 10,000 row ceiling

### Dense


**100** · 3/3 trials verified

4,950 pairs · median on disk 45,198 bytes

Phase | p50 / p95 ms | min–max ms | load p50 ms | host / children / combined peak MiB
---|---:|---:|---:|---:
import | 47.3 / 51.2 | 34.7–51.2 | – | 25.1 / 13.4 / 38.5
preview | 32.6 / 32.8 | 31.9–32.8 | – | 26.8 / 5.3 / 32.1
join | 192.0 / 196.5 | 184.8–196.5 | – | 32.8 / 8.9 / 41.0
reopen | 15.8 / 16.4 | 15.5–16.4 | – | 18.9 / 0.0 / 18.9

**400** · 3/3 trials verified

79,800 pairs · median on disk 638,723 bytes

Phase | p50 / p95 ms | min–max ms | load p50 ms | host / children / combined peak MiB
---|---:|---:|---:|---:
import | 67.6 / 68.8 | 62.2–68.8 | – | 32.2 / 15.4 / 44.3
preview | 135.9 / 136.5 | 134.9–136.5 | – | 28.1 / 6.2 / 34.3
join | 3,108.7 / 3,231.8 | 3,024.0–3,231.8 | – | 49.6 / 48.9 / 95.6
reopen | 47.8 / 51.0 | 47.4–51.0 | – | 35.1 / 0.0 / 35.1

**1,000** · 0/3 trials verified

- skipped · row or 100k pair ceiling

**10,000** · 0/3 trials verified

- skipped · row or 100k pair ceiling
### Network


**1,000** · 3/3 trials verified

999 arcs · median on disk 67,996 bytes

Phase | p50 / p95 ms | min–max ms | load p50 ms | host / children / combined peak MiB
---|---:|---:|---:|---:
create | 32.9 / 33.2 | 32.5–33.2 | – | 20.3 / 0.0 / 20.3
index | 16.1 / 19.3 | 15.5–19.3 | – | 18.8 / 0.0 / 18.8
wire | 30.8 / 37.8 | 30.6–37.8 | – | 30.1 / 0.0 / 30.1
route1 | 103.9 / 108.9 | 100.0–108.9 | 61 | 31.9 / 9.7 / 40.0
reopen1 | 16.4 / 16.6 | 16.0–16.6 | – | 16.4 / 0.0 / 16.4
route20 | 175.2 / 242.9 | 165.5–242.9 | 58 | 31.9 / 20.0 / 51.3
reopen20 | 16.3 / 19.0 | 15.6–19.0 | – | 16.6 / 0.0 / 16.6

**10,000** · 3/3 trials verified

9,999 arcs · median on disk 1,266,981 bytes

Phase | p50 / p95 ms | min–max ms | load p50 ms | host / children / combined peak MiB
---|---:|---:|---:|---:
create | 123.5 / 125.8 | 108.8–125.8 | – | 40.9 / 0.0 / 40.9
index | 46.1 / 47.1 | 33.1–47.1 | – | 32.8 / 0.0 / 32.8
wire | 271.5 / 276.3 | 226.4–276.3 | – | 66.2 / 0.0 / 66.2
route1 | 858.2 / 867.2 | 846.9–867.2 | 659 | 85.8 / 46.3 / 113.0
reopen1 | 61.7 / 62.8 | 56.5–62.8 | – | 34.6 / 0.0 / 34.6
route20 | 1,729.7 / 1,833.4 | 1,637.2–1,833.4 | 634 | 86.1 / 140.9 / 211.1
reopen20 | 61.9 / 65.6 | 52.0–65.6 | – | 37.7 / 0.0 / 37.7

**100,000** · 0/3 trials verified

- skipped · row or 100k pair ceiling

**1,000,000** · 0/3 trials verified

- skipped · row or 100k pair ceiling
### Polygon


**1,000** · 3/3 trials verified

1,000 pairs · median on disk 67,825 bytes

1,000 candidates · 1,000 refinements · 20,890 output bytes

- firstReadMs p50 / p95 · 0.0168 / 0.0203 ms
- firstDecodeMs p50 / p95 · 0.7668 / 1.0925 ms
- cachedReadMs p50 / p95 · 0.0007 / 0.0015 ms
- cachedDecodeMs p50 / p95 · 0.6560 / 0.9274 ms

Phase | p50 / p95 ms | min–max ms | load p50 ms | host / children / combined peak MiB
---|---:|---:|---:|---:
importSite | 134.1 / 209.6 | 130.3–209.6 | – | 39.6 / 19.4 / 55.9
importYard | 49.0 / 50.7 | 47.2–50.7 | – | 29.0 / 12.4 / 41.4
preview | 67.6 / 76.7 | 65.8–76.7 | – | 29.0 / 5.6 / 34.6
join | 118.5 / 130.5 | 106.9–130.5 | – | 33.1 / 6.2 / 37.7
reopen | 30.7 / 32.5 | 30.6–32.5 | – | 15.7 / 0.0 / 15.7

**10,000** · 3/3 trials verified

10,000 pairs · median on disk 552,795 bytes

10,000 candidates · 10,000 refinements · 218,890 output bytes

- firstReadMs p50 / p95 · 0.0299 / 0.0337 ms
- firstDecodeMs p50 / p95 · 7.1946 / 9.4717 ms
- cachedReadMs p50 / p95 · 0.0012 / 0.0020 ms
- cachedDecodeMs p50 / p95 · 6.7066 / 7.0117 ms

Phase | p50 / p95 ms | min–max ms | load p50 ms | host / children / combined peak MiB
---|---:|---:|---:|---:
importSite | 1,121.3 / 1,200.9 | 1,113.2–1,200.9 | – | 53.8 / 19.3 / 69.6
importYard | 153.4 / 199.1 | 146.7–199.1 | – | 48.2 / 12.4 / 58.1
preview | 499.7 / 502.6 | 434.3–502.6 | – | 46.3 / 5.7 / 52.0
join | 922.0 / 944.1 | 807.6–944.1 | – | 53.1 / 6.2 / 57.6
reopen | 115.2 / 119.1 | 100.5–119.1 | – | 59.9 / 0.0 / 59.9

**100,000** · 0/3 trials verified

- skipped · row or 100k pair ceiling

**1,000,000** · 0/3 trials verified

- skipped · row or 100k pair ceiling
### Timetable


**1,000** · 3/3 trials verified

500 trips · median on disk 75,188 bytes

Phase | p50 / p95 ms | min–max ms | load p50 ms | host / children / combined peak MiB
---|---:|---:|---:|---:
import | 182.8 / 194.2 | 181.7–194.2 | – | 39.7 / 8.9 / 45.3
reopen | 15.7 / 33.0 | 15.6–33.0 | – | 18.0 / 0.0 / 18.0
transit | 61.8 / 63.6 | 61.5–63.6 | – | 34.6 / 8.2 / 41.9
verify | 15.5 / 15.5 | 15.4–15.5 | – | 18.3 / 0.0 / 18.3

**10,000** · 3/3 trials verified

5,000 trips · median on disk 656,647 bytes

Phase | p50 / p95 ms | min–max ms | load p50 ms | host / children / combined peak MiB
---|---:|---:|---:|---:
import | 1,835.0 / 2,033.2 | 1,775.6–2,033.2 | – | 57.4 / 23.7 / 73.9
reopen | 100.0 / 101.2 | 82.4–101.2 | – | 46.0 / 0.0 / 46.0
transit | 393.9 / 396.1 | 368.9–396.1 | – | 81.1 / 27.3 / 98.1
verify | 83.7 / 105.5 | 82.7–105.5 | – | 46.6 / 0.0 / 46.6

**100,000** · 0/3 trials verified

- skipped · row or 100k pair ceiling

**1,000,000** · 0/3 trials verified

- skipped · row or 100k pair ceiling

## cartesian-v2 · npm 0.4.0 · AMD EPYC 9V74 80-Core Processor

[Raw trials](observations/spatial-node24.jsonl) · Linux x86_64 · {'duckdb': '2.0.1', 'psutil': '7.2.2'} · cloud overlay · unknown power mode

Limits · {'sites': 25000, 'edges': 100000, 'rssMiB': 1536, 'seconds': 180}

### Skips and stops

- 1,000 coincident  skipped · output or site ceiling
- 10,000 coincident  skipped · output or site ceiling
- 25,000 coincident  skipped · output or site ceiling
- 100,000 coincident  skipped · output or site ceiling
- 100,000 grid  skipped · output or site ceiling
- 1,000,000 coincident  skipped · output or site ceiling
- 1,000,000 grid  skipped · output or site ceiling

### 1,000 sites · 1,890 unordered pairs

Engine | trials | median process peak MiB | load sites ms | build near ms | edit + refresh ms | export bytes
---|---:|---:|---:|---:|---:|---:
graph | 3 | 348.27 | 327.56 | 327.51 | 249.07 | 26,588.00
sql | 3 | 139.84 | 15.05 | 8.30 | 21.51 | 18,688.00

#### Radius

Method | p50 / p95 ms | trial p50 range | initial ms | +1% edit ms | +replacement ms
---|---:|---:|---:|---:|---:
graph point | 0.254 / 0.339 | 0.194–0.271 | 706.4 | 733.1 | 783.8
graph linked | 0.199 / 0.285 | 0.155–0.213 | 1,061.1 | 1,310.2 | 1,227.8
sql point | 0.926 / 1.432 | 0.906–0.989 | 393.6 | 398.7 | 816.8
sql linked | 0.539 / 0.910 | 0.529–0.543 | 401.9 | 423.4 | 831.2

Median estimated initial cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point                 706.6 ███████████
graph linked              1,061.3 ████████████
sql point                   394.5 ██████████
sql linked                  402.4 ██████████
100 queries
graph point                 732.4 ███████████
graph linked              1,081.1 ████████████
sql point                   486.1 ███████████
sql linked                  456.1 ███████████
1,000 queries
graph point                 966.3 ████████████
graph linked              1,260.7 ████████████
sql point                 1,318.3 ████████████
sql linked                  944.4 ████████████
10,000 queries
graph point               3,306.2 ██████████████
graph linked              3,056.3 ██████████████
sql point                 9,641.1 ████████████████
sql linked                5,827.3 ███████████████
100,000 queries
graph point              26,705.2 ██████████████████
graph linked             21,013.1 █████████████████
sql point                92,868.9 ████████████████████
sql linked               54,333.7 ███████████████████
```

Median estimated refresh cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point                 733.4 ███████████
graph linked              1,310.4 ████████████
sql point                   399.6 ██████████
sql linked                  423.9 ███████████
100 queries
graph point                 759.1 ████████████
graph linked              1,330.2 ████████████
sql point                   491.2 ███████████
sql linked                  477.6 ███████████
1,000 queries
graph point                 993.1 ████████████
graph linked              1,509.7 █████████████
sql point                 1,323.4 ████████████
sql linked                  965.9 ████████████
10,000 queries
graph point               3,333.0 ██████████████
graph linked              3,305.4 ██████████████
sql point                 9,646.2 ████████████████
sql linked                5,848.8 ███████████████
100,000 queries
graph point              26,731.9 ██████████████████
graph linked             21,262.2 █████████████████
sql point                92,874.0 ████████████████████
sql linked               54,355.9 ███████████████████
```

Median estimated replacement cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point                 784.0 ████████████
graph linked              1,228.0 ████████████
sql point                   817.7 ████████████
sql linked                  831.7 ████████████
100 queries
graph point                 809.8 ████████████
graph linked              1,247.7 ████████████
sql point                   907.3 ████████████
sql linked                  884.0 ████████████
1,000 queries
graph point               1,043.8 ████████████
graph linked              1,427.3 █████████████
sql point                 1,722.6 █████████████
sql linked                1,360.0 █████████████
10,000 queries
graph point               3,383.7 ██████████████
graph linked              3,223.0 ██████████████
sql point                10,016.9 ████████████████
sql linked                6,209.6 ███████████████
100,000 queries
graph point              26,782.6 ██████████████████
graph linked             21,179.7 █████████████████
sql point                93,244.7 ████████████████████
sql linked               54,877.3 ███████████████████
```

Preparation recovery bounds, in order of initial, edited and replaced sources.

- graph · ≥ 10,277 queries / ≥ 16,715 queries / ≥ 12,861 queries
- sql · ≥ 29 queries / ≥ 74 queries / ≥ 45 queries

#### Inspection

Method | p50 / p95 ms | trial p50 range | initial ms | +1% edit ms | +replacement ms
---|---:|---:|---:|---:|---:
graph inspection | 0.240 / 0.475 | 0.183–0.248 | 1,315.5 | 1,564.6 | 1,545.5
sql directInspection | 2.801 / 4.282 | 2.689–2.904 | 396.1 | 401.2 | 822.6
sql inspection | 1.655 / 3.363 | 1.631–1.740 | 409.0 | 430.6 | 846.1

Median estimated initial cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection          1,315.7 ████████████
sql directInspection        399.0 ██████████
sql inspection              410.8 ██████████
100 queries
graph inspection          1,339.7 █████████████
sql directInspection        683.4 ███████████
sql inspection              583.1 ███████████
1,000 queries
graph inspection          1,557.0 █████████████
sql directInspection      3,269.2 ██████████████
sql inspection            2,149.4 █████████████
10,000 queries
graph inspection          3,730.4 ██████████████
sql directInspection     29,126.8 ██████████████████
sql inspection           17,271.8 █████████████████
100,000 queries
graph inspection         25,464.6 ██████████████████
sql directInspection    287,703.5 ██████████████████████
sql inspection          167,190.6 █████████████████████
```

Median estimated refresh cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection          1,564.8 █████████████
sql directInspection        404.1 ██████████
sql inspection              432.3 ███████████
100 queries
graph inspection          1,588.7 █████████████
sql directInspection        688.5 ███████████
sql inspection              604.6 ███████████
1,000 queries
graph inspection          1,806.1 █████████████
sql directInspection      3,274.3 ██████████████
sql inspection            2,170.9 █████████████
10,000 queries
graph inspection          3,979.5 ██████████████
sql directInspection     29,131.9 ██████████████████
sql inspection           17,294.0 █████████████████
100,000 queries
graph inspection         25,713.7 ██████████████████
sql directInspection    287,708.6 ██████████████████████
sql inspection          167,212.8 █████████████████████
```

Median estimated replacement cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection          1,545.8 █████████████
sql directInspection        825.3 ████████████
sql inspection              847.7 ████████████
100 queries
graph inspection          1,569.7 █████████████
sql directInspection      1,091.5 ████████████
sql inspection            1,009.2 ████████████
1,000 queries
graph inspection          1,787.0 █████████████
sql directInspection      3,650.0 ██████████████
sql inspection            2,540.5 ██████████████
10,000 queries
graph inspection          3,960.4 ██████████████
sql directInspection     29,507.7 ██████████████████
sql inspection           17,824.0 █████████████████
100,000 queries
graph inspection         25,694.6 ██████████████████
sql directInspection    288,084.3 ██████████████████████
sql inspection          167,742.8 █████████████████████
```

Preparation recovery bounds, in order of initial, edited and replaced sources.

- sql · ≥ 18 queries / ≥ 34 queries / ≥ 27 queries

### 10,000 sites · 19,800 unordered pairs

Engine | trials | median process peak MiB | load sites ms | build near ms | edit + refresh ms | export bytes
---|---:|---:|---:|---:|---:|---:
graph | 3 | 330.95 | 1,141.18 | 1,365.13 | 1,638.90 | 295,598.00
sql | 3 | 129.35 | 23.63 | 47.42 | 74.24 | 206,698.00

#### Radius

Method | p50 / p95 ms | trial p50 range | initial ms | +1% edit ms | +replacement ms
---|---:|---:|---:|---:|---:
graph point | 0.210 / 0.495 | 0.172–0.230 | 1,403.8 | 1,437.6 | 2,088.7
graph linked | 0.168 / 0.392 | 0.132–0.184 | 2,973.6 | 4,612.5 | 5,047.0
sql point | 1.647 / 2.113 | 1.519–1.940 | 444.6 | 460.8 | 991.1
sql linked | 0.591 / 0.826 | 0.534–0.685 | 494.2 | 590.1 | 1,113.1

Median estimated initial cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point               1,404.0 █████████████
graph linked              2,973.8 ██████████████
sql point                   446.6 ███████████
sql linked                  494.8 ███████████
100 queries
graph point               1,426.7 █████████████
graph linked              2,986.8 ██████████████
sql point                   619.6 ███████████
sql linked                  560.6 ███████████
1,000 queries
graph point               1,633.3 █████████████
graph linked              3,105.6 ██████████████
sql point                 2,083.2 █████████████
sql linked                1,120.5 ████████████
10,000 queries
graph point               3,373.6 ██████████████
graph linked              4,293.3 ███████████████
sql point                16,719.2 █████████████████
sql linked                6,757.4 ███████████████
100,000 queries
graph point              22,341.2 █████████████████
graph linked             19,068.3 █████████████████
sql point               163,079.2 █████████████████████
sql linked               63,126.0 ███████████████████
```

Median estimated refresh cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point               1,437.8 █████████████
graph linked              4,612.7 ███████████████
sql point                   462.7 ███████████
sql linked                  590.6 ███████████
100 queries
graph point               1,460.6 █████████████
graph linked              4,625.7 ███████████████
sql point                   632.2 ███████████
sql linked                  643.5 ███████████
1,000 queries
graph point               1,667.2 █████████████
graph linked              4,744.5 ███████████████
sql point                 2,095.8 █████████████
sql linked                1,194.8 ████████████
10,000 queries
graph point               3,413.0 ██████████████
graph linked              5,932.2 ███████████████
sql point                16,731.8 █████████████████
sql linked                6,831.6 ███████████████
100,000 queries
graph point              22,380.6 █████████████████
graph linked             20,524.3 █████████████████
sql point               163,091.8 █████████████████████
sql linked               63,200.2 ███████████████████
```

Median estimated replacement cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point               2,089.0 █████████████
graph linked              5,047.1 ███████████████
sql point                   992.8 ████████████
sql linked                1,113.8 ████████████
100 queries
graph point               2,111.7 █████████████
graph linked              5,060.2 ███████████████
sql point                 1,153.7 ████████████
sql linked                1,175.8 ████████████
1,000 queries
graph point               2,318.3 █████████████
graph linked              5,178.9 ███████████████
sql point                 2,617.3 ██████████████
sql linked                1,739.4 █████████████
10,000 queries
graph point               4,206.2 ██████████████
graph linked              6,366.6 ███████████████
sql point                17,253.3 █████████████████
sql linked                7,376.3 ███████████████
100,000 queries
graph point              22,992.6 █████████████████
graph linked             20,701.5 █████████████████
sql point               163,613.3 █████████████████████
sql linked               63,744.9 ███████████████████
```

Preparation recovery bounds, in order of initial, edited and replaced sources.

- graph · ≥ 60,172 queries / ≥ 128,084 queries / ≥ 109,027 queries
- sql · ≥ 117 queries / ≥ 174 queries / ≥ 177 queries

#### Inspection

Method | p50 / p95 ms | trial p50 range | initial ms | +1% edit ms | +replacement ms
---|---:|---:|---:|---:|---:
graph inspection | 0.193 / 0.527 | 0.176–0.211 | 3,617.8 | 5,256.7 | 6,259.8
sql directInspection | 2.108 / 2.883 | 1.891–2.491 | 447.8 | 463.9 | 999.0
sql inspection | 1.227 / 2.873 | 0.951–1.354 | 513.6 | 617.4 | 1,149.6

Median estimated initial cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection          3,617.9 ██████████████
sql directInspection        450.3 ███████████
sql inspection              514.9 ███████████
100 queries
graph inspection          3,635.4 ██████████████
sql directInspection        665.7 ███████████
sql inspection              647.6 ███████████
1,000 queries
graph inspection          3,794.2 ██████████████
sql directInspection      2,510.2 ██████████████
sql inspection            1,741.3 █████████████
10,000 queries
graph inspection          5,381.6 ███████████████
sql directInspection     20,955.5 █████████████████
sql inspection           12,803.1 ████████████████
100,000 queries
graph inspection         21,256.3 █████████████████
sql directInspection    205,408.8 █████████████████████
sql inspection          123,421.3 ████████████████████
```

Median estimated refresh cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection          5,256.8 ███████████████
sql directInspection        466.4 ███████████
sql inspection              618.7 ███████████
100 queries
graph inspection          5,274.3 ███████████████
sql directInspection        678.3 ███████████
sql inspection              714.1 ███████████
1,000 queries
graph inspection          5,433.1 ███████████████
sql directInspection      2,522.8 ██████████████
sql inspection            1,815.5 █████████████
10,000 queries
graph inspection          7,020.5 ███████████████
sql directInspection     20,968.1 █████████████████
sql inspection           12,877.4 ████████████████
100,000 queries
graph inspection         22,895.2 █████████████████
sql directInspection    205,421.4 █████████████████████
sql inspection          123,495.5 ████████████████████
```

Median estimated replacement cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection          6,260.0 ███████████████
sql directInspection      1,001.0 ████████████
sql inspection            1,150.8 ████████████
100 queries
graph inspection          6,277.4 ███████████████
sql directInspection      1,203.9 ████████████
sql inspection            1,272.5 ████████████
1,000 queries
graph inspection          6,436.2 ███████████████
sql directInspection      3,048.5 ██████████████
sql inspection            2,378.7 ██████████████
10,000 queries
graph inspection          8,023.6 ████████████████
sql directInspection     21,493.8 █████████████████
sql inspection           13,440.5 █████████████████
100,000 queries
graph inspection         23,898.3 ██████████████████
sql directInspection    205,947.0 █████████████████████
sql inspection          124,058.7 ████████████████████
```

Preparation recovery bounds, in order of initial, edited and replaced sources.

- sql · ≥ 170 queries / ≥ 237 queries / ≥ 408 queries

### 25,000 sites · 49,650 unordered pairs

Engine | trials | median process peak MiB | load sites ms | build near ms | edit + refresh ms | export bytes
---|---:|---:|---:|---:|---:|---:
graph | 3 | 403.54 | 2,487.27 | 3,857.27 | 3,941.99 | 788,948.00
sql | 3 | 135.95 | 64.30 | 92.97 | 145.87 | 550,048.00

#### Radius

Method | p50 / p95 ms | trial p50 range | initial ms | +1% edit ms | +replacement ms
---|---:|---:|---:|---:|---:
graph point | 0.188 / 0.297 | 0.140–0.208 | 2,963.5 | 3,007.8 | 4,756.1
graph linked | 0.144 / 0.221 | 0.109–0.165 | 6,820.8 | 10,762.8 | 11,635.7
sql point | 2.974 / 6.017 | 2.857–3.546 | 606.7 | 628.7 | 1,099.4
sql linked | 0.646 / 1.232 | 0.617–0.759 | 699.7 | 835.4 | 1,275.1

Median estimated initial cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point               2,963.7 ██████████████
graph linked              6,820.9 ███████████████
sql point                   609.7 ███████████
sql linked                  700.3 ███████████
100 queries
graph point               2,984.3 ██████████████
graph linked              6,837.3 ███████████████
sql point                   902.9 ████████████
sql linked                  762.6 ████████████
1,000 queries
graph point               3,171.4 ██████████████
graph linked              6,986.0 ███████████████
sql point                 3,568.3 ██████████████
sql linked                1,328.7 ████████████
10,000 queries
graph point               5,042.2 ███████████████
graph linked              8,472.8 ████████████████
sql point                30,222.8 ██████████████████
sql linked                6,990.2 ███████████████
100,000 queries
graph point              22,043.7 █████████████████
graph linked             22,660.2 █████████████████
sql point               296,767.2 ██████████████████████
sql linked               63,604.9 ███████████████████
```

Median estimated refresh cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point               3,008.0 ██████████████
graph linked             10,762.9 ████████████████
sql point                   631.7 ███████████
sql linked                  836.1 ████████████
100 queries
graph point               3,028.6 ██████████████
graph linked             10,779.3 ████████████████
sql point                   924.9 ████████████
sql linked                  898.3 ████████████
1,000 queries
graph point               3,215.7 ██████████████
graph linked             10,928.0 ████████████████
sql point                 3,590.3 ██████████████
sql linked                1,464.5 █████████████
10,000 queries
graph point               5,086.5 ███████████████
graph linked             12,414.8 ████████████████
sql point                30,244.7 ██████████████████
sql linked                7,126.0 ███████████████
100,000 queries
graph point              22,096.1 █████████████████
graph linked             27,283.1 ██████████████████
sql point               296,789.1 ██████████████████████
sql linked               63,740.6 ███████████████████
```

Median estimated replacement cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point               4,756.3 ███████████████
graph linked             11,635.9 ████████████████
sql point                 1,102.4 ████████████
sql linked                1,275.7 ████████████
100 queries
graph point               4,776.9 ███████████████
graph linked             11,652.2 ████████████████
sql point                 1,395.6 █████████████
sql linked                1,338.0 █████████████
1,000 queries
graph point               4,964.0 ███████████████
graph linked             11,800.9 ████████████████
sql point                 4,061.0 ██████████████
sql linked                1,904.1 █████████████
10,000 queries
graph point               6,834.9 ███████████████
graph linked             13,287.7 ████████████████
sql point                30,715.5 ██████████████████
sql linked                7,565.6 ████████████████
100,000 queries
graph point              24,545.9 ██████████████████
graph linked             28,156.1 ██████████████████
sql point               297,259.9 ██████████████████████
sql linked               64,180.3 ███████████████████
```

Preparation recovery bounds, in order of initial, edited and replaced sources.

- graph · ≥ 175,494 queries / ≥ 357,818 queries / ≥ 311,895 queries
- sql · ≥ 50 queries / ≥ 107 queries / ≥ 102 queries

#### Inspection

Method | p50 / p95 ms | trial p50 range | initial ms | +1% edit ms | +replacement ms
---|---:|---:|---:|---:|---:
graph inspection | 0.180 / 0.281 | 0.130–0.199 | 8,931.6 | 12,873.5 | 15,245.2
sql directInspection | 3.375 / 6.565 | 3.263–4.279 | 611.8 | 633.8 | 1,107.7
sql inspection | 1.300 / 2.911 | 1.131–1.695 | 737.0 | 872.7 | 1,344.7

Median estimated initial cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection          8,931.8 ████████████████
sql directInspection        615.1 ███████████
sql inspection              738.1 ███████████
100 queries
graph inspection          8,951.5 ████████████████
sql directInspection        941.3 ████████████
sql inspection              852.1 ████████████
1,000 queries
graph inspection          9,130.8 ████████████████
sql directInspection      3,906.2 ██████████████
sql inspection            1,888.2 █████████████
10,000 queries
graph inspection         10,923.7 ████████████████
sql directInspection     33,555.8 ██████████████████
sql inspection           12,249.1 ████████████████
100,000 queries
graph inspection         28,442.4 ██████████████████
sql directInspection    330,051.3 ██████████████████████
sql inspection          115,858.1 ████████████████████
```

Median estimated refresh cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection         12,873.7 ████████████████
sql directInspection        637.1 ███████████
sql inspection              873.9 ████████████
100 queries
graph inspection         12,893.5 ████████████████
sql directInspection        963.3 ████████████
sql inspection              987.9 ████████████
1,000 queries
graph inspection         13,072.8 ████████████████
sql directInspection      3,928.2 ██████████████
sql inspection            2,024.0 █████████████
10,000 queries
graph inspection         14,865.7 █████████████████
sql directInspection     33,577.8 ██████████████████
sql inspection           12,384.9 ████████████████
100,000 queries
graph inspection         32,794.9 ██████████████████
sql directInspection    330,073.3 ██████████████████████
sql inspection          115,993.9 ████████████████████
```

Median estimated replacement cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection         15,245.4 █████████████████
sql directInspection      1,111.0 ████████████
sql inspection            1,345.8 █████████████
100 queries
graph inspection         15,265.1 █████████████████
sql directInspection      1,437.2 █████████████
sql inspection            1,459.8 █████████████
1,000 queries
graph inspection         15,444.4 █████████████████
sql directInspection      4,402.1 ███████████████
sql inspection            2,495.9 ██████████████
10,000 queries
graph inspection         17,237.3 █████████████████
sql directInspection     34,051.7 ██████████████████
sql inspection           12,856.8 ████████████████
100,000 queries
graph inspection         35,166.5 ██████████████████
sql directInspection    330,547.2 ██████████████████████
sql inspection          116,465.8 ████████████████████
```

Preparation recovery bounds, in order of initial, edited and replaced sources.

- sql · ≥ 73 queries / ≥ 136 queries / ≥ 154 queries

## cartesian-v1 · npm 0.4.0 · AMD EPYC 9V74 80-Core Processor

[Raw trials](observations/linux-node24.jsonl) · Linux x86_64 · {'duckdb': '2.0.1', 'psutil': '7.2.2'} · cloud overlay · unknown power mode

Limits · {'sites': 25000, 'edges': 100000, 'rssMiB': 1536, 'seconds': 180}

### Skips and stops

- 1,000 coincident  skipped · output or site ceiling
- 10,000 coincident  skipped · output or site ceiling
- 25,000 coincident  skipped · output or site ceiling
- 100,000 coincident  skipped · output or site ceiling
- 100,000 grid  skipped · output or site ceiling
- 1,000,000 coincident  skipped · output or site ceiling
- 1,000,000 grid  skipped · output or site ceiling

### 1,000 sites · 1,890 unordered pairs

Engine | trials | median process peak MiB | load sites ms | build near ms | edit + refresh ms | export bytes
---|---:|---:|---:|---:|---:|---:
graph | 3 | 309.44 | 209.50 | 352.20 | 240.51 | 26,588.00
sql | 3 | 143.07 | 18.08 | 66.94 | 76.45 | 18,688.00

#### Radius

Method | p50 / p95 ms | trial p50 range | initial ms | +1% edit ms | +replacement ms
---|---:|---:|---:|---:|---:
graph point | 0.175 / 0.275 | 0.162–0.190 | 545.3 | 565.1 | 616.1
graph linked | 0.141 / 0.213 | 0.129–0.152 | 847.6 | 1,057.9 | 1,015.0
sql point | 0.890 / 1.206 | 0.875–0.908 | 390.8 | 395.0 | 777.3
sql linked | 0.518 / 0.796 | 0.502–0.537 | 457.7 | 560.0 | 903.2

Median estimated initial cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point                 545.5 ███████████
graph linked                847.8 ████████████
sql point                   391.7 ██████████
sql linked                  458.3 ███████████
100 queries
graph point                 564.3 ███████████
graph linked                860.6 ████████████
sql point                   481.6 ███████████
sql linked                  510.0 ███████████
1,000 queries
graph point                 734.9 ███████████
graph linked                976.9 ████████████
sql point                 1,298.9 ████████████
sql linked                  980.3 ████████████
10,000 queries
graph point               2,433.0 ██████████████
graph linked              2,284.4 █████████████
sql point                 9,461.1 ████████████████
sql linked                5,683.0 ███████████████
100,000 queries
graph point              18,424.4 █████████████████
graph linked             15,228.4 █████████████████
sql point                88,779.7 ████████████████████
sql linked               52,710.2 ███████████████████
```

Median estimated refresh cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point                 565.2 ███████████
graph linked              1,058.1 ████████████
sql point                   395.9 ██████████
sql linked                  560.5 ███████████
100 queries
graph point                 584.0 ███████████
graph linked              1,070.9 ████████████
sql point                   485.8 ███████████
sql linked                  610.2 ███████████
1,000 queries
graph point                 754.6 ████████████
graph linked              1,187.2 ████████████
sql point                 1,303.1 ████████████
sql linked                1,062.2 ████████████
10,000 queries
graph point               2,461.0 ██████████████
graph linked              2,524.9 ██████████████
sql point                 9,465.7 ████████████████
sql linked                5,759.4 ███████████████
100,000 queries
graph point              18,457.4 █████████████████
graph linked             15,493.5 █████████████████
sql point                88,784.4 ████████████████████
sql linked               52,786.7 ███████████████████
```

Median estimated replacement cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point                 616.3 ███████████
graph linked              1,015.1 ████████████
sql point                   778.2 ████████████
sql linked                  903.7 ████████████
100 queries
graph point                 635.1 ███████████
graph linked              1,027.9 ████████████
sql point                   868.1 ████████████
sql linked                  955.4 ████████████
1,000 queries
graph point                 805.7 ████████████
graph linked              1,144.3 ████████████
sql point                 1,685.4 █████████████
sql linked                1,425.7 █████████████
10,000 queries
graph point               2,512.0 ██████████████
graph linked              2,438.4 ██████████████
sql point                 9,858.1 ████████████████
sql linked                6,128.4 ███████████████
100,000 queries
graph point              18,508.2 █████████████████
graph linked             15,416.3 █████████████████
sql point                89,236.0 ████████████████████
sql linked               53,155.7 ███████████████████
```

Preparation recovery bounds, in order of initial, edited and replaced sources.

- graph · ≥ 12,432 queries / ≥ 20,243 queries / ≥ 15,808 queries
- sql · ≥ 235 queries / ≥ 557 queries / ≥ 425 queries

#### Inspection

Method | p50 / p95 ms | trial p50 range | initial ms | +1% edit ms | +replacement ms
---|---:|---:|---:|---:|---:
graph inspection | 0.171 / 0.285 | 0.164–0.175 | 943.1 | 1,153.4 | 1,166.7
sql directInspection | 2.754 / 3.776 | 2.646–2.815 | 394.4 | 398.6 | 788.3
sql inspection | 1.574 / 3.358 | 1.525–1.674 | 470.7 | 568.3 | 927.4

Median estimated initial cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection            943.3 ████████████
sql directInspection        397.2 ██████████
sql inspection              472.4 ███████████
100 queries
graph inspection            960.6 ████████████
sql directInspection        675.9 ███████████
sql inspection              638.1 ███████████
1,000 queries
graph inspection          1,118.3 ████████████
sql directInspection      3,209.3 ██████████████
sql inspection            2,145.0 █████████████
10,000 queries
graph inspection          2,694.7 ██████████████
sql directInspection     28,543.3 ██████████████████
sql inspection           16,207.2 █████████████████
100,000 queries
graph inspection         18,072.8 █████████████████
sql directInspection    281,106.7 ██████████████████████
sql inspection          155,458.4 █████████████████████
```

Median estimated refresh cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection          1,153.6 ████████████
sql directInspection        401.5 ██████████
sql inspection              569.8 ███████████
100 queries
graph inspection          1,171.0 ████████████
sql directInspection        680.1 ███████████
sql inspection              720.8 ███████████
1,000 queries
graph inspection          1,328.6 ████████████
sql directInspection      3,213.5 ██████████████
sql inspection            2,221.4 █████████████
10,000 queries
graph inspection          2,905.0 ██████████████
sql directInspection     28,547.5 ██████████████████
sql inspection           16,280.1 █████████████████
100,000 queries
graph inspection         18,313.3 █████████████████
sql directInspection    281,111.4 ██████████████████████
sql inspection          155,531.3 █████████████████████
```

Median estimated replacement cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection          1,166.9 ████████████
sql directInspection        791.1 ████████████
sql inspection              929.0 ████████████
100 queries
graph inspection          1,184.2 ████████████
sql directInspection      1,069.8 ████████████
sql inspection            1,094.8 ████████████
1,000 queries
graph inspection          1,341.8 █████████████
sql directInspection      3,603.2 ██████████████
sql inspection            2,601.7 ██████████████
10,000 queries
graph inspection          2,918.2 ██████████████
sql directInspection     28,937.2 ██████████████████
sql inspection           16,737.0 █████████████████
100,000 queries
graph inspection         18,283.6 █████████████████
sql directInspection    281,567.8 ██████████████████████
sql inspection          155,988.2 █████████████████████
```

Preparation recovery bounds, in order of initial, edited and replaced sources.

- sql · ≥ 85 queries / ≥ 194 queries / ≥ 154 queries

### 10,000 sites · 19,800 unordered pairs

Engine | trials | median process peak MiB | load sites ms | build near ms | edit + refresh ms | export bytes
---|---:|---:|---:|---:|---:|---:
graph | 3 | 312.03 | 912.77 | 1,110.51 | 1,346.18 | 295,598.00
sql | 3 | 126.91 | 23.19 | 5,511.21 | 5,381.34 | 206,698.00

#### Radius

Method | p50 / p95 ms | trial p50 range | initial ms | +1% edit ms | +replacement ms
---|---:|---:|---:|---:|---:
graph point | 0.179 / 0.286 | 0.146–0.201 | 1,185.3 | 1,211.4 | 1,825.5
graph linked | 0.145 / 0.243 | 0.118–0.156 | 2,308.6 | 3,654.8 | 3,896.4
sql point | 1.529 / 2.086 | 1.508–1.588 | 382.9 | 392.4 | 796.9
sql linked | 0.543 / 0.761 | 0.539–0.567 | 5,894.1 | 11,221.0 | 11,574.6

Median estimated initial cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point               1,185.5 ████████████
graph linked              2,308.7 █████████████
sql point                   384.4 ██████████
sql linked                5,894.6 ███████████████
100 queries
graph point               1,205.3 ████████████
graph linked              2,320.3 █████████████
sql point                   535.9 ███████████
sql linked                5,948.0 ███████████████
1,000 queries
graph point               1,385.8 █████████████
graph linked              2,426.1 ██████████████
sql point                 1,931.8 █████████████
sql linked                6,433.0 ███████████████
10,000 queries
graph point               3,147.5 ██████████████
graph linked              3,813.5 ██████████████
sql point                15,566.0 █████████████████
sql linked               11,382.5 ████████████████
100,000 queries
graph point              19,253.3 █████████████████
graph linked             16,973.9 █████████████████
sql point               151,907.2 █████████████████████
sql linked               60,401.7 ███████████████████
```

Median estimated refresh cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point               1,211.6 ████████████
graph linked              3,654.9 ██████████████
sql point                   393.9 ██████████
sql linked               11,221.5 ████████████████
100 queries
graph point               1,231.4 ████████████
graph linked              3,666.5 ██████████████
sql point                   546.2 ███████████
sql linked               11,274.8 ████████████████
1,000 queries
graph point               1,411.9 █████████████
graph linked              3,772.3 ██████████████
sql point                 1,940.2 █████████████
sql linked               11,759.9 ████████████████
10,000 queries
graph point               3,171.1 ██████████████
graph linked              5,145.0 ███████████████
sql point                15,574.3 █████████████████
sql linked               16,763.8 █████████████████
100,000 queries
graph point              19,276.9 █████████████████
graph linked             18,199.9 █████████████████
sql point               151,915.5 █████████████████████
sql linked               65,832.7 ███████████████████
```

Median estimated replacement cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point               1,825.7 █████████████
graph linked              3,896.6 ██████████████
sql point                   798.4 ████████████
sql linked               11,575.1 ████████████████
100 queries
graph point               1,845.5 █████████████
graph linked              3,912.1 ██████████████
sql point                   955.7 ████████████
sql linked               11,628.5 ████████████████
1,000 queries
graph point               2,026.0 █████████████
graph linked              4,052.9 ██████████████
sql point                 2,325.8 █████████████
sql linked               12,113.5 ████████████████
10,000 queries
graph point               3,740.8 ██████████████
graph linked              5,426.2 ███████████████
sql point                15,959.9 █████████████████
sql linked               17,029.9 █████████████████
100,000 queries
graph point              19,846.6 █████████████████
graph linked             18,481.0 █████████████████
sql point               152,301.1 █████████████████████
sql linked               66,088.5 ███████████████████
```

Preparation recovery bounds, in order of initial, edited and replaced sources.

- graph · ≥ 46,705 queries / ≥ 98,924 queries / ≥ 86,295 queries
- sql · ≥ 5,836 queries / ≥ 11,515 queries / ≥ 11,379 queries

#### Inspection

Method | p50 / p95 ms | trial p50 range | initial ms | +1% edit ms | +replacement ms
---|---:|---:|---:|---:|---:
graph inspection | 0.170 / 0.244 | 0.136–0.192 | 2,765.3 | 4,111.4 | 4,842.4
sql directInspection | 1.899 / 2.628 | 1.862–2.086 | 386.1 | 395.6 | 807.5
sql inspection | 0.975 / 2.372 | 0.921–1.161 | 5,915.7 | 11,242.6 | 11,614.8

Median estimated initial cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection          2,765.4 ██████████████
sql directInspection        388.0 ██████████
sql inspection            5,916.6 ███████████████
100 queries
graph inspection          2,778.9 ██████████████
sql directInspection        588.5 ███████████
sql inspection            6,007.8 ███████████████
1,000 queries
graph inspection          2,933.6 ██████████████
sql directInspection      2,315.7 █████████████
sql inspection            6,895.2 ███████████████
10,000 queries
graph inspection          4,658.3 ███████████████
sql directInspection     19,363.4 █████████████████
sql inspection           15,760.7 █████████████████
100,000 queries
graph inspection         20,100.0 █████████████████
sql directInspection    189,841.1 █████████████████████
sql inspection          103,552.8 ████████████████████
```

Median estimated refresh cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection          4,111.6 ██████████████
sql directInspection        397.4 ██████████
sql inspection           11,243.5 ████████████████
100 queries
graph inspection          4,125.1 ██████████████
sql directInspection        598.9 ███████████
sql inspection           11,334.7 ████████████████
1,000 queries
graph inspection          4,281.6 ███████████████
sql directInspection      2,324.0 █████████████
sql inspection           12,276.5 ████████████████
10,000 queries
graph inspection          5,936.3 ███████████████
sql directInspection     19,371.8 █████████████████
sql inspection           21,191.6 █████████████████
100,000 queries
graph inspection         21,326.0 █████████████████
sql directInspection    189,849.5 █████████████████████
sql inspection          108,983.7 ████████████████████
```

Median estimated replacement cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection          4,842.5 ███████████████
sql directInspection        809.6 ████████████
sql inspection           11,615.7 ████████████████
100 queries
graph inspection          4,861.5 ███████████████
sql directInspection      1,007.7 ████████████
sql inspection           11,706.9 ████████████████
1,000 queries
graph inspection          5,034.0 ███████████████
sql directInspection      2,712.5 ██████████████
sql inspection           12,566.7 ████████████████
10,000 queries
graph inspection          6,698.8 ███████████████
sql directInspection     19,760.2 █████████████████
sql inspection           21,465.6 █████████████████
100,000 queries
graph inspection         22,088.5 █████████████████
sql directInspection    190,237.9 █████████████████████
sql inspection          109,257.7 ████████████████████
```

Preparation recovery bounds, in order of initial, edited and replaced sources.

- sql · ≥ 6,506 queries / ≥ 12,823 queries / ≥ 12,689 queries

### 25,000 sites · 49,650 unordered pairs

Engine | trials | median process peak MiB | load sites ms | build near ms | edit + refresh ms | export bytes
---|---:|---:|---:|---:|---:|---:
graph | 3 | 401.05 | 2,042.07 | 2,902.98 | 3,324.06 | 788,948.00
sql | 3 | 137.43 | 43.61 | 33,639.39 | 33,459.36 | 550,048.00

#### Radius

Method | p50 / p95 ms | trial p50 range | initial ms | +1% edit ms | +replacement ms
---|---:|---:|---:|---:|---:
graph point | 0.170 / 0.284 | 0.139–0.196 | 2,450.5 | 2,493.9 | 3,942.7
graph linked | 0.141 / 0.235 | 0.110–0.172 | 5,410.5 | 8,566.5 | 9,420.7
sql point | 2.958 / 3.343 | 2.891–2.986 | 434.0 | 457.3 | 933.3
sql linked | 0.636 / 0.851 | 0.611–0.660 | 34,041.7 | 67,971.8 | 67,068.3

Median estimated initial cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point               2,450.7 ██████████████
graph linked              5,410.6 ███████████████
sql point                   436.9 ███████████
sql linked               34,042.4 ██████████████████
100 queries
graph point               2,464.5 ██████████████
graph linked              5,421.6 ███████████████
sql point                   723.1 ███████████
sql linked               34,105.7 ██████████████████
1,000 queries
graph point               2,589.8 ██████████████
graph linked              5,521.0 ███████████████
sql point                 3,379.8 ██████████████
sql linked               34,681.5 ██████████████████
10,000 queries
graph point               4,049.5 ██████████████
graph linked              6,544.2 ███████████████
sql point                30,176.7 ██████████████████
sql linked               40,439.9 ██████████████████
100,000 queries
graph point              19,309.9 █████████████████
graph linked             19,398.0 █████████████████
sql point               298,145.6 ██████████████████████
sql linked               98,023.5 ████████████████████
```

Median estimated refresh cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point               2,494.0 ██████████████
graph linked              8,566.6 ████████████████
sql point                   460.2 ███████████
sql linked               67,972.4 ███████████████████
100 queries
graph point               2,507.8 ██████████████
graph linked              8,577.5 ████████████████
sql point                   746.4 ███████████
sql linked               68,035.7 ███████████████████
1,000 queries
graph point               2,633.1 ██████████████
graph linked              8,676.9 ████████████████
sql point                 3,401.8 ██████████████
sql linked               68,611.6 ███████████████████
10,000 queries
graph point               4,092.6 ██████████████
graph linked              9,868.2 ████████████████
sql point                30,198.7 ██████████████████
sql linked               74,369.9 ███████████████████
100,000 queries
graph point              19,353.0 █████████████████
graph linked             22,722.1 █████████████████
sql point               298,167.6 ██████████████████████
sql linked              131,953.6 ████████████████████
```

Median estimated replacement cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph point               3,942.8 ██████████████
graph linked              9,420.8 ████████████████
sql point                   936.2 ████████████
sql linked               67,069.0 ███████████████████
100 queries
graph point               3,959.6 ██████████████
graph linked              9,435.0 ████████████████
sql point                 1,222.4 ████████████
sql linked               67,132.3 ███████████████████
1,000 queries
graph point               4,112.2 ██████████████
graph linked              9,563.5 ████████████████
sql point                 3,824.0 ██████████████
sql linked               67,708.1 ███████████████████
10,000 queries
graph point               5,638.3 ███████████████
graph linked             10,848.9 ████████████████
sql point                30,611.4 ██████████████████
sql linked               73,466.5 ███████████████████
100,000 queries
graph point              20,898.7 █████████████████
graph linked             23,702.8 █████████████████
sql point               298,580.4 ██████████████████████
sql linked              131,050.1 ████████████████████
```

Preparation recovery bounds, in order of initial, edited and replaced sources.

- graph · ≥ 127,972 queries / ≥ 290,048 queries / ≥ 237,943 queries
- sql · ≥ 15,187 queries / ≥ 30,062 queries / ≥ 29,678 queries

#### Inspection

Method | p50 / p95 ms | trial p50 range | initial ms | +1% edit ms | +replacement ms
---|---:|---:|---:|---:|---:
graph inspection | 0.159 / 0.300 | 0.130–0.186 | 6,674.6 | 9,850.6 | 11,911.9
sql directInspection | 3.433 / 4.421 | 3.250–3.518 | 437.7 | 461.1 | 939.5
sql inspection | 1.184 / 2.888 | 1.085–1.247 | 34,075.5 | 68,005.6 | 67,144.3

Median estimated initial cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection          6,674.8 ███████████████
sql directInspection        441.0 ███████████
sql inspection           34,076.7 ██████████████████
100 queries
graph inspection          6,693.2 ███████████████
sql directInspection        762.7 ████████████
sql inspection           34,195.1 ██████████████████
1,000 queries
graph inspection          6,824.3 ███████████████
sql directInspection      3,874.4 ██████████████
sql inspection           35,271.4 ██████████████████
10,000 queries
graph inspection          7,991.6 ████████████████
sql directInspection     35,089.7 ██████████████████
sql inspection           46,034.6 ███████████████████
100,000 queries
graph inspection         22,155.4 █████████████████
sql directInspection    347,242.6 ██████████████████████
sql inspection          153,665.8 █████████████████████
```

Median estimated refresh cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection          9,850.7 ████████████████
sql directInspection        464.3 ███████████
sql inspection           68,006.8 ███████████████████
100 queries
graph inspection          9,863.6 ████████████████
sql directInspection        786.1 ████████████
sql inspection           68,125.2 ███████████████████
1,000 queries
graph inspection          9,980.3 ████████████████
sql directInspection      3,896.5 ██████████████
sql inspection           69,201.5 ███████████████████
10,000 queries
graph inspection         11,178.1 ████████████████
sql directInspection     35,111.8 ██████████████████
sql inspection           79,964.6 ████████████████████
100,000 queries
graph inspection         25,479.4 ██████████████████
sql directInspection    347,264.7 ██████████████████████
sql inspection          187,595.9 █████████████████████
```

Median estimated replacement cost in ms. Each block is 0.25 log₁₀(ms).

```text
1 queries
graph inspection         11,912.1 ████████████████
sql directInspection        942.8 ████████████
sql inspection           67,145.5 ███████████████████
100 queries
graph inspection         11,930.6 ████████████████
sql directInspection      1,264.5 ████████████
sql inspection           67,263.9 ███████████████████
1,000 queries
graph inspection         12,094.8 ████████████████
sql directInspection      4,319.0 ███████████████
sql inspection           68,340.2 ███████████████████
10,000 queries
graph inspection         13,491.9 █████████████████
sql directInspection     35,534.3 ██████████████████
sql inspection           79,103.3 ████████████████████
100,000 queries
graph inspection         27,793.2 ██████████████████
sql directInspection    347,687.2 ██████████████████████
sql inspection          186,734.6 █████████████████████
```

Preparation recovery bounds, in order of initial, edited and replaced sources.

- sql · ≥ 16,488 queries / ≥ 32,620 queries / ≥ 32,221 queries

## host-v1 · spatial 0.4.0 · AMD EPYC 9V74 80-Core Processor

[Raw trials](observations/host-linux.jsonl) · Linux x86_64 · {'duckdb': '2.0.1', 'psutil': '7.2.2'} · cloud overlay · unknown power mode

Host Relate v1.7.0 · debug · 1024 MiB · 120 s per phase · 10,000 row ceiling

### Dense


**100** · 3/3 trials verified

4,950 pairs · median on disk 45,201 bytes

Phase | p50 / p95 ms | min–max ms | load p50 ms | host / children / combined peak MiB
---|---:|---:|---:|---:
import | 85.3 / 86.2 | 52.4–86.2 | – | 28.5 / 13.4 / 38.4
preview | 49.9 / 51.9 | 32.1–51.9 | – | 27.3 / 5.3 / 32.5
join | 317.7 / 374.0 | 196.8–374.0 | – | 32.5 / 8.9 / 40.9
reopen | 25.8 / 51.3 | 16.8–51.3 | – | 20.3 / 0.0 / 20.3

**400** · 3/3 trials verified

79,800 pairs · median on disk 638,720 bytes

Phase | p50 / p95 ms | min–max ms | load p50 ms | host / children / combined peak MiB
---|---:|---:|---:|---:
import | 101.3 / 163.2 | 91.1–163.2 | – | 30.5 / 15.4 / 44.5
preview | 279.4 / 358.5 | 146.3–358.5 | – | 27.8 / 6.3 / 34.1
join | 4,664.2 / 5,142.8 | 3,693.5–5,142.8 | – | 49.4 / 48.8 / 95.6
reopen | 73.5 / 108.7 | 68.3–108.7 | – | 35.9 / 0.0 / 35.9

**1,000** · 0/3 trials verified

- skipped · row or 100k pair ceiling

**10,000** · 0/3 trials verified

- skipped · row or 100k pair ceiling
### Network


**1,000** · 3/3 trials verified

999 arcs · median on disk 67,995 bytes

Phase | p50 / p95 ms | min–max ms | load p50 ms | host / children / combined peak MiB
---|---:|---:|---:|---:
create | 55.2 / 55.8 | 40.2–55.8 | – | 27.2 / 0.0 / 27.2
index | 43.8 / 46.3 | 36.0–46.3 | – | 24.7 / 0.0 / 24.7
wire | 71.7 / 76.5 | 55.3–76.5 | – | 29.2 / 0.0 / 29.2
route1 | 148.9 / 188.1 | 140.7–188.1 | 83 | 31.2 / 9.7 / 40.1
reopen1 | 17.0 / 45.1 | 15.7–45.1 | – | 18.8 / 0.0 / 18.8
route20 | 253.6 / 338.5 | 233.3–338.5 | 96 | 31.9 / 20.1 / 51.2
reopen20 | 35.9 / 49.4 | 21.7–49.4 | – | 17.2 / 0.0 / 17.2

**10,000** · 3/3 trials verified

9,999 arcs · median on disk 1,266,978 bytes

Phase | p50 / p95 ms | min–max ms | load p50 ms | host / children / combined peak MiB
---|---:|---:|---:|---:
create | 229.1 / 316.2 | 164.6–316.2 | – | 40.8 / 0.0 / 40.8
index | 70.8 / 81.9 | 53.5–81.9 | – | 33.3 / 0.0 / 33.3
wire | 422.9 / 450.8 | 333.8–450.8 | – | 66.2 / 0.0 / 66.2
route1 | 1,166.3 / 1,280.6 | 1,082.0–1,280.6 | 890 | 85.8 / 46.3 / 113.1
reopen1 | 97.2 / 138.4 | 52.1–138.4 | – | 39.2 / 0.0 / 39.2
route20 | 2,095.3 / 2,937.7 | 1,940.6–2,937.7 | 907 | 85.9 / 141.0 / 209.5
reopen20 | 88.2 / 94.8 | 72.0–94.8 | – | 37.3 / 0.0 / 37.3

**100,000** · 0/3 trials verified

- skipped · row or 100k pair ceiling

**1,000,000** · 0/3 trials verified

- skipped · row or 100k pair ceiling
### Timetable


**1,000** · 3/3 trials verified

500 trips · median on disk 75,184 bytes

Phase | p50 / p95 ms | min–max ms | load p50 ms | host / children / combined peak MiB
---|---:|---:|---:|---:
import | 423.2 / 530.7 | 250.0–530.7 | – | 39.4 / 8.9 / 45.3
reopen | 37.2 / 41.2 | 19.3–41.2 | – | 28.9 / 0.0 / 28.9
transit | 158.2 / 160.2 | 123.1–160.2 | – | 34.4 / 8.0 / 41.4
verify | 37.8 / 49.1 | 32.7–49.1 | – | 17.5 / 0.0 / 17.5

**10,000** · 3/3 trials verified

5,000 trips · median on disk 656,649 bytes

Phase | p50 / p95 ms | min–max ms | load p50 ms | host / children / combined peak MiB
---|---:|---:|---:|---:
import | 2,963.7 / 3,421.2 | 2,108.4–3,421.2 | – | 57.6 / 24.4 / 76.4
reopen | 138.7 / 143.9 | 94.7–143.9 | – | 42.7 / 0.0 / 42.7
transit | 741.3 / 835.5 | 613.1–835.5 | – | 81.2 / 28.0 / 98.4
verify | 126.8 / 173.1 | 101.5–173.1 | – | 47.0 / 0.0 / 47.0

**100,000** · 0/3 trials verified

- skipped · row or 100k pair ceiling

**1,000,000** · 0/3 trials verified

- skipped · row or 100k pair ceiling
