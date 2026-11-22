import { defineConfig } from "vite";

export default defineConfig({
  // The relate-wasm store runs in a dedicated module worker (OPFS needs one).
  worker: { format: "es" },
  // Relative asset URLs, so the built app can be served from a sub-path
  // (the Quarto site copies it in as static assets — design D10/D11).
  base: "./",
  server: {
    port: 5198,
    strictPort: true,
    fs: {
      allow: [".."],
      // Vite's default deny list includes `.git`, but this checkout can
      // live under `.git/gbuild/…` (a git worktree) — serve it anyway.
      deny: ["node_modules/.vite"],
    },
  },
  preview: { port: 5198, strictPort: true },
});
