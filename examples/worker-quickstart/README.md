# Four places in a module worker

Copy this directory anywhere. Use Node.js 22.12+ with npm and a modern
browser with WebAssembly and module workers. The lockfile exercises the
published 0.4.0 npm package, the 1.7.0 engine and Vite. No Rust checkout
or map service is needed.

```sh
npm ci
npm run dev
```

Open the printed URL with the **/field/** suffix. Expect **Pioneer
Courthouse**. Stop the dev server and check the optimized build too.

```sh
npm run build
npm run preview
```

The CSV contains four Portland points from the project quick start.
The worker imports them into memory, stores straight-line links within
100 metres and reads one neighbour of Pioneer Square. It closes the graph
before reporting the result. Reload to start over.

## Deploy and diagnose

Serve the complete `dist/` directory over HTTP at `/field/` or set
`base` in `vite.config.js` to the actual deployment prefix and rebuild.
Use HTTPS for a deployed application. Opening the HTML directly from a
file URL will not provide a module worker origin.

In the browser Network panel filter by `wasm`. Both requests should
return 200 with `Content-Type: application/wasm`. A 200 HTML fallback
usually means the URL points to the site's index page.

| Failed asset | What to check |
|---|---|
| `relate_bg*.wasm` | Database engine. Keep the explicit `@relate/relate-wasm` dependency, check the worker's `relateWasm` URL and use the matching engine version. |
| `relate_geo_web_bg*.wasm` | Spatial commands. Resolve the npm package's `spatial.wasm?url` export, keep the module and binary in the same deployment, and pass `spatialWasm` on first open. |
| Worker script | Keep `type: "module"`, Vite's ES worker format and dependency exclusions. Check the site's worker policy, MIME and base URL. |

The **raster** module has a separate WASM asset. This graph-only exercise
does not import or download it.

## Reinstall from a local cache

On a connected host with the target OS, CPU and npm version, run
`npm ci --cache ./npm-cache --no-audit --no-fund`. Copy this folder,
including the lockfile and that cache, to the disconnected host. Run

```sh
npm ci --offline --cache ./npm-cache --no-audit --no-fund
npm run build
npm run preview
```

Test this before travelling. An npm cache miss requires another connected
prefetch for the target. A spatial tarball alone does not include the
engine, Vite or platform-specific dependencies. This example serves local
files. It does not install a service worker or a persistent store.

## Check discovery and data sources

Run `node ontology.mjs` to compare sampled and exact discovery and recover
from a simulated metadata write failure. The script checks both kiosk names,
one run record and 33 relationships before and after the retry.

For the optional `node sources.mjs` exercise, keep this directory in the
checkout alongside `../../fixtures/`. Bring the eight files listed in
[SHA256SUMS](SHA256SUMS) with their relative paths when working offline.
They are synthetic inputs from commit `e90a325344c2c4d7e424b2910b79547f4c4a8671`.
Expect four downtown buildings, five survey points, ten places, six Overture
buildings and a warning for place-bad. The example rejects changed sources
and simulates an ignored range request without contacting an external host.
