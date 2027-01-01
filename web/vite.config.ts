import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { gzipSync } from "node:zlib";
import { build } from "esbuild";
import { defineConfig, type Plugin } from "vite";

const integrity = (bytes: Uint8Array) => "sha256-" + createHash("sha256").update(bytes).digest("base64");

// Browser and Node snippets need one dependency-free module. A separate
// build prevents Rollup splitting it with the app or rewriting WASM paths.
// Inline its compressed bytes only in the downloadable, portable programs.
function portableModule(): Plugin {
  return {
    name: "portable-live-module",
    enforce: "pre",
    async load(id) {
      if (!id.endsWith("/src/landing/live.ts?portable")) return;
      const [bundle, store, spatial] = await Promise.all([
        build({
          entryPoints: [id.split("?")[0]],
          bundle: true,
          format: "esm",
          minify: true,
          target: "es2022",
          metafile: true,
          write: false,
        }),
        readFile("node_modules/@relate/relate-wasm/relate_bg.wasm"),
        readFile("src/gen/relate_geo_web_bg.wasm"),
      ]);
      for (const file of Object.keys(bundle.metafile.inputs))
        if (file.startsWith("src/")) this.addWatchFile(resolve(file));
      const source = bundle.outputFiles[0].contents;
      const path = "assets/live-" + bundle.outputFiles[0].hash.replace(/[^a-z0-9]/gi, "") + ".mjs";
      if (!this.meta.watchMode) this.emitFile({ type: "asset", fileName: path, source });
      const portable = {
        path,
        integrity: integrity(source),
        compressed: gzipSync(source).toString("base64"),
        store: integrity(store),
        spatial: integrity(spatial),
      };
      return "export const portable = " + JSON.stringify(portable);
    },
  };
}

export default defineConfig({
  plugins: [portableModule()],
  // The relate-wasm store and the relate-geo-web bridge run in a dedicated
  // module worker (OPFS needs one).
  worker: { format: "es" },
  optimizeDeps: { include: ["h3-js"] },
  // Relative asset URLs, so the built app serves from a sub-path (GitHub
  // Pages hosts it under the showcase site's /app/).
  base: "./",
  // The Quarto guide and the copied JavaScript load these entries by name.
  resolve: { dedupe: ["@relate/relate-wasm"] },
  build: {
    rollupOptions: {
      input: {
        app: "index.html",
        demo: "demo.html",
        "demo-runtime": "src/landing/runtime.ts",
        guide: "src/guide/index.ts",
        fieldwork: "src/guide/fieldwork.ts",
      },
      preserveEntrySignatures: "exports-only",
      output: {
        entryFileNames: (chunk) =>
          ["guide", "fieldwork", "demo-runtime"].includes(chunk.name)
            ? "[name].js"
            : "assets/[name]-[hash].js",
      },
    },
  },
  server: {
    port: 5199,
    strictPort: true,
    fs: {
      allow: [".."],
      // Vite's default deny list includes `.git`, but this checkout can
      // live under `.git/gbuild/…` (a git worktree) — serve it anyway.
      deny: ["node_modules/.vite"],
    },
  },
  preview: { port: 5199, strictPort: true },
});
