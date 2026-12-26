# Measuring the two Lonboard pages

An executed Quarto build on Portland's prepared store (63,507 directed arcs)
gave the following result. All sizes are bytes. **HTML** counts the decoded
document. **Gzip** counts the compressed HTTP body measured by the navigation
timing API. The two columns exclude headers, figures, styles, site navigation
assets and the opt-in maps. The separate previews cost about 316 KiB for 03
and 632 KiB for 14 as PNGs.

| Page | HTML | Gzip | Result check (ms) | Sampled initial JS heap peak |
|---|---:|---:|---:|---:|
| 03 before | 16,902,235 | 5,961,205 | 538 | 2,881,064 |
| 03 after | 67,688 | 15,581 | 222 | 2,090,240 |
| 14 before | 13,566,062 | 5,611,382 | 390 | 2,025,328 |
| 14 after | 88,074 | 20,560 | 223 | 2,161,356 |

One local Linux x86-64 run on AMD EPYC 9V74, Chromium 156 with SwiftShader,
Quarto 1.11.10, Lonboard 0.17.0, Relate 1.7.0, Node 24.22.3.
Each navigation used a fresh browser context, loopback HTTP and blocked
external requests. Time runs from navigation start through load and checking
the first numeric cell output. The old pages cannot start their remote
widget loader under these conditions. This compares access to the static
result. It does not estimate interactive readiness on a phone.

The original pages held three and two copies of 4,390,209 bytes of
Lonboard module text. The revised documents embed zero copies. Both use
one 4,390,189-byte module at a shared URL on activation, plus the widget
manager, local Parquet decoder, scripts, fonts and the chosen scene.
Resource reuse depends on browser caching. Selecting all scenes in turn
and unloading each frame gave sampled JS heap peaks of 44,508,740 and
45,815,012 bytes. Samples at 50 ms intervals can miss short spikes.
DOM, process, WebAssembly and GPU memory are outside that V8 counter.
The 14 initial heap sample rose slightly even as the document shrank.
[Notebook 14](../notebooks/14-arrow-all-the-way.qmd) measures Python
allocations and process memory separately.

## Repeat the measurement

Build the web app with `npm ci && npm run build` under `web/`. Use the
[site environment](../../.github/workflows/site.yml) with a prepared
`examples/data/pdx` and a working DuckDB spatial extension. Render
the two notebooks with the same kernel environment and store before and
after the change. Keep the original HTML files from commit `6597704` in
a separate directory under their original names. From the checkout root
with that environment on PATH, run

```sh
export QUARTO_PYTHON="$(command -v python)"
python examples/site/_notebooks.py
for n in 03 14; do
  quarto render examples/site/notebooks/"$n"-*.qmd --execute --no-cache --no-execute-daemon
done
cd web
NOTEBOOK_BASELINE=/path/to/baseline node scripts/test-notebook-maps.mjs
```

Omit the environment variable to test just the current pages. Set
`CHROME_BIN` if using Chromium outside Chrome's standard path.
The script rejects any initial HTML above 250,000 bytes, inline widget
state, eager map downloads, failed local requests or broken interactions.
Run it with `--omit-decoder` to deliberately return a 404. It must show a
fallback and then exit with the page and decoder URL. This injection
changes only the intercepted response.
